//! What a found server says about itself.

/// The longest name an answer carries, in bytes. A TXT entry holds 255 with
/// its key, and a question of 512 bytes must be longer than its answer.
const NAME_MAX: usize = 200;

/// The server, as every answer names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The server id: 32 lower-case hex characters.
    pub id: String,
    /// The server's name without control characters; empty when it has none.
    pub name: String,
    /// The port an app connects to.
    pub port: u16,
    /// Whether that port speaks HTTPS.
    pub https: bool,
}

impl Identity {
    /// The server `id`, whose name is cleaned and cut to fit an answer.
    pub fn new(id: &str, name: &str, port: u16, https: bool) -> Identity {
        let mut clean = String::new();
        for c in name.trim().chars().filter(|c| !c.is_control()) {
            if clean.len() + c.len_utf8() > NAME_MAX {
                break;
            }
            clean.push(c);
        }
        Identity {
            id: id.to_string(),
            name: clean,
            port,
            https,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_cleaned_and_cut_between_characters() {
        let name = |text: &str| Identity::new("id", text, 1, false).name;
        assert_eq!(name(" Living\nroom\u{0} "), "Livingroom");
        assert_eq!(name(""), "");
        assert_eq!(name(&"é".repeat(300)), "é".repeat(100));
        assert_eq!(name(&format!("a{}", "é".repeat(300))).len(), 199);
    }
}
