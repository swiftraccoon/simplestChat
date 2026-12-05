//! Interpret bounded generator evidence without treating incomplete windows as passes.

use super::{
    artifacts, parsers,
    types::StepResult,
    watch::{Marks, apply_marks},
};
use crate::capacity::json::{self, Json};
use anyhow::{Context as _, Result, bail, ensure};
use std::path::Path;

fn count(value: &Json, name: &str) -> Result<i64> {
    let Json::Number(raw) = &value[name] else {
        bail!("{name} must be a nonnegative integer");
    };
    let count = raw
        .parse::<i64>()
        .with_context(|| format!("{name} must be an integer"))?;
    ensure!(count >= 0, "{name} must be nonnegative");
    Ok(count)
}

fn number(value: &Json, name: &str) -> Result<f64> {
    let number = value[name].number(name)?;
    ensure!(
        number.is_finite() && number >= 0.0,
        "{name} must be finite and nonnegative"
    );
    Ok(number)
}

pub(super) fn read_summary(result: &mut StepResult, summary: &Json) -> Result<()> {
    summary.object("summary")?;
    if summary.get("totalDatagramsSent").is_none() {
        bail!("the generator does not count its datagrams; rebuild the load-test image");
    }
    let run = &summary["run"];
    run.object("run")?;
    let Json::Bool(passed) = run["passed"] else {
        bail!("run.passed must be a boolean");
    };
    result.generator_passed = passed;
    let failures = run["failureReasons"].array("failureReasons")?;
    ensure!(
        failures.iter().all(|reason| reason.string().is_some()),
        "failureReasons must contain strings"
    );
    result.generator_failures = failures.iter().take(5).map(Json::display).collect();
    result.generator_failure_count = failures.len() as i64;
    result.generator_errors = count(summary, "totalErrors")?;
    result.failed_connections = count(summary, "failedConnections")?;
    result.failed_consumers = count(summary, "failedConsumers")?;
    result.validated_consumers = count(summary, "validatedConsumers")?;
    result.sent_datagrams = count(summary, "totalDatagramsSent")?;
    ensure!(
        result.sent_datagrams > 0,
        "totalDatagramsSent must be positive to measure drops"
    );
    let measurement = &summary["measurement"];
    measurement.object("measurement")?;
    result.received_packets = count(measurement, "packetsReceived")?;
    result.received_payload_bytes = count(measurement, "bytesReceived")?;
    let duration = count(measurement, "durationMs")?;
    ensure!(duration > 0, "measurement durationMs must be positive");
    result.measurement_seconds = duration as f64 / 1000.0;
    if let Some(value @ Json::Object(_)) = summary.get("receiveMediaReady") {
        result.receive_ready_p99_ms = number(value, "p99Ms")?;
    }
    if let Some(value @ Json::Object(_)) = summary.get("videoStart") {
        result.video_start_p99_ms = number(value, "p99Ms")?;
    }
    Ok(())
}

pub(super) fn read_clients(result: &mut StepResult, clients: &Json) -> Result<()> {
    for client in clients.array("clients")? {
        client.object("client")?;
        if let Some(bitrate) = client
            .get("lastAvailableBitrate")
            .filter(|value| !matches!(value, Json::Null))
            && bitrate.number("bitrate")? >= 0.95 * 3_000_000.0
        {
            result.viewers_at_cap += 1;
        }
        let deliveries = client
            .get("consumerDelivery")
            .map_or(Ok(&[][..]), |value| value.array("consumerDelivery"))?;
        for consumer in deliveries {
            consumer.object("consumer")?;
            if matches!(consumer["passed"], Json::Bool(false))
                && matches!(consumer["isAudio"], Json::Bool(false))
            {
                result.failed_video_consumers += 1;
            }
        }
    }
    Ok(())
}

pub(super) fn conclude(result: &mut StepResult, marks: Marks, summary: &Path) {
    let (setup, start, end) = marks;
    if let (Some(start), Some(end)) = (start, end) {
        apply_marks(result, start, end);
    }
    if let (Some(setup), Some(start)) = (setup, start) {
        result.generator_setup_throttled = parsers::throttled(setup.generator, start.generator);
    }
    if !summary.exists() {
        if result.error.is_empty() && !result.generator_out_of_memory {
            result.error = "the generator wrote no summary".into();
        }
        return;
    }
    let read: Result<()> = (|| {
        let summary_value = json::parse(&artifacts::read_regular(summary, 8 * 1024 * 1024)?)?;
        read_summary(result, &summary_value)?;
        let clients = summary.with_file_name("load_test_results.json");
        if clients.try_exists()? {
            read_clients(
                result,
                &json::parse(&artifacts::read_regular(&clients, artifacts::MAX_RESULT)?)?,
            )?;
        }
        Ok(())
    })();
    if let Err(error) = read {
        if result.error.is_empty() {
            result.error = format!("the generator's summary is unusable: {error}");
        }
        return;
    }
    if !result.error.is_empty() || !result.server_exit.is_empty() || result.generator_out_of_memory
    {
        return;
    }
    if end.is_none() {
        result.error =
            "no CPU readings cover the window, so the generator's throttling is unknown".into();
    } else if result.load_scrapes < 2 {
        result.error = concat!(
            "the server's per-worker loads were not readable through the window, ",
            "so its busiest worker is unknown"
        )
        .into();
    }
}
