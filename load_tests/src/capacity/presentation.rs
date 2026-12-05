//! Human-readable suggestions and ranked report rows, with reference formatting.

use super::format::{general, grouped};
use super::json::Json;
use super::model::{Ceilings, Host, Suggestion};
use anyhow::{Result, ensure};

pub(super) fn suggestion(
    value: &Suggestion,
    host: Host,
    ceilings: &Ceilings,
    source: &str,
    included_egress: f64,
) -> Vec<String> {
    let per_person = ceilings
        .get("meetings")
        .and_then(|entry| {
            entry
                .size
                .filter(|size| *size != 0)
                .map(|size| entry.egress_mbps / size as f64)
        })
        .unwrap_or(0.0);
    let monthly_tb = value.meetings as f64 * per_person * 3600.0 * 730.0 / 8.0 / 1e6;
    let mut lines = vec![
        format!(
            "Sizing a {}-vCPU, {} GiB host with a {} Mbit/s port ({source}):",
            host.vcpus,
            general(host.memory_mib as f64 / 1024.0),
            general(host.port_mbps)
        ),
        String::new(),
    ];
    lines.extend(value.settings());
    lines.extend([
        String::new(),
        format!(
            concat!(
                "The app gets {} CPUs ({} media workers) and {} MiB; the rest serves ",
                "the database, the proxy, TURN and the system."
            ),
            general(value.deployment.cpus),
            value.deployment.workers(),
            value.deployment.memory_mib
        ),
        format!(
            concat!(
                "Meetings of five: about {} participants ({}-bound; {:.2} Mbit/s of ",
                "egress each, {:.0} Mbit/s in all)."
            ),
            value.meetings,
            value.meeting_limit,
            per_person,
            value.meetings as f64 * per_person
        ),
        format!(
            concat!(
                "Webinars: about {} viewers across the workers ({}-bound; ",
                "one room spreads over every worker)."
            ),
            value.viewers, value.viewer_limit
        ),
        format!(
            concat!(
                "All-publishing rooms: {} people, whatever the host: every viewer ",
                "downloads every tile within the 3 Mbit/s per-viewer cap, which ",
                "MAX_BROADCASTERS_PER_ROOM=30 keeps in reach; MAX_PARTICIPANTS_PER_ROOM ",
                "follows the webinar instead."
            ),
            value.room
        ),
        concat!(
            "MAX_CONNECTIONS counts the lightest participants; heavier shapes meet ",
            "the per-worker CPU ",
            "guard (0.7 cores) first. SIMPLESTCHAT_MEMORY_LIMIT is the app's share of the host, a ",
            "process ceiling, not a memory admission guard; monitor RSS and measure the intended ",
            "workload before raising these estimates."
        )
        .into(),
        format!(
            "Open UDP 40000-{} at the firewall: one port per worker.",
            40000 + value.deployment.workers() - 1
        ),
        format!(
            concat!(
                "Egress is the next wall after CPU: check the provider's quota ",
                "and price against the Mbit/s above (a full month of meetings at that rate ",
                "is {:.1} TB)."
            ),
            monthly_tb
        ),
    ]);
    let per_viewer = ceilings
        .get("webinar")
        .and_then(|entry| {
            entry
                .size
                .filter(|size| *size != 0)
                .map(|size| entry.egress_mbps / size as f64)
        })
        .unwrap_or(0.0);
    if included_egress > 0.0 && per_person > 0.0 && per_viewer > 0.0 {
        let bits = included_egress * 1e12 * 8.0;
        let participant_hours = bits / (per_person * 1e6) / 3600.0;
        let viewer_hours = bits / (per_viewer * 1e6) / 3600.0;
        lines.push(format!(
            concat!(
                "A transfer allowance of {} TB a month is about {} ",
                "meeting participant-hours or {} webinar viewer-hours: {:.0} meeting ",
                "participants or {:.0} viewers around the clock, and the host's {} meeting ",
                "participants use it in {:.0} hours. Providers usually count both directions, ",
                "and a meeting participant uploads about as much as they download, so meetings ",
                "spend it faster than this."
            ),
            general(included_egress),
            grouped(participant_hours),
            grouped(viewer_hours),
            participant_hours / 730.0,
            viewer_hours / 730.0,
            value.meetings,
            participant_hours / value.meetings.max(1) as f64
        ));
    }
    lines
}

