//! The files of the bug reports (the layout is in the module above). A file is
//! replaced by a rename, so a reader sees the old one or the new one, and every
//! change holds one lock, so two writers cannot lose an update.

use std::collections::HashSet;
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::de::DeserializeOwned;
use serde::Serialize;

use moss_platform::api::{self, Expected, Failure, Got, Invalid};
use moss_platform::random;
use moss_platform::timestamp::Timestamp;

use super::{
    title_of, valid_id, Context, Draft, DraftText, ImageType, Message, Person, Status, Ticket,
    MAX_CONTEXT_CHARS, MAX_IMAGES, MAX_TEXT_CHARS, MAX_TITLE_CHARS, MAX_TOTAL_BYTES,
};

const TICKET_FILE: &str = "ticket.json";
const DRAFT_FILE: &str = "draft.json";
const DRAFTS: &str = "drafts";
const NUMBER_FILE: &str = "last-number";
/// The slot of the draft for a new report. The other slots are ticket ids.
pub const NEW: &str = "new";

/// Held by every change. The server makes a router for each listener, so there
/// is more than one [`Store`] over one folder.
static WRITES: Mutex<()> = Mutex::new(());

/// The reports in one data folder. Its methods block: call them outside the
/// async threads.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    max_bytes: u64,
}

type Result<T> = std::result::Result<T, Failure>;

impl Store {
    /// The store in `data_dir`. It removes the images that a crash left without
    /// a message. The folder is made by the first write.
    pub fn open(data_dir: impl AsRef<Path>) -> Store {
        let store = Store {
            dir: data_dir.as_ref().join("bug-reports"),
            max_bytes: MAX_TOTAL_BYTES,
        };
        if let Err(error) = store.clean() {
            tracing::warn!(%error, "bug reports: cannot clean the folder");
        }
        store
    }

    #[cfg(test)]
    pub(super) fn with_max_bytes(mut self, max: u64) -> Store {
        self.max_bytes = max;
        self
    }

    // --- tickets -------------------------------------------------------

