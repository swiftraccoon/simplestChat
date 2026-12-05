//! One bounded child process: no input, both output streams combined, its
//! own process group, stopped at its deadline or output ceiling. Output is
//! returned to the caller or retained as evidence, never printed.

use super::files::{metadata, write_record};
use super::{Refusal, Result};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The most combined output a captured command may produce.
const MAX_CAPTURE: usize = 2 * 1024 * 1024;
/// The most combined output a logged command may write to its log.
const MAX_LOG: u64 = 4 * 1024 * 1024;

/// The complete environment of a child; nothing is inherited.
pub(super) type Environment = BTreeMap<String, String>;

/// A command that ran to its own exit.
#[derive(Debug)]
pub(super) struct Finished {
    pub status: i32,
    pub text: String,
}

/// Excludes inherited interpreters, loaders, plugins, agents and shell hooks.
pub(super) fn controller_environment(home: &Path) -> Environment {
    let home = home.to_string_lossy().into_owned();
    [
        ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin".to_owned()),
        ("HOME", home),
        ("LC_ALL", "C".to_owned()),
        ("LANG", "C".to_owned()),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

/// Selects the checkout's Ansible and configuration without inherited
/// Ansible overrides. Ansible refuses the plain C locale, so it gets C.UTF-8.
pub(super) fn ansible_environment(root: &Path, home: &Path) -> Environment {
    let mut result = controller_environment(home);
    let tools = root.join("ops/ansible/.venv/bin");
    let path = format!("{}:{}", tools.display(), result["PATH"]);
    let config = root.join("ops/ansible/ansible.cfg");
    for (name, value) in [
        ("PATH", path),
        ("LC_ALL", "C.UTF-8".to_owned()),
        ("LANG", "C.UTF-8".to_owned()),
        ("ANSIBLE_CONFIG", config.display().to_string()),
        ("ANSIBLE_HOST_KEY_CHECKING", "True".to_owned()),
        ("ANSIBLE_RETRY_FILES_ENABLED", "False".to_owned()),
    ] {
        result.insert(name.to_owned(), value);
    }
    result
}

fn command(argv: &[String], cwd: &Path, environment: &Environment) -> Command {
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]).current_dir(cwd).env_clear();
    command.envs(environment).stdin(Stdio::null());
    command.process_group(0);
    command
}

/// Signal before reaping, so a reused group identity can never be signalled.
/// A Darwin zombie-only group refuses the signal, then disappears on reap.
pub(super) fn retire(child: &mut Child) -> Result<i32> {
    let failed = Refusal("controller_command_failed");
    let pid = Pid::from_child(child);
    simplestchat_ops::owned_process::exited_now(pid).map_err(|_| failed)?;
    let killed = kill_process_group(pid, Signal::KILL);
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                match killed {
                    Ok(()) | Err(rustix::io::Errno::SRCH) => {}
                    #[cfg(target_os = "macos")]
                    Err(rustix::io::Errno::PERM)
                        if rustix::process::test_kill_process_group(pid)
                            == Err(rustix::io::Errno::SRCH) => {}
                    Err(_) => return Err(failed),
                }
                return Ok(status.code().unwrap_or(-1));
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Err(error) if error.kind() == ErrorKind::Interrupted && Instant::now() < end => {}
            _ => return Err(failed),
        }
    }
}

enum Completion {
    Finished,
    TimedOut,
    Limited,
    Failed,
}

struct Observation {
    pid: u32,
    status: Option<i32>,
    completion: Completion,
}

