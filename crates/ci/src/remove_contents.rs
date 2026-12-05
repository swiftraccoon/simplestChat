//! Bounded cleanup beneath an owned directory descriptor.

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use simplestchat_ops::file_identity::same_inode_mode_owner as same;
use simplestchat_toolkit::tooling::{Failure, Result};
use std::{fs::File, os::unix::fs::MetadataExt};

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
fn failure(message: &str) -> Failure {
    Failure::new(1, message)
}
fn io<T>(value: std::io::Result<T>) -> Result<T> {
    value.map_err(|_| failure("CI directory storage operation failed."))
}
fn close(file: File) -> Result<()> {
    nix::unistd::close(file).map_err(|_| failure("CI directory storage close failed."))
}
fn directory(parent: &File, name: &std::ffi::CStr) -> Result<File> {
    rustix::fs::openat(parent, name, DIRECTORY, Mode::empty())
        .map(File::from)
        .map_err(|_| failure("CI cleanup directory unavailable."))
}

/// Remove only beneath a retained directory, with explicit caller policy caps.
pub(crate) fn remove_contents_bounded(
    root: &File,
    depth: usize,
    budget: &mut usize,
    maximum: usize,
    maximum_depth: usize,
) -> bool {
    if depth > maximum_depth {
        return false;
    }
    let entries = match Dir::read_from(root) {
        Ok(entries) => entries,
        Err(_) => return false,
    };
    let mut passed = true;
    for entry in entries {
        let Ok(entry) = entry else {
            passed = false;
            continue;
        };
        let name = entry.file_name();
        if [b".".as_slice(), b".."].contains(&name.to_bytes()) {
            continue;
        }
        *budget += 1;
        if *budget > maximum {
            return false;
        }
        let metadata = match rustix::fs::statat(root, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(value) => value,
            Err(_) => {
                passed = false;
                continue;
            }
        };
        if FileType::from_raw_mode(metadata.st_mode) == FileType::Directory {
            let child = match directory(root, name) {
                Ok(child) => child,
                Err(_) => {
                    passed = false;
                    continue;
                }
            };
            let initial = child.metadata();
            let parent = root.metadata();
            let admitted = initial.as_ref().is_ok_and(|child| {
                parent
                    .as_ref()
                    .is_ok_and(|parent| child.dev() == parent.dev() && child.uid() == parent.uid())
            });
            if admitted {
                passed &=
                    remove_contents_bounded(&child, depth + 1, budget, maximum, maximum_depth);
            } else {
                passed = false;
            }
            let observed = directory(root, name).and_then(|visible| {
                let observed = io(visible.metadata());
                let closed = close(visible);
                let observed = observed?;
                closed?;
                Ok(observed)
            });
            if admitted
                && observed.is_ok_and(|value| initial.as_ref().is_ok_and(|old| same(&value, old)))
            {
                passed &= rustix::fs::unlinkat(root, name, AtFlags::REMOVEDIR).is_ok();
            } else {
                passed = false;
            }
            passed &= close(child).is_ok();
        } else {
            passed &= rustix::fs::unlinkat(root, name, AtFlags::empty()).is_ok();
        }
    }
    passed
}
