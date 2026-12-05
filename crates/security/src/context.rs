//! One invocation's bounded commands and its private copy of the sources.
//! What a command prints can hold source text, so both streams go to private
//! files in the invocation's directory, and only fixed codes and compact
//! summaries leave it. Every command has a deadline and a fixed environment
//! and leads its own process group, which is stopped with it.

use crate::{
    Fault, digest, files,
    record::{pretty, safe_name},
    require,
};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use serde_json::{Map, Value};
use std::{
    collections::BTreeSet,
    ffi::{OsStr, OsString},
    fs::{DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, OpenOptionsExt},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

/// How often a quiet command is looked at.
const POLL: Duration = Duration::from_millis(100);
/// How long a killed leader has to be reaped.
const REAP: Duration = Duration::from_secs(5);
/// What a command is stopped as when what it needs is gone.
const LOST: &str = "command_lease_lost";
/// Where a command without a search path of the caller's looks.
const SEARCH: &str = "/usr/bin:/bin";

/// Why an invocation stopped: a fixed code, with the name of the check or of
/// the program where there is one. Never anything a command printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// A fixed code.
    Fixed(&'static str),
    /// The check's command ended with a status the check does not accept.
    Command(&'static str),
    /// The program is nowhere on the search path.
    Prerequisite(&'static str),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fixed(code) => formatter.write_str(code),
            Self::Command(name) => write!(formatter, "scanner_command_failed_{name}"),
            Self::Prerequisite(name) => write!(formatter, "missing_security_prerequisite_{name}"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<Fault> for Failure {
    fn from(fault: Fault) -> Self {
        Self::Fixed(fault.0)
    }
}

/// An answer of the invocation, or why it stopped.
pub type Outcome<T> = std::result::Result<T, Failure>;

/// The bounds of one invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes one source file may hold.
    pub source: u64,
    /// The most bytes a snapshot may hold.
    pub tree: u64,
    /// The most names a snapshot may list.
    pub files: usize,
    /// The most bytes a command may write to either of its streams.
    pub report: u64,
    /// How long a command past its bounds has to end when asked.
    pub grace: Duration,
}

impl Limits {
    /// The reviewed bounds.
    pub const REVIEWED: Self = Self {
        source: 16 * 1024 * 1024,
        tree: 128 * 1024 * 1024,
        files: 20_000,
        report: 16 * 1024 * 1024,
        grace: Duration::from_secs(5),
    };
}

/// What one command is given besides its arguments.
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    /// The working directory; the sources' root when there is none.
    pub directory: Option<&'a Path>,
    /// How long the command may take.
    pub within: Duration,
    /// The exit statuses that are answers. A signal's is its negative number.
    pub accepted: &'a [i32],
    /// What the command reads.
    pub input: &'a [u8],
    /// Variables added to the fixed environment, or replacing its own.
    pub variables: &'a [(&'a str, &'a OsStr)],
}

impl Default for Run<'_> {
    fn default() -> Self {
        Self {
            directory: None,
            within: Duration::from_secs(180),
            accepted: &[0],
            input: &[],
            variables: &[],
        }
    }
}

/// Which copy of the sources a snapshot is: the one the checks read, or the
/// one taken after them to prove that nothing changed meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Snapshot {
    /// Taken before the checks.
    Source,
    /// Taken after them.
    Final,
}

impl Snapshot {
    /// The directory, and the stem of the manifest.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Final => "final-source",
        }
    }

    const fn inventory(self) -> &'static str {
        match self {
            Self::Source => "source-inventory",
            Self::Final => "final-source-inventory",
        }
    }
}

