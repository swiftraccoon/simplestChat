// Worker pool management for mediasoup

use crate::media::config::{MediaConfig, clamped_socket_buffer, kernel_socket_buffer_max};
use crate::media::types::{MediaError, MediaResult};
use crate::saturation::{WorkerThreadInfo, WorkerThreads};
use crate::sync::{Mutex, RwLock as SyncRwLock};
use anyhow::Result;
use mediasoup::prelude::*;
use mediasoup::types::data_structures::SocketFlags;
use mediasoup::webrtc_server::EmptyListError;
use mediasoup::worker::WorkerId;
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{Mutex as TokioMutex, RwLock};
use tracing::{debug, error, info, warn};

/// Consumers remain the primary cost signal; reserved and registered routers
/// break ties so rooms created before media starts spread across the pool.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct WorkerLoad {
    consumers: usize,
    routers: usize,
}

/// Unavailable workers have no load entry and must not win against live ones.
fn select_worker_by_load(
    loads: impl IntoIterator<Item = Option<WorkerLoad>>,
) -> MediaResult<(usize, WorkerLoad)> {
    loads
        .into_iter()
        .enumerate()
        .filter_map(|(index, count)| count.map(|count| (index, count)))
        .min_by_key(|(_, count)| *count)
        .ok_or_else(|| MediaError::WorkerError("No live media workers available".to_string()))
}

fn worker_has_capacity(worker_closed: bool, server_closed: Option<bool>) -> bool {
    !worker_closed && server_closed == Some(false)
}

/// Owns one pending or registered router's contribution to allocation load.
///
/// Move this into the room's router entry after creation. Dropping it refunds
/// the reservation synchronously, including on errors, future cancellation,
/// room removal, and manager shutdown. It must not be cloned or released by a
/// spawned task: subsequent allocations must observe cleanup immediately.
#[must_use = "dropping the reservation releases the worker's router load"]
pub(crate) struct RouterLoadReservation {
    worker_id: WorkerId,
    worker_load: Arc<Mutex<HashMap<WorkerId, usize>>>,
}

impl Drop for RouterLoadReservation {
    fn drop(&mut self) {
        let mut load = self.worker_load.lock();
        // A retired worker's entry may already have been removed. Its ID is
        // never reused, so this cannot decrement a replacement worker's load.
        if let Some(count) = load.get_mut(&self.worker_id) {
            *count = count.saturating_sub(1);
        }
    }
}

// The vendor initializes this slot on the native worker thread itself. Its
// destructor runs after the native loop and the vendor's exit callback return.
thread_local! {
    static WORKER_LIFETIME: std::cell::RefCell<Option<NativeWorkerLifetime>> =
        const { std::cell::RefCell::new(None) };
}

struct NativeWorkerLifetime {
    active: tokio::sync::watch::Sender<usize>,
    // Keep the vendor manager alive until every native loop has exited. Its
    // last destructor can otherwise block the async shutdown coordinator.
    _manager: mediasoup::worker_manager::WorkerManager,
}

impl Drop for NativeWorkerLifetime {
    fn drop(&mut self) {
        self.active.send_modify(|active| *active -= 1);
    }
}

/// Manages a pool of mediasoup Workers
pub struct WorkerManager {
    /// Serializes pool changes without blocking reads of healthy capacity during
    /// native worker/listener creation. Shutdown and recovery share this order.
    reconfiguration: TokioMutex<()>,
    active_threads: tokio::sync::watch::Sender<usize>,
    workers: Arc<RwLock<Vec<Worker>>>,
    // Selection and reservation share this short synchronous critical section.
    // No native IPC or await is allowed while it is held.
    worker_load: Arc<Mutex<HashMap<WorkerId, usize>>>,
    webrtc_servers: Arc<RwLock<HashMap<WorkerId, WebRtcServer>>>,
    worker_consumer_counts: Arc<SyncRwLock<HashMap<WorkerId, Arc<AtomicUsize>>>>,
    config: Arc<MediaConfig>,
    mediasoup_worker_manager: Arc<mediasoup::worker_manager::WorkerManager>,
    /// Worker deaths are queued here for the room manager's recovery task.
    deaths: tokio::sync::mpsc::Sender<WorkerId>,
    death_events: Mutex<Option<tokio::sync::mpsc::Receiver<WorkerId>>>,
    /// Each worker's position in the pool and native thread, for the
    /// per-worker CPU monitor.
    worker_threads: SyncRwLock<HashMap<WorkerId, WorkerThreadInfo>>,
    /// Workers the saturation monitor reports as CPU saturated: placement
    /// avoids them and rooms on them refuse fresh joins.
    saturated_workers: SyncRwLock<HashSet<WorkerId>>,
}

