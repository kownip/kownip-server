//! moss-files: the library served as files to other apps. A media server
//! that plays `.strm` files, a WebDAV client, an NFS client or the local
//! mount read the library through it, and so does the holder of a signed
//! per-file link. The catalog's media file records stay in moss-catalog;
//! this crate serves them.
//!
//! - What every way in shares: access keys ([`keys`]), the one tree of the
//!   catalog ([`tree`], as a file system in [`tree::fs`]) and the byte
//!   server ([`bytes`]).
//! - [`serve`]: the ways in. WebDAV at `/dav/library/` ([`serve::dav`]),
//!   signed per-file links `/x/<key id>/<mac>/<file id>/<export name>`
//!   ([`serve::links`], made by [`url_for`]), the read-only NFSv3 export on
//!   `127.0.0.1` ([`serve::nfs`]) and the FUSE file system (`serve::fuse`,
//!   built on Linux with the `fuse` feature, and for tests).
//! - [`jobs`]: the work that keeps them up. The `.strm` export writes one
//!   URL file per catalog file to a folder another media server reads
//!   ([`jobs::strm`]); the library mount mounts the tree at a folder of this
//!   computer and keeps it healthy, over NFS on macOS and FUSE on Linux
//!   ([`jobs::mount`]).
//! - [`http`]: the admin routes. `GET/POST /api/v1/admin/access-keys` and
//!   `DELETE .../{id}` make, list and revoke keys; `POST
//!   /api/v1/admin/exports/strm/rebuild` runs the `.strm` export now.
//! - [`download`]: the signed download links of the `/video/` mount.
//! - [`saves`]: the titles that people keep on a device, and their links.
#![deny(unsafe_code)]

pub mod bytes;
pub mod download;
pub mod http;
pub mod jobs;
pub mod keys;
pub mod saves;
pub mod serve;
pub mod tree;

pub use serve::links::Exports;

/// The path prefix of the per-file URLs.
pub const URL_PREFIX: &str = "/x/";

/// The per-file URL of `entry` for `key`:
/// `<base>/x/<key id>/<mac>/<file id>/<export name>`. `base` is the server's
/// public URL without a trailing slash (one is dropped). The URL lives as
/// long as the key and the file; the name segment is for the reading app and
/// is ignored when served.
pub fn url_for(key: &keys::Credential, entry: &tree::Entry, base: &str) -> String {
    format!(
        "{}{URL_PREFIX}{}/{}/{}/{}",
        base.trim_end_matches('/'),
        bytes::segment(&key.id),
        keys::mac(&key.key, &entry.file_id),
        bytes::segment(&entry.file_id),
        bytes::segment(entry.name()),
    )
}

#[cfg(test)]
mod tests;
