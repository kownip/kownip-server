//! The images of catalogue titles: the `file_path` each slot is served at,
//! and the answer for it (the file's bytes, an error status, or an image the
//! stub makes).

use std::io::Write as _;
use std::sync::Arc;

use axum::response::{IntoResponse, Response};

use super::{Generate, Slot, Title};

/// The content type of an image file, by its extension.
pub(super) fn content_type(file: &str) -> Option<&'static str> {
    let ext = file.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "webp" => Some("image/webp"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        _ => None,
    }
}

/// The TMDB-style `file_path` of `title`'s image `slot` (`poster`,
/// `backdrop`, `still-s01e02`). It names the record and what the slot holds,
/// so a changed image has a new path, as on TMDB.
pub(super) fn path(title: &Title, slot: &str, art: &Slot) -> String {
    let tag = match art {
        Slot::File { file, .. } => file.clone(),
        Slot::Status { status } => format!("status-{status}.jpg"),
        Slot::Generate {
            generate,
            width,
            height,
        } => format!("{}-{width}x{height}.png", generate.name()),
    };
    format!("/{}-{}-{slot}-{tag}", title.kind, title.id)
}

/// The slot name of an episode's still.
pub(super) fn still_slot(season: i64, episode: i64) -> String {
    format!("still-s{season:02}e{episode:02}")
}

/// Every image slot of `title` and of its changed version, by served path.
pub(super) fn slots_of(title: &Title) -> Vec<(String, Slot, u64)> {
    let mut out = Vec::new();
    let mut add = |t: &Title| {
        let seed = t.id as u64;
        if let Some(slot) = &t.images.poster {
            out.push((path(t, "poster", slot), slot.clone(), seed));
        }
        if let Some(slot) = &t.images.backdrop {
            out.push((path(t, "backdrop", slot), slot.clone(), seed));
        }
        for (season, episodes) in &t.seasons {
            for episode in episodes {
                if let Some(slot) = &episode.still {
                    let name = still_slot(*season, episode.number);
                    out.push((path(t, &name, slot), slot.clone(), seed));
                }
            }
        }
    };
    add(title);
    if let Some(changed) = &title.changed {
        add(changed);
    }
    out
}

/// The answer for a slot. `seed` (the title's id) and the path fix the colour
/// of a plain image and the pixels of a huge one.
pub(super) async fn serve(slot: Slot, seed: u64, path: &str) -> Response {
    let seed = seed ^ fnv(path);
    match slot {
        Slot::File { file, bytes } => match (content_type(&file), bytes.0) {
            (Some(kind), Some(bytes)) => (
                [(axum::http::header::CONTENT_TYPE, kind)],
                axum::body::Bytes::from_owner(ArcBytes(bytes)),
            )
                .into_response(),
            // Only a hand-made title can get here: the loader reads every file.
            _ => axum::http::StatusCode::NOT_FOUND.into_response(),
        },
        Slot::Status { status } => axum::http::StatusCode::from_u16(status)
            .unwrap_or(axum::http::StatusCode::NOT_FOUND)
            .into_response(),
        Slot::Generate {
            generate,
            width,
            height,
        } => {
            let made = tokio::task::spawn_blocking(move || match generate {
                Generate::Plain => plain(width, height, seed),
                Generate::Huge => huge(width, height, seed),
            })
            .await;
            match made {
                Ok(png) => ([(axum::http::header::CONTENT_TYPE, "image/png")], png).into_response(),
                Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }
    }
}

struct ArcBytes(Arc<[u8]>);

impl AsRef<[u8]> for ArcBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

fn fnv(text: &str) -> u64 {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        value ^= u64::from(byte);
        value = value.wrapping_mul(0x0100_0000_01b3);
    }
    value
}

/// A `width` x `height` PNG of one colour, which compresses to almost nothing.
pub(super) fn plain(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let bytes = crate::rng::Rng::new(seed).next_u64().to_be_bytes();
    let colour = [bytes[0], bytes[1], bytes[2]];
    encode(
        width,
        height,
        Colour::Rgb,
        flate2::Compression::best(),
        |_, row| {
            for pixel in row.as_chunks_mut::<3>().0 {
                *pixel = colour;
            }
        },
    )
}

/// A `width` x `height` greyscale PNG of random pixels, which does not
/// compress: 1000x15000 is about 15 MB, a large file that is still under what
/// moss stores (20 MB), so the odd shape reaches what shows it.
pub(super) fn huge(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let mut rng = crate::rng::Rng::new(seed);
    encode(
        width,
        height,
        Colour::Grey,
        flate2::Compression::none(),
        |_, row| {
            for chunk in row.chunks_mut(8) {
                let bytes = rng.next_u64().to_le_bytes();
                chunk.copy_from_slice(&bytes[..chunk.len()]);
            }
        },
    )
}

#[derive(Clone, Copy)]
enum Colour {
    Grey,
    Rgb,
}

/// An 8-bit PNG whose rows `fill` writes (without the filter byte).
fn encode(
    width: u32,
    height: u32,
    colour: Colour,
    level: flate2::Compression,
    mut fill: impl FnMut(u32, &mut [u8]),
) -> Vec<u8> {
    let (kind, channels) = match colour {
        Colour::Grey => (0u8, 1usize),
        Colour::Rgb => (2u8, 3usize),
    };
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), level);
    let mut line = vec![0u8; 1 + width as usize * channels];
    for y in 0..height {
        fill(y, &mut line[1..]);
        // Writing to a Vec cannot fail.
        z.write_all(&line).expect("compress a row");
    }
    let data = z.finish().expect("finish the image data");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, kind, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    for (name, body) in [(b"IHDR", ihdr.as_slice()), (b"IDAT", &data), (b"IEND", &[])] {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(body);
        out.extend_from_slice(&super::crc32(name, body).to_be_bytes());
    }
    out
}
