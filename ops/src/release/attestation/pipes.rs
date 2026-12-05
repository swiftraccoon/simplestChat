//! Bounded child pipes shared by staging and verification.
use super::control::{Cause, Result};
use std::time::Duration;
use tokio::{
    io::AsyncReadExt,
    process::{ChildStderr, ChildStdout},
};

pub(super) struct Pipes {
    pub(super) stdout: Option<ChildStdout>,
    pub(super) stderr: Option<ChildStderr>,
    pub(super) out_stopped: bool,
    pub(super) err_stopped: bool,
    pub(super) out_buffer: Vec<u8>,
    pub(super) err_buffer: Vec<u8>,
}
pub(super) struct ReadLimit<'a> {
    pub eof: &'a mut bool,
    pub remaining: u64,
}
pub(super) struct Chunk {
    pub stdout: bool,
    pub buffer: Vec<u8>,
    pub count: usize,
}
impl Pipes {
    pub fn new() -> Self {
        Self {
            stdout: None,
            stderr: None,
            out_stopped: false,
            err_stopped: false,
            out_buffer: vec![0; 65536],
            err_buffer: vec![0; 65536],
        }
    }
    pub fn readable(&self, out_eof: bool, err_eof: bool) -> bool {
        (self.stdout.is_some() && !self.out_stopped && !out_eof)
            || (self.stderr.is_some() && !self.err_stopped && !err_eof)
    }
    pub async fn read(
        &mut self,
        stdout: ReadLimit<'_>,
        stderr: ReadLimit<'_>,
        fault: impl Fn(bool) -> bool,
    ) -> Result<Option<Chunk>> {
        let out = self.stdout.is_some() && !self.out_stopped && !*stdout.eof;
        let err = self.stderr.is_some() && !self.err_stopped && !*stderr.eof;
        if out && fault(true) {
            self.out_stopped = true;
            return Err(Cause::Io);
        }
        if err && fault(false) {
            self.err_stopped = true;
            return Err(Cause::Io);
        }
        let out_max =
            (stdout.remaining.saturating_add(1)).min(self.out_buffer.len() as u64) as usize;
        let err_max =
            (stderr.remaining.saturating_add(1)).min(self.err_buffer.len() as u64) as usize;
        let event = {
            // The same nonempty allocations remain in this owner throughout a
            // losing/cancelled read future. Only disjoint borrows cross await.
            let (stdout, stderr) = (&mut self.stdout, &mut self.stderr);
            let (out_buffer, err_buffer) = (&mut self.out_buffer, &mut self.err_buffer);
            tokio::select! {
                read = async { stdout.as_mut().expect("admitted stdout")
                    .read(&mut out_buffer[..out_max]).await }, if out => Some((true, read)),
                read = async { stderr.as_mut().expect("admitted stderr")
                    .read(&mut err_buffer[..err_max]).await }, if err => Some((false, read)),
                _ = tokio::time::sleep(Duration::from_millis(5)) => None,
            }
        };
        match event {
            Some((out, Ok(0))) => {
                *if out { stdout.eof } else { stderr.eof } = true;
                Ok(None)
            }
            Some((stdout, Ok(count))) => {
                let buffer = std::mem::take(self.buffer(stdout));
                Ok(Some(Chunk {
                    stdout,
                    buffer,
                    count,
                }))
            }
            Some((_, Err(error))) if error.kind() == std::io::ErrorKind::Interrupted => Ok(None),
            Some((out, Err(_))) => {
                *if out {
                    &mut self.out_stopped
                } else {
                    &mut self.err_stopped
                } = true;
                Err(Cause::Io)
            }
            None => Ok(None),
        }
    }
    fn buffer(&mut self, stdout: bool) -> &mut Vec<u8> {
        if stdout {
            &mut self.out_buffer
        } else {
            &mut self.err_buffer
        }
    }
    pub fn recycle(&mut self, chunk: Chunk) {
        *self.buffer(chunk.stdout) = chunk.buffer;
    }
    /// Consume both original pipes and preserve the success of each close.
    pub fn close(&mut self, fault: impl Fn(u8) -> bool) -> [Option<bool>; 2] {
        let checked = |fd: std::io::Result<std::os::fd::OwnedFd>, stream| {
            fd.and_then(|fd| nix::unistd::close(fd).map_err(std::io::Error::from))
                .is_ok()
                && !fault(stream)
        };
        [
            self.stdout
                .take()
                .map(|pipe| checked(pipe.into_owned_fd(), 1)),
            self.stderr
                .take()
                .map(|pipe| checked(pipe.into_owned_fd(), 2)),
        ]
    }
}
