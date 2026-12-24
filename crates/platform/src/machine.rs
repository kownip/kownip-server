//! The CPU cores and the memory this process may use: those of the machine, or
//! less in a container.
//!
//! The standard library's `available_parallelism` reads the CPU limits of a
//! cgroup. The memory limit is the smallest of three: `memory.max` of the
//! process's cgroup and of each cgroup above it (v2), `memory.limit_in_bytes`
//! (v1), and the memory the kernel reports. In an LXC container the kernel's
//! answer (`/proc/meminfo`) already is the container's limit.

use std::path::Path;

/// What the process may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    /// CPU cores, at least 1.
    pub cores: u64,
    /// Bytes of memory; `None` when the system does not say.
    pub memory: Option<u64>,
}

impl Machine {
    /// Reads the limits now.
    pub fn here() -> Machine {
        let total = sysinfo::System::new().ok().and_then(|mut system| {
            system.refresh_memory();
            Some(system.total_memory()).filter(|n| *n > 0)
        });
        let groups = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let limit = cgroup_memory(Path::new("/sys/fs/cgroup"), &groups);
        Machine {
            cores: std::thread::available_parallelism().map_or(1, |n| n.get() as u64),
            memory: total.into_iter().chain(limit).min(),
        }
    }
}

/// The smallest memory limit of the process's cgroups below the mount `root`.
/// `groups` is `/proc/self/cgroup`: one `id:controllers:path` per line. A
/// container often sees its own cgroup as the root, whatever that path says, so
/// the root counts too.
fn cgroup_memory(root: &Path, groups: &str) -> Option<u64> {
    let mut found: Option<u64> = None;
    for line in groups.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(_), Some(controllers), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (mount, file) = if controllers.is_empty() {
            (root.to_path_buf(), "memory.max")
        } else if controllers.split(',').any(|c| c == "memory") {
            (root.join("memory"), "memory.limit_in_bytes")
        } else {
            continue;
        };
        let path = Path::new(path.trim_start_matches('/'));
        if path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            continue;
        }
        for group in path.ancestors() {
            // "max" (v2) is no limit and does not parse. v1 writes a number
            // larger than any memory, which the machine's own total undercuts.
            let limit = std::fs::read_to_string(mount.join(group).join(file))
                .ok()
                .and_then(|text| text.trim().parse::<u64>().ok());
            found = found.into_iter().chain(limit).min();
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn this_machine_has_cores_and_memory() {
        let here = Machine::here();
        assert!(here.cores >= 1);
        assert!(here.memory.expect("memory") > 64 << 20);
    }

    #[test]
    fn a_v2_limit_is_the_smallest_on_the_way_up() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), "a/memory.max", "4294967296\n");
        write(dir.path(), "a/b/memory.max", "max\n");
        assert_eq!(cgroup_memory(dir.path(), "0::/a/b\n"), Some(4 * GIB));
        write(dir.path(), "a/b/memory.max", "2147483648\n");
        assert_eq!(cgroup_memory(dir.path(), "0::/a/b\n"), Some(2 * GIB));
    }

    #[test]
    fn a_container_that_sees_its_cgroup_as_the_root_is_limited() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), "memory.max", "4294967296\n");
        for groups in ["0::/\n", "0::/docker/abc\n", "0::/../abc\n0::/\n"] {
            assert_eq!(cgroup_memory(dir.path(), groups), Some(4 * GIB), "{groups}");
        }
    }

    #[test]
    fn a_v1_limit_is_read_from_the_memory_controller() {
        let dir = tempfile::tempdir().expect("dir");
        write(
            dir.path(),
            "memory/docker/abc/memory.limit_in_bytes",
            "4294967296\n",
        );
        let groups = "5:cpu,cpuacct:/docker/abc\n4:memory:/docker/abc\n0::/docker/abc\n";
        assert_eq!(cgroup_memory(dir.path(), groups), Some(4 * GIB));
    }

    #[test]
    fn no_limit_and_no_cgroups_say_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), "memory.max", "max\n");
        assert_eq!(cgroup_memory(dir.path(), "0::/\n"), None);
        assert_eq!(cgroup_memory(dir.path(), ""), None);
        assert_eq!(cgroup_memory(dir.path(), "not a cgroup line"), None);
    }
}