/// The listeners of one worker's WebRtcServer: UDP on its dedicated port and,
/// when enabled, ICE-TCP on the same port number. mediasoup derives every
/// transport's ICE candidates from these, filtered by the transport's
/// `enable_udp`/`enable_tcp`. The socket buffers come from the configuration
/// (0 keeps the kernel default); the worker applies them with `SO_RCVBUF` and
/// `SO_SNDBUF`, which the kernel clamps to its `net.core` ceilings.
///
/// # Errors
/// `EmptyListError` for a configuration without a listener, which
/// `MediaConfig::validate` refuses before any worker starts.
fn webrtc_server_listen_infos(
    port: u16,
    tcp: bool,
    config: &MediaConfig,
) -> Result<WebRtcServerListenInfos, EmptyListError> {
    let buffer = |bytes: u32| (bytes > 0).then_some(bytes);
    // mediasoup sets IPV6_V6ONLY only from this flag; without it a `::` socket
    // claims both families and collides with `0.0.0.0` on the same port.
    let info = |protocol, listener: &ListenInfo| ListenInfo {
        protocol,
        ip: listener.ip,
        announced_address: listener.announced_address.clone(),
        port: Some(port),
        port_range: None,
        flags: listener.ip.is_ipv6().then_some(SocketFlags {
            ipv6_only: true,
            udp_reuse_port: false,
        }),
        send_buffer_size: buffer(config.webrtc_send_buffer_bytes),
        recv_buffer_size: buffer(config.webrtc_recv_buffer_bytes),
        expose_internal_ip: false,
    };
    let listeners = &config.webrtc_transport_config.listen_ips;
    let mut entries = Vec::with_capacity(listeners.len() * 2);
    for listener in listeners {
        entries.push(info(Protocol::Udp, listener));
        if tcp {
            entries.push(info(Protocol::Tcp, listener));
        }
    }
    WebRtcServerListenInfos::try_from(entries)
}

/// The kernel grants at most `net.core.rmem_max`/`wmem_max` per socket and
/// says nothing when it clamps a larger request, so a deployment that has not
/// raised those sysctls silently keeps the default buffers. Say so once at
/// startup; the worker's own `info` debug tag prints the granted sizes (the
/// kernel reports twice the request, its bookkeeping allowance included).
fn warn_if_kernel_clamps_socket_buffers(config: &MediaConfig) {
    for (name, requested, sysctl) in [
        (
            "WEBRTC_RECV_BUFFER_BYTES",
            config.webrtc_recv_buffer_bytes,
            "rmem_max",
        ),
        (
            "WEBRTC_SEND_BUFFER_BYTES",
            config.webrtc_send_buffer_bytes,
            "wmem_max",
        ),
    ] {
        if let Some(ceiling) = clamped_socket_buffer(requested, kernel_socket_buffer_max(sysctl)) {
            warn!(
                "{name}={requested} exceeds net.core.{sysctl}={ceiling}: the kernel clamps \
                 each media worker's socket buffer to {ceiling} bytes, which dropped inbound \
                 media under load; raise the sysctl on the host to apply the configured size"
            );
        }
    }
}

/// Linux thread IDs of the mediasoup worker threads in this process. The
/// kernel truncates the crate's `mediasoup-worker-<id>` thread name to 15
/// bytes, so a worker's thread is learned by diffing this set around its
/// creation. Empty where `/proc` is absent.
pub(crate) fn mediasoup_thread_ids() -> HashSet<u32> {
    let Ok(entries) = std::fs::read_dir("/proc/self/task") else {
        return HashSet::new();
    };
    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let tid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let comm = std::fs::read_to_string(entry.path().join("comm")).ok()?;
            comm.starts_with("mediasoup-worke").then_some(tid)
        })
        .collect()
}

