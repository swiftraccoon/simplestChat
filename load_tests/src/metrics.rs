use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

mod measurement;
pub use measurement::*;
pub use simplestchat_load_test::LatencyStats;

/// Metrics collected during a test client session
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientMetrics {
    pub client_id: String,
    pub room_id: String,
    pub connection_successful: bool,
    pub connection_time_ms: u64,
    pub time_to_first_media_sent_ms: Option<u64>,
    pub time_to_first_media_received_ms: Option<u64>,
    pub total_packets_sent: u64,
    pub total_packets_received: u64,
    pub total_bytes_sent: u64,
    pub total_bytes_received: u64,
    /// Lifetime keyframes generated; a requested one is 19 packets in place
    /// of 4, so the offered packet rate depends on server feedback.
    #[serde(default)]
    pub keyframes_generated: u64,
    #[serde(default)]
    pub keyframes_requested: u64,
    /// Bandwidth estimates the SFU reported for this client's downlink. A
    /// nonzero count proves the transport-cc feedback loop ran.
    #[serde(default)]
    pub bandwidth_estimates: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_available_bitrate: Option<u32>,
    /// Each estimate the SFU pushed, as [ms since the client started, bit/s],
    /// so a collapse can be dated against the run's other timelines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bandwidth_timeline: Vec<[u64; 2]>,
    /// Every UDP datagram the client's transports sent (RTP, RTCP, STUN and
    /// DTLS): what the server's media workers received from it.
    #[serde(default)]
    pub datagrams_sent: u64,
    pub errors: Vec<String>,
    pub session_duration_ms: u64,
    pub producers_created: u32,
    pub consumers_created: u32,
    pub signaling_latencies: SignalingLatencyReport,
    pub reconnections: u32,
    pub reconnection_failures: u32,
    pub connection_attempts: Vec<ConnectionAttempt>,
    pub measurement: MeasurementMetrics,
    pub consumer_delivery: Vec<ConsumerDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<DiagnosticReport>,
}

/// Opt-in, bounded lifecycle evidence. Times are relative to client creation,
/// not the measurement window. No packet-by-packet events are collected.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticReport {
    pub events: Vec<DiagnosticEntry>,
    pub snapshots: Vec<DiagnosticEntry>,
    /// Separate from ordinary pre-close capacity; older reports omit this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receiver_stalls: Vec<DiagnosticEntry>,
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEntry {
    pub attempt: usize,
    pub elapsed_ms: u64,
    pub kind: String,
    pub details: serde_json::Value,
}

const MAX_DIAGNOSTIC_EVENTS: usize = 4096;
const MAX_DIAGNOSTIC_SNAPSHOTS: usize = 128;
const MAX_RECEIVER_STALL_SNAPSHOTS: usize = 8;
const MAX_RECEIVER_STALL_BYTES: usize = 256 * 1024;

/// Signaling latency report per operation
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalingLatencyReport {
    pub operations: HashMap<String, LatencyStats>,
}

/// Real-time metrics collector (thread-safe)
/// The SFU pushes an estimate every 10 s at most, so this covers hours.
const MAX_BANDWIDTH_SAMPLES: usize = 1_024;

pub struct MetricsCollector {
    client_id: String,
    room_id: std::sync::Mutex<String>,
    start_time: Instant,
    pub(crate) observations: Measurements,
    connection_successful: AtomicBool,
    connection_time_ms: AtomicU64,
    first_media_sent: AtomicU64,     // 0 = not set
    first_media_received: AtomicU64, // 0 = not set
    packets_sent: AtomicU64,
    keyframes_generated: AtomicU64,
    keyframes_requested: AtomicU64,
    bandwidth_estimates: AtomicU64,
    bandwidth_timeline: std::sync::Mutex<Vec<[u64; 2]>>,
    last_available_bitrate: AtomicU64,
    packets_received: AtomicU64,
    datagrams_sent: std::sync::Arc<AtomicU64>,
    bytes_sent: AtomicU64,
    bytes_received: AtomicU64,
    producers_created: AtomicU64,
    consumers_created: AtomicU64,
    errors: std::sync::Mutex<Vec<String>>,
    signaling_latencies: std::sync::Mutex<HashMap<String, std::collections::BTreeMap<u64, u64>>>,
    reconnections: AtomicU64,
    reconnection_failures: AtomicU64,
    diagnostics_enabled: AtomicBool,
    diagnostics: std::sync::Mutex<DiagnosticReport>,
}

impl MetricsCollector {
    #[cfg(test)]
    pub fn new(client_id: String) -> Self {
        Self::with_window(
            client_id,
            std::sync::Arc::new(MeasurementWindow::new(
                Instant::now(),
                std::time::Duration::from_secs(30),
            )),
        )
    }

    pub fn with_window(client_id: String, window: std::sync::Arc<MeasurementWindow>) -> Self {
        let now = Instant::now();
        Self {
            client_id: client_id.clone(),
            room_id: std::sync::Mutex::new(String::new()),
            start_time: now,
            observations: Measurements::new(client_id, window),
            connection_successful: AtomicBool::new(false),
            connection_time_ms: AtomicU64::new(0),
            first_media_sent: AtomicU64::new(0),
            first_media_received: AtomicU64::new(0),
            packets_sent: AtomicU64::new(0),
            keyframes_generated: AtomicU64::new(0),
            keyframes_requested: AtomicU64::new(0),
            bandwidth_estimates: AtomicU64::new(0),
            bandwidth_timeline: std::sync::Mutex::new(Vec::new()),
            last_available_bitrate: AtomicU64::new(0),
            packets_received: AtomicU64::new(0),
            datagrams_sent: std::sync::Arc::new(AtomicU64::new(0)),
            bytes_sent: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
            producers_created: AtomicU64::new(0),
            consumers_created: AtomicU64::new(0),
            errors: std::sync::Mutex::new(Vec::new()),
            signaling_latencies: std::sync::Mutex::new(HashMap::new()),
            reconnections: AtomicU64::new(0),
            reconnection_failures: AtomicU64::new(0),
            diagnostics_enabled: AtomicBool::new(false),
            diagnostics: std::sync::Mutex::new(DiagnosticReport::default()),
        }
    }

    pub fn enable_diagnostics(&self) {
        self.diagnostics_enabled.store(true, Ordering::Relaxed);
    }

    pub fn diagnostics_enabled(&self) -> bool {
        self.diagnostics_enabled.load(Ordering::Relaxed)
    }

    pub fn diagnostic_attempt(&self) -> usize {
        self.observations.attempts.lock().unwrap().len()
    }

    /// Collector-relative monotonic time, shared by events and capture boundaries.
    pub fn diagnostic_elapsed_ms(&self) -> u64 {
        self.start_time.elapsed().as_millis() as u64
    }

    pub fn diagnostic_event(&self, kind: &str, details: serde_json::Value) {
        if self.diagnostics_enabled() {
            self.diagnostic_event_for_attempt(self.diagnostic_attempt(), kind, details);
        }
    }

    pub fn diagnostic_event_for_attempt(
        &self,
        attempt: usize,
        kind: &str,
        details: serde_json::Value,
    ) {
        if !self.diagnostics_enabled() {
            return;
        }
        self.push_diagnostic(attempt, kind, details, false);
    }

    pub fn diagnostic_snapshot(&self, details: serde_json::Value) {
        if self.diagnostics_enabled() {
            self.push_diagnostic(self.diagnostic_attempt(), "pre-close", details, true);
        }
    }

    /// A failed setup is not normal pre-close coverage. Use the same bounded
    /// snapshot inventory, sanitized payload and immutable attempt attribution.
    pub fn diagnostic_send_readiness_snapshot_for_attempt(
        &self,
        attempt: usize,
        triggered_elapsed_ms: u64,
        snapshot: serde_json::Value,
    ) {
        if self.diagnostics_enabled() {
            self.push_diagnostic(
                attempt,
                "send-readiness-failure",
                serde_json::json!({
                    "phase": "setup",
                    "triggerElapsedMs": triggered_elapsed_ms,
                    "snapshot": snapshot,
                }),
                true,
            );
        }
    }

