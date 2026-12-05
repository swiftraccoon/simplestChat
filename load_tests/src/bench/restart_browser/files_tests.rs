use super::*;
use crate::bench::restart_browser::fixtures::Fixture;
use rustix::fs::{FlockOperation::NonBlockingLockExclusive, flock};
use serde_json::json;

#[test]
fn a_changed_source_refuses_and_closes_every_acquired_file() {
    let fixture = Fixture::new(json!({}));
    let sources = Sources::open(&fixture.root).unwrap();
    for source in &sources.0 {
        flock(source.file.as_ref().unwrap(), NonBlockingLockExclusive).unwrap();
    }
    std::fs::write(fixture.root.join(NAMES[2]), b"// changed source bytes\n").unwrap();
    assert!(sources.finish().is_err());
    for name in NAMES {
        let file = std::fs::File::open(fixture.root.join(name)).unwrap();
        flock(file, NonBlockingLockExclusive).unwrap();
    }
}
#[test]
fn same_bytes_replaced_inode_and_symlink_are_refused() {
    let fixture = Fixture::new(json!({}));
    let sources = Sources::open(&fixture.root).unwrap();
    let path = fixture.root.join(NAMES[0]);
    std::fs::rename(&path, path.with_extension("held")).unwrap();
    std::fs::write(&path, b"// inert selected source\n").unwrap();
    assert!(sources.check().is_err());
    assert!(sources.finish().is_err());
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(path.with_extension("held"), &path).unwrap();
    assert!(Sources::open(&fixture.root).is_err());
}
