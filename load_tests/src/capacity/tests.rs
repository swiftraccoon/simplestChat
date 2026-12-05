//! Pure policy and offline CLI parity with the answers recorded from the
//! retired Python capacity tool.

use super::*;
use serde_json::json;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn native(arguments_: &[&str]) -> Result<String> {
    execute(arguments(&arguments_.iter().map(OsString::from).collect::<Vec<_>>()).unwrap())
}

/// The answers the retired Python adviser gave, recorded before its removal.
fn recorded() -> serde_json::Value {
    serde_json::from_str(include_str!("recorded_reference.json")).unwrap()
}

/// The digest that binds a recorded answer list to the exact generated input.
fn digest(input: &str) -> String {
    use sha2::Digest as _;
    let bytes = sha2::Sha256::digest(input.as_bytes());
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn original_reference_suggestions_respect_workers_memory_ports_and_explicit_quotas() {
    let ceilings = model::reference();
    let normal = model::suggest(
        model::Host {
            vcpus: 4,
            memory_mib: 12_288,
            port_mbps: 1000.0,
        },
        &ceilings,
        None,
        None,
    )
    .unwrap();
    assert_eq!(normal.deployment.workers(), 3);
    assert_eq!(normal.deployment.memory_mib, 9216);
    assert_eq!((normal.meetings, normal.meeting_limit), (255, "cpu"));
    assert_eq!((normal.viewers, normal.viewer_limit), (525, "cpu"));
    assert_eq!((normal.room, normal.connections), (25, 525));
    for setting in [
        "MEDIA_WORKERS=3",
        "SIMPLESTCHAT_CPUS=3",
        "SIMPLESTCHAT_MEMORY_LIMIT=9216m",
        "MAX_CONNECTIONS=525",
        "MAX_ROOMS=525",
        "MAX_PARTICIPANTS_PER_ROOM=525",
        "MAX_BROADCASTERS_PER_ROOM=30",
        "RTC_PORT_END=40002",
    ] {
        assert!(normal.settings().iter().any(|line| line == setting));
    }
    assert_eq!(
        normal
            .settings()
            .iter()
            .filter(|line| line.starts_with("MAX_PARTICIPANTS"))
            .count(),
        1
    );
    let slow = model::suggest(
        model::Host {
            vcpus: 16,
            memory_mib: 65_536,
            port_mbps: 100.0,
        },
        &ceilings,
        None,
        None,
    )
    .unwrap();
    assert_eq!(slow.deployment.workers(), 15);
    assert_eq!((slow.meetings, slow.meeting_limit), (33, "network"));
    assert_eq!((slow.viewers, slow.viewer_limit), (80, "network"));
    let pinned = model::suggest(
        model::Host {
            vcpus: 16,
            memory_mib: 65_536,
            port_mbps: 1000.0,
        },
        &ceilings,
        Some(2.0),
        Some(2048),
    )
    .unwrap();
    assert_eq!(
        (
            pinned.deployment.workers(),
            pinned.deployment.memory_mib,
            pinned.viewers
        ),
        (2, 2048, 350)
    );
    let small = model::suggest(
        model::Host {
            vcpus: 8,
            memory_mib: 2048,
            port_mbps: 1000.0,
        },
        &ceilings,
        None,
        None,
    )
    .unwrap();
    assert_eq!((small.viewers, small.viewer_limit), (400, "memory"));
    let large = model::suggest(
        model::Host {
            vcpus: 128,
            memory_mib: 262_144,
            port_mbps: 40_000.0,
        },
        &ceilings,
        None,
        None,
    )
    .unwrap();
    assert_eq!(large.deployment.workers(), 64);
    assert_eq!(large.viewers, 11200);
    assert!(
        large
            .settings()
            .contains(&"MAX_PARTICIPANTS_PER_ROOM=10000".into())
    );
}

#[test]
fn suggest_stdout_matches_the_recorded_python_examples_and_quota_edges() {
    let recorded = recorded();
    let examples = recorded["suggest"].as_array().unwrap();
    let cases = [
        vec!["suggest", "--vcpus", "8", "--memory-gib", "16"],
        vec![
            "suggest",
            "--vcpus",
            "4",
            "--memory-gib",
            "12",
            "--included-egress-tb",
            "5",
        ],
        vec!["suggest", "--vcpus", "4", "--memory-gib", "12", "--env"],
        vec![
            "suggest",
            "--vcpus",
            "16",
            "--memory-gib",
            "64",
            "--port-mbps",
            "100",
        ],
        vec![
            "suggest",
            "--vcpus",
            "1",
            "--memory-gib",
            "0.125",
            "--app-cpus",
            "0",
            "--app-memory-mib",
            "0",
        ],
        vec![
            "suggest",
            "--vcpus",
            "8",
            "--memory-gib",
            "16",
            "--app-cpus",
            "2.75",
            "--app-memory-mib",
            "2048",
        ],
    ];
    assert_eq!(examples.len(), cases.len());
    for (arguments, expected) in cases.iter().zip(examples) {
        assert_eq!(expected["arguments"], json!(arguments));
        assert_eq!(
            json!(native(arguments).unwrap()),
            expected["stdout"],
            "{arguments:?}"
        );
    }
    assert!(native(&["suggest", "--vcpus", "0", "--memory-gib", "16"]).is_err());
}

#[test]
fn calibration_numbers_preserve_precision_and_refuse_nonfinite_values() {
    let value = json::parse(br#"{"a":1.0000000000000002,"b":"NaN","c":9007199254740993}"#).unwrap();
    assert_eq!(value["a"].number("a").unwrap(), 1.0000000000000002);
    assert_eq!(value["b"].string(), Some("NaN"));
    assert_eq!(value["c"].integer("c").unwrap(), 9007199254740993);
    for token in [
        "NaN",
        "Infinity",
        "-Infinity",
        "1e999",
        "01",
        ".1",
        "1.",
        "1e",
        "+1",
    ] {
        assert!(
            json::parse(format!("[{token}]").as_bytes()).is_err(),
            "{token}"
        );
    }
}

/// Python answered with `format(x, 'g')`, `repr(x)` and `format(x, ',.0f')`.
#[test]
fn formatter_matches_the_recorded_rounding_general_exponents_and_commas() {
    let values = [
        0.0, -0.0, 1.25, 999999.9, 1e6, 1e-4, 1e-5, 1e16, 1e15, 4648.9, 11111.1,
    ];
    let recorded = recorded();
    let entry = &recorded["format"];
    assert_eq!(
        entry["inputSha256"],
        digest(&serde_json::to_string(&values).unwrap())
    );
    let expected: Vec<Vec<String>> = serde_json::from_value(entry["answers"].clone()).unwrap();
    assert_eq!(expected.len(), values.len());
    for (value, expected) in values.into_iter().zip(expected) {
        assert_eq!(
            [
                format::general(value),
                format::repr(value),
                format::grouped(value)
            ],
            expected.as_slice()
        );
    }
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "simplestchat-capacity-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, value: &serde_json::Value) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, value.to_string()).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn calibration(label: &str, price: Option<f64>) -> serde_json::Value {
    let mut report = json!({"schemaVersion":2,"label":label, "host":{"logicalCpus":4,"cpuModel":"EPYC test machine"},
        "measurement":{"meetingSize":5,"browser":{"capture":"720p","speakers":1,
            "viewportWidth":1440,"pixelRatio":2.0,"layout":"classic","audioOnly":false,"chatIntervalMs":0}},
        "ceilings":{"meetings":{"ceiling":85,"workers":1,"egressMbps":203.15,
            "memoryPeakBytes":178257920,"bound":"measured"},
            "large-meeting":{"ceiling":28,"workers":2,"egressMbps":84.0,
                "memoryPeakBytes":88080384,"bound":"measured"},
            "webinar":{"ceiling":175,"workers":1,"egressMbps":175.0,
                "memoryPeakBytes":234881024,"bound":"measured"}},
        "projection":{"meetingParticipants":255,"lowerBound":false,"egressMbpsPerParticipant":2.39},
        "cost":price.map(|price|json!({"dollarsPer1000ParticipantHours":price/255.0/730.0*1000.0,
            "prices":{"monthly":price}}))});
    for name in model::WORKLOADS {
        let entry = &mut report["ceilings"][name];
        entry["workload"] = json!(name);
        entry["busiestWorker"] = json!(0.5);
        entry["limit"] = json!("");
    }
    report
}

#[test]
fn current_calibrations_require_version_profile_and_unambiguous_ceiling_fields() {
    let fixture = Fixture::new();
    let current = calibration("current", None);
    let path = fixture.write("current.json", &current);
    let args = [
        "suggest",
        "--vcpus",
        "4",
        "--memory-gib",
        "12",
        "--calibration",
        path.to_str().unwrap(),
    ];
    assert!(native(&args).unwrap().contains("about 255 participants"));
    for pointer in [
        "/schemaVersion",
        "/measurement/browser/audioOnly",
        "/measurement/browser/chatIntervalMs",
        "/ceilings/meetings/egressMbps",
        "/ceilings/large-meeting",
    ] {
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        let mut changed = current.clone();
        changed
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        fixture.write("current.json", &changed);
        assert!(native(&args).is_err(), "{pointer}");
    }
    for (pointer, value) in [
        ("/schemaVersion", json!(999)),
        ("/schemaVersion", json!(1)),
        ("/measurement/browser/speakers", json!(1.5)),
        ("/measurement/browser/capture", json!(true)),
    ] {
        let mut changed = current.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        fixture.write("current.json", &changed);
        assert!(native(&args).is_err(), "{pointer}");
    }
    let mut ambiguous = current;
    ambiguous["ceilings"]["meetings"]["egress_mbps"] = json!(20315);
    fixture.write("current.json", &ambiguous);
    assert!(native(&args).is_err());
    assert!(native(&["compare", path.to_str().unwrap()]).is_err());
}

#[test]
fn nonreference_calibration_shapes_refuse_before_printing_any_settings() {
    let fixture = Fixture::new();
    let recorded = recorded();
    for (field, change) in [
        ("meetingSize", json!(30)),
        ("audioOnly", json!(true)),
        ("speakers", json!(5)),
        ("chatIntervalMs", json!(30000)),
        ("layout", json!("modern")),
    ] {
        let mut report = calibration("changed", Some(10.0));
        if field == "meetingSize" {
            report["measurement"][field] = change;
        } else {
            report["measurement"]["browser"][field] = change;
        }
        let path = fixture.write("changed.json", &report);
        let args = [
            "suggest",
            "--vcpus",
            "6",
            "--memory-gib",
            "12",
            "--calibration",
            path.to_str().unwrap(),
            "--env",
        ];
        // The Python tool printed nothing and wrote this refusal to stderr.
        let error = native(&args).unwrap_err().to_string();
        assert_eq!(
            json!(format!("capacity: {error}\n")),
            recorded["nonreference"][field]
        );
    }
}

#[test]
fn comparison_rank_lower_bounds_absent_measurements_and_unicode_match_the_record() {
    let fixture = Fixture::new();
    let mut dear = calibration("dear", Some(40.0));
    dear["host"]["cpuModel"] = json!("processor 🦊 é repeated long model text");
    dear["projection"]["lowerBound"] = json!(true);
    dear["ceilings"]["large-meeting"]["bound"] = json!("generator-limited");
    let cheap = calibration("cheap", Some(5.0));
    let mut unknown = calibration("unpriced", None);
    unknown["projection"]["lowerBound"] = json!(true);
    unknown["projection"]["meetingParticipants"] = json!(0);
    for workload in model::WORKLOADS {
        unknown["ceilings"][workload]["ceiling"] = serde_json::Value::Null;
    }
    let paths = [
        fixture.write("dear.json", &dear),
        fixture.write("cheap.json", &cheap),
        fixture.write("unknown.json", &unknown),
    ];
    let args = [
        "compare",
        paths[0].to_str().unwrap(),
        paths[1].to_str().unwrap(),
        paths[2].to_str().unwrap(),
    ];
    let output = native(&args).unwrap();
    assert_eq!(json!(output), recorded()["comparison"]["stdout"]);
    let rows = output.lines().collect::<Vec<_>>();
    assert!(rows[1].starts_with("cheap"));
    assert!(rows[2].starts_with("dear"));
    assert!(rows[3].starts_with("unpriced"));
    assert!(!output.contains("None"));
    assert!(!output.contains("≥0"));
}

#[test]
fn comparison_rejects_mixed_profiles_before_emitting_any_rankings() {
    let fixture = Fixture::new();
    let normal = fixture.write("video.json", &calibration("video", Some(10.0)));
    let mut changed = calibration("audio", Some(10.0));
    changed["measurement"]["browser"]["audioOnly"] = json!(true);
    let changed = fixture.write("audio.json", &changed);
    let args = [
        "compare",
        normal.to_str().unwrap(),
        changed.to_str().unwrap(),
    ];
    // The Python tool printed nothing and wrote this refusal to stderr.
    assert_eq!(
        json!(format!("capacity: {}\n", native(&args).unwrap_err())),
        recorded()["mixedProfiles"]["stderr"]
    );
}

#[test]
fn comparison_refuses_invalid_quantities_and_browser_profiles() {
    let fixture = Fixture::new();
    for (pointer, bad) in [
        ("/projection/egressMbpsPerParticipant", json!("Infinity")),
        ("/projection/meetingParticipants", serde_json::Value::Null),
        ("/projection/lowerBound", json!("true")),
        ("/measurement/browser/viewportWidth", json!(-5)),
        ("/measurement/browser/capture", json!("unused")),
    ] {
        let mut report = calibration("current", None);
        *report.pointer_mut(pointer).unwrap() = bad;
        let path = fixture.write("report.json", &report);
        assert!(
            native(&["compare", path.to_str().unwrap()]).is_err(),
            "{pointer}"
        );
    }
}

#[test]
fn undefined_cost_displays_without_a_numeric_ranking() {
    let fixture = Fixture::new();
    let mut report = calibration("unpriced ratio", Some(1.0));
    report["cost"]["dollarsPer1000ParticipantHours"] = serde_json::Value::Null;
    let path = fixture.write("report.json", &report);
    let output = native(&["compare", path.to_str().unwrap()]).unwrap();
    assert!(output.lines().nth(1).unwrap().ends_with("        -"));
}

#[test]
fn report_reads_refuse_final_symlinks_devices_and_files_over_the_original_bound() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let path = fixture.write("report.json", &calibration("original", None));
    let alias = fixture.0.join("alias.json");
    symlink(&path, &alias).unwrap();
    assert!(json::read(&alias).is_err());
    assert!(json::read(std::path::Path::new("/dev/null")).is_err());
    let file = fs::File::create(&path).unwrap();
    file.set_len(128 * 1024 * 1024 + 1).unwrap();
    assert!(
        json::read(&path)
            .unwrap_err()
            .to_string()
            .contains("result_too_large")
    );
}

/// Python answered with the standard output of its `main` for each case.
#[test]
fn generated_host_suggestions_match_the_recorded_python_answers() {
    let mut cases = Vec::new();
    for index in 0..160 {
        let cpus = [1, 2, 4, 8, 16, 65, 128, 256][index % 8];
        let memory = [0.125, 0.5, 1.0, 2.0, 3.125123, 12.0, 128.0, 2048.0][(index / 2) % 8];
        let port = [0.0, 0.125, 100.0, 999.999, 1000.0, 10000.0, -1.0][(index / 3) % 7];
        let mut arguments = vec![
            "suggest".to_owned(),
            "--vcpus".into(),
            cpus.to_string(),
            "--memory-gib".into(),
            memory.to_string(),
            "--port-mbps".into(),
            port.to_string(),
        ];
        if index % 3 == 0 {
            arguments.extend(["--env".into()]);
        }
        if index % 4 == 0 {
            arguments.extend(["--included-egress-tb".into(), "5.25".into()]);
        }
        if index % 5 == 0 {
            arguments.extend([
                "--app-cpus".into(),
                "2.75".into(),
                "--app-memory-mib".into(),
                "2048".into(),
            ]);
        }
        cases.push(arguments);
    }
    let recorded = recorded();
    let entry = &recorded["hosts"];
    assert_eq!(
        entry["inputSha256"],
        digest(&serde_json::to_string(&cases).unwrap())
    );
    let expected: Vec<String> = serde_json::from_value(entry["answers"].clone()).unwrap();
    assert_eq!(expected.len(), cases.len());
    for (arguments_, expected) in cases.into_iter().zip(expected) {
        let command =
            arguments(&arguments_.iter().map(OsString::from).collect::<Vec<_>>()).unwrap();
        assert_eq!(execute(command).unwrap(), expected, "{arguments_:?}");
    }
}

/// Python answered with `record(suggest_for(Host(*host), ceilings, …))` for
/// each case, reading the ceilings through `ceilings_from_report`.
#[test]
fn generated_calibrated_suggestions_preserve_cpu_memory_network_and_fallback_policy() {
    let mut cases = Vec::new();
    for index in 0..120 {
        let meetings = 5 * (1 + index % 31);
        let viewers = 10 * (1 + index % 37);
        let mut ceilings = json!({
            "meetings":{"ceiling":meetings,"egressMbps":meetings as f64 * (0.5 + (index % 7) as f64),
                "memoryPeakBytes":(index % 8) * 64 * 1048576,"workers":1 + index % 4},
            "large-meeting":{"ceiling":10 + index % 30,"memoryPeakBytes":128 * 1048576,"workers":2},
            "webinar":{"ceiling":viewers,"egress_mbps":viewers as f64 * 0.75,
                "memory_peak_bytes":(index % 7) * 64 * 1048576,"workers":1 + index % 3},
        });
        if index % 11 == 0 {
            ceilings.as_object_mut().unwrap().remove("meetings");
        }
        if index % 13 == 0 {
            ceilings.as_object_mut().unwrap().remove("webinar");
        }
        cases.push(json!({"host":[1 + index % 65, (512 + index % 24 * 512),
            ([10.0, 100.0, 1000.0, 10000.0][index as usize % 4])],
            "ceilings":ceilings,"cpus":if index%3==0 {Some(2.75)} else {None},
            "memory":if index%5==0 {Some(1536)} else {None}}));
    }
    let recorded = recorded();
    let entry = &recorded["calibrated"];
    assert_eq!(
        entry["inputSha256"],
        digest(&serde_json::to_string(&cases).unwrap())
    );
    let expected: Vec<serde_json::Value> =
        serde_json::from_value(entry["answers"].clone()).unwrap();
    assert_eq!(expected.len(), cases.len());
    for (case, expected) in cases.into_iter().zip(expected) {
        let mut current = calibration("recorded-policy", None);
        for workload in model::WORKLOADS {
            let old = &case["ceilings"][workload];
            let entry = &mut current["ceilings"][workload];
            entry["ceiling"] = old["ceiling"].clone();
            entry["egressMbps"] = old
                .get("egressMbps")
                .or_else(|| old.get("egress_mbps"))
                .cloned()
                .unwrap_or(json!(0));
            entry["memoryPeakBytes"] = old
                .get("memoryPeakBytes")
                .or_else(|| old.get("memory_peak_bytes"))
                .cloned()
                .unwrap_or(json!(0));
            entry["workers"] = old.get("workers").cloned().unwrap_or(json!(1));
        }
        let report = json::parse(&serde_json::to_vec(&current).unwrap()).unwrap();
        let host = model::Host {
            vcpus: case["host"][0].as_i64().unwrap(),
            memory_mib: case["host"][1].as_i64().unwrap(),
            port_mbps: case["host"][2].as_f64().unwrap(),
        };
        let value = model::suggest(
            host,
            &model::ceilings(&report).unwrap(),
            case["cpus"].as_f64(),
            case["memory"].as_i64(),
        )
        .unwrap();
        let actual = json!({"deployment":{"app_cpus":value.deployment.cpus,
            "memory_mib":value.deployment.memory_mib,"worker_threshold":0.7},
            "meetingParticipants":value.meetings,"meetingLimitedBy":value.meeting_limit,
            "webinarViewers":value.viewers,"webinarLimitedBy":value.viewer_limit,
            "roomParticipants":value.room,"maxConnections":value.connections,"settings":value.settings()});
        assert_eq!(actual, expected, "{case}");
    }
}