    /// Retain a bounded, sanitized receiver snapshot without consuming pre-close
    /// slots. The caller records a failed capture if this independent quota or
    /// serialized-size bound rejects the result. No raw native errors are stored.
    pub fn receiver_stall_snapshot_for_attempt(
        &self,
        attempt: usize,
        triggered_elapsed_ms: u64,
        trigger: ReceiverStallTrigger,
        snapshot: serde_json::Value,
    ) -> bool {
        if !self.diagnostics_enabled() {
            return false;
        }
        let entry = DiagnosticEntry {
            attempt,
            elapsed_ms: self.diagnostic_elapsed_ms(),
            kind: "receiver-stall".into(),
            details: serde_json::json!({
                "triggerElapsedMs": triggered_elapsed_ms,
                "trigger": trigger,
                "snapshot": snapshot,
            }),
        };
        let Ok(bytes) = serde_json::to_vec(&entry) else {
            return false;
        };
        if bytes.len() > MAX_RECEIVER_STALL_BYTES {
            return false;
        }
        let mut report = self.diagnostics.lock().unwrap();
        if report.receiver_stalls.len() >= MAX_RECEIVER_STALL_SNAPSHOTS {
            return false;
        }
        report.receiver_stalls.push(entry);
        true
    }

    fn push_diagnostic(
        &self,
        attempt: usize,
        kind: &str,
        details: serde_json::Value,
        snapshot: bool,
    ) {
        let mut report = self.diagnostics.lock().unwrap();
        let (entries, limit) = if snapshot {
            (&mut report.snapshots, MAX_DIAGNOSTIC_SNAPSHOTS)
        } else {
            (&mut report.events, MAX_DIAGNOSTIC_EVENTS)
        };
        if entries.len() < limit {
            entries.push(DiagnosticEntry {
                attempt,
                elapsed_ms: self.start_time.elapsed().as_millis() as u64,
                kind: kind.to_string(),
                details,
            });
        } else {
            drop(report);
            self.diagnostic_failure_for_attempt(
                attempt,
                "Diagnostic capture limit exceeded; evidence is incomplete",
            );
        }
    }

    pub fn diagnostic_failure(&self, reason: &str) {
        self.diagnostic_failure_for_attempt(self.diagnostic_attempt(), reason);
    }

    /// Asynchronous captures keep their original attempt even after cancellation
    /// or a later connection attempt. Their failure cannot be credited elsewhere.
    pub fn diagnostic_failure_for_attempt(&self, attempt: usize, reason: &str) {
        if !self.diagnostics_enabled() {
            return;
        }
        let failure = format!("Attempt {attempt}: {reason}");
        let mut report = self.diagnostics.lock().unwrap();
        if !report.failures.contains(&failure) {
            report.failures.push(failure.clone());
            drop(report);
            self.record_error_for_attempt(attempt, format!("Diagnostic failure: {failure}"));
        }
    }

    pub fn set_room_id(&self, room_id: &str) {
        if let Ok(mut r) = self.room_id.lock() {
            *r = room_id.to_string();
        }
    }

    pub fn mark_connection_successful(&self) {
        let elapsed = self.observations.attempt_elapsed_ms();
        if !self.connection_successful.swap(true, Ordering::SeqCst) {
            self.connection_time_ms.store(elapsed, Ordering::SeqCst);
        }
        if let Some(attempt) = self.observations.attempts.lock().unwrap().last_mut() {
            attempt.report.room_join_ms = Some(elapsed);
        }
    }

    pub fn mark_first_media_sent(&self) {
        let current = self.first_media_sent.load(Ordering::SeqCst);
        if current == 0 {
            let elapsed = self.observations.attempt_elapsed_ms().max(1);
            self.first_media_sent.store(elapsed, Ordering::SeqCst);
        }
    }

    pub fn mark_first_media_received(&self) {
        let current = self.first_media_received.load(Ordering::SeqCst);
        if current == 0 {
            let elapsed = self.observations.attempt_elapsed_ms().max(1);
            self.first_media_received.store(elapsed, Ordering::SeqCst);
        }
    }

