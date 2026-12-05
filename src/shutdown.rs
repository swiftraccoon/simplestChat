//! One-way drain coordination. Admission guards cover only synchronous commits;
//! never hold one across an await. The process coordinator bounds each cleanup
//! stage and reports incomplete work before tearing down its runtime.

use crate::sync::Mutex;
use std::future::Future;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Shared, persistent drain notification, including for late subscribers.
#[derive(Clone)]
pub(crate) struct DrainSignal {
    state: watch::Sender<bool>,
    admission: Arc<Mutex<()>>,
}

impl Default for DrainSignal {
    fn default() -> Self {
        Self {
            state: watch::channel(false).0,
            admission: Arc::new(Mutex::new(())),
        }
    }
}

impl DrainSignal {
    /// Atomically closes admission and wakes all current and future waiters.
    pub(crate) fn begin_draining(&self) {
        let _guard = self.admission.lock();
        self.state.send_replace(true);
    }

    /// Whether shutdown has begun; drain cannot be reversed.
    pub(crate) fn is_draining(&self) -> bool {
        *self.state.borrow()
    }

    /// Serialize a short in-memory admission commit with drain initiation.
    pub(crate) fn admit(&self) -> anyhow::Result<MutexGuard<'_, ()>> {
        let guard = self.admission.lock();
        anyhow::ensure!(!self.is_draining(), "Server shutting down");
        Ok(guard)
    }

    /// Completes immediately for late subscribers after shutdown has begun.
    pub(crate) async fn wait(&self) {
        let mut receiver = self.state.subscribe();
        while !*receiver.borrow_and_update() {
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

/// Wait for accepted database work before pool closure. Expired claims can
/// be retried if the drain budget forces cancellation of an in-flight job.
pub(crate) async fn drain_database_workers(
    workers: &mut tokio::task::JoinSet<()>,
    budget: Duration,
) -> anyhow::Result<()> {
    let result = run_stage("database workers", budget, async {
        let mut clean = true;
        while let Some(joined) = workers.join_next().await {
            if let Err(error) = joined {
                tracing::error!(%error, "Database worker stopped abnormally");
                clean = false;
            }
        }
        anyhow::ensure!(clean, "Database worker failed");
        Ok::<_, anyhow::Error>(())
    })
    .await;
    if result.is_err()
        && tokio::time::timeout(Duration::from_secs(1), workers.shutdown())
            .await
            .is_err()
    {
        tracing::error!(
            remaining = workers.len(),
            "Database worker cancellation incomplete"
        );
    }
    result
}

/// Run a cleanup stage within its budget. Failure is logged and returned so the
/// caller can continue later stages without reporting a false successful exit.
pub(crate) async fn run_stage<E: std::fmt::Display>(
    stage: &'static str,
    budget: Duration,
    work: impl Future<Output = Result<(), E>>,
) -> anyhow::Result<()> {
    let started = Instant::now();
    match tokio::time::timeout(budget, work).await {
        Ok(Ok(())) => {
            tracing::info!(
                stage,
                elapsed_ms = started.elapsed().as_millis(),
                "Shutdown stage complete"
            );
            Ok(())
        }
        Ok(Err(error)) => {
            tracing::error!(stage, elapsed_ms = started.elapsed().as_millis(), %error,
                "Shutdown stage failed; continuing remaining cleanup");
            anyhow::bail!("Shutdown stage failed: {stage}")
        }
        Err(_) => {
            tracing::error!(
                stage,
                elapsed_ms = started.elapsed().as_millis(),
                budget_ms = budget.as_millis(),
                "Shutdown stage timed out; unfinished work will be cancelled"
            );
            anyhow::bail!("Shutdown stage timed out: {stage}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn database_drain_waits_for_admitted_work_and_joins_on_timeout() {
        let mut workers = tokio::task::JoinSet::new();
        let (finish, accepted) = tokio::sync::oneshot::channel();
        workers.spawn(async move {
            accepted.await.unwrap();
        });
        {
            let join = drain_database_workers(&mut workers, Duration::from_secs(2));
            tokio::pin!(join);
            assert!(futures_util::poll!(&mut join).is_pending());
            finish.send(()).unwrap();
            join.await.unwrap();
        }
        workers.spawn(std::future::pending());
        assert!(
            drain_database_workers(&mut workers, Duration::from_millis(10))
                .await
                .is_err()
        );
        assert!(workers.is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_non_yielding_worker_cannot_extend_cancellation_indefinitely() {
        let mut workers = tokio::task::JoinSet::new();
        let (started, running) = tokio::sync::oneshot::channel();
        let (release, barrier) = std::sync::mpsc::channel();
        workers.spawn(async move {
            started.send(()).unwrap();
            let _ = barrier.recv_timeout(Duration::from_secs(5));
        });
        running.await.unwrap();
        let expired = tokio::time::timeout(
            Duration::from_secs(3),
            drain_database_workers(&mut workers, Duration::from_millis(10)),
        )
        .await;
        assert!(expired.expect("cancellation stays bounded").is_err());
        assert!(
            !workers.is_empty(),
            "this owner still has no completion receipt"
        );
        release.send(()).unwrap();
        workers.shutdown().await;
    }

    #[tokio::test]
    async fn drain_wakes_existing_and_late_waiters_and_closes_admission() {
        let signal = DrainSignal::default();
        assert!(signal.admit().is_ok());
        let waiting = signal.clone();
        let task = tokio::spawn(async move { waiting.wait().await });
        tokio::task::yield_now().await;
        assert!(!task.is_finished());
        signal.begin_draining();
        signal.begin_draining();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), signal.wait())
            .await
            .unwrap();
        assert!(signal.admit().is_err());
    }

    #[tokio::test]
    async fn shutdown_stages_report_failure_and_timeout_without_skipping_later_work() {
        assert!(
            run_stage("failed test", Duration::from_secs(1), async {
                Err::<(), _>("test failure")
            })
            .await
            .is_err()
        );
        assert!(
            run_stage(
                "stalled test",
                Duration::from_millis(5),
                std::future::pending::<Result<(), String>>()
            )
            .await
            .is_err()
        );
        assert!(
            run_stage("following test", Duration::from_secs(1), async {
                Ok::<(), String>(())
            })
            .await
            .is_ok()
        );
    }
}