fn ceiling(entry: &Json) -> Result<String> {
    entry.object("ceiling")?;
    let value = &entry["ceiling"];
    if matches!(value, Json::Null) {
        return Ok("-".into());
    }
    let lower = matches!(
        entry["bound"].string(),
        Some("generator-limited" | "step-limited" | "interrupted")
    );
    Ok(format!(
        "{}{}",
        if lower { "≥" } else { "" },
        value.display()
    ))
}

fn comparison_row(report: &Json) -> Result<(Option<f64>, String)> {
    let host = &report["host"];
    host.object("host")?;
    let projection = &report["projection"];
    projection.object("projection")?;
    let ceilings = &report["ceilings"];
    let label = report["label"]
        .string()
        .ok_or_else(|| anyhow::anyhow!("invalid host label"))?;
    let cpus = host["logicalCpus"].integer("logicalCpus")?;
    let cpu_model = host["cpuModel"]
        .string()
        .ok_or_else(|| anyhow::anyhow!("invalid cpuModel"))?;
    let participants = projection["meetingParticipants"].integer("meetingParticipants")?;
    let egress = projection["egressMbpsPerParticipant"].number("egressMbpsPerParticipant")?;
    let Json::Bool(lower_bound) = projection["lowerBound"] else {
        anyhow::bail!("lowerBound must be a boolean");
    };
    ensure!(
        cpus > 0 && participants >= 0 && egress >= 0.0,
        "invalid measured projection"
    );
    let room = ceiling(&ceilings["large-meeting"])?;
    let webinar = ceiling(&ceilings["webinar"])?;
    let mut meetings = format!("{}{}", if lower_bound { "≥" } else { "" }, participants);
    ceilings["meetings"].object("meetings")?;
    if matches!(ceilings["meetings"]["ceiling"], Json::Null) {
        meetings = "-".into();
    }
    let (price, per_1000) = match report.get("cost") {
        Some(Json::Null) => ("-".into(), None),
        Some(cost @ Json::Object(_)) => {
            let ratio = match cost.get("dollarsPer1000ParticipantHours") {
                Some(Json::Null) => None,
                Some(value) => Some(value.number("dollarsPer1000ParticipantHours")?),
                None => anyhow::bail!("missing dollarsPer1000ParticipantHours"),
            };
            let monthly = cost["prices"]["monthly"].number("monthly price")?;
            ensure!(
                monthly >= 0.0 && ratio.is_none_or(|value| value >= 0.0),
                "invalid cost"
            );
            (format!("${}", general(monthly)), ratio)
        }
        _ => anyhow::bail!("cost must be an object or null"),
    };
    let dollars = per_1000.map_or_else(|| "-".into(), |value| format!("{value:.3}"));
    let model = cpu_model.chars().take(28).collect::<String>();
    let row = format!(
        "{:<24} {:>4} {:<28} {:>8} {:>6} {:>5} {:>6} {:>6} {:>9}",
        label,
        cpus,
        model,
        price,
        meetings,
        room,
        webinar,
        projection["egressMbpsPerParticipant"].display(),
        dollars
    );
    Ok((per_1000, row))
}

pub(super) fn compare(reports: &[Json]) -> Result<String> {
    let profiles = reports
        .iter()
        .map(|report| super::model::calibration(report).map(|(profile, _)| profile))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        profiles
            .first()
            .is_none_or(|first| profiles.iter().skip(1).all(|profile| profile == first)),
        concat!(
            "cannot compare costs across different workload shapes; use reports with ",
            "the same meeting size, media, speakers, browser settings and chat interval"
        )
    );
    let mut rows = reports
        .iter()
        .map(comparison_row)
        .collect::<Result<Vec<_>>>()?;
    rows.sort_by(|(left_cost, left), (right_cost, right)| {
        match (left_cost, right_cost) {
            (Some(a), Some(b)) => a.total_cmp(b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
        .then_with(|| left.cmp(right))
    });
    let mut output = format!(
        "{:<24} {:>4} {:<28} {:>8} {:>6} {:>5} {:>6} {:>6} {:>9}\n",
        "host", "cpus", "model", "price", "meet", "room", "webin", "Mb/s", "$/1k ph"
    );
    for (_, row) in rows {
        output.push_str(&row);
        output.push('\n');
    }
    if let Some(profile) = profiles.first() {
        output.push_str(&format!("Workload: {}\n", profile.describe()));
    }
    Ok(output)
}