    /// Every ticket that can be read, the newest first. One that cannot is
    /// logged and left out.
    pub fn list(&self) -> Result<Vec<Ticket>> {
        let mut tickets = Vec::new();
        for id in self.ticket_ids().map_err(disk)? {
            match self.read_ticket(&id) {
                Ok(Some(ticket)) => tickets.push(ticket),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(ticket = %id, %error, "bug reports: cannot read a ticket");
                }
            }
        }
        tickets.sort_by_key(|ticket| std::cmp::Reverse(ticket.number));
        Ok(tickets)
    }

    /// One ticket.
    pub fn get(&self, id: &str) -> Result<Ticket> {
        if !valid_id(id) {
            return Err(no_ticket(id));
        }
        self.read_ticket(id)
            .map_err(disk)?
            .ok_or_else(|| no_ticket(id))
    }

    /// Makes a ticket of the user's draft `draft`, and removes the draft. A
    /// draft that was sent already answers the ticket it became.
    pub fn create_from_draft(&self, user: &Person, draft: &str) -> Result<(Ticket, bool)> {
        let _lock = lock();
        if valid_id(draft) {
            if let Some(ticket) = self.read_ticket(draft).map_err(disk)? {
                // A crash can leave the draft behind.
                self.drop_draft_if(user, NEW, draft)?;
                return Ok((ticket, false));
            }
        }
        let draft = self.draft_to_send(user, NEW, draft)?;
        let message = self.take_message(user, NEW, &draft, &self.dir.join(&draft.id))?;
        let ticket = self.add_ticket(message, draft.context.clone())?;
        remove_dir(&self.draft_dir(user, NEW)?).map_err(disk)?;
        Ok((ticket, true))
    }

    /// Makes a ticket of `text`, with no draft (an agent, a script).
    pub fn create(&self, user: &Person, text: &str, context: Context) -> Result<Ticket> {
        check_text(text)?;
        check_context(&context)?;
        check_message(text, &[])?;
        let _lock = lock();
        self.check_space(text.len())?;
        self.add_ticket(new_message(user, text), context)
    }

    /// Adds the user's reply draft `draft` to the ticket, and removes the
    /// draft. A draft that was sent already changes nothing.
    pub fn reply_from_draft(&self, user: &Person, id: &str, draft: &str) -> Result<Ticket> {
        let _lock = lock();
        let mut ticket = self.get(id)?;
        if ticket.messages.iter().any(|message| message.id == draft) {
            self.drop_draft_if(user, id, draft)?;
            return Ok(ticket);
        }
        let draft = self.draft_to_send(user, id, draft)?;
        let message = self.take_message(user, id, &draft, &self.dir.join(id))?;
        self.add_message(&mut ticket, message)?;
        remove_dir(&self.draft_dir(user, id)?).map_err(disk)?;
        Ok(ticket)
    }

    /// Adds `text` to the ticket, with no draft.
    pub fn reply(&self, user: &Person, id: &str, text: &str) -> Result<Ticket> {
        check_text(text)?;
        check_message(text, &[])?;
        let _lock = lock();
        self.check_space(text.len())?;
        let mut ticket = self.get(id)?;
        self.add_message(&mut ticket, new_message(user, text))?;
        Ok(ticket)
    }

    /// Changes the title, the status, or both.
    pub fn update(&self, id: &str, title: Option<&str>, status: Option<Status>) -> Result<Ticket> {
        let title = title.map(check_title).transpose()?;
        let _lock = lock();
        let mut ticket = self.get(id)?;
        if let Some(title) = title {
            ticket.title = title;
        }
        if let Some(status) = status {
            ticket.status = status;
        }
        ticket.updated_at = Timestamp::now();
        self.write_ticket(&ticket)?;
        Ok(ticket)
    }

    /// Deletes a ticket, its images, and every reply to it that is not sent.
    /// It also deletes one whose file cannot be read.
    pub fn delete(&self, id: &str) -> Result<()> {
        let _lock = lock();
        let dir = self.dir.join(id);
        if !valid_id(id) || !dir.join(TICKET_FILE).exists() {
            return Err(no_ticket(id));
        }
        remove_dir(&dir).map_err(disk)?;
        for user in names(&self.dir.join(DRAFTS)).map_err(disk)? {
            remove_dir(&self.dir.join(DRAFTS).join(user).join(id)).map_err(disk)?;
        }
        Ok(())
    }

    /// An image of a ticket, with its type.
    pub fn image(&self, id: &str, name: &str) -> Result<(ImageType, Vec<u8>)> {
        if !valid_id(id) {
            return Err(no_ticket(id));
        }
        read_image(&self.dir.join(id), name)
    }

    // --- drafts --------------------------------------------------------

    /// The user's draft in `slot`, if there is one.
    pub fn draft(&self, user: &Person, slot: &str) -> Result<Option<Draft>> {
        self.read_draft(&self.draft_dir(user, slot)?)
    }

    /// Keeps the text of a draft. The images stay: only
    /// [`add_image`](Self::add_image) and [`remove_image`](Self::remove_image)
    /// change them. A draft with neither text nor images is removed.
    pub fn save_draft(&self, user: &Person, slot: &str, new: DraftText) -> Result<Option<Draft>> {
        check_text(&new.text)?;
        check_context(&new.context)?;
        if new.editor.len() > 64 {
            return Err(Invalid::new("editor", Expected::String, Got::TooLong)
                .max(64)
                .error(crate::codes::INVALID_CLIENT, "editor is too long")
                .into());
        }
        let _lock = lock();
        let dir = self.draft_dir(user, slot)?;
        let old = self.read_draft(&dir)?;
        if let Some(old) = &old {
            // Two saves of one form can arrive in the wrong order (the last one
            // goes out while the page closes). The older text must not win.
            if old.editor == new.editor && old.edited_at > new.edited_at {
                return Ok(Some(old.clone()));
            }
        }
        let draft = Draft {
            id: old.as_ref().map_or_else(new_id, |old| old.id.clone()),
            images: old.map(|old| old.images).unwrap_or_default(),
            text: new.text,
            context: new.context,
            editor: new.editor,
            edited_at: new.edited_at,
        };
        self.keep_draft(&dir, draft)
    }

    /// Removes a draft and its images.
    pub fn delete_draft(&self, user: &Person, slot: &str) -> Result<()> {
        let _lock = lock();
        remove_dir(&self.draft_dir(user, slot)?).map_err(disk)
    }

    /// Adds an image to a draft, and makes the draft when there is none.
    pub fn add_image(&self, user: &Person, slot: &str, bytes: &[u8]) -> Result<(String, Draft)> {
        let Some(kind) = ImageType::of(bytes) else {
            return Err(api::error(
                api::codes::UNSUPPORTED_MEDIA_TYPE,
                "the file is not a PNG, JPEG, WebP or GIF image",
            )
            .into());
        };
        let _lock = lock();
        let dir = self.draft_dir(user, slot)?;
        let mut draft = self.read_draft(&dir)?.unwrap_or_else(|| Draft {
            id: new_id(),
            text: String::new(),
            images: Vec::new(),
            context: Context::default(),
            editor: String::new(),
            edited_at: 0,
        });
        if draft.images.len() >= MAX_IMAGES {
            return Err(Invalid::new("images", Expected::List, Got::TooLong)
                .max(MAX_IMAGES)
                .error(
                    crate::codes::INVALID_NOTE,
                    format!("a message holds at most {MAX_IMAGES} images"),
                )
                .into());
        }
        self.check_space(bytes.len())?;
        let name = format!("{}.{}", new_id(), kind.extension());
        std::fs::create_dir_all(&dir).map_err(disk)?;
        write_file(&dir.join(&name), bytes).map_err(disk)?;
        draft.images.push(name.clone());
        write_json(&dir.join(DRAFT_FILE), &draft)?;
        Ok((name, draft))
    }

    /// Takes an image out of a draft and deletes it.
    pub fn remove_image(&self, user: &Person, slot: &str, name: &str) -> Result<Option<Draft>> {
        let _lock = lock();
        let dir = self.draft_dir(user, slot)?;
        let Some(mut draft) = self.read_draft(&dir)? else {
            return Err(no_image(name));
        };
        let before = draft.images.len();
        draft.images.retain(|image| image != name);
        if draft.images.len() == before {
            return Err(no_image(name));
        }
        let kept = self.keep_draft(&dir, draft)?;
        if let Some(draft) = &kept {
            remove_unheld(&dir, draft.images.iter()).map_err(disk)?;
        }
        Ok(kept)
    }

    /// An image of a draft, with its type.
    pub fn draft_image(
        &self,
        user: &Person,
        slot: &str,
        name: &str,
    ) -> Result<(ImageType, Vec<u8>)> {
        read_image(&self.draft_dir(user, slot)?, name)
    }

    // --- the parts -----------------------------------------------------

    /// The folder of a draft. The slot must be [`NEW`] or a ticket.
    fn draft_dir(&self, user: &Person, slot: &str) -> Result<PathBuf> {
        if slot != NEW && !(valid_id(slot) && self.dir.join(slot).join(TICKET_FILE).exists()) {
            return Err(no_ticket(slot));
        }
        // moss makes the user ids; the check keeps a path out of them all the same.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        if user.id.is_empty() || !user.id.bytes().all(plain) {
            return Err(Failure::internal(io::Error::new(
                ErrorKind::InvalidInput,
                "bug reports: the user id cannot name a folder",
            )));
        }
        Ok(self.dir.join(DRAFTS).join(&user.id).join(slot))
    }

    fn read_draft(&self, dir: &Path) -> Result<Option<Draft>> {
        read_json(&dir.join(DRAFT_FILE)).map_err(disk)
    }

    fn keep_draft(&self, dir: &Path, draft: Draft) -> Result<Option<Draft>> {
        if draft.text.trim().is_empty() && draft.images.is_empty() {
            remove_dir(dir).map_err(disk)?;
            return Ok(None);
        }
        std::fs::create_dir_all(dir).map_err(disk)?;
        write_json(&dir.join(DRAFT_FILE), &draft)?;
        Ok(Some(draft))
    }

    fn draft_to_send(&self, user: &Person, slot: &str, id: &str) -> Result<Draft> {
        self.read_draft(&self.draft_dir(user, slot)?)?
            .filter(|draft| draft.id == id)
            .ok_or_else(|| api::not_found("draft", id, "the draft is gone").into())
    }

    /// Removes the user's draft in `slot` if its id is `id`.
    fn drop_draft_if(&self, user: &Person, slot: &str, id: &str) -> Result<()> {
        let dir = self.draft_dir(user, slot)?;
        if self.read_draft(&dir)?.is_some_and(|draft| draft.id == id) {
            remove_dir(&dir).map_err(disk)?;
        }
        Ok(())
    }

    /// The message a draft becomes, with its images in `to`. The draft keeps its
    /// images until the ticket is written, so a crash loses nothing.
    fn take_message(&self, user: &Person, slot: &str, draft: &Draft, to: &Path) -> Result<Message> {
        check_message(&draft.text, &draft.images)?;
        self.check_space(draft.text.len())?;
        let from = self.draft_dir(user, slot)?;
        std::fs::create_dir_all(to).map_err(disk)?;
        for image in &draft.images {
            let (from, to) = (from.join(image), to.join(image));
            // Not every file system has hard links.
            if std::fs::hard_link(&from, &to).is_err() {
                std::fs::copy(&from, &to).map_err(disk)?;
            }
        }
        Ok(Message {
            id: draft.id.clone(),
            author: user.clone(),
            at: Timestamp::now(),
            text: draft.text.trim_end().to_string(),
            images: draft.images.clone(),
        })
    }

    fn add_ticket(&self, message: Message, context: Context) -> Result<Ticket> {
        let ticket = Ticket {
            id: message.id.clone(),
            number: self.next_number()?,
            title: title_of(&message.text),
            status: Status::Open,
            created_at: message.at,
            updated_at: message.at,
            reporter: message.author.clone(),
            context,
            messages: vec![message],
        };
        self.write_ticket(&ticket)?;
        Ok(ticket)
    }

    fn add_message(&self, ticket: &mut Ticket, message: Message) -> Result<()> {
        ticket.updated_at = message.at;
        ticket.messages.push(message);
        self.write_ticket(ticket)
    }

    /// The number after the last one, also when the newest ticket was deleted:
    /// a number never names two tickets.
    fn next_number(&self) -> Result<u64> {
        let path = self.dir.join(NUMBER_FILE);
        let kept: u64 = match std::fs::read_to_string(&path) {
            Ok(text) => text.trim().parse().unwrap_or(0),
            Err(e) if e.kind() == ErrorKind::NotFound => 0,
            Err(e) => return Err(disk(e)),
        };
        let listed = self.list()?.first().map_or(0, |ticket| ticket.number);
        let number = kept.max(listed) + 1;
        std::fs::create_dir_all(&self.dir).map_err(disk)?;
        replace(&path, number.to_string().as_bytes()).map_err(disk)?;
        Ok(number)
    }

    fn read_ticket(&self, id: &str) -> io::Result<Option<Ticket>> {
        read_json(&self.dir.join(id).join(TICKET_FILE))
    }

    fn write_ticket(&self, ticket: &Ticket) -> Result<()> {
        let dir = self.dir.join(&ticket.id);
        std::fs::create_dir_all(&dir).map_err(disk)?;
        write_json(&dir.join(TICKET_FILE), ticket)
    }

    /// The folders that are named as tickets are.
    fn ticket_ids(&self) -> io::Result<Vec<String>> {
        let mut ids = names(&self.dir)?;
        ids.retain(|name| valid_id(name));
        Ok(ids)
    }

    fn check_space(&self, more: usize) -> Result<()> {
        if size_of(&self.dir).map_err(disk)? + more as u64 > self.max_bytes {
            return Err(api::error(
                crate::codes::ISSUES_FULL,
                "the bug reports have used up their space; delete some that are done",
            )
            .into());
        }
        Ok(())
    }

    /// Removes the images that no message and no draft holds, and the folder of
    /// a ticket that was never written. A ticket or draft that cannot be read
    /// keeps its files.
    fn clean(&self) -> io::Result<()> {
        let _lock = lock();
        for id in self.ticket_ids()? {
            let dir = self.dir.join(&id);
            match self.read_ticket(&id) {
                Ok(Some(ticket)) => {
                    remove_unheld(&dir, ticket.messages.iter().flat_map(|m| &m.images))?;
                }
                Ok(None) => remove_dir(&dir)?,
                Err(_) => {}
            }
        }
        let drafts = self.dir.join(DRAFTS);
        for user in names(&drafts)? {
            for slot in names(&drafts.join(&user))? {
                let dir = drafts.join(&user).join(slot);
                match read_json::<Draft>(&dir.join(DRAFT_FILE)) {
                    Ok(Some(draft)) => remove_unheld(&dir, draft.images.iter())?,
                    Ok(None) => remove_dir(&dir)?,
                    Err(_) => {}
                }
            }
        }
        Ok(())
    }
}

