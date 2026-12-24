//! The folder of the disk level, and the only code that deletes in it.
//!
//! Every name is taken relative to the open folder and no link is followed, so a folder
//! or a file that is swapped for a link leads nowhere else.

use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{
    fchmod, flock, fstatvfs, openat, statat, unlinkat, AtFlags, Dir, FileType, FlockOperation,
    Mode, OFlags, CWD,
};
use rustix::io::Errno;

/// What the names of the segment files end in; before it are eight digits.
const SUFFIX: &str = ".articles";

/// The space on a volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Space {
    pub(super) free: u64,
    pub(super) total: u64,
}

/// The cache's own folder, held by this process alone.
pub(super) struct Folder(OwnedFd);

impl Folder {
    /// Opens the folder at `path` and empties it; makes it when there is none and `create`
    /// is set, and is `None` otherwise. Fails, and deletes nothing, when the folder holds
    /// anything that a cache did not write, is a link, or is used by another process.
    pub(super) fn open(path: &Path, create: bool) -> io::Result<Option<Self>> {
        if create {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            match rustix::fs::mkdir(path, Mode::RWXU) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC;
        let folder = match openat(CWD, path, flags, Mode::empty()) {
            Ok(fd) => Self(fd),
            Err(Errno::NOENT) if !create => return Ok(None),
            Err(Errno::LOOP | Errno::NOTDIR) => {
                return Err(io::Error::other("it is a link or a file, not a folder"))
            }
            Err(error) => return Err(error.into()),
        };
        // A file system without such locks (NFS refuses one on a folder) goes without.
        if flock(&folder.0, FlockOperation::NonBlockingLockExclusive) == Err(Errno::WOULDBLOCK) {
            return Err(io::Error::other("another kownip uses it"));
        }
        let ours = folder.ours()?;
        // One that somebody else made keeps its mode where that cannot be changed; what is
        // in the files is encrypted.
        let _ = fchmod(&folder.0, Mode::RWXU);
        for name in ours {
            unlinkat(&folder.0, &name, AtFlags::empty())?;
        }
        Ok(Some(folder))
    }

    /// The names of the files a cache left behind; an error when anything else is there.
    fn ours(&self) -> io::Result<Vec<std::ffi::CString>> {
        let mut ours = Vec::new();
        for entry in Dir::read_from(&self.0)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == c"." || name == c".." {
                continue;
            }
            let stat = statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if !is_ours(name) || FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
                return Err(io::Error::other(format!(
                    "it holds {name:?}, which the cache did not write"
                )));
            }
            ours.push(name.to_owned());
        }
        Ok(ours)
    }

    /// A new segment file.
    pub(super) fn create(&self, segment: u64) -> io::Result<File> {
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::RDWR;
        let mode = Mode::RUSR | Mode::WUSR;
        Ok(openat(&self.0, name(segment), flags | OFlags::CLOEXEC, mode)?.into())
    }

    /// Deletes a segment file. Its space is free once nobody reads from it.
    pub(super) fn delete(&self, segment: u64) -> io::Result<()> {
        match unlinkat(&self.0, name(segment), AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// The space on the folder's volume, as a program without special rights may use it.
    pub(super) fn space(&self) -> io::Result<Space> {
        let stats = fstatvfs(&self.0)?;
        Ok(Space {
            free: stats.f_bavail.saturating_mul(stats.f_frsize),
            total: stats.f_blocks.saturating_mul(stats.f_frsize),
        })
    }
}

fn name(segment: u64) -> String {
    format!("{segment:08}{SUFFIX}")
}

fn is_ours(name: &CStr) -> bool {
    name.to_str()
        .ok()
        .and_then(|name| name.strip_suffix(SUFFIX))
        .is_some_and(|digits| digits.len() >= 8 && digits.bytes().all(|b| b.is_ascii_digit()))
}
