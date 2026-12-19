//! Bug reports: what testers write about kownip itself, as a list of tickets
//! with messages and screenshots. Built only with the `bug-reports` feature,
//! which a release does not have. Issues (`crate::issues`) are another thing:
//! problems that users report with their films and files.
//!
//! The reports are files in the data folder, not rows, so the release database
//! has no table for them:
//!
//! ```text
//! bug-reports/
//!   last-number                       the newest ticket number
//!   <ticket id>/ticket.json           the ticket and its messages
//!   <ticket id>/<image id>.png        a screenshot of one of its messages
//!   drafts/<user id>/new/             a new report that is not sent yet
//!   drafts/<user id>/<ticket id>/     a reply that is not sent yet
//!     draft.json, <image id>.png
//! ```

pub mod http;
mod store;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Deserializer, Serialize};

use moss_platform::timestamp::Timestamp;

pub use store::Store;

/// The longest message.
pub const MAX_TEXT_CHARS: usize = 20_000;
/// The longest title. A title taken from a message is cut to it.
pub const MAX_TITLE_CHARS: usize = 120;
/// The longest field of [`Context`].
pub const MAX_CONTEXT_CHARS: usize = 500;
/// The most images in one message.
pub const MAX_IMAGES: usize = 20;
/// The largest image.
pub const MAX_IMAGE_BYTES: usize = 15 * 1024 * 1024;
/// The most that all reports and drafts may hold together.
pub const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// A ticket's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Not fixed yet, or opened again.
    Open,
    /// Fixed, or not a bug.
    Done,
}

impl Status {
    pub(crate) fn parse(text: &str) -> Option<Status> {
        match text {
            "open" => Some(Status::Open),
            "done" => Some(Status::Done),
            _ => None,
        }
    }
}

/// Who wrote a message, with the name they had then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// The user id.
    pub id: String,
    /// The name to show.
    pub name: String,
}

/// Where the tester was. The browser says it; it is shown and never trusted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    /// The path of the page.
    #[serde(default)]
    pub page: String,
    /// The version of the app.
    #[serde(default)]
    pub version: String,
    /// The size of the window.
    #[serde(default)]
    pub window: String,
    /// The browser's user agent.
    #[serde(default)]
    pub browser: String,
}

/// One message of a ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// The message id: the id of the draft it was sent from, so a draft that
    /// is sent twice makes one message.
    pub id: String,
    /// Who wrote it.
    pub author: Person,
    /// When it was sent.
    #[serde(deserialize_with = "time")]
    pub at: Timestamp,
    /// The text; can be empty when there are images.
    pub text: String,
    /// The file names of its images.
    #[serde(default)]
    pub images: Vec<String>,
}

/// A bug report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    /// The ticket id: the id of the draft it was sent from.
    pub id: String,
    /// The short number people use (#12).
    pub number: u64,
    /// The first line of the first message, until somebody changes it.
    pub title: String,
    /// Open or done.
    pub status: Status,
    /// When it was sent.
    #[serde(deserialize_with = "time")]
    pub created_at: Timestamp,
    /// When a message or a change last came.
    #[serde(deserialize_with = "time")]
    pub updated_at: Timestamp,
    /// Who found the bug.
    pub reporter: Person,
    /// Where they were.
    #[serde(default)]
    pub context: Context,
    /// The messages, oldest first.
    pub messages: Vec<Message>,
}

/// A ticket in the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// The ticket id.
    pub id: String,
    /// The short number.
    pub number: u64,
    /// The title.
    pub title: String,
    /// Open or done.
    pub status: Status,
    /// When it was sent.
    pub created_at: Timestamp,
    /// When a message or a change last came.
    pub updated_at: Timestamp,
    /// Who found the bug.
    pub reporter: Person,
    /// Where they were.
    pub context: Context,
    /// How many messages it has.
    pub messages: usize,
    /// Its first image, for a thumbnail.
    pub image: Option<String>,
}

impl From<Ticket> for Summary {
    fn from(ticket: Ticket) -> Summary {
        Summary {
            messages: ticket.messages.len(),
            image: ticket
                .messages
                .iter()
                .find_map(|message| message.images.first().cloned()),
            id: ticket.id,
            number: ticket.number,
            title: ticket.title,
            status: ticket.status,
            created_at: ticket.created_at,
            updated_at: ticket.updated_at,
            reporter: ticket.reporter,
            context: ticket.context,
        }
    }
}

/// A message that is not sent yet. Each user has one for a new report and one
/// for a reply to each ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    /// The id the ticket or message gets when it is sent.
    pub id: String,
    /// The text so far.
    pub text: String,
    /// The file names of its images.
    pub images: Vec<String>,
    /// Where the tester was when they started it.
    pub context: Context,
    /// The open form that wrote it last.
    pub editor: String,
    /// When that form last changed the text, by its own clock (ms).
    pub edited_at: i64,
}

/// The text of a draft, as the form sends it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftText {
    /// The whole text.
    pub text: String,
    /// Where the tester was when they started.
    #[serde(default)]
    pub context: Context,
    /// A random name for the open form.
    pub editor: String,
    /// When it last changed the text, by its own clock (ms).
    pub edited_at: i64,
}

/// The images the store takes, told by their first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageType {
    /// `image/png`
    Png,
    /// `image/jpeg`
    Jpeg,
    /// `image/webp`
    Webp,
    /// `image/gif`
    Gif,
}

impl ImageType {
    const ALL: [ImageType; 4] = [
        ImageType::Png,
        ImageType::Jpeg,
        ImageType::Webp,
        ImageType::Gif,
    ];

    /// The type of `bytes`. What the sender calls the file does not count.
    pub fn of(bytes: &[u8]) -> Option<ImageType> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(ImageType::Png)
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            Some(ImageType::Jpeg)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(ImageType::Gif)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(ImageType::Webp)
        } else {
            None
        }
    }

    /// The file name's ending.
    pub fn extension(self) -> &'static str {
        match self {
            ImageType::Png => "png",
            ImageType::Jpeg => "jpg",
            ImageType::Webp => "webp",
            ImageType::Gif => "gif",
        }
    }

    /// The media type it is sent with.
    pub fn media_type(self) -> &'static str {
        match self {
            ImageType::Png => "image/png",
            ImageType::Jpeg => "image/jpeg",
            ImageType::Webp => "image/webp",
            ImageType::Gif => "image/gif",
        }
    }

    /// The type of an image's file name, or `None` when the store cannot have
    /// made that name.
    pub fn of_name(name: &str) -> Option<ImageType> {
        let (id, extension) = name.split_once('.')?;
        ImageType::ALL
            .into_iter()
            .find(|kind| valid_id(id) && kind.extension() == extension)
    }
}

/// Whether `id` is one that the store makes: 32 lower-case hex characters.
/// Nothing else reaches a path.
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The title of a ticket whose first message is `text`: its first line with
/// something on it, cut.
fn title_of(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    let Some(line) = line else {
        return "Screenshot".to_string();
    };
    if line.chars().count() <= MAX_TITLE_CHARS {
        return line.to_string();
    }
    let cut: String = line.chars().take(MAX_TITLE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Reads a time as [`Timestamp`] writes it.
fn time<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
    let text = String::deserialize(deserializer)?;
    Timestamp::parse_rfc3339(&text)
        .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is not a UTC time")))
}