fn lock() -> MutexGuard<'static, ()> {
    // The files are whole at any point, so a panic in another change is no reason to stop.
    WRITES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_id() -> String {
    random::hex(16)
}

fn new_message(user: &Person, text: &str) -> Message {
    Message {
        id: new_id(),
        author: user.clone(),
        at: Timestamp::now(),
        text: text.trim_end().to_string(),
        images: Vec::new(),
    }
}

// --- checks --------------------------------------------------------------

fn check_text(text: &str) -> Result<()> {
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(Invalid::new("text", Expected::String, Got::TooLong)
            .max(MAX_TEXT_CHARS)
            .error(
                crate::codes::INVALID_NOTE,
                format!("a message holds at most {MAX_TEXT_CHARS} characters"),
            )
            .into());
    }
    Ok(())
}

fn check_message(text: &str, images: &[String]) -> Result<()> {
    if text.trim().is_empty() && images.is_empty() {
        return Err(Invalid::new("text", Expected::String, Got::Missing)
            .error(
                crate::codes::INVALID_NOTE,
                "the message has no text and no image",
            )
            .into());
    }
    Ok(())
}

fn check_title(title: &str) -> Result<String> {
    let title = title.trim();
    let chars = title.chars().count();
    if chars == 0 || chars > MAX_TITLE_CHARS {
        let got = if chars == 0 {
            Got::Missing
        } else {
            Got::TooLong
        };
        return Err(Invalid::new("title", Expected::String, got)
            .range(1, MAX_TITLE_CHARS)
            .error(
                crate::codes::INVALID_TITLE,
                format!("the title must have 1 to {MAX_TITLE_CHARS} characters"),
            )
            .into());
    }
    Ok(title.to_string())
}