    /// Keyframes change the offered packet rate, so comparisons need to see
    /// how many were generated and how many the SFU asked for.
    pub fn record_keyframe(&self, requested: bool) {
        self.keyframes_generated.fetch_add(1, Ordering::Relaxed);
        if requested {
            self.keyframes_requested.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The SFU pushes its downlink estimate whenever it changes; `None` means
    /// the estimator has nothing yet and is not counted.
    pub fn record_bandwidth_estimate(&self, available_bitrate: Option<u32>) {
        if let Some(bitrate) = available_bitrate {
            self.bandwidth_estimates.fetch_add(1, Ordering::Relaxed);
            self.last_available_bitrate
                .store(u64::from(bitrate) + 1, Ordering::Relaxed);
            if let Ok(mut timeline) = self.bandwidth_timeline.lock()
                && timeline.len() < MAX_BANDWIDTH_SAMPLES
            {
                timeline.push([
                    self.start_time.elapsed().as_millis() as u64,
                    u64::from(bitrate),
                ]);
            }
        }
    }

    pub fn record_packet_sent_for_attempt(&self, attempt: usize, size: usize) {
        self.packets_sent.fetch_add(1, Ordering::Relaxed);
        self.bytes_sent.fetch_add(size as u64, Ordering::Relaxed);
        self.observations.record_queued(attempt, size);
    }

    #[cfg(test)]
    pub fn record_packet_sent(&self, size: usize) {
        self.record_packet_sent_for_attempt(self.diagnostic_attempt(), size);
    }

    /// The counter a transport's sockets add each sent datagram to.
    pub fn datagram_counter(&self) -> std::sync::Arc<AtomicU64> {
        std::sync::Arc::clone(&self.datagrams_sent)
    }

    pub fn record_packet_received(&self, size: usize) {
        self.packets_received.fetch_add(1, Ordering::Relaxed);
        self.bytes_received
            .fetch_add(size as u64, Ordering::Relaxed);
        self.observations.record_received(size);
    }

    pub fn record_rtp_received_for_attempt(&self, attempt: usize, ssrc: u32, size: usize) {
        self.record_packet_received(size);
        self.observations.record_ssrc(attempt, ssrc);
    }

    #[cfg(test)]
    pub fn record_rtp_received(&self, ssrc: u32, size: usize) {
        self.record_rtp_received_for_attempt(self.diagnostic_attempt(), ssrc, size);
    }

    pub fn record_producer_created(&self) {
        self.producers_created.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_consumer_created(&self) {
        self.consumers_created.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_error(&self, error: String) {
        self.record_error_for_attempt(self.diagnostic_attempt(), error);
    }

    pub fn record_error_for_attempt(&self, ordinal: usize, error: String) {
        if let Ok(mut attempts) = self.observations.attempts.lock()
            && let Some(attempt) = ordinal
                .checked_sub(1)
                .and_then(|index| attempts.get_mut(index))
        {
            attempt.failed = true;
        }
        if let Ok(mut errors) = self.errors.lock() {
            errors.push(error);
        }
    }

    /// Record a signaling round-trip latency for a named operation
    pub fn record_signaling_latency(&self, operation: &str, ms: u64) {
        if let Ok(mut latencies) = self.signaling_latencies.lock() {
            *latencies
                .entry(operation.to_string())
                .or_default()
                .entry(ms)
                .or_default() += 1;
        }
    }

    pub fn record_reconnection(&self) {
        self.reconnections.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_reconnection_failure(&self) {
        self.reconnection_failures.fetch_add(1, Ordering::Relaxed);
    }

    /// Generate final metrics report (sync — safe to call from OS thread)
    pub fn generate_report(&self) -> ClientMetrics {
        let session_duration = self.start_time.elapsed().as_millis() as u64;
        let errors = self.errors.lock().map(|e| e.clone()).unwrap_or_default();
        let room_id = self.room_id.lock().map(|r| r.clone()).unwrap_or_default();

        let first_sent = self.first_media_sent.load(Ordering::SeqCst);
        let first_received = self.first_media_received.load(Ordering::SeqCst);

        let signaling_latencies = self.compute_latency_report();
        let consumer_delivery = self.observations.delivery_report();
        let connection_attempts = self.observations.attempt_report(&consumer_delivery);

        ClientMetrics {
            client_id: self.client_id.clone(),
            room_id,
            connection_successful: self.connection_successful.load(Ordering::SeqCst),
            connection_time_ms: self.connection_time_ms.load(Ordering::SeqCst),
            time_to_first_media_sent_ms: if first_sent > 0 {
                Some(first_sent)
            } else {
                None
            },
            time_to_first_media_received_ms: if first_received > 0 {
                Some(first_received)
            } else {
                None
            },
            total_packets_sent: self.packets_sent.load(Ordering::Relaxed),
            total_packets_received: self.packets_received.load(Ordering::Relaxed),
            total_bytes_sent: self.bytes_sent.load(Ordering::Relaxed),
            total_bytes_received: self.bytes_received.load(Ordering::Relaxed),
            keyframes_generated: self.keyframes_generated.load(Ordering::Relaxed),
            keyframes_requested: self.keyframes_requested.load(Ordering::Relaxed),
            bandwidth_estimates: self.bandwidth_estimates.load(Ordering::Relaxed),
            bandwidth_timeline: self
                .bandwidth_timeline
                .lock()
                .map(|timeline| timeline.clone())
                .unwrap_or_default(),
            last_available_bitrate: match self.last_available_bitrate.load(Ordering::Relaxed) {
                0 => None,
                stored => u32::try_from(stored - 1).ok(),
            },
            datagrams_sent: self.datagrams_sent.load(Ordering::Relaxed),
            errors,
            session_duration_ms: session_duration,
            producers_created: self.producers_created.load(Ordering::Relaxed) as u32,
            consumers_created: self.consumers_created.load(Ordering::Relaxed) as u32,
            signaling_latencies,
            reconnections: self.reconnections.load(Ordering::Relaxed) as u32,
            reconnection_failures: self.reconnection_failures.load(Ordering::Relaxed) as u32,
            connection_attempts,
            measurement: self.observations.measurement.lock().unwrap().total.clone(),
            consumer_delivery,
            diagnostics: self
                .diagnostics_enabled()
                .then(|| self.diagnostics.lock().unwrap().clone()),
        }
    }

    fn compute_latency_report(&self) -> SignalingLatencyReport {
        let latencies = self
            .signaling_latencies
            .lock()
            .map(|l| l.clone())
            .unwrap_or_default();

        let mut operations = HashMap::new();
        for (op, histogram) in latencies {
            operations.insert(op, histogram_stats(histogram));
        }

        SignalingLatencyReport { operations }
    }
}

/// Per-room summary statistics
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSummary {
    pub room_id: String,
    pub total_clients: usize,
    pub successful_connections: usize,
    pub total_packets_sent: u64,
    pub total_packets_received: u64,
    pub total_errors: usize,
    pub total_producers_created: u32,
    pub total_consumers_created: u32,
}

/// Aggregated signaling latency across all clients
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregatedLatencies {
    pub operations: HashMap<String, LatencyStats>,
}

/// Aggregates metrics from multiple clients
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSummary {
    pub total_clients: usize,
    pub successful_connections: usize,
    pub failed_connections: usize,
    pub average_connection_time_ms: u64,
    pub p50_connection_time_ms: u64,
    pub p95_connection_time_ms: u64,
    pub p99_connection_time_ms: u64,
    pub total_packets_sent: u64,
    pub total_packets_received: u64,
    pub total_bytes_sent: u64,
    pub total_bytes_received: u64,
    /// Every datagram the clients sent the server's workers; see `ClientMetrics`.
    #[serde(default)]
    pub total_datagrams_sent: u64,
    /// Lifetime keyframe counts across clients; see `ClientMetrics`.
    #[serde(default)]
    pub keyframes_generated: u64,
    #[serde(default)]
    pub keyframes_requested: u64,
    /// Downlink bandwidth estimates received across clients, and how many
    /// clients received at least one; zero means congestion control never ran.
    #[serde(default)]
    pub bandwidth_estimates: u64,
    #[serde(default)]
    pub clients_with_bandwidth_estimate: usize,
    pub average_session_duration_ms: u64,
    pub total_errors: usize,
    pub total_producers_created: u32,
    pub total_consumers_created: u32,
    pub signaling_latencies: AggregatedLatencies,
    pub rooms: Vec<RoomSummary>,
    pub total_reconnections: u32,
    pub total_reconnection_failures: u32,
    pub connection_attempts: usize,
    pub failed_connection_attempts: usize,
    pub send_media_ready: LatencyStats,
    pub receive_media_ready: LatencyStats,
    /// Video consumers' resume-to-first-packet times: the keyframe wait.
    #[serde(default)]
    pub video_start: LatencyStats,
    pub measurement: MeasurementMetrics,
    pub validated_consumers: usize,
    pub failed_consumers: usize,
    pub skipped_short_lived_consumers: usize,
    #[serde(default)]
    pub diagnostic_failures: usize,
}

impl TestSummary {
    pub fn from_metrics(metrics: &[ClientMetrics]) -> Self {
        if metrics.is_empty() {
            return Self::default();
        }

        let total_clients = metrics.len();
        let successful_connections = metrics.iter().filter(|m| m.connection_successful).count();
        let failed_connections = total_clients - successful_connections;

        // Connection time statistics
        let mut connection_times: Vec<u64> = metrics
            .iter()
            .flat_map(|m| &m.connection_attempts)
            .filter_map(|attempt| attempt.room_join_ms)
            .collect();
        connection_times.sort_unstable();

        let avg_connection_time = if !connection_times.is_empty() {
            connection_times.iter().sum::<u64>() / connection_times.len() as u64
        } else {
            0
        };

        let p50 = percentile(&connection_times, 0.50);
        let p95 = percentile(&connection_times, 0.95);
        let p99 = percentile(&connection_times, 0.99);

        // Aggregated totals
        let total_packets_sent: u64 = metrics.iter().map(|m| m.total_packets_sent).sum();
        let total_packets_received: u64 = metrics.iter().map(|m| m.total_packets_received).sum();
        let total_bytes_sent: u64 = metrics.iter().map(|m| m.total_bytes_sent).sum();
        let total_bytes_received: u64 = metrics.iter().map(|m| m.total_bytes_received).sum();
        let total_datagrams_sent: u64 = metrics.iter().map(|m| m.datagrams_sent).sum();
        let keyframes_generated: u64 = metrics.iter().map(|m| m.keyframes_generated).sum();
        let keyframes_requested: u64 = metrics.iter().map(|m| m.keyframes_requested).sum();
        let bandwidth_estimates: u64 = metrics.iter().map(|m| m.bandwidth_estimates).sum();
        let clients_with_bandwidth_estimate =
            metrics.iter().filter(|m| m.bandwidth_estimates > 0).count();
        let avg_session_duration: u64 =
            metrics.iter().map(|m| m.session_duration_ms).sum::<u64>() / total_clients as u64;
        let total_errors: usize = metrics.iter().map(|m| m.errors.len()).sum();
        let total_producers: u32 = metrics.iter().map(|m| m.producers_created).sum();
        let total_consumers: u32 = metrics.iter().map(|m| m.consumers_created).sum();
        let total_reconnections: u32 = metrics.iter().map(|m| m.reconnections).sum();
        let total_reconnection_failures: u32 =
            metrics.iter().map(|m| m.reconnection_failures).sum();

        // Per-room breakdown
        let rooms = Self::compute_room_summaries(metrics);

        // Aggregate signaling latencies across all clients
        let signaling_latencies = Self::aggregate_latencies(metrics);

        Self {
            total_clients,
            successful_connections,
            failed_connections,
            average_connection_time_ms: avg_connection_time,
            p50_connection_time_ms: p50,
            p95_connection_time_ms: p95,
            p99_connection_time_ms: p99,
            total_packets_sent,
            total_packets_received,
            total_bytes_sent,
            total_bytes_received,
            total_datagrams_sent,
            keyframes_generated,
            keyframes_requested,
            bandwidth_estimates,
            clients_with_bandwidth_estimate,
            average_session_duration_ms: avg_session_duration,
            total_errors,
            total_producers_created: total_producers,
            total_consumers_created: total_consumers,
            signaling_latencies,
            rooms,
            total_reconnections,
            total_reconnection_failures,
            connection_attempts: metrics.iter().map(|m| m.connection_attempts.len()).sum(),
            failed_connection_attempts: metrics
                .iter()
                .flat_map(|m| &m.connection_attempts)
                .filter(|a| a.room_join_ms.is_none())
                .count(),
            send_media_ready: samples_stats(
                metrics
                    .iter()
                    .flat_map(|m| &m.connection_attempts)
                    .filter_map(|a| a.send_media_ready_ms),
            ),
            receive_media_ready: samples_stats(
                metrics
                    .iter()
                    .flat_map(|m| &m.connection_attempts)
                    .filter_map(|a| a.receive_media_ready_ms),
            ),
            video_start: samples_stats(
                metrics
                    .iter()
                    .flat_map(|m| &m.consumer_delivery)
                    .filter(|c| c.is_audio == Some(false))
                    .filter_map(|c| c.first_packet_ms),
            ),
            measurement: MeasurementMetrics {
                duration_ms: metrics[0].measurement.duration_ms,
                packets_queued: metrics.iter().map(|m| m.measurement.packets_queued).sum(),
                packets_received: metrics.iter().map(|m| m.measurement.packets_received).sum(),
                bytes_queued: metrics.iter().map(|m| m.measurement.bytes_queued).sum(),
                bytes_received: metrics.iter().map(|m| m.measurement.bytes_received).sum(),
            },
            validated_consumers: metrics
                .iter()
                .flat_map(|m| &m.consumer_delivery)
                .filter(|c| c.passed)
                .count(),
            failed_consumers: metrics
                .iter()
                .flat_map(|m| &m.consumer_delivery)
                .filter(|c| !c.passed && !c.skipped_short_lived)
                .count(),
            skipped_short_lived_consumers: metrics
                .iter()
                .flat_map(|m| &m.consumer_delivery)
                .filter(|c| c.skipped_short_lived)
                .count(),
            diagnostic_failures: metrics
                .iter()
                .filter_map(|m| m.diagnostics.as_ref())
                .map(|d| d.failures.len())
                .sum(),
        }
    }

    fn compute_room_summaries(metrics: &[ClientMetrics]) -> Vec<RoomSummary> {
        let mut room_map: HashMap<String, Vec<&ClientMetrics>> = HashMap::new();
        for m in metrics {
            room_map.entry(m.room_id.clone()).or_default().push(m);
        }

        let mut rooms: Vec<RoomSummary> = room_map
            .into_iter()
            .map(|(room_id, clients)| RoomSummary {
                room_id,
                total_clients: clients.len(),
                successful_connections: clients.iter().filter(|c| c.connection_successful).count(),
                total_packets_sent: clients.iter().map(|c| c.total_packets_sent).sum(),
                total_packets_received: clients.iter().map(|c| c.total_packets_received).sum(),
                total_errors: clients.iter().map(|c| c.errors.len()).sum(),
                total_producers_created: clients.iter().map(|c| c.producers_created).sum(),
                total_consumers_created: clients.iter().map(|c| c.consumers_created).sum(),
            })
            .collect();

        rooms.sort_by(|a, b| a.room_id.cmp(&b.room_id));
        rooms
    }

    fn aggregate_latencies(metrics: &[ClientMetrics]) -> AggregatedLatencies {
        let mut all_samples: HashMap<String, std::collections::BTreeMap<u64, u64>> = HashMap::new();
        for m in metrics {
            for (op, stats) in &m.signaling_latencies.operations {
                let histogram = all_samples.entry(op.clone()).or_default();
                for (ms, count) in &stats.histogram_ms {
                    *histogram.entry(*ms).or_default() += count;
                }
            }
        }

        let mut operations = HashMap::new();
        for (op, histogram) in all_samples {
            operations.insert(op, histogram_stats(histogram));
        }

        AggregatedLatencies { operations }
    }

    pub fn print_summary(&self) {
        println!("\n=== Load Test Summary ===");
        println!("Total Clients: {}", self.total_clients);
        println!("Successful Connections: {}", self.successful_connections);
        println!("Failed Connections: {}", self.failed_connections);
        println!("\nWebSocket + room admission (per attempt; not ICE/DTLS):");
        println!("  Average: {} ms", self.average_connection_time_ms);
        println!("  P50: {} ms", self.p50_connection_time_ms);
        println!("  P95: {} ms", self.p95_connection_time_ms);
        println!("  P99: {} ms", self.p99_connection_time_ms);
        println!("\nMedia Statistics:");
        println!("  Producers Created: {}", self.total_producers_created);
        println!("  Consumers Created: {}", self.total_consumers_created);
        println!(
            "  Lifetime Packets Queued (not confirmed egress): {}",
            self.total_packets_sent
        );
        println!("  Total Packets Received: {}", self.total_packets_received);
        println!(
            "  Total Bytes Sent: {} ({:.2} MB)",
            self.total_bytes_sent,
            self.total_bytes_sent as f64 / 1_000_000.0
        );
        println!(
            "  Total Bytes Received: {} ({:.2} MB)",
            self.total_bytes_received,
            self.total_bytes_received as f64 / 1_000_000.0
        );
        println!(
            "  Shared measurement: {} ms, {} queued / {} received packets",
            self.measurement.duration_ms,
            self.measurement.packets_queued,
            self.measurement.packets_received
        );
        println!(
            "  Consumer delivery: {} passed, {} failed, {} too short to validate",
            self.validated_consumers, self.failed_consumers, self.skipped_short_lived_consumers
        );

        // Bandwidth (computed from bytes + duration)
        if self.successful_connections > 0 && self.average_session_duration_ms > 0 {
            let bytes_sent_per_client = self.total_bytes_sent / self.successful_connections as u64;
            let bytes_recv_per_client =
                self.total_bytes_received / self.successful_connections as u64;
            let send_bps = bytes_sent_per_client * 8 * 1000 / self.average_session_duration_ms;
            let recv_bps = bytes_recv_per_client * 8 * 1000 / self.average_session_duration_ms;
            let total_send_bps =
                self.total_bytes_sent * 8 * 1000 / self.average_session_duration_ms;
            println!(
                "  Avg Send Bitrate: {:.2} Mbps/client",
                send_bps as f64 / 1_000_000.0
            );
            println!(
                "  Avg Recv Bitrate: {:.2} Mbps/client",
                recv_bps as f64 / 1_000_000.0
            );
            println!(
                "  Total Aggregate Send: {:.2} Gbps",
                total_send_bps as f64 / 1_000_000_000.0
            );
        }

        // Signaling latencies
        if !self.signaling_latencies.operations.is_empty() {
            println!("\nSignaling Latencies (aggregated across clients):");
            let mut ops: Vec<_> = self.signaling_latencies.operations.iter().collect();
            ops.sort_by_key(|(k, _)| (*k).clone());
            for (op, stats) in &ops {
                println!(
                    "  {}: avg={}ms p50={}ms p95={}ms p99={}ms (n={})",
                    op, stats.avg_ms, stats.p50_ms, stats.p95_ms, stats.p99_ms, stats.count
                );
            }
        }

        // Room breakdown (only if more than 1 room)
        if self.rooms.len() > 1 {
            println!("\nPer-Room Breakdown ({} rooms):", self.rooms.len());
            for room in &self.rooms {
                let recv_ratio = if room.total_packets_sent > 0 {
                    format!(
                        "{:.1}%",
                        (room.total_packets_received as f64 / room.total_packets_sent as f64)
                            * 100.0
                    )
                } else {
                    "N/A".to_string()
                };
                println!(
                    "  {}: {} clients, {} producers, {} consumers, recv ratio: {}",
                    room.room_id,
                    room.total_clients,
                    room.total_producers_created,
                    room.total_consumers_created,
                    recv_ratio
                );
            }
        }

        // Churn stats (only if churn occurred)
        if self.total_reconnections > 0 || self.total_reconnection_failures > 0 {
            println!("\nChurn Statistics:");
            println!("  Total Reconnections: {}", self.total_reconnections);
            println!(
                "  Reconnection Failures: {}",
                self.total_reconnection_failures
            );
        }

        println!("\nSession:");
        println!(
            "  Average Duration: {} ms ({:.2} s)",
            self.average_session_duration_ms,
            self.average_session_duration_ms as f64 / 1000.0
        );
        println!("  Total Errors: {}", self.total_errors);
        println!("========================\n");
    }
}

fn percentile(sorted_data: &[u64], p: f64) -> u64 {
    if sorted_data.is_empty() {
        return 0;
    }
    let idx = (p * sorted_data.len() as f64).ceil().max(1.0) as usize - 1;
    sorted_data[idx.min(sorted_data.len() - 1)]
}

fn samples_stats(samples: impl Iterator<Item = u64>) -> LatencyStats {
    let mut histogram = std::collections::BTreeMap::new();
    for ms in samples {
        *histogram.entry(ms).or_default() += 1;
    }
    histogram_stats(histogram)
}

fn histogram_stats(histogram_ms: std::collections::BTreeMap<u64, u64>) -> LatencyStats {
    let count = histogram_ms.values().sum::<u64>();
    if count == 0 {
        return LatencyStats::default();
    }
    let percentile = |fraction: f64| {
        let rank = (fraction * count as f64).ceil().max(1.0) as u64;
        let mut accumulated = 0;
        for (ms, frequency) in &histogram_ms {
            accumulated += frequency;
            if accumulated >= rank {
                return *ms;
            }
        }
        0
    };
    LatencyStats {
        count: count as usize,
        min_ms: *histogram_ms.first_key_value().unwrap().0,
        max_ms: *histogram_ms.last_key_value().unwrap().0,
        avg_ms: (histogram_ms
            .iter()
            .map(|(ms, n)| *ms as u128 * *n as u128)
            .sum::<u128>()
            / count as u128) as u64,
        p50_ms: percentile(0.50),
        p95_ms: percentile(0.95),
        p99_ms: percentile(0.99),
        histogram_ms,
    }
}

#[cfg(test)]
mod measurement_tests {
    use super::*;
    use std::{sync::Arc, time::Duration};

    #[test]
    fn bandwidth_estimates_are_counted_only_when_the_estimator_reported() {
        let metrics = MetricsCollector::new("bwe".into());
        metrics.record_bandwidth_estimate(None);
        assert_eq!(metrics.generate_report().bandwidth_estimates, 0);
        metrics.record_bandwidth_estimate(Some(0));
        metrics.record_bandwidth_estimate(Some(750_000));
        let report = metrics.generate_report();
        assert_eq!(report.bandwidth_estimates, 2);
        assert_eq!(report.last_available_bitrate, Some(750_000));
        // Each estimate is kept with its time, so a collapse can be dated.
        assert_eq!(report.bandwidth_timeline.len(), 2);
        assert_eq!(report.bandwidth_timeline[1][1], 750_000);
        assert!(report.bandwidth_timeline[0][0] <= report.bandwidth_timeline[1][0]);
    }

    #[test]
    fn keyframe_counts_reach_the_client_report() {
        let metrics = MetricsCollector::new("keyframes".into());
        metrics.record_keyframe(false);
        metrics.record_keyframe(true);
        let report = metrics.generate_report();
        assert_eq!(
            (report.keyframes_generated, report.keyframes_requested),
            (2, 1)
        );
    }

    #[test]
    fn stall_snapshots_have_independent_capacity_and_legacy_compatibility() {
        let metrics = MetricsCollector::new("stall-storage".into());
        metrics.observations.begin_connection_attempt();
        let trigger = ReceiverStallTrigger {
            consumer_ordinal: 1,
            ssrc: 42,
            is_audio: Some(false),
            begin_bucket: 3,
            end_bucket: 6,
        };
        assert!(!metrics.receiver_stall_snapshot_for_attempt(
            1,
            0,
            trigger.clone(),
            serde_json::json!({})
        ));
        metrics.enable_diagnostics();
        for _ in 0..MAX_DIAGNOSTIC_SNAPSHOTS {
            metrics.diagnostic_snapshot(serde_json::json!({"ordinary": true}));
        }
        metrics.observations.begin_connection_attempt();
        for _ in 0..MAX_RECEIVER_STALL_SNAPSHOTS {
            assert!(metrics.receiver_stall_snapshot_for_attempt(
                1,
                0,
                trigger.clone(),
                serde_json::json!({"receiver": true})
            ));
        }
        assert!(!metrics.receiver_stall_snapshot_for_attempt(1, 0, trigger, serde_json::json!({})));
        metrics.diagnostic_failure_for_attempt(1, "snapshot test failure");
        let report = metrics.generate_report().diagnostics.unwrap();
        assert_eq!(report.snapshots.len(), MAX_DIAGNOSTIC_SNAPSHOTS);
        assert_eq!(report.receiver_stalls.len(), MAX_RECEIVER_STALL_SNAPSHOTS);
        assert!(
            report
                .receiver_stalls
                .iter()
                .all(|entry| entry.attempt == 1)
        );
        assert!(metrics.observations.attempts.lock().unwrap()[0].failed);
        assert!(!metrics.observations.attempts.lock().unwrap()[1].failed);
        let legacy: DiagnosticReport = serde_json::from_value(
            serde_json::json!({"events": [], "snapshots": [], "failures": []}),
        )
        .unwrap();
        assert!(legacy.receiver_stalls.is_empty());
        assert!(
            serde_json::to_value(legacy)
                .unwrap()
                .get("receiverStalls")
                .is_none()
        );
    }

    #[test]
    fn diagnostics_are_opt_in_and_preserve_attempt_and_resume_evidence() {
        let metrics = MetricsCollector::new("diagnostic".into());
        metrics.observations.begin_connection_attempt();
        metrics.diagnostic_event("ignored", serde_json::json!({}));
        assert!(
            serde_json::to_value(metrics.generate_report())
                .unwrap()
                .get("diagnostics")
                .is_none()
        );
        metrics.enable_diagnostics();
        metrics.diagnostic_event("resume-requested", serde_json::json!({"consumerId": "c1"}));
        metrics.diagnostic_event("resume-ack", serde_json::json!({"consumerId": "c1"}));
        metrics.diagnostic_snapshot(serde_json::json!({"transports": []}));
        metrics.observations.begin_connection_attempt();
        metrics.diagnostic_event_for_attempt(
            1,
            "peer-state",
            serde_json::json!({"state": "closed"}),
        );
        metrics.diagnostic_event("resume-requested", serde_json::json!({"consumerId": "c2"}));
        metrics.diagnostic_failure("snapshot unavailable");
        let report = metrics.generate_report();
        let evidence = report.diagnostics.as_ref().unwrap();
        assert_eq!(
            evidence
                .events
                .iter()
                .map(|e| e.attempt)
                .collect::<Vec<_>>(),
            vec![1, 1, 1, 2]
        );
        assert_eq!(evidence.events[1].kind, "resume-ack");
        assert_eq!(evidence.events[1].details["consumerId"], "c1");
        assert_eq!(evidence.snapshots[0].attempt, 1);
        assert_eq!(evidence.failures, vec!["Attempt 2: snapshot unavailable"]);
        assert_eq!(report.errors.len(), 1);
        assert_eq!(TestSummary::from_metrics(&[report]).diagnostic_failures, 1);
    }

    #[test]
    fn diagnostic_capture_limit_fails_instead_of_silently_truncating() {
        let metrics = MetricsCollector::new("bounded".into());
        metrics.observations.begin_connection_attempt();
        metrics.enable_diagnostics();
        for _ in 0..MAX_DIAGNOSTIC_EVENTS + 2 {
            metrics.diagnostic_event("event", serde_json::json!({}));
        }
        let report = metrics.generate_report();
        let evidence = report.diagnostics.unwrap();
        assert_eq!(evidence.events.len(), MAX_DIAGNOSTIC_EVENTS);
        assert_eq!(evidence.failures.len(), 1);
        assert_eq!(report.errors.len(), 1);
    }

    #[test]
    fn aggregate_percentiles_merge_every_operation_not_client_medians() {
        let first = MetricsCollector::new("first".into());
        for ms in [1, 1, 1000] {
            first.record_signaling_latency("consume", ms);
        }
        let second = MetricsCollector::new("second".into());
        second.record_signaling_latency("consume", 2);
        let summary =
            TestSummary::from_metrics(&[first.generate_report(), second.generate_report()]);
        let stats = &summary.signaling_latencies.operations["consume"];
        assert_eq!(stats.count, 4);
        assert_eq!(stats.p50_ms, 1);
        assert_eq!(stats.p99_ms, 1000);
        assert_eq!(stats.histogram_ms[&1], 2);
    }

    #[test]
    fn reconnection_timing_excludes_idle_and_preserves_initial_admission() {
        let metrics = MetricsCollector::new("client".into());
        metrics.observations.begin_connection_attempt();
        *metrics.observations.connection_start.lock().unwrap() =
            Instant::now() - Duration::from_millis(30);
        metrics.mark_connection_successful();
        let initial = metrics.generate_report().connection_time_ms;
        *metrics.observations.connection_start.lock().unwrap() =
            Instant::now() - Duration::from_secs(60);
        metrics.observations.begin_connection_attempt();
        metrics.mark_connection_successful();
        metrics.observations.mark_media_ready_for_attempt(2, true);
        let report = metrics.generate_report();
        assert_eq!(report.connection_time_ms, initial);
        assert_eq!(report.connection_attempts.len(), 2);
        assert!(report.connection_attempts[1].room_join_ms.unwrap() < 1000);
        assert!(report.connection_attempts[1].send_media_ready_ms.unwrap() < 1000);
        assert_eq!(TestSummary::from_metrics(&[report]).connection_attempts, 2);
    }

    #[test]
    fn shared_window_excludes_ramp_and_late_packets() {
        let now = Instant::now();
        let future = Arc::new(MeasurementWindow::new(
            now + Duration::from_secs(10),
            Duration::from_secs(5),
        ));
        let warmup = MetricsCollector::with_window("warmup".into(), future);
        warmup.record_packet_sent(100);
        assert_eq!(warmup.generate_report().measurement.packets_queued, 0);
        let past = Arc::new(MeasurementWindow::new(
            now - Duration::from_secs(10),
            Duration::from_secs(5),
        ));
        let late = MetricsCollector::with_window("late".into(), past);
        late.record_rtp_received(1, 100);
        assert_eq!(late.generate_report().measurement.packets_received, 0);
        let active = Arc::new(MeasurementWindow::new(
            now - Duration::from_secs(1),
            Duration::from_secs(5),
        ));
        let steady = MetricsCollector::with_window("steady".into(), active);
        steady.record_packet_sent(100);
        steady.record_rtp_received(1, 80);
        assert_eq!(steady.generate_report().measurement.packets_queued, 1);
        assert_eq!(steady.generate_report().measurement.bytes_received, 80);
    }

    #[test]
    fn delivery_detects_stalls_but_excludes_intentional_publisher_churn() {
        let start = Instant::now() - Duration::from_secs(10);
        let window = Arc::new(MeasurementWindow::new(start, Duration::from_secs(10)));
        let metrics = MetricsCollector::with_window("viewer".into(), window.clone());
        metrics
            .observations
            .record_consumer("consumer", "producer", 123);
        {
            let mut consumers = metrics.observations.consumers.lock().unwrap();
            consumers[0].created = start - Duration::from_secs(3);
            consumers[0].packets_by_second = vec![10, 10, 10, 10, 0, 0, 0, 0, 0, 0];
        }
        let before = metrics.generate_report();
        assert!(!before.consumer_delivery[0].passed);
        assert_eq!(before.consumer_delivery[0].longest_gap_seconds, 6);
        window.publishers.lock().unwrap().insert(
            "producer".into(),
            (
                start - Duration::from_secs(3),
                Some(start + Duration::from_secs(4)),
            ),
        );
        let after = metrics.generate_report();
        assert!(after.consumer_delivery[0].passed);
        assert_eq!(after.consumer_delivery[0].eligible_seconds, 4);
    }

    #[test]
    fn first_packet_is_timed_from_the_resume_even_before_the_window() {
        let window = Arc::new(MeasurementWindow::new(
            Instant::now() + Duration::from_secs(10),
            Duration::from_secs(5),
        ));
        let metrics = MetricsCollector::with_window("viewer".into(), window);
        metrics.observations.subscribe("camera", false);
        metrics.observations.subscribe("microphone", true);
        metrics.observations.record_consumer("video", "camera", 7);
        metrics
            .observations
            .record_consumer("audio", "microphone", 8);
        metrics
            .observations
            .record_consumer("unresumed", "camera", 9);
        metrics.observations.record_resume_requested("video");
        metrics.observations.record_resume_requested("audio");
        {
            let mut consumers = metrics.observations.consumers.lock().unwrap();
            let resumed = consumers[0].resumed.unwrap();
            consumers[0].resumed = Some(resumed - Duration::from_millis(250));
        }
        metrics.record_rtp_received(7, 1_000);
        metrics.record_rtp_received(8, 100);
        metrics.record_rtp_received(9, 100);
        {
            let mut consumers = metrics.observations.consumers.lock().unwrap();
            let first = consumers[0].first_packet.unwrap();
            consumers[0].first_packet = Some(first + Duration::from_millis(1));
        }
        metrics.record_rtp_received(7, 1_000);

        let report = metrics.generate_report();
        let video = report.consumer_delivery[0].first_packet_ms.unwrap();
        assert!((251..1_000).contains(&video), "{video}");
        assert!(report.consumer_delivery[1].first_packet_ms.unwrap() < 250);
        assert!(report.consumer_delivery[2].first_packet_ms.is_none());
        assert!(
            report
                .consumer_delivery
                .iter()
                .all(|consumer| consumer.packets_by_second.iter().all(|&count| count == 0)),
            "packets before the window count toward no delivery second"
        );
        let summary = TestSummary::from_metrics(&[report]);
        assert_eq!(summary.video_start.count, 1);
        assert_eq!(summary.video_start.max_ms, video);
    }

    #[test]
    fn empty_and_short_lived_delivery_is_not_a_success() {
        assert_eq!(delivery_coverage(&[0, 0, 0, 0]), (0, 4));
        let metrics = MetricsCollector::new("client".into());
        metrics
            .observations
            .record_consumer("consumer", "producer", 1);
        metrics.observations.end_session();
        let delivery = &metrics.generate_report().consumer_delivery[0];
        assert!(delivery.skipped_short_lived);
        assert!(!delivery.passed);
    }

    #[test]
    fn unexpected_server_closure_does_not_excuse_an_active_publishers_missing_tail() {
        let start = Instant::now() - Duration::from_secs(10);
        let window = Arc::new(MeasurementWindow::new(start, Duration::from_secs(10)));
        let viewer = MetricsCollector::with_window("viewer".into(), window.clone());
        window
            .publishers
            .lock()
            .unwrap()
            .insert("producer".into(), (start - Duration::from_secs(3), None));
        viewer.observations.subscribe("producer", true);
        viewer
            .observations
            .record_consumer("consumer", "producer", 123);
        {
            let mut consumers = viewer.observations.consumers.lock().unwrap();
            consumers[0].created = start - Duration::from_secs(3);
            consumers[0].packets_by_second = vec![10, 10, 10, 10, 0, 0, 0, 0, 0, 0];
        }
        let (kind, unexpected) = viewer.observations.close_producer("producer");
        assert_eq!(kind, Some(true));
        assert!(unexpected);
        let delivery = &viewer.generate_report().consumer_delivery[0];
        assert_eq!(delivery.eligible_seconds, 10);
        assert!(!delivery.passed);
    }

    #[test]
    fn planned_lifetime_is_published_before_other_clients_observe_closure() {
        let window = Arc::new(MeasurementWindow::new(
            Instant::now(),
            Duration::from_secs(10),
        ));
        let publisher = MetricsCollector::with_window("publisher".into(), window.clone());
        let viewer = MetricsCollector::with_window("viewer".into(), window);
        assert!(!viewer.observations.producer_retired("unknown"));
        publisher.observations.record_publisher("producer", false);
        assert!(!viewer.observations.producer_retired("producer"));
        viewer.observations.subscribe("producer", false);
        viewer
            .observations
            .record_consumer("consumer", "producer", 123);
        publisher.observations.end_session();
        assert!(viewer.observations.producer_retired("producer"));
        let (kind, unexpected) = viewer.observations.close_producer("producer");
        assert_eq!(kind, Some(false));
        assert!(!unexpected);
    }

    #[test]
    fn server_close_does_not_turn_an_active_or_unknown_publisher_into_owned_retirement() {
        let publisher = MetricsCollector::new("publisher".into());
        publisher.observations.record_publisher("active", true);
        assert!(publisher.observations.close_producer("active").1);
        assert!(!publisher.observations.producer_retired("active"));
        assert!(!publisher.observations.close_producer("unknown").1);
        assert!(!publisher.observations.producer_retired("unknown"));
    }

    fn coverage_fixture() -> (MetricsCollector, Instant) {
        let start = Instant::now() - Duration::from_secs(20);
        let window = Arc::new(MeasurementWindow::new(start, Duration::from_secs(20)));
        let metrics = MetricsCollector::with_window("viewer".into(), window);
        (metrics, start)
    }

    fn planned_attempt(metrics: &MetricsCollector, start: Instant, deadline: Instant) -> usize {
        let attempt = metrics.observations.begin_planned_attempt(AttemptPlan {
            deadline,
            stable_publishers: Arc::new(["stable".into(), "second-stable".into()].into()),
            expected_audio: 1,
            expected_video: 1,
            is_publisher: false,
            planned_targets: None,
        });
        metrics.observations.attempts.lock().unwrap()[attempt - 1].started = start;
        metrics.mark_connection_successful();
        attempt
    }

    fn delivered_consumer(
        metrics: &MetricsCollector,
        producer: &str,
        owner: &str,
        audio: bool,
        start: Instant,
    ) {
        metrics
            .observations
            .window
            .publisher_owners
            .lock()
            .unwrap()
            .insert(producer.into(), (owner.into(), audio));
        metrics.observations.subscribe(producer, audio);
        metrics
            .observations
            .record_consumer(producer, producer, 123);
        let mut consumers = metrics.observations.consumers.lock().unwrap();
        let consumer = consumers.last_mut().unwrap();
        consumer.created = start;
        consumer.packets_by_second.fill(1);
    }

    #[test]
    fn later_attempt_cannot_borrow_earlier_delivery_or_skip_slow_setup() {
        let (metrics, start) = coverage_fixture();
        planned_attempt(&metrics, start, start + Duration::from_secs(10));
        delivered_consumer(&metrics, "audio", "stable", true, start);
        delivered_consumer(&metrics, "video", "stable", false, start);
        metrics.observations.end_session();
        planned_attempt(
            &metrics,
            start + Duration::from_secs(10),
            start + Duration::from_secs(20),
        );
        let before_setup = metrics.generate_report();
        assert!(
            before_setup.connection_attempts[0]
                .coverage
                .as_ref()
                .unwrap()
                .passed
        );
        let failed = before_setup.connection_attempts[1]
            .coverage
            .as_ref()
            .unwrap();
        assert_eq!(failed.planned_eligible_seconds, 7);
        assert_eq!((failed.validated_audio, failed.validated_video), (0, 0));
        assert!(!failed.passed && !failed.skipped_short_tail);
        delivered_consumer(
            &metrics,
            "late-audio",
            "stable",
            true,
            start + Duration::from_secs(19),
        );
        delivered_consumer(
            &metrics,
            "late-video",
            "stable",
            false,
            start + Duration::from_secs(19),
        );
        let late = metrics.generate_report();
        assert!(late.consumer_delivery[2].skipped_short_lived);
        assert!(
            !late.connection_attempts[1]
                .coverage
                .as_ref()
                .unwrap()
                .skipped_short_tail
        );
        assert!(
            !late.connection_attempts[1]
                .coverage
                .as_ref()
                .unwrap()
                .passed
        );
    }

    #[test]
    fn coverage_requires_distinct_stable_peers_and_separate_media_kinds() {
        let (metrics, start) = coverage_fixture();
        planned_attempt(&metrics, start, start + Duration::from_secs(20));
        metrics.observations.attempts.lock().unwrap()[0]
            .plan
            .as_mut()
            .unwrap()
            .expected_audio = 2;
        delivered_consumer(&metrics, "audio", "stable", true, start);
        delivered_consumer(&metrics, "duplicate-audio", "stable", true, start);
        delivered_consumer(&metrics, "dynamic-audio", "churner", true, start);
        delivered_consumer(&metrics, "dynamic-video", "churner", false, start);
        let report = metrics.generate_report();
        let coverage = report.connection_attempts[0].coverage.as_ref().unwrap();
        assert_eq!((coverage.validated_audio, coverage.validated_video), (1, 0));
        assert!(!coverage.passed);
        delivered_consumer(&metrics, "second-audio", "second-stable", true, start);
        delivered_consumer(&metrics, "video", "stable", false, start);
        assert!(
            metrics.generate_report().connection_attempts[0]
                .coverage
                .as_ref()
                .unwrap()
                .passed
        );
    }

    #[test]
    fn planned_short_tail_skips_but_failed_admission_does_not() {
        let (metrics, start) = coverage_fixture();
        planned_attempt(
            &metrics,
            start + Duration::from_secs(17),
            start + Duration::from_secs(20),
        );
        let report = metrics.generate_report();
        let coverage = report.connection_attempts[0].coverage.as_ref().unwrap();
        assert!(coverage.skipped_short_tail && !coverage.passed);
        metrics.observations.attempts.lock().unwrap()[0]
            .report
            .room_join_ms = None;
        let report = metrics.generate_report();
        let coverage = report.connection_attempts[0].coverage.as_ref().unwrap();
        assert!(!coverage.skipped_short_tail && !coverage.passed);
        assert_eq!(coverage.failure_reasons.len(), 1);
    }

    #[test]
    fn setup_errors_fail_short_tails_and_late_errors_keep_their_attempt() {
        let (metrics, start) = coverage_fixture();
        planned_attempt(
            &metrics,
            start + Duration::from_secs(17),
            start + Duration::from_secs(20),
        );
        metrics.record_error("setup failed after admission".into());
        planned_attempt(
            &metrics,
            start + Duration::from_secs(17),
            start + Duration::from_secs(20),
        );
        metrics.record_error_for_attempt(1, "old native transport failed".into());
        let report = metrics.generate_report();
        assert!(
            !report.connection_attempts[0]
                .coverage
                .as_ref()
                .unwrap()
                .skipped_short_tail
        );
        assert!(
            !report.connection_attempts[0]
                .coverage
                .as_ref()
                .unwrap()
                .passed
        );
        assert!(
            report.connection_attempts[1]
                .coverage
                .as_ref()
                .unwrap()
                .skipped_short_tail
        );
        assert_eq!(report.errors.len(), 2);
    }

    #[test]
    fn attempt_eligibility_uses_complete_shared_window_seconds() {
        let (metrics, start) = coverage_fixture();
        planned_attempt(
            &metrics,
            start + Duration::from_millis(500),
            start + Duration::from_millis(5900),
        );
        assert_eq!(
            metrics.generate_report().connection_attempts[0]
                .coverage
                .as_ref()
                .unwrap()
                .planned_eligible_seconds,
            1
        );
        planned_attempt(
            &metrics,
            start - Duration::from_secs(10),
            start + Duration::from_secs(30),
        );
        assert_eq!(
            metrics.generate_report().connection_attempts[1]
                .coverage
                .as_ref()
                .unwrap()
                .planned_eligible_seconds,
            20
        );
    }

    #[test]
    fn stale_native_callbacks_cannot_credit_a_new_attempt_with_reused_ssrc() {
        let metrics = MetricsCollector::new("client".into());
        metrics.observations.begin_connection_attempt();
        metrics
            .observations
            .record_consumer("old", "old-producer", 123);
        metrics.observations.end_session();
        metrics.observations.begin_connection_attempt();
        metrics
            .observations
            .record_consumer("new", "new-producer", 123);
        metrics.observations.mark_media_ready_for_attempt(1, false);
        metrics.observations.mark_media_ready_for_attempt(0, false);
        metrics
            .observations
            .mark_media_ready_for_attempt(100, false);
        metrics.record_rtp_received_for_attempt(1, 123, 80);
        let report = metrics.generate_report();
        assert!(
            report.connection_attempts[0]
                .receive_media_ready_ms
                .is_some()
        );
        assert!(
            report.connection_attempts[1]
                .receive_media_ready_ms
                .is_none()
        );
        assert_eq!(
            report.consumer_delivery[1]
                .packets_by_second
                .iter()
                .sum::<u64>(),
            0
        );
        metrics.record_rtp_received_for_attempt(2, 123, 80);
        let report = metrics.generate_report();
        assert_eq!(report.consumer_delivery[1].attempt, Some(2));
        assert_eq!(
            report.consumer_delivery[1]
                .packets_by_second
                .iter()
                .sum::<u64>(),
            1
        );
    }

    #[test]
    fn publisher_counts_are_attempt_scoped_and_freeze_at_owned_departure() {
        let metrics = MetricsCollector::new("publisher".into());
        let plan = AttemptPlan {
            deadline: Instant::now() + Duration::from_secs(20),
            stable_publishers: Arc::default(),
            expected_audio: 0,
            expected_video: 0,
            is_publisher: true,
            planned_targets: None,
        };
        let first = metrics.observations.begin_planned_attempt(plan.clone());
        assert!(metrics.observations.attempt_accepts_work(first));
        metrics.mark_connection_successful();
        metrics.record_packet_sent_for_attempt(first, 100);
        metrics.observations.end_session();
        metrics.record_packet_sent_for_attempt(first, 100);
        assert!(!metrics.observations.attempt_accepts_work(first));
        metrics.observations.end_session();
        let second = metrics.observations.begin_planned_attempt(plan);
        assert!(metrics.observations.attempt_accepts_work(second));
        assert!(!metrics.observations.attempt_accepts_work(first));
        metrics.mark_connection_successful();
        metrics.record_packet_sent_for_attempt(first, 100);
        let report = metrics.generate_report();
        let earlier = report.connection_attempts[0].coverage.as_ref().unwrap();
        let later = report.connection_attempts[1].coverage.as_ref().unwrap();
        assert!(earlier.passed);
        assert_eq!(earlier.packets_queued, 1);
        assert!(!later.passed);
        assert_eq!(later.packets_queued, 0);
        metrics.record_packet_sent_for_attempt(second, 100);
        assert!(
            metrics.generate_report().connection_attempts[1]
                .coverage
                .as_ref()
                .unwrap()
                .passed
        );
    }

    #[test]
    fn legacy_artifacts_have_unknown_attempt_metadata_not_invented_success() {
        let attempt: ConnectionAttempt = serde_json::from_value(serde_json::json!({
            "roomJoinMs": 1, "sendMediaReadyMs": 2, "receiveMediaReadyMs": 3
        }))
        .unwrap();
        assert!(attempt.coverage.is_none());
        let metrics = MetricsCollector::new("viewer".into());
        metrics
            .observations
            .record_consumer("consumer", "producer", 123);
        let report = metrics.generate_report();
        let value = serde_json::to_value(&report.consumer_delivery[0]).unwrap();
        assert!(value.get("attempt").is_none());
        assert!(value.get("isAudio").is_none());
        let legacy: ConsumerDelivery = serde_json::from_value(value).unwrap();
        assert!(legacy.attempt.is_none() && legacy.is_audio.is_none());
    }

    #[test]
    fn delivery_after_planned_departure_cannot_rescue_an_attempt() {
        let (metrics, start) = coverage_fixture();
        planned_attempt(&metrics, start, start + Duration::from_secs(5));
        delivered_consumer(
            &metrics,
            "audio",
            "stable",
            true,
            start + Duration::from_secs(1),
        );
        delivered_consumer(
            &metrics,
            "video",
            "stable",
            false,
            start + Duration::from_secs(1),
        );
        for consumer in metrics.observations.consumers.lock().unwrap().iter_mut() {
            consumer.closed = Some(start + Duration::from_secs(8));
            consumer.packets_by_second.fill(0);
            consumer.packets_by_second[6] = 1;
            consumer.packets_by_second[7] = 1;
        }
        let report = metrics.generate_report();
        assert_eq!(report.consumer_delivery[0].eligible_seconds, 1);
        assert_eq!(report.consumer_delivery[0].seconds_with_packets, 0);
        assert!(
            !report.connection_attempts[0]
                .coverage
                .as_ref()
                .unwrap()
                .passed
        );
    }

    #[test]
    fn publisher_queues_after_planned_departure_are_not_attempt_evidence() {
        let now = Instant::now();
        let metrics = MetricsCollector::with_window(
            "publisher".into(),
            Arc::new(MeasurementWindow::new(
                now - Duration::from_secs(10),
                Duration::from_secs(20),
            )),
        );
        let attempt = metrics.observations.begin_planned_attempt(AttemptPlan {
            deadline: now - Duration::from_secs(1),
            stable_publishers: Arc::default(),
            expected_audio: 0,
            expected_video: 0,
            is_publisher: true,
            planned_targets: None,
        });
        metrics.observations.attempts.lock().unwrap()[0].started = now - Duration::from_secs(10);
        assert!(!metrics.observations.attempt_accepts_work(attempt));
        metrics.mark_connection_successful();
        metrics.record_packet_sent_for_attempt(attempt, 100);
        let report = metrics.generate_report();
        let coverage = report.connection_attempts[0].coverage.as_ref().unwrap();
        assert_eq!(report.measurement.packets_queued, 1);
        assert_eq!(coverage.packets_queued, 0);
        assert!(!coverage.passed && !coverage.skipped_short_tail);
    }
}