impl WorkerManager {
    /// Creates a new `WorkerManager` with the specified configuration
    ///
    /// # Errors
    /// Returns an error if worker creation fails
    pub async fn new(config: Arc<MediaConfig>) -> Result<Self> {
        config.validate()?;
        let num_workers = config.worker_config.num_workers;
        info!("Creating WorkerManager with {} workers", num_workers);

        let mediasoup_worker_manager = Arc::new(mediasoup::worker_manager::WorkerManager::new());
        let (deaths, death_events) = tokio::sync::mpsc::channel(64);
        let mut workers = Vec::with_capacity(num_workers);
        let mut worker_load = HashMap::new();
        let mut webrtc_servers = HashMap::new();
        let mut worker_consumer_counts = HashMap::new();

        let active_threads = tokio::sync::watch::channel(0).0;
        let mut worker_threads = HashMap::new();
        warn_if_kernel_clamps_socket_buffers(&config);

        // Create all workers
        for i in 0..num_workers {
            let (worker, tid) = Self::create_worker_with_manager(
                &config.worker_config,
                &mediasoup_worker_manager,
                &active_threads,
            )
            .await?;
            let worker_id = worker.id();
            worker_threads.insert(
                worker_id,
                WorkerThreadInfo {
                    worker_id,
                    index: i,
                    tid,
                },
            );

            info!(
                "Created worker {} with id: {} (thread {:?})",
                i, worker_id, tid
            );

            // Set up worker event handlers
            Self::setup_worker_handlers(&worker, i, deaths.clone());

            // Create a WebRtcServer for this worker on a dedicated port
            let port = config.worker_port(i)?;
            let server_options = WebRtcServerOptions::new(webrtc_server_listen_infos(
                port,
                config.webrtc_server_tcp,
                &config,
            )?);
            let webrtc_server = worker
                .create_webrtc_server(server_options)
                .await
                .map_err(|e| {
                    MediaError::WorkerError(format!(
                        "Failed to create WebRtcServer on port {port} for worker {worker_id}: {e}"
                    ))
                })?;
            info!(
                "Created WebRtcServer on port {} ({}) for worker {} (index {})",
                port,
                if config.webrtc_server_tcp {
                    "UDP and TCP"
                } else {
                    "UDP"
                },
                worker_id,
                i
            );
            webrtc_servers.insert(worker_id, webrtc_server);

            worker_load.insert(worker_id, 0);
            worker_consumer_counts.insert(worker_id, Arc::new(AtomicUsize::new(0)));
            workers.push(worker);
        }

        Ok(Self {
            reconfiguration: TokioMutex::new(()),
            active_threads,
            workers: Arc::new(RwLock::new(workers)),
            worker_load: Arc::new(Mutex::new(worker_load)),
            webrtc_servers: Arc::new(RwLock::new(webrtc_servers)),
            worker_consumer_counts: Arc::new(SyncRwLock::new(worker_consumer_counts)),
            config,
            mediasoup_worker_manager,
            deaths,
            death_events: Mutex::new(Some(death_events)),
            worker_threads: SyncRwLock::new(worker_threads),
            saturated_workers: SyncRwLock::new(HashSet::new()),
        })
    }

    /// Marks a worker as CPU saturated or not; the saturation monitor owns the
    /// decision, placement and admission only read it.
    pub fn set_worker_saturated(&self, worker_id: WorkerId, saturated: bool) {
        let mut set = self.saturated_workers.write();
        if saturated {
            set.insert(worker_id);
        } else {
            set.remove(&worker_id);
        }
    }

    pub fn worker_saturated(&self, worker_id: WorkerId) -> bool {
        self.saturated_workers.read().contains(&worker_id)
    }

    /// The death queue, handed once to the recovery task that owns it.
    pub fn take_death_events(&self) -> Option<tokio::sync::mpsc::Receiver<WorkerId>> {
        self.death_events.lock().take()
    }

    /// Queues a death exactly as the native callback does, for recovery tests.
    #[cfg(test)]
    pub(crate) fn simulate_death(&self, worker_id: WorkerId) -> bool {
        self.deaths.try_send(worker_id).is_ok()
    }