fn check_context(context: &Context) -> Result<()> {
    for (field, value) in [
        ("context.page", &context.page),
        ("context.version", &context.version),
        ("context.window", &context.window),
        ("context.browser", &context.browser),
    ] {
        if value.chars().count() > MAX_CONTEXT_CHARS {
            return Err(Invalid::new(field, Expected::String, Got::TooLong)
                .max(MAX_CONTEXT_CHARS)
                .error(
                    crate::codes::INVALID_CLIENT,
                    format!("{field} is longer than {MAX_CONTEXT_CHARS} characters"),
                )
                .into());
        }
    }
    Ok(())
}

fn no_ticket(id: &str) -> Failure {
    api::not_found("bug_report", id, "bug report not found").into()
}

fn no_image(name: &str) -> Failure {
    api::not_found("image", name, "image not found").into()
}

// --- files ---------------------------------------------------------------

fn disk(error: io::Error) -> Failure {
    Failure::internal(error)
}

/// The names in a folder; none when the folder does not exist.
fn names(dir: &Path) -> io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for entry in entries {
        if let Ok(name) = entry?.file_name().into_string() {
            out.push(name);
        }
    }
    Ok(out)
}

/// The bytes of every file below `dir`.
fn size_of(dir: &Path) -> io::Result<u64> {
    let mut total = 0;
    for name in names(dir)? {
        let path = dir.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => total += size_of(&path)?,
            Ok(meta) => total += meta.len(),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

/// Deletes the images in `dir` that are not in `held`, and the temporary files
/// of a write that did not finish.
fn remove_unheld<'a>(dir: &Path, held: impl Iterator<Item = &'a String>) -> io::Result<()> {
    let held: HashSet<&str> = held.map(String::as_str).collect();
    for name in names(dir)? {
        let image = ImageType::of_name(&name).is_some() && !held.contains(name.as_str());
        if image || name.ends_with(".tmp") {
            std::fs::remove_file(dir.join(name))?;
        }
    }
    Ok(())
}

fn remove_dir(dir: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn read_image(dir: &Path, name: &str) -> Result<(ImageType, Vec<u8>)> {
    let kind = ImageType::of_name(name).ok_or_else(|| no_image(name))?;
    match std::fs::read(dir.join(name)) {
        Ok(bytes) => Ok((kind, bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Err(no_image(name)),
        Err(e) => Err(disk(e)),
    }
}

/// Reads a JSON file; `None` when there is none.
fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = serde_json::to_vec_pretty(value).map_err(Failure::internal)?;
    replace(path, &text).map_err(disk)
}

/// Writes a temporary file beside `path` and renames it over `path`, so a crash
/// leaves the old file or the new one. The caller holds the lock.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = write_file(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