/// One line of an invocation's summary: fields in the order they were given.
pub type Note = Vec<(&'static str, Value)>;

/// One invocation: where the sources are, where its evidence goes, and what
/// its commands have answered so far.
#[derive(Debug)]
pub struct Context {
    root: PathBuf,
    output: PathBuf,
    evidence_root: PathBuf,
    limits: Limits,
    variables: Vec<(&'static str, OsString)>,
    sequence: u32,
    checks: Vec<Note>,
}

/// `name` below a caller's home, spelled as the reference spells a path:
/// trailing and repeated separators and current-directory steps are dropped,
/// and exactly two leading separators are kept.
fn below_home(home: &OsStr, name: &str) -> OsString {
    let mut given = home.as_bytes();
    while let [rest @ .., b'/'] = given {
        given = rest;
    }
    if given.is_empty() {
        given = b"/";
    }
    let mut path = match given.iter().take_while(|byte| **byte == b'/').count() {
        0 => Vec::new(),
        2 => b"//".to_vec(),
        _ => b"/".to_vec(),
    };
    let steps = given.split(|byte| *byte == b'/');
    for step in steps.filter(|step| !step.is_empty() && *step != b".") {
        path.extend_from_slice(step);
        path.push(b'/');
    }
    path.extend_from_slice(name.as_bytes());
    OsString::from_vec(path)
}

/// The environment of every command, with the new private directory `home`
/// as its home. Of the caller's own, only the search path, the Cargo and
/// rustup homes, the certificate stores and the temporary directory pass: no
/// credential, interpreter hook or scanner configuration does.
fn environment(
    home: &Path,
    ambient: &dyn Fn(&str) -> Option<OsString>,
    linux: bool,
) -> Outcome<Vec<(&'static str, OsString)>> {
    DirBuilder::new()
        .mode(0o700)
        .create(home)
        .map_err(|error| files::unusable(&error))?;
    let locale = if linux { "C.UTF-8" } else { "en_US.UTF-8" };
    let tools = |name: &str, below: &str| match ambient(name) {
        Some(given) => Ok(given),
        None => ambient("HOME")
            .map(|home| below_home(&home, below))
            .ok_or(Failure::Fixed("security_home_unset")),
    };
    let mut variables: Vec<(&'static str, OsString)> = vec![
        ("PATH", ambient("PATH").unwrap_or_else(|| SEARCH.into())),
        ("HOME", home.into()),
        ("LANG", locale.into()),
        ("LC_ALL", locale.into()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
        ("GIT_CONFIG_SYSTEM", "/dev/null".into()),
        ("GIT_TERMINAL_PROMPT", "0".into()),
        ("PIP_CONFIG_FILE", "/dev/null".into()),
        ("PIP_DISABLE_PIP_VERSION_CHECK", "1".into()),
        ("PYTHONNOUSERSITE", "1".into()),
        ("PYTHONDONTWRITEBYTECODE", "1".into()),
        ("CARGO_HOME", tools("CARGO_HOME", ".cargo")?),
        ("RUSTUP_HOME", tools("RUSTUP_HOME", ".rustup")?),
        ("SEMGREP_SEND_METRICS", "off".into()),
        ("NO_COLOR", "1".into()),
    ];
    for name in ["SSL_CERT_FILE", "SSL_CERT_DIR", "TMPDIR"] {
        if let Some(given) = ambient(name) {
            variables.push((name, given));
        }
    }
    Ok(variables)
}

/// The first file named `name` that this account may execute in the
/// directories of the search path `path`. Only absolute directories are
/// looked in, so the answer never depends on the working directory.
pub fn executable(name: &'static str, path: Option<&OsStr>) -> Outcome<PathBuf> {
    std::env::split_paths(path.unwrap_or(OsStr::new(SEARCH)))
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(name))
        .find(|candidate| {
            !candidate.is_dir()
                && rustix::fs::access(candidate, rustix::fs::Access::EXEC_OK).is_ok()
        })
        .ok_or(Failure::Prerequisite(name))
}

/// Run `command` to its end and answer its exit status, whatever it is, and
/// what it printed; what it complains of is dropped. It may take `within`,
/// print `room.0` bytes and complain in `room.1`. The command keeps the
/// environment it was given: one that is no check of the gate, and needs
/// what its caller holds, is run through here.
pub(crate) fn asked(
    command: &mut Command,
    input: &[u8],
    within: Duration,
    room: (u64, u64),
) -> Outcome<(i32, Vec<u8>)> {
    let (hand, handed) = mpsc::channel();
    let kept: (Box<dyn Write + Send>, Box<dyn Write + Send>) =
        (Box::new(Handed(hand)), Box::new(std::io::sink()));
    let patience = (within, Limits::REVIEWED.grace);
    let status = pumped(command, input, patience, kept, room, &mut || true)?;
    // Both streams were closed, so everything printed has been handed on.
    Ok((status, handed.try_iter().flatten().collect()))
}

/// Run `command` to its end as `asked` does, without input, and answer
/// what it complained of as well as what it printed.
pub(crate) fn heard(
    command: &mut Command,
    within: Duration,
    room: (u64, u64),
) -> Outcome<(i32, Vec<u8>, Vec<u8>)> {
    let (hand, handed) = mpsc::channel();
    let (complaint, complained) = mpsc::channel();
    let kept = (Handed(hand), Handed(complaint));
    let patience = (within, Limits::REVIEWED.grace);
    let status = pumped(command, &[], patience, kept, room, &mut || true)?;
    let printed = handed.try_iter().flatten().collect();
    Ok((status, printed, complained.try_iter().flatten().collect()))
}

/// Run `command` as [`ended`] runs one, and answer its exit status or why
/// it was stopped.
fn pumped<W: Write + Send + 'static>(
    command: &mut Command,
    input: &[u8],
    patience: (Duration, Duration),
    kept: (W, W),
    room: (u64, u64),
    healthy: &mut dyn FnMut() -> bool,
) -> Outcome<i32> {
    ended(command, input, patience, kept, room, healthy).outcome
}

/// How a command that was stopped ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped {
    /// Its exit status once it was reaped; a signal's is its negative number.
    pub status: Option<i32>,
    /// Whether its leader was still there when its grace was over.
    pub forced: bool,
    /// Whether its group refused a signal.
    pub denied: bool,
}

