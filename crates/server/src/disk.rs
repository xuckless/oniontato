//! Which disk a path is on: by the device, never by the name. Two folders that share one are lost together.

use std::collections::BTreeSet;
use std::path::Path;

/// Whether the two share a disk. What can't be told is taken to, so that nobody is reassured by a guess.
pub fn shared(a: &Path, b: &Path) -> bool {
    match (disks(a), disks(b)) {
        (Some(a), Some(b)) => !a.is_disjoint(&b),
        _ => true,
    }
}

/// The physical disks under a path. Volumes, partitions and subvolumes of one disk give the same name.
#[cfg(target_os = "linux")]
fn disks(path: &Path) -> Option<BTreeSet<String>> {
    let path = path.canonicalize().ok()?;
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let source = source(&mounts, &path)?;
    let mut found = BTreeSet::new();
    match Path::new(source).canonicalize() {
        Ok(device) if source.starts_with("/dev/") => {
            physical(device.file_name()?.to_str()?, &mut found);
        }
        // A network share, a pool or memory: its source is all there is to compare.
        _ => drop(found.insert(source.to_owned())),
    }
    Some(found)
}

/// Down through encrypted and striped volumes and from a partition to its disk.
#[cfg(target_os = "linux")]
fn physical(name: &str, found: &mut BTreeSet<String>) {
    let sys = Path::new("/sys/class/block").join(name);
    let below: Vec<String> = std::fs::read_dir(sys.join("slaves"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    if !below.is_empty() {
        below.iter().for_each(|name| physical(name, found));
        return;
    }
    let disk = sys
        .join("partition")
        .exists()
        .then(|| sys.canonicalize().ok())
        .flatten()
        .and_then(|path| Some(path.parent()?.file_name()?.to_str()?.to_owned()));
    found.insert(disk.unwrap_or_else(|| name.to_owned()));
}

/// The device mounted deepest above `path`, from `/proc/self/mountinfo`.
#[cfg(any(target_os = "linux", test))]
fn source<'a>(mounts: &'a str, path: &Path) -> Option<&'a str> {
    mounts
        .lines()
        .filter_map(|line| {
            let (mount, rest) = line.split_once(" - ")?;
            // Spaces in the folder's name are written as `\040`.
            let at = mount.split(' ').nth(4)?.replace("\\040", " ");
            let source = rest.split(' ').nth(1)?;
            path.starts_with(&at).then_some((at.len(), source))
        })
        // Of two mounted at one place, the later one is what is seen.
        .max_by_key(|&(depth, _)| depth)
        .map(|(_, source)| source)
}

/// The device number. macOS gives each volume of a disk its own, so two volumes of one disk count as apart there.
#[cfg(all(unix, not(target_os = "linux")))]
fn disks(path: &Path) -> Option<BTreeSet<String>> {
    use std::os::unix::fs::MetadataExt;
    let device = std::fs::metadata(path).ok()?.dev();
    Some(BTreeSet::from([device.to_string()]))
}

/// The drive or share.
#[cfg(windows)]
fn disks(path: &Path) -> Option<BTreeSet<String>> {
    let path = path.canonicalize().ok()?;
    let drive = path
        .components()
        .next()?
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    Some(BTreeSet::from([drive]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deepest_mount_holds_a_path() {
        let mounts = "1 0 0:1 / / rw - btrfs /dev/sda2 rw
2 1 0:2 / /home rw shared:1 - btrfs /dev/sda2 rw
3 1 8:17 / /media/my\\040stick rw - ext4 /dev/sdb1 rw
4 1 0:3 / /tmp rw - tmpfs tmpfs rw";
        for (path, on) in [
            ("/etc/passwd", "/dev/sda2"),
            ("/home/me/data", "/dev/sda2"),
            ("/media/my stick/backups", "/dev/sdb1"),
            ("/tmp/x", "tmpfs"),
            ("/tmpfile", "/dev/sda2"),
        ] {
            assert_eq!(source(mounts, Path::new(path)), Some(on), "{path}");
        }
    }

    #[test]
    fn a_folder_shares_its_parents_disk_and_memory_is_another() {
        let dir = tempfile::tempdir().expect("a folder");
        let inner = dir.path().join("backups");
        std::fs::create_dir(&inner).expect("made");
        assert!(shared(dir.path(), &inner));
        assert!(shared(dir.path(), &dir.path().join("not there")));
        #[cfg(target_os = "linux")]
        assert!(!shared(dir.path(), Path::new("/proc")));
    }
}