/// Drain the combined pipe and observe the leader without consuming its PID.
/// A writer that outlives the leader is still subject to the same deadline.
fn observed(
    argv: &[String],
    cwd: &Path,
    environment: &Environment,
    deadline: Instant,
    mut room: u64,
    output: &mut impl Write,
) -> std::io::Result<Observation> {
    let (mut reader, writer) = std::io::pipe()?;
    let flags = rustix::fs::fcntl_getfl(&reader)?;
    rustix::fs::fcntl_setfl(&reader, flags | rustix::fs::OFlags::NONBLOCK)?;
    let mut command = command(argv, cwd, environment);
    command.stdout(writer.try_clone()?).stderr(writer);
    let mut child = command.spawn()?;
    let pid = Pid::from_child(&child);
    drop(command);
    let mut buffer = [0u8; 8192];
    let completion = loop {
        if Instant::now() >= deadline {
            break Completion::TimedOut;
        }
        match reader.read(&mut buffer) {
            Ok(0) => match simplestchat_ops::owned_process::exited_now(pid) {
                Ok(true) => break Completion::Finished,
                Ok(false) => {}
                Err(_) => break Completion::Failed,
            },
            Ok(read) => {
                let count = read as u64;
                if count > room {
                    break Completion::Limited;
                }
                if output.write_all(&buffer[..read]).is_err() {
                    break Completion::Failed;
                }
                room -= count;
                continue;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(_) => break Completion::Failed,
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let reaped = retire(&mut child);
    let status = reaped
        .ok()
        .filter(|_| matches!(completion, Completion::Finished));
    Ok(Observation {
        pid: child.id(),
        status,
        completion,
    })
}

/// Runs `argv` and returns its status with its combined, trimmed output.
/// A start failure, the deadline, too much output or output that is not
/// UTF-8 are all the same fixed refusal.
pub(super) fn capture(
    argv: &[String],
    cwd: &Path,
    environment: &Environment,
    timeout: Duration,
) -> Result<Finished> {
    let deadline = Instant::now() + timeout;
    let mut bytes = Vec::new();
    let refused = Refusal("controller_command_failed");
    let child = observed(
        argv,
        cwd,
        environment,
        deadline,
        MAX_CAPTURE as u64,
        &mut bytes,
    )
    .map_err(|_| refused)?;
    let status = child.status.ok_or(refused)?;
    let text = String::from_utf8(bytes);
    let text = text.map_err(|_| Refusal("controller_command_failed"))?;
    let text = text.trim().to_owned();
    Ok(Finished { status, text })
}

/// Runs `argv` with its output retained in `directory` as `<name>.log`,
/// beside a record of the command and of its outcome, and returns its
/// status. Nothing of the output is read back. The deadline and the log's
/// ceiling stop the command's whole group and refuse.
pub(super) fn logged(
    argv: &[String],
    cwd: &Path,
    environment: &Environment,
    timeout: Duration,
    directory: &Path,
    name: &str,
) -> Result<i32> {
    let mut options = OpenOptions::new();
    let options = options.write(true).create_new(true).mode(0o600);
    let log = directory.join(format!("{name}.log"));
    let mut log = options.open(log).map_err(metadata)?;
    let recorded = json!({"argv": argv, "timeoutSeconds": timeout.as_secs()});
    write_record(&directory.join(format!("{name}.command.json")), &recorded)?;
    let started = Instant::now();
    let child =
        observed(argv, cwd, environment, started + timeout, MAX_LOG, &mut log).map_err(metadata)?;
    let closed = nix::unistd::close(log);
    let status = child.status.filter(|_| closed.is_ok());
    let outcome = json!({
        "pid": child.pid,
        "exitStatus": status,
        "timedOut": matches!(child.completion, Completion::TimedOut),
        "outputLimited": matches!(child.completion, Completion::Limited),
        "elapsedSeconds": started.elapsed().as_secs_f64(),
    });
    write_record(&directory.join(format!("{name}.outcome.json")), &outcome)?;
    status.ok_or(Refusal("provisioning_interrupted_inspect_host"))
}

#[cfg(test)]
mod tests {
    use super::super::files::tests::Scratch;
    use super::*;

    fn shell(script: &str) -> Vec<String> {
        ["/bin/sh", "-c", script].map(String::from).to_vec()
    }

    fn environment() -> Environment {
        controller_environment(Path::new("/nonexistent-home"))
    }

    /// Status and both streams come back; nothing of the caller's environment
    /// reaches the child.
    #[test]
    fn capture_returns_status_and_combined_trimmed_output() {
        let scratch = Scratch::new();
        let script = "printf 'out\\n'; printf 'err\\n' >&2; echo \"$HOME:${CARGO-}\"; exit 3";
        let finished = capture(
            &shell(script),
            &scratch.0,
            &environment(),
            Duration::from_secs(10),
        );
        let finished = finished.unwrap();
        assert_eq!(finished.status, 3);
        let mut lines = finished.text.lines().collect::<Vec<_>>();
        lines.sort_unstable();
        assert_eq!(lines, ["/nonexistent-home:", "err", "out"]);
    }

    /// From `test_timeout_reaps_child_and_does_not_print_transcript` and
    /// `test_output_limit_discards_untrusted_banner`: a stuck or noisy child
    /// is stopped with its group and reported only as a fixed refusal.
    #[test]
    fn deadline_missing_program_and_excess_output_are_one_fixed_refusal() {
        let scratch = Scratch::new();
        let started = Instant::now();
        let stuck = capture(
            &shell("sleep 30 & sleep 30"),
            &scratch.0,
            &environment(),
            Duration::from_millis(200),
        );
        assert_eq!(stuck.unwrap_err(), Refusal("controller_command_failed"));
        assert!(started.elapsed() < Duration::from_secs(10));
        let missing = vec!["/nonexistent/program".to_owned()];
        let missing = capture(&missing, &scratch.0, &environment(), Duration::from_secs(5));
        assert_eq!(missing.unwrap_err(), Refusal("controller_command_failed"));
        let noisy = shell("head -c 3000000 /dev/zero | tr '\\0' x");
        let noisy = capture(&noisy, &scratch.0, &environment(), Duration::from_secs(30));
        assert_eq!(noisy.unwrap_err(), Refusal("controller_command_failed"));
    }

    #[test]
    fn a_descendant_that_keeps_the_pipe_open_cannot_outlive_the_capture_deadline() {
        let scratch = Scratch::new();
        let argv = shell("sleep 20 & exit 0");
        let timeout = Duration::from_millis(150);
        let started = Instant::now();
        assert_eq!(
            capture(&argv, &scratch.0, &environment(), timeout).unwrap_err(),
            Refusal("controller_command_failed")
        );
        assert_eq!(
            logged(
                &argv,
                &scratch.0,
                &environment(),
                timeout,
                &scratch.0,
                "held"
            ),
            Err(Refusal("provisioning_interrupted_inspect_host"))
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// Evidence keeps the command, its outcome and its whole output in
    /// private files that are never overwritten.
    #[test]
    fn logged_commands_retain_private_evidence() {
        use std::os::unix::fs::MetadataExt;
        let scratch = Scratch::new();
        let argv = shell("echo provisioning; exit 4");
        let status = logged(
            &argv,
            &scratch.0,
            &environment(),
            Duration::from_secs(10),
            &scratch.0,
            "01-ansible-playbook",
        );
        assert_eq!(status.unwrap(), 4);
        let log = scratch.0.join("01-ansible-playbook.log");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "provisioning\n");
        assert_eq!(log.metadata().unwrap().mode() & 0o7777, 0o600);
        let read = |name: &str| -> serde_json::Value {
            let text = std::fs::read(scratch.0.join(name)).unwrap();
            serde_json::from_slice(&text).unwrap()
        };
        let command = read("01-ansible-playbook.command.json");
        assert_eq!(command["argv"], json!(argv));
        assert_eq!(command["timeoutSeconds"], 10);
        let outcome = read("01-ansible-playbook.outcome.json");
        assert_eq!(outcome["exitStatus"], 4);
        assert_eq!(outcome["timedOut"], false);
        assert_eq!(outcome["outputLimited"], false);
        let noisy = shell("head -c 5000000 /dev/zero | tr '\\0' x; sleep 30");
        let stopped = logged(
            &noisy,
            &scratch.0,
            &environment(),
            Duration::from_secs(30),
            &scratch.0,
            "02-noisy",
        );
        let interrupted = Refusal("provisioning_interrupted_inspect_host");
        assert_eq!(stopped.unwrap_err(), interrupted);
        assert_eq!(read("02-noisy.outcome.json")["outputLimited"], true);
        let kept = scratch.0.join("02-noisy.log").metadata().unwrap().len();
        assert!(kept <= MAX_LOG, "{kept}");
        let slow = logged(
            &shell("sleep 30"),
            &scratch.0,
            &environment(),
            Duration::from_millis(200),
            &scratch.0,
            "03-slow",
        );
        assert_eq!(slow.unwrap_err(), interrupted);
        assert_eq!(read("03-slow.outcome.json")["timedOut"], true);
        let again = logged(
            &argv,
            &scratch.0,
            &environment(),
            Duration::from_secs(10),
            &scratch.0,
            "01-ansible-playbook",
        );
        assert!(again.is_err());
    }

    /// From `test_controller_environment_excludes_inherited_code_and_agent_hooks`.
    #[test]
    fn environments_are_closed_and_ansible_gets_the_checkout_configuration() {
        let home = Path::new("/home/operator");
        let plain = controller_environment(home);
        let names = plain.keys().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(names, ["HOME", "LANG", "LC_ALL", "PATH"]);
        assert_eq!(plain["PATH"], "/usr/bin:/bin:/usr/sbin:/sbin");
        assert_eq!(
            (plain["LC_ALL"].as_str(), plain["LANG"].as_str()),
            ("C", "C")
        );
        let ansible = ansible_environment(Path::new("/checkout"), home);
        assert_eq!(
            ansible["PATH"],
            "/checkout/ops/ansible/.venv/bin:/usr/bin:/bin:/usr/sbin:/sbin"
        );
        assert_eq!(
            ansible["ANSIBLE_CONFIG"],
            "/checkout/ops/ansible/ansible.cfg"
        );
        assert_eq!(ansible["ANSIBLE_HOST_KEY_CHECKING"], "True");
        assert_eq!(ansible["ANSIBLE_RETRY_FILES_ENABLED"], "False");
        assert_eq!(ansible["LC_ALL"], "C.UTF-8");
        assert_eq!(ansible.len(), 7);
        for forbidden in [
            "SSH_AUTH_SOCK",
            "PYTHONPATH",
            "LD_PRELOAD",
            "ANSIBLE_LIBRARY",
        ] {
            assert!(!ansible.contains_key(forbidden));
        }
    }
}