/// What became of a command that [`ended`] ran.
#[derive(Debug)]
pub struct Ended {
    /// The number of its leader, once it was started.
    pub pid: Option<u32>,
    /// Its exit status, or why it was stopped.
    pub outcome: Outcome<i32>,
    /// How it ended when it was stopped.
    pub stopped: Option<Stopped>,
}

/// Run `command` to its end, or stop it at its deadline or when a stream
/// says more than its `room`. A command is over when both streams are closed
/// and its leader has exited, so one that leaves a descendant holding a
/// stream runs until the deadline. It reads `input`, and what it prints goes
/// to the two `kept` writers, standard output first. Its `patience` is how
/// long it may take, and how long it is given to end once it is stopped.
/// It is also stopped, as lost, when `healthy` says that what it needs is
/// gone: that is asked while it runs, whether or not it prints, and once
/// more when it has ended.
pub fn ended<W: Write + Send + 'static>(
    command: &mut Command,
    input: &[u8],
    patience: (Duration, Duration),
    kept: (W, W),
    room: (u64, u64),
    healthy: &mut dyn FnMut() -> bool,
) -> Ended {
    let deadline = Instant::now() + patience.0;
    let spawned = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let outcome = Err(files::unusable(&error).into());
            return Ended {
                pid: None,
                outcome,
                stopped: None,
            };
        }
    };
    let number = Some(child.id());
    let pid = Pid::from_child(&child);
    let (sender, events) = mpsc::channel();
    let mut open = 0;
    if let Some(mut stream) = child.stdin.take() {
        let input = input.to_vec();
        // A command that ends without reading is judged by its status.
        std::thread::spawn(move || stream.write_all(&input));
    }
    if let Some(stream) = child.stdout.take() {
        let (events, over) = (sender.clone(), "command_stdout_limit_exceeded");
        std::thread::spawn(move || copied(stream, kept.0, room.0, over, &events));
        open += 1;
    }
    if let Some(stream) = child.stderr.take() {
        let over = "command_stderr_limit_exceeded";
        std::thread::spawn(move || copied(stream, kept.1, room.1, over, &sender));
        open += 1;
    }
    let stopped = loop {
        if !healthy() {
            break Some(LOST);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break Some("command_timed_out");
        }
        if open == 0 {
            match exited(pid) {
                Ok(true) => break None,
                Ok(false) => {}
                Err(_) => break Some("scanner_command_unobserved"),
            }
            std::thread::sleep(left.min(POLL));
            continue;
        }
        match events.recv_timeout(left.min(POLL)) {
            Ok(Event::Closed) => open -= 1,
            Ok(Event::Over(code)) => break Some(code),
            Ok(Event::Unreadable) => break Some("command_output_read_failed"),
            Ok(Event::Unwritten) => break Some("tool_entry_unavailable"),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break Some("command_output_read_failed"),
        }
    };
    if let Some(code) = stopped {
        return Ended {
            pid: number,
            outcome: Err(Failure::Fixed(code)),
            stopped: Some(stop(&mut child, pid, patience.1)),
        };
    }
    let retired = stop(&mut child, pid, Duration::ZERO);
    let outcome = match (retired.denied, retired.status) {
        (false, Some(status)) if healthy() => Ok(status),
        (false, Some(_)) => Err(Failure::Fixed(LOST)),
        _ => Err(Failure::Fixed("scanner_command_unobserved")),
    };
    Ended {
        pid: number,
        outcome,
        stopped: outcome.is_err().then_some(retired),
    }
}

