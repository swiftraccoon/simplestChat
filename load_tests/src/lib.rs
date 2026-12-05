//! Offline planning, bounded diagnostic readers and explicit capacity measurement.
//! Importing these modules starts no runtime, connection, engine or workload;
//! only explicit `capacity run` or `bench` runtime commands construct a
//! measurement runtime and create owned resources.

#[cfg(feature = "full")]
pub mod bench;
#[cfg(feature = "capacity-runtime")]
pub mod capacity;
#[cfg(feature = "capacity-runtime")]
mod capacity_run;
#[cfg(feature = "capacity-runtime")]
pub(crate) mod owned_process;
#[cfg(feature = "full")]
pub mod report;

#[cfg(feature = "full")]
mod evidence;
#[cfg(feature = "full")]
pub use evidence::{LatencyStats, MeasurementMetrics, PlannedSubscriptionEdge, RunMetadata};

#[cfg(feature = "full")]
mod plan;
#[cfg(feature = "full")]
pub use plan::{
    MAX_PLANNED_CLIENTS, MAX_PLANNED_TARGETS_PER_KIND, PlannedClient, PlannedTargets,
    SubscriptionPlan,
};

/// Comparisons used by callers retaining Unix filesystem objects across operations.
pub mod file_identity {
    use std::{fs::Metadata, os::unix::fs::MetadataExt};

    /// Match device and inode, without checking mutable metadata.
    pub fn same_inode(a: &Metadata, b: &Metadata) -> bool {
        a.dev() == b.dev() && a.ino() == b.ino()
    }

    /// Match device, inode, mode, UID and GID.
    pub fn same_inode_mode_owner(a: &Metadata, b: &Metadata) -> bool {
        same_inode(a, b) && a.mode() == b.mode() && a.uid() == b.uid() && a.gid() == b.gid()
    }

    /// Also require the original hard-link count.
    pub fn same_inode_mode_owner_links(a: &Metadata, b: &Metadata) -> bool {
        same_inode_mode_owner(a, b) && a.nlink() == b.nlink()
    }

    /// Bind two regular files including their hard-link count.
    pub fn same_regular_inode_mode_owner_links(a: &Metadata, b: &Metadata) -> bool {
        a.is_file() && b.is_file() && same_inode_mode_owner_links(a, b)
    }

    /// Match identity, ownership, length and modification time to nanosecond precision.
    pub fn same_inode_mode_owner_size_mtime(a: &Metadata, b: &Metadata) -> bool {
        same_inode_mode_owner(a, b)
            && a.len() == b.len()
            && a.mtime() == b.mtime()
            && a.mtime_nsec() == b.mtime_nsec()
    }

    /// Also match the change time to nanosecond precision.
    pub fn same_inode_mode_owner_size_times(a: &Metadata, b: &Metadata) -> bool {
        same_inode_mode_owner_size_mtime(a, b)
            && a.ctime() == b.ctime()
            && a.ctime_nsec() == b.ctime_nsec()
    }

    /// Match identity, ownership, links, length and modification time across a rename.
    pub fn same_inode_mode_owner_links_size_mtime(a: &Metadata, b: &Metadata) -> bool {
        a.nlink() == b.nlink() && same_inode_mode_owner_size_mtime(a, b)
    }

    /// Bind inode, mode, ownership, links, length, modification and change times.
    pub fn same_inode_mode_owner_links_size_times(a: &Metadata, b: &Metadata) -> bool {
        a.nlink() == b.nlink() && same_inode_mode_owner_size_times(a, b)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        #[test]
        fn file_changes_preserve_only_the_matching_identity_fields() {
            let directory = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            fs::create_dir(&directory).unwrap();
            let path = directory.join("original");
            let alias = directory.join("link");
            fs::write(&path, b"a").unwrap();
            let original = fs::metadata(&path).unwrap();

            fs::hard_link(&path, &alias).unwrap();
            let linked = fs::metadata(&alias).unwrap();
            assert!(same_inode_mode_owner_size_mtime(&original, &linked));
            assert!(!same_inode_mode_owner_links(&original, &linked));
            assert!(!same_inode_mode_owner_links_size_mtime(&original, &linked));

            fs::write(&alias, b"ab").unwrap();
            let changed = fs::metadata(&path).unwrap();
            assert!(same_regular_inode_mode_owner_links(&linked, &changed));
            assert!(!same_inode_mode_owner_size_mtime(&linked, &changed));
            assert!(!same_inode_mode_owner_size_times(&linked, &changed));
            assert!(!same_inode_mode_owner_links_size_times(&linked, &changed));

            let parent = fs::metadata(&directory).unwrap();
            assert!(same_inode_mode_owner(&parent, &parent));
            assert!(!same_regular_inode_mode_owner_links(&parent, &parent));
            assert!(!same_inode(&parent, &changed));
            fs::remove_dir_all(directory).unwrap();
        }
    }
}