    /// Drops a live worker's listener and waits until its port can be bound
    /// again. A worker thread cannot be killed through the API, and this is
    /// the state a dead worker leaves behind for recreation.
    #[cfg(test)]
    pub(crate) async fn release_worker_listener(&self, worker_id: WorkerId) -> bool {
        let position = self
            .workers
            .read()
            .await
            .iter()
            .position(|worker| worker.id() == worker_id);
        let Some(port) = position.and_then(|pos| self.config.worker_port(pos).ok()) else {
            return false;
        };
        let Some(listener) = self.webrtc_servers.write().await.remove(&worker_id) else {
            return false;
        };
        drop(listener);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// Creates a single worker with the given configuration, returning the
    /// Linux thread it runs on when exactly one worker thread appeared.
    /// Callers create workers one at a time, so the diff is unambiguous.
    async fn create_worker_with_manager(
        config: &crate::media::config::WorkerConfig,
        manager: &mediasoup::worker_manager::WorkerManager,
        active: &tokio::sync::watch::Sender<usize>,
    ) -> Result<(Worker, Option<u32>)> {
        let mut worker_settings = config.to_worker_settings();
        active.send_modify(|count| *count += 1);
        let lifetime = Mutex::new(Some(NativeWorkerLifetime {
            active: active.clone(),
            _manager: manager.clone(),
        }));
        worker_settings.thread_initializer = Some(Arc::new(move || {
            WORKER_LIFETIME.with(|slot| *slot.borrow_mut() = lifetime.lock().take());
        }));

        let before = mediasoup_thread_ids();
        let worker = manager
            .create_worker(worker_settings)
            .await
            .map_err(|e| MediaError::WorkerError(format!("Failed to create worker: {e}")))?;
        let after = mediasoup_thread_ids();
        let mut fresh = after.difference(&before);
        let tid = match (fresh.next(), fresh.next()) {
            (Some(tid), None) => Some(*tid),
            _ => None,
        };

        Ok((worker, tid))
    }

    /// Sets up event handlers for a worker
    fn setup_worker_handlers(
        worker: &Worker,
        worker_index: usize,
        deaths: tokio::sync::mpsc::Sender<WorkerId>,
    ) {
        let worker_id = worker.id();

        // Handle worker death: allocation already excludes a closed worker; the
        // recovery task recreates it and closes its rooms with a rejoin notice.
        // .detach() — dropping the HandlerId would unregister the callback immediately
        worker
            .on_dead({
                move |reason| {
                    error!(
                        ?reason,
                        "Worker {} (index {}) died; queuing recreation and room recovery",
                        worker_id,
                        worker_index
                    );
                    if deaths.try_send(worker_id).is_err() {
                        error!(
                            "Worker death queue is unavailable; worker {} will not be recreated \
                                until restart",
                            worker_id
                        );
                    }
                }
            })
            .detach();

        // Observe new shared UDP/ICE-TCP listeners.
        worker
            .on_new_webrtc_server({
                move |webrtc_server| {
                    debug!("New WebRTC server created on worker {}", worker_index);

                    webrtc_server
                        .on_close({
                            move || {
                                debug!("WebRTC server closed on worker {}", worker_index);
                            }
                        })
                        .detach();
                }
            })
            .detach();
    }

    /// Reserves a router slot on an open worker with an open shared listener.
    ///
    /// Consumer count is the primary score; pending and registered router
    /// counts break ties. Selection and increment are serialized so concurrent
    /// empty-room creation does not repeatedly choose the same worker.
    /// The returned reservation must live with the registered router entry.
    ///
    /// # Errors
    /// Returns `MediaError::WorkerError` if no eligible worker is available or
    /// its router reservation count cannot be incremented.
    pub(crate) async fn reserve_worker(&self) -> MediaResult<(Worker, RouterLoadReservation)> {
        let workers = self.workers.read().await;
        let servers = self.webrtc_servers.read().await;

        let mut load = self.worker_load.lock();
        let consumer_counts = self.worker_consumer_counts.read();
        let saturated = self.saturated_workers.read().clone();
        // One pass over the pool, read lazily under the locks held above.
        let candidates = |skip_saturated: bool| {
            let (servers, load, consumer_counts, saturated) =
                (&*servers, &*load, &*consumer_counts, &saturated);
            workers.iter().map(move |worker| {
                let worker_id = worker.id();
                if !worker_has_capacity(
                    worker.closed(),
                    servers.get(&worker_id).map(WebRtcServer::closed),
                ) || (skip_saturated && saturated.contains(&worker_id))
                {
                    return None;
                }
                Some(WorkerLoad {
                    consumers: consumer_counts.get(&worker_id)?.load(Ordering::Relaxed),
                    routers: *load.get(&worker_id)?,
                })
            })
        };
        // A saturated worker is skipped while another can host the router;
        // when every worker is saturated the least loaded one still does, so
        // reconnects and admitted lobby members keep working. The second pass
        // runs only when the first finds no candidate.
        let (best_idx, best_load) = select_worker_by_load(candidates(true))
            .or_else(|_| select_worker_by_load(candidates(false)))?;

        let worker = workers[best_idx].clone();
        let worker_id = worker.id();

        let reserved_load = best_load.routers.checked_add(1).ok_or_else(|| {
            MediaError::WorkerError("Worker router reservation count exhausted".to_string())
        })?;
        load.insert(worker_id, reserved_load);
        drop(load);
        drop(consumer_counts);
        let reservation = RouterLoadReservation {
            worker_id,
            worker_load: Arc::clone(&self.worker_load),
        };

        debug!(
            "Selected worker {} (index {}, {} consumers, {} router reservations)",
            worker_id, best_idx, best_load.consumers, reserved_load
        );
        Ok((worker, reservation))
    }

    /// Gets the WebRtcServer associated with a worker.
    ///
    /// # Errors
    /// Returns `MediaError::WorkerError` if no open WebRtcServer exists for the given worker_id
    pub async fn get_webrtc_server(&self, worker_id: WorkerId) -> MediaResult<WebRtcServer> {
        let servers = self.webrtc_servers.read().await;
        servers
            .get(&worker_id)
            .filter(|server| !server.closed())
            .cloned()
            .ok_or_else(|| {
                MediaError::WorkerError(format!("No open WebRtcServer for worker: {worker_id}"))
            })
    }

    /// Gets the consumer counter for a specific worker (for real-time tracking)
    pub(crate) fn get_consumer_counter(&self, worker_id: WorkerId) -> Option<Arc<AtomicUsize>> {
        let counts = self.worker_consumer_counts.read();
        counts.get(&worker_id).cloned()
    }

    /// Counts workers with an open shared WebRTC listener without making IPC requests.
    pub async fn live_worker_count(&self) -> usize {
        let workers = self.workers.read().await;
        let servers = self.webrtc_servers.read().await;
        workers
            .iter()
            .filter(|worker| {
                worker_has_capacity(
                    worker.closed(),
                    servers.get(&worker.id()).map(WebRtcServer::closed),
                )
            })
            .count()
    }

    /// Gets pending plus registered router counts for allocation tie-breaking.
    pub async fn get_load_distribution(&self) -> HashMap<WorkerId, usize> {
        self.worker_load.lock().clone()
    }

    /// Checks if a worker is still alive
    pub async fn is_worker_alive(&self, worker_id: WorkerId) -> bool {
        let workers = self.workers.read().await;
        workers.iter().any(|w| w.id() == worker_id && !w.closed())
    }

    /// Replaces a dead worker with a new one on the same listener port.
    ///
    /// The replacement is fully built before the registries change, so a
    /// failure leaves the dead entry in place (already excluded from
    /// allocation) for a later attempt instead of silently shrinking the pool.
    ///
    /// # Errors
    /// Returns an error if the worker or its listener cannot be created; the
    /// pool is unchanged in that case.
    pub async fn recreate_worker(&self, dead_worker_id: WorkerId) -> MediaResult<()> {
        warn!("Recreating dead worker: {}", dead_worker_id);

        let _reconfiguration = self.reconfiguration.lock().await;
        let position = self
            .workers
            .read()
            .await
            .iter()
            .position(|worker| worker.id() == dead_worker_id);
        let Some(pos) = position else {
            warn!(
                "Worker {} is not in the pool; nothing to recreate",
                dead_worker_id
            );
            return Ok(());
        };

        let (new_worker, tid) = Self::create_worker_with_manager(
            &self.config.worker_config,
            &self.mediasoup_worker_manager,
            &self.active_threads,
        )
        .await
        .map_err(|e| MediaError::WorkerError(format!("Failed to recreate worker: {e}")))?;
        let new_worker_id = new_worker.id();
        info!(
            "Created replacement worker with id: {} (thread {:?})",
            new_worker_id, tid
        );
        Self::setup_worker_handlers(&new_worker, pos, self.deaths.clone());

        // The listener reuses the dead worker's port so announced addresses stay stable.
        let port = self.config.worker_port(pos).map_err(|error| {
            MediaError::ConfigurationError(format!("Invalid worker port configuration: {error}"))
        })?;
        let listen_infos = webrtc_server_listen_infos(
            port,
            self.config.webrtc_server_tcp,
            &self.config,
        )
        .map_err(|error| {
            MediaError::ConfigurationError(format!("Invalid media listener configuration: {error}"))
        })?;
        let server_options = WebRtcServerOptions::new(listen_infos);
        let webrtc_server = new_worker
            .create_webrtc_server(server_options)
            .await
            .map_err(|e| {
                MediaError::WorkerError(format!(
                    "Failed to create WebRtcServer for replacement worker {new_worker_id}: {e}"
                ))
            })?;

        // Swap the registries only now that the replacement is ready.
        // Acquire both registries before changing either; cancellation while
        // waiting cannot leave a partially installed replacement. Reconfiguration
        // holds the slot stable while native creation runs without registry locks.
        let mut workers = self.workers.write().await;
        let mut servers = self.webrtc_servers.write().await;
        let old_worker = std::mem::replace(&mut workers[pos], new_worker);
        servers.remove(&dead_worker_id);
        servers.insert(new_worker_id, webrtc_server);
        {
            let mut load = self.worker_load.lock();
            load.remove(&dead_worker_id);
            load.insert(new_worker_id, 0);
        }
        {
            let mut counts = self.worker_consumer_counts.write();
            counts.remove(&dead_worker_id);
            counts.insert(new_worker_id, Arc::new(AtomicUsize::new(0)));
        }
        {
            let mut threads = self.worker_threads.write();
            threads.remove(&dead_worker_id);
            threads.insert(
                new_worker_id,
                WorkerThreadInfo {
                    worker_id: new_worker_id,
                    index: pos,
                    tid,
                },
            );
        }
        self.saturated_workers.write().remove(&dead_worker_id);
        drop(old_worker);

        info!(
            "Replacement worker {} fully initialized with WebRtcServer on port {}",
            new_worker_id, port
        );
        Ok(())
    }

    /// Release the pool and wait up to two seconds for native worker exit.
    /// A retained handle or delayed exit returns a timeout. A later call may
    /// observe completion after the holder releases its worker or listener.
    pub async fn shutdown(&self) -> Result<()> {
        crate::shutdown::run_stage(
            "media workers",
            std::time::Duration::from_secs(2),
            self.stop_workers(),
        )
        .await
    }

    async fn stop_workers(&self) -> Result<()> {
        info!("Shutting down all workers");
        let _reconfiguration = self.reconfiguration.lock().await;

        // Match recovery's lock order and obtain both locks before mutating.
        let mut workers = self.workers.write().await;
        let mut servers = self.webrtc_servers.write().await;
        // Drop WebRtcServers first (they reference workers).
        servers.clear();

        // Dropping the last worker handle requests close on the native executor.
        workers.clear();
        drop(servers);
        drop(workers);

        self.worker_load.lock().clear();
        self.worker_consumer_counts.write().clear();
        self.worker_threads.write().clear();
        self.saturated_workers.write().clear();

        self.active_threads
            .subscribe()
            .wait_for(|count| *count == 0)
            .await?;
        info!("All native worker threads exited");
        Ok(())
    }
}

/// Reserves `count` contiguous UDP ports for a test pool. The sockets are
/// released on return, just before the native listeners bind the ports.
#[cfg(test)]
pub(crate) fn reserve_worker_ports(count: u16) -> u16 {
    for _ in 0..64 {
        let first = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let base = first.local_addr().unwrap().port();
        let rest: Option<Vec<std::net::UdpSocket>> = (1..count)
            .map(|offset| {
                base.checked_add(offset)
                    .and_then(|port| std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).ok())
            })
            .collect();
        if rest.is_some() {
            return base;
        }
    }
    panic!("could not reserve {count} contiguous local UDP ports");
}

