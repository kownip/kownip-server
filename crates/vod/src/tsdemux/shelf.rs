//! Scans that were interrupted.
use super::Scanner;
use crate::source::Id;
use std::sync::Mutex;

/// The scans that are kept. One takes the memory of its file's frame tables.
const PLACES: usize = 2;

/// A probe has a time limit, and a large file on a slow disk takes longer. Its
/// scan waits here, and the next probe of the same version goes on with it. If
/// each one started again, such a file would never play.
#[derive(Debug, Default)]
pub struct Shelf(Mutex<Vec<(Id, String, Box<Scanner>)>>);

impl Shelf {
    pub fn take(&self, id: &Id, version: &str) -> Option<Box<Scanner>> {
        let mut scans = self.0.lock().unwrap();
        let at = scans.iter().position(|(i, v, _)| i == id && v == version)?;
        Some(scans.remove(at).2)
    }

    pub fn put(&self, id: &Id, version: &str, scan: Box<Scanner>) {
        let mut scans = self.0.lock().unwrap();
        scans.retain(|(i, _, _)| i != id);
        if scans.len() >= PLACES {
            scans.remove(0);
        }
        scans.push((id.clone(), version.to_string(), scan));
    }
}
