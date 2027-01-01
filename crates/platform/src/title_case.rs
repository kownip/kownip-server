//! How kownip writes its own titles: the name of a setting, a page or a row.

const SMALL: [&str; 12] = [
    "a", "an", "and", "at", "for", "in", "of", "on", "or", "per", "the", "to",
];
/// Names that start with a small letter.
const NAMES: [&str; 6] = [
    "kownip",
    "moss",
    "qbittorrent",
    "rtorrent",
    "nzbdav",
    "ffmpeg",
];

/// `text` in title case: every word starts with a capital except short joining
/// words. A word with a capital inside it ("iPhone"), one that starts with
/// something else than a small letter ("(GB)") and a name with a small letter
/// ("kownip") are left alone. The web app (`titleCase.ts`) and the phone apps
/// have the same rule.
///
/// A title is written this way in the source, and a test next to each list of
/// titles compares it with this. Never for a name that a person gave.
pub fn title_case(text: &str) -> String {
    let word = |(at, word): (usize, &str)| {
        let bare = word.trim_end_matches(|c: char| !c.is_alphanumeric());
        let bare = bare.strip_suffix("'s").unwrap_or(bare);
        let first = word.chars().next().filter(char::is_ascii_lowercase);
        let stays = (at > 0 && SMALL.contains(&word))
            || NAMES.contains(&bare)
            || word.contains(|c: char| c.is_ascii_uppercase())
            || bare.contains(['.', '/', '_']);
        match first {
            Some(first) if !stays => format!("{}{}", first.to_ascii_uppercase(), &word[1..]),
            _ => word.to_string(),
        }
    };
    let words: Vec<String> = text.split(' ').enumerate().map(word).collect();
    words.join(" ")
}

/// Panics when one of `titles` is not in title case, and says how to write it.
#[track_caller]
pub fn assert_title_case<'a>(titles: impl IntoIterator<Item = &'a str>) {
    let wrong: Vec<String> = titles
        .into_iter()
        .filter(|title| title_case(title) != *title)
        .map(|title| format!("{title:?} is {:?}", title_case(title)))
        .collect();
    assert!(
        wrong.is_empty(),
        "a title is written in Title Case: {}",
        wrong.join(", ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_have_capitals_but_for_joining_words() {
        for (text, title) in [
            ("Trusted proxies", "Trusted Proxies"),
            ("Mount the library at", "Mount the Library at"),
            ("the last day", "The Last Day"),
            ("Size limit (GB) for iPhone", "Size Limit (GB) for iPhone"),
            ("What kownip found", "What kownip Found"),
            ("Path to moss.log", "Path to moss.log"),
        ] {
            assert_eq!(title_case(text), title);
        }
    }

    #[test]
    #[should_panic(expected = "\"Top rated\" is \"Top Rated\"")]
    fn a_wrong_title_is_named() {
        assert_title_case(["Just Added", "Top rated"]);
    }
}