impl WorkerThreads for WorkerManager {
    fn worker_threads(&self) -> Vec<WorkerThreadInfo> {
        let mut threads: Vec<WorkerThreadInfo> =
            self.worker_threads.read().values().copied().collect();
        threads.sort_by_key(|thread| thread.index);
        threads
    }

    fn set_worker_saturated(&self, worker_id: WorkerId, saturated: bool) {
        WorkerManager::set_worker_saturated(self, worker_id, saturated);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::config::WebRtcTransportConfig;

    async fn two_worker_manager() -> WorkerManager {
        let mut config = MediaConfig::default();
        config.worker_config.num_workers = 2;
        config.webrtc_server_port_base = reserve_worker_ports(2);
        WorkerManager::new(Arc::new(config)).await.unwrap()
    }

    async fn worker_ids(manager: &WorkerManager) -> Vec<WorkerId> {
        manager
            .workers
            .read()
            .await
            .iter()
            .map(Worker::id)
            .collect()
    }

    #[tokio::test]
    async fn shutdown_waits_for_the_last_external_native_handle_across_a_timeout() {
        let manager = two_worker_manager().await;
        let worker_id = worker_ids(&manager).await[0];
        let listener = manager.get_webrtc_server(worker_id).await.unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), manager.shutdown())
                .await
                .is_err()
        );
        assert_eq!(manager.live_worker_count().await, 0);
        drop(listener);
        tokio::time::timeout(std::time::Duration::from_secs(2), manager.shutdown())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*manager.active_threads.borrow(), 0);
    }

    #[tokio::test]
    async fn a_dual_stack_worker_binds_both_families_on_one_port() {
        // Without the v6-only flag the `::` bind fails with "address already in use".
        let mut config = MediaConfig::default();
        config.worker_config.num_workers = 1;
        config.webrtc_server_port_base = reserve_worker_ports(1);
        config.webrtc_transport_config = WebRtcTransportConfig::default()
            .with_public_ip("127.0.0.1".parse().unwrap())
            .with_announced_address("::1".parse().unwrap());
        let infos =
            webrtc_server_listen_infos(config.webrtc_server_port_base, false, &config).unwrap();
        let manager = WorkerManager::new(Arc::new(config)).await.unwrap();
        let ids = worker_ids(&manager).await;
        assert!(manager.get_webrtc_server(ids[0]).await.is_ok());
        manager.shutdown().await.unwrap();
        drop(infos);
    }

    #[test]
    fn listen_infos_come_only_from_the_configured_listeners() {
        let mut config = MediaConfig {
            webrtc_transport_config: WebRtcTransportConfig::default()
                .with_public_ip("127.0.0.1".parse().unwrap()),
            ..MediaConfig::default()
        };
        let infos = webrtc_server_listen_infos(40_000, true, &config).unwrap();
        assert_eq!(
            infos
                .iter()
                .map(|info| (info.protocol, info.announced_address.as_deref(), info.port))
                .collect::<Vec<_>>(),
            [
                (Protocol::Udp, Some("127.0.0.1"), Some(40_000)),
                (Protocol::Tcp, Some("127.0.0.1"), Some(40_000)),
            ],
            "UDP and ICE-TCP on the worker's port for the configured listener"
        );
        config.webrtc_transport_config.listen_ips.clear();
        assert!(
            webrtc_server_listen_infos(40_000, false, &config).is_err(),
            "a configuration without a listener is refused, not given a wildcard one"
        );
    }

    #[tokio::test]
    async fn recreate_worker_replaces_a_worker_whose_listener_is_gone() {
        let manager = two_worker_manager().await;
        let ids = worker_ids(&manager).await;
        assert!(manager.release_worker_listener(ids[0]).await);
        assert_eq!(manager.live_worker_count().await, 1);

        manager.recreate_worker(ids[0]).await.unwrap();

        assert_eq!(manager.live_worker_count().await, 2);
        let replaced = worker_ids(&manager).await;
        assert_ne!(replaced[0], ids[0], "the dead worker is replaced in place");
        assert_eq!(replaced[1], ids[1], "the live worker is untouched");
        assert!(manager.get_webrtc_server(replaced[0]).await.is_ok());
        assert!(manager.get_webrtc_server(ids[0]).await.is_err());
        let load = manager.get_load_distribution().await;
        assert_eq!(load.get(&replaced[0]), Some(&0));
        assert!(!load.contains_key(&ids[0]));
        assert!(manager.get_consumer_counter(replaced[0]).is_some());
        assert!(manager.get_consumer_counter(ids[0]).is_none());
        manager.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn native_worker_recreation_keeps_healthy_capacity_readable() {
        use futures_util::FutureExt;
        use std::sync::atomic::AtomicBool;

        let manager = Arc::new(two_worker_manager().await);
        let ids = worker_ids(&manager).await;
        assert!(manager.release_worker_listener(ids[0]).await);
        let readable = Arc::new(AtomicBool::new(false));
        let checked = readable.clone();
        let weak = Arc::downgrade(&manager);
        let _handler = manager.mediasoup_worker_manager.on_new_worker(move |_| {
            let Some(manager) = weak.upgrade() else {
                return;
            };
            // This callback runs inside the real replacement creation. Neither
            // readiness nor a new room on the other worker may wait for it.
            let ready = manager.live_worker_count().now_or_never() == Some(1);
            let allocated = manager.reserve_worker().now_or_never();
            let usable = allocated.is_some_and(|result| {
                result.is_ok_and(|(worker, _reservation)| worker.id() == ids[1])
            });
            checked.store(ready && usable, Ordering::Relaxed);
        });
        let retired = worker_ids(&manager).await[0];
        manager.recreate_worker(retired).await.unwrap();
        assert!(readable.load(Ordering::Relaxed));
        manager.shutdown().await.unwrap();
        assert!(manager.worker_threads().is_empty());
    }

    #[tokio::test]
    async fn recreate_worker_keeps_the_pool_when_the_replacement_cannot_bind() {
        let manager = two_worker_manager().await;
        let ids = worker_ids(&manager).await;

        // The worker is alive and still holds its port, so the replacement
        // cannot bind it; the pool must not lose the slot.
        let error = manager.recreate_worker(ids[0]).await.unwrap_err();
        assert!(matches!(error, MediaError::WorkerError(_)), "{error}");

        assert_eq!(manager.live_worker_count().await, 2);
        assert_eq!(worker_ids(&manager).await, ids);
        assert!(manager.get_webrtc_server(ids[0]).await.is_ok());
        manager.shutdown().await.unwrap();
    }

    fn load(consumers: usize, routers: usize) -> WorkerLoad {
        WorkerLoad { consumers, routers }
    }

    #[test]
    fn closed_workers_or_listeners_have_no_ready_capacity() {
        assert!(worker_has_capacity(false, Some(false)));
        assert!(!worker_has_capacity(true, Some(false)), "dead worker");
        assert!(!worker_has_capacity(false, Some(true)), "closed listener");
        assert!(!worker_has_capacity(true, Some(true)));
        assert!(
            !worker_has_capacity(false, None),
            "listener not initialized"
        );
    }

    #[test]
    fn worker_selection_skips_unavailable_workers() {
        assert_eq!(
            select_worker_by_load([None, Some(load(8, 1)), Some(load(3, 2)), None]).unwrap(),
            (2, load(3, 2)),
            "dead workers must not outrank live workers carrying calls"
        );
        assert_eq!(
            select_worker_by_load([None, Some(load(usize::MAX, usize::MAX))]).unwrap(),
            (1, load(usize::MAX, usize::MAX)),
            "a live worker remains selectable at any load"
        );
    }

    #[test]
    fn worker_selection_prioritizes_consumers_and_breaks_ties_by_router_load() {
        assert_eq!(
            select_worker_by_load([Some(load(1, 0)), Some(load(0, usize::MAX))]).unwrap(),
            (1, load(0, usize::MAX)),
            "router counts must not override the primary consumer score or overflow a sum"
        );
        assert_eq!(
            select_worker_by_load([Some(load(0, 3)), Some(load(0, 1)), Some(load(0, 2))]).unwrap(),
            (1, load(0, 1)),
            "rooms without consumers must spread by pending and registered router counts"
        );
        assert_eq!(
            select_worker_by_load([Some(load(7, 3)), Some(load(7, 1))]).unwrap(),
            (1, load(7, 1)),
            "router counts also break ties between workers already carrying media"
        );
        assert_eq!(
            select_worker_by_load([Some(load(0, 0)), Some(load(0, 0))]).unwrap(),
            (0, load(0, 0)),
            "equal scores keep a deterministic worker order"
        );
    }

    #[test]
    fn cancelling_a_reservation_refunds_load_without_a_runtime() {
        let worker_id = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        let worker_load = Arc::new(Mutex::new(HashMap::from([(worker_id, 1)])));
        let reservation = RouterLoadReservation {
            worker_id,
            worker_load: Arc::clone(&worker_load),
        };
        let mut future = Box::pin(async move {
            std::future::pending::<()>().await;
            drop(reservation);
        });
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(future.as_mut(), &mut context).is_pending());
        assert_eq!(worker_load.lock()[&worker_id], 1);
        drop(future);
        assert_eq!(worker_load.lock()[&worker_id], 0);
    }

    #[test]
    fn retired_worker_reservations_do_not_change_replacement_load() {
        let old_id = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        let new_id = "00000000-0000-4000-8000-000000000002".parse().unwrap();
        let worker_load = Arc::new(Mutex::new(HashMap::from([(old_id, 1)])));
        let reservation = RouterLoadReservation {
            worker_id: old_id,
            worker_load: Arc::clone(&worker_load),
        };
        {
            let mut load = worker_load.lock();
            load.remove(&old_id);
            load.insert(new_id, 4);
        }
        drop(reservation);
        assert_eq!(*worker_load.lock(), HashMap::from([(new_id, 4)]));
    }

    #[test]
    fn worker_selection_reports_no_live_capacity() {
        for loads in [vec![], vec![None], vec![None, None]] {
            assert!(matches!(
                select_worker_by_load(loads),
                Err(MediaError::WorkerError(message))
                    if message == "No live media workers available"
            ));
        }
    }

    #[tokio::test]
    async fn test_worker_creation() {
        // Do not compete with an application already listening on the default
        // media ports. Release an OS-selected port immediately before startup.
        let reservation = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut config = MediaConfig::default();
        config.worker_config.num_workers = 1;
        config.webrtc_server_port_base = reservation.local_addr().unwrap().port();
        drop(reservation);
        let config = Arc::new(config);
        let manager = WorkerManager::new(config).await;
        assert!(manager.is_ok());

        if let Ok(manager) = manager {
            assert_eq!(manager.live_worker_count().await, 1);
            let worker = manager.reserve_worker().await;
            assert!(worker.is_ok());
            assert_eq!(
                manager
                    .get_load_distribution()
                    .await
                    .values()
                    .sum::<usize>(),
                1
            );
            drop(worker);
            assert_eq!(
                manager
                    .get_load_distribution()
                    .await
                    .values()
                    .sum::<usize>(),
                0
            );

            // Keep the listener alive but remove it from the registry. This
            // exercises missing-listener exclusion without killing a worker.
            let (worker_id, listener) = {
                let mut servers = manager.webrtc_servers.write().await;
                let worker_id = *servers.keys().next().unwrap();
                (worker_id, servers.remove(&worker_id).unwrap())
            };
            assert!(!listener.closed());
            assert_eq!(manager.live_worker_count().await, 0);
            assert!(manager.reserve_worker().await.is_err());
            assert!(manager.get_webrtc_server(worker_id).await.is_err());
            assert_eq!(manager.get_load_distribution().await[&worker_id], 0);
            manager
                .webrtc_servers
                .write()
                .await
                .insert(worker_id, listener);
            assert!(manager.get_webrtc_server(worker_id).await.is_ok());
            assert_eq!(manager.live_worker_count().await, 1);
            manager.shutdown().await.unwrap();
            assert_eq!(manager.live_worker_count().await, 0);
        }
    }

    #[tokio::test]
    async fn reservation_avoids_saturated_workers_until_none_remain() {
        let manager = two_worker_manager().await;
        let ids = worker_ids(&manager).await;
        let (first, reservation) = manager.reserve_worker().await.unwrap();
        // The second router normally goes to the other, emptier worker.
        manager.set_worker_saturated(ids[1], true);
        assert!(manager.worker_saturated(ids[1]));
        let (second, second_reservation) = manager.reserve_worker().await.unwrap();
        assert_eq!(
            second.id(),
            first.id(),
            "a saturated worker is skipped while another can take the router"
        );
        manager.set_worker_saturated(ids[0], true);
        let (third, _third) = manager.reserve_worker().await.unwrap();
        assert_eq!(
            third.id(),
            ids[1],
            "when every worker is saturated the least loaded one still hosts the room"
        );
        manager.set_worker_saturated(ids[1], false);
        assert!(!manager.worker_saturated(ids[1]));
        drop((reservation, second_reservation));
    }

    #[test]
    fn worker_thread_lookup_survives_a_missing_proc() {
        // Where /proc is absent the set is empty and the gauge is simply missing.
        let _ = mediasoup_thread_ids();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn worker_threads_are_discovered_from_proc() {
        let manager = two_worker_manager().await;
        let threads = manager.worker_threads();
        assert_eq!(threads.len(), 2);
        for thread in &threads {
            let tid = thread.tid.expect("worker thread id is known on Linux");
            let comm = std::fs::read_to_string(format!("/proc/self/task/{tid}/comm")).unwrap();
            assert!(comm.starts_with("mediasoup-worke"), "{comm}");
        }
        assert_ne!(threads[0].tid, threads[1].tid);
        assert_eq!(
            threads.iter().map(|t| t.index).collect::<Vec<_>>(),
            vec![0, 1]
        );
    }
}