/// The exit status a command ended with; a signal's is its negative number.
fn answered(status: std::process::ExitStatus) -> Option<i32> {
    let signal = status.signal().map(|signal| -signal);
    status.code().or(signal)
}

/// A check that has begun: where what it prints is kept, the files of its
/// two streams and when it began.
struct Opened {
    printed: PathBuf,
    output: File,
    error: File,
    started: Instant,
}

/// A new private file; a name that exists is never reused.
fn created(path: &Path) -> Outcome<File> {
    let mut options = OpenOptions::new();
    let opened = options.write(true).create_new(true).mode(0o600).open(path);
    Ok(opened.map_err(|error| files::unusable(&error))?)
}

/// A writer that hands on what it is given to whoever asked the question.
struct Handed(mpsc::Sender<Vec<u8>>);

impl Write for Handed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let sent = self.0.send(bytes.to_vec());
        sent.map(|()| bytes.len())
            .map_err(|_| std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How a stream ended.
enum Event {
    Closed,
    Unreadable,
    Over(&'static str),
    Unwritten,
}

/// Copy `source` into `file` until it closes. A stream that says more than
/// `limit` bytes is left unread from there on, and `over` is reported: the
/// file then holds exactly the limit.
fn copied(
    mut source: impl Read,
    mut file: impl Write,
    limit: u64,
    over: &'static str,
    events: &mpsc::Sender<Event>,
) {
    let mut kept = 0_u64;
    let mut chunk = vec![0_u8; 65536];
    let event = loop {
        let count = match source.read(&mut chunk) {
            Ok(0) => break Event::Closed,
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break Event::Unreadable,
        };
        let room = usize::try_from(limit - kept).map_or(count, |room| room.min(count));
        if file.write_all(&chunk[..room]).is_err() {
            break Event::Unwritten;
        }
        kept += room as u64;
        if room < count {
            break Event::Over(over);
        }
    };
    let _ = events.send(event);
}

/// Whether the leader has exited. Looking does not reap it, so the number of
/// its group stays this invocation's until the group has been signalled.
fn exited(pid: Pid) -> rustix::io::Result<bool> {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    loop {
        match waitid(WaitId::Pid(pid), options) {
            Ok(status) => return Ok(status.is_some()),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
}

/// End the group: ask it to, give the leader `grace`, kill whatever is left
/// (a descendant may have ignored the request), then reap the leader. A
/// group that is gone has nothing left to refuse a signal; one that is
/// still there and refuses it might outlive its command.
fn stop(child: &mut Child, pid: Pid, grace: Duration) -> Stopped {
    let unobserved = Stopped {
        status: None,
        forced: false,
        denied: true,
    };
    let Ok(observed) = exited(pid) else {
        return unobserved;
    };
    if !observed {
        let _ = kill_process_group(pid, Signal::TERM);
        let asked = Instant::now();
        while exited(pid) == Ok(false) && asked.elapsed() < grace {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // A wait error loses the reservation needed to signal safely.
    let Ok(exited) = exited(pid) else {
        return unobserved;
    };
    let forced = !exited;
    let signal = kill_process_group(pid, Signal::KILL);
    let killed = Instant::now();
    let mut status = None;
    while killed.elapsed() < REAP {
        match child.try_wait() {
            Ok(Some(reaped)) => {
                status = answered(reaped);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let denied = match signal {
        Ok(()) | Err(rustix::io::Errno::SRCH) => false,
        // Darwin denies a group signal to a zombie-only group. After reaping
        // the leader, a signal-free existence probe can prove it disappeared.
        #[cfg(target_os = "macos")]
        Err(rustix::io::Errno::PERM) if status.is_some() => {
            rustix::process::test_kill_process_group(pid) != Err(rustix::io::Errno::SRCH)
        }
        Err(_) => true,
    };
    Stopped {
        status,
        forced,
        denied,
    }
}

impl Context {
    /// An invocation over the sources below `root` whose evidence goes to
    /// the existing private directory `output`. `ambient` reads the caller's
    /// environment.
    pub fn new(
        root: &Path,
        output: &Path,
        limits: Limits,
        ambient: &dyn Fn(&str) -> Option<OsString>,
    ) -> Outcome<Self> {
        let linux = cfg!(target_os = "linux");
        Ok(Self {
            root: root.to_path_buf(),
            output: output.to_path_buf(),
            evidence_root: output.to_owned(),
            limits,
            variables: environment(&output.join("home"), ambient, linux)?,
            sequence: 0,
            checks: Vec::new(),
        })
    }

    /// Where the sources are.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where the evidence goes.
    pub fn output(&self) -> &Path {
        &self.output
    }

    /// What the invocation has recorded so far.
    pub fn checks(&self) -> &[Note] {
        &self.checks
    }

    /// Record a line of the summary.
    pub fn note(&mut self, note: Note) {
        self.checks.push(note);
    }

    /// Record a line of the summary that is completed later, and answer
    /// where it is.
    pub fn begin(&mut self, note: Note) -> usize {
        self.checks.push(note);
        self.checks.len() - 1
    }

    /// Set fields of the line at `place`: a field the line holds already
    /// takes the new value.
    pub fn complete(
        &mut self,
        place: usize,
        fields: impl IntoIterator<Item = (&'static str, Value)>,
    ) {
        let Some(line) = self.checks.get_mut(place) else {
            return;
        };
        for (name, value) in fields {
            match line.iter_mut().find(|(held, _)| *held == name) {
                Some(field) => field.1 = value,
                None => line.push((name, value)),
            }
        }
    }

    /// Add fields to the line recorded last.
    pub fn annotate(&mut self, fields: impl IntoIterator<Item = (&'static str, Value)>) {
        if let Some(last) = self.checks.last_mut() {
            last.extend(fields);
        }
    }

    /// The bounds of the invocation.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Run `argv` as the check `name` and answer its exit status and what it
    /// printed. Both streams are kept in new private files numbered in the
    /// order of the commands; the status and the time taken are recorded
    /// whether or not the status is one of the accepted answers.
    pub fn run<S: AsRef<OsStr>>(
        &mut self,
        name: &'static str,
        argv: &[S],
        how: &Run<'_>,
    ) -> Outcome<(i32, Vec<u8>)> {
        let opened = self.opened(name)?;
        let room = (self.limits.report, self.limits.report);
        let status = self.pump(argv, how, (opened.output, opened.error), room)?;
        self.timed(name, status, opened.started);
        if !how.accepted.contains(&status) {
            return Err(Failure::Command(name));
        }
        let size = opened.printed.metadata();
        if size.map_err(|error| files::unusable(&error))?.len() == 0 {
            return Ok((status, Vec::new()));
        }
        let printed = files::bounded(&opened.printed, self.limits.report, false)?;
        Ok((status, printed))
    }

    /// Begin the check `name`: its two evidence files, new, private and
    /// numbered in the order of the checks.
    fn opened(&mut self, name: &'static str) -> Outcome<Opened> {
        require(
            safe_name(name) && !name.contains(['/', '.']),
            "invalid_scanner_check_name",
        )?;
        self.sequence += 1;
        let stem = format!("{:02}-{name}", self.sequence);
        let printed = self.output.join(format!("{stem}.stdout"));
        let started = Instant::now();
        let output = created(&printed)?;
        let error = created(&self.output.join(format!("{stem}.stderr")))?;
        Ok(Opened {
            printed,
            output,
            error,
            started,
        })
    }

    /// Record that the check `name` ended with `status`, and how long it
    /// took since `started`.
    fn timed(&mut self, name: &'static str, status: i32, started: Instant) {
        let elapsed = (started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
        self.checks.push(vec![
            ("name", name.into()),
            ("exitStatus", status.into()),
            ("elapsedSeconds", elapsed.into()),
        ]);
    }

    /// Run `argv` and answer its exit status, whatever it is, and what it
    /// printed. Nothing it says is kept as evidence and no check is
    /// recorded: whoever asks judges the answer and records what was
    /// learned. The command may print `room.0` bytes and complain in
    /// `room.1`.
    pub fn ask<S: AsRef<OsStr>>(
        &self,
        argv: &[S],
        how: &Run<'_>,
        room: (u64, u64),
    ) -> Outcome<(i32, Vec<u8>)> {
        let mut command = self.command(argv, how)?;
        asked(&mut command, how.input, how.within, room)
    }

    /// Do `work` as the check `name` and keep it as a command is kept: two
    /// private files numbered in the order of the commands, the second
    /// holding what `complaint` makes of the failure when the work fails,
    /// and a line of the summary with the status 0 or 1 and the time taken.
    /// A failure is answered as the failure of that command.
    pub fn step(
        &mut self,
        name: &'static str,
        work: impl FnOnce(&Self) -> Outcome<()>,
        complaint: impl FnOnce(&Failure) -> String,
    ) -> Outcome<()> {
        let mut opened = self.opened(name)?;
        let outcome = work(self);
        if let Err(failure) = &outcome {
            let complained = opened.error.write_all(complaint(failure).as_bytes());
            complained.map_err(|error| files::unusable(&error))?;
        }
        self.timed(name, i32::from(outcome.is_err()), opened.started);
        outcome.map_err(|_| Failure::Command(name))
    }

    /// Do `work` as the check `name` where the reference ran a command of
    /// its own: the work answers the one line that command printed and the
    /// status it ended with. The line is kept as a command's output is kept,
    /// in the first of two private files numbered in the order of the
    /// commands, and the status and the time taken are recorded. Whoever
    /// asks judges the status.
    pub fn told(
        &mut self,
        name: &'static str,
        work: impl FnOnce(&Self) -> (String, u8),
    ) -> Outcome<(i32, Vec<u8>)> {
        let mut opened = self.opened(name)?;
        let (line, status) = work(self);
        let kept = opened.output.write_all(line.as_bytes());
        kept.map_err(|error| files::unusable(&error))?;
        self.timed(name, i32::from(status), opened.started);
        Ok((i32::from(status), line.into_bytes()))
    }

    /// An invocation over the same sources whose evidence goes to the
    /// existing private directory `output`, with the environment a command
    /// of this invocation has as the caller's own.
    pub fn nested(&self, output: &Path) -> Outcome<Self> {
        let ambient = |name: &str| {
            let held = self.variables.iter().find(|(held, _)| *held == name);
            held.map(|(_, value)| value.clone())
        };
        let mut nested = Self::new(&self.root, output, self.limits, &ambient)?;
        nested.evidence_root.clone_from(&self.evidence_root);
        Ok(nested)
    }

    /// Run `argv` to its end with what it prints kept in the new private
    /// files `stem.stdout` and `stem.stderr`, and stop it as lost when
    /// `healthy` says so. It is no check of the invocation: no status and no
    /// time is recorded, and whoever asks judges the status.
    pub fn watch<S: AsRef<OsStr>>(
        &self,
        stem: &str,
        argv: &[S],
        how: &Run<'_>,
        healthy: &mut dyn FnMut() -> bool,
    ) -> Outcome<i32> {
        let output = created(&self.output.join(format!("{stem}.stdout")))?;
        let error = created(&self.output.join(format!("{stem}.stderr")))?;
        let mut command = self.command(argv, how)?;
        let patience = (how.within, self.limits.grace);
        let room = (self.limits.report, self.limits.report);
        pumped(
            &mut command,
            how.input,
            patience,
            (output, error),
            room,
            healthy,
        )
    }

    /// The value of the variable `name` in the fixed environment of the
    /// checks.
    pub fn variable(&self, name: &str) -> Option<&OsStr> {
        let held = self.variables.iter().find(|(held, _)| *held == name);
        held.map(|(_, value)| value.as_os_str())
    }

    /// The command `argv` in the fixed environment of the checks, in the
    /// directory `how` names or at the sources' root.
    fn command<S: AsRef<OsStr>>(&self, argv: &[S], how: &Run<'_>) -> Outcome<Command> {
        let (program, arguments) = argv
            .split_first()
            .ok_or(Failure::Fixed("invalid_scanner_command"))?;
        let fixed = self.variables.iter();
        let mut command = Command::new(program);
        command
            .args(arguments)
            .current_dir(how.directory.unwrap_or(&self.root))
            .env_clear()
            .envs(fixed.map(|(name, value)| (*name, value.as_os_str())))
            .envs(how.variables.iter().copied());
        Ok(command)
    }

    /// Run the command `argv` as [`pumped`] runs one.
    fn pump<S: AsRef<OsStr>, W: Write + Send + 'static>(
        &self,
        argv: &[S],
        how: &Run<'_>,
        kept: (W, W),
        room: (u64, u64),
    ) -> Outcome<i32> {
        let mut command = self.command(argv, how)?;
        let patience = (how.within, self.limits.grace);
        pumped(&mut command, how.input, patience, kept, room, &mut || true)
    }

    /// Give every later command the variable `name` with `value`, in place
    /// of any value it had.
    pub fn set(&mut self, name: &'static str, value: OsString) {
        match self.variables.iter_mut().find(|(held, _)| *held == name) {
            Some((_, held)) => *held = value,
            None => self.variables.push((name, value)),
        }
    }

    /// Have every later command look in `directory` before anywhere else
    /// on its search path.
    pub fn prefer(&mut self, directory: &Path) {
        if let Some((_, search)) = self.variables.iter_mut().find(|(name, _)| *name == "PATH") {
            let mut first = directory.as_os_str().to_owned();
            first.push(":");
            first.push(&*search);
            *search = first;
        }
    }

    /// Copy every tracked and every unignored file into a new private
    /// directory, with a manifest of their SHA-256 beside it, and answer the
    /// directory. `git` lists the files.
    pub fn snapshot(&mut self, which: Snapshot, git: &Path) -> Outcome<PathBuf> {
        let mut argv = vec![
            git.as_os_str(),
            OsStr::new("ls-files"),
            OsStr::new("-z"),
            OsStr::new("--cached"),
            OsStr::new("--others"),
            OsStr::new("--exclude-standard"),
        ];
        let unavailable = |error: std::io::Error| files::unusable(&error);
        let root = self.root.canonicalize().map_err(unavailable)?;
        let evidence = self.evidence_root.canonicalize().map_err(unavailable)?;
        let exclude;
        if let Ok(path) = evidence.strip_prefix(root)
            && !path.as_os_str().is_empty()
        {
            // This ignore rule applies only to untracked paths. Tracked files
            // remain in the inventory. Escape names as literal Git patterns.
            let mut pattern = b"--exclude=/".to_vec();
            for byte in path.as_os_str().as_bytes() {
                if b"\\*?[] ".contains(byte) {
                    pattern.push(b'\\');
                }
                pattern.push(*byte);
            }
            pattern.push(b'/');
            exclude = OsString::from_vec(pattern);
            argv.push(&exclude);
        }
        let (_, listing) = self.run(which.inventory(), &argv, &Run::default())?;
        let destination = self.output.join(which.label());
        let manifest = format!("{}-manifest.json", which.label());
        mirror(
            &listing,
            &self.root,
            &destination,
            &self.output.join(manifest),
            &self.limits,
        )?;
        Ok(destination)
    }
}

/// Copy the files a NUL-separated `listing` names from below `root` into the
/// new directory `destination` and write the manifest. A listed file that is
/// gone has no bytes to scan and is left out; a link, a directory or any
/// other special file is refused, as is a file below a linked directory.
fn mirror(
    listing: &[u8],
    root: &Path,
    destination: &Path,
    manifest: &Path,
    limits: &Limits,
) -> Outcome<()> {
    let text = std::str::from_utf8(listing).map_err(|_| Fault("security_source_path"))?;
    let names: BTreeSet<&str> = text.trim_end_matches('\0').split('\0').collect();
    require(names.len() <= limits.files, "security_source_count")?;
    let mut private = DirBuilder::new();
    private.mode(0o700);
    private
        .create(destination)
        .map_err(|error| files::unusable(&error))?;
    private.recursive(true);
    let mut total = 0_u64;
    let mut identities = Map::new();
    for name in names {
        require(safe_name(name), "security_source_path")?;
        let source = root.join(name);
        let metadata = match source.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(error) => return Err(files::unusable(&error).into()),
        };
        // The last of them is empty: joined to the root it is the root with
        // a separator after it, which is the directory and never a link.
        let mut above = Path::new(name).ancestors().skip(1);
        let linked = above.any(|directory| root.join(directory).is_symlink());
        require(!linked, "security_source_parent_link")?;
        require(metadata.is_file(), "security_source_type")?;
        let content = if metadata.len() == 0 {
            Vec::new()
        } else {
            files::bounded(&source, limits.source, false)?
        };
        total += content.len() as u64;
        require(total <= limits.tree, "security_source_size")?;
        let target = destination.join(name);
        if let Some(directory) = target.parent() {
            private
                .create(directory)
                .map_err(|error| files::unusable(&error))?;
        }
        files::write_private(&target, &content, 0o600)?;
        identities.insert(name.to_owned(), digest(&content).into());
    }
    let document = pretty(&Value::Object(identities));
    files::write_private(manifest, document.as_bytes(), 0o600)?;
    Ok(())
}

#[cfg(test)]
mod tests;
