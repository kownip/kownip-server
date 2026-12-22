//! What the mock reads from an NZB: the job name its head gives and the
//! size its segments add up to.

/// The parts of an NZB the mock uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Nzb {
    /// `<meta type="name">`, when the head has one.
    pub name: Option<String>,
    /// The sum of the segments' `bytes`; `None` when no segment says.
    pub size: Option<u64>,
}

/// Reads an NZB. An error says why it is not one (as SABnzbd refuses a
/// file that is no NZB).
pub(crate) fn read(bytes: &[u8]) -> Result<Nzb, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "the NZB is not UTF-8 text".to_string())?;
    // Most NZBs, the mock indexer's too, start with the NZB 1.1 DOCTYPE,
    // which SABnzbd reads; roxmltree refuses a DTD unless asked.
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options)
        .map_err(|e| format!("the NZB is not XML: {e}"))?;
    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("nzb") {
        return Err("the file is not an NZB".into());
    }
    let mut nzb = Nzb::default();
    let mut files = 0;
    for node in root.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "meta" if node.attribute("type") == Some("name") => {
                if let Some(t) = node.text().map(str::trim).filter(|t| !t.is_empty()) {
                    nzb.name.get_or_insert_with(|| t.to_string());
                }
            }
            "file" => files += 1,
            "segment" => {
                if let Some(b) = node
                    .attribute("bytes")
                    .and_then(|b| b.trim().parse::<u64>().ok())
                {
                    *nzb.size.get_or_insert(0) += b;
                }
            }
            _ => {}
        }
    }
    if files == 0 {
        return Err("the NZB lists no files".into());
    }
    Ok(nzb)
}

/// The file name in a URL's path, decoded, without `.nzb`; `None` when the
/// path ends in `/`.
pub(crate) fn name_of_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    let last = path.split_once('/')?.1.rsplit('/').next()?;
    let last = percent_encoding::percent_decode_str(last)
        .decode_utf8_lossy()
        .into_owned();
    without_nzb(&last)
}

/// `name` without a `.nzb` ending; `None` when nothing is left.
pub(crate) fn without_nzb(name: &str) -> Option<String> {
    let name = name.trim();
    let stem = match name.len().checked_sub(4) {
        Some(i) if name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(".nzb") => &name[..i],
        _ => name,
    };
    (!stem.is_empty()).then(|| stem.to_string())
}

/// The `filename` of a `Content-Disposition` header.
pub(crate) fn disposition_name(header: &str) -> Option<String> {
    header.split(';').map(str::trim).find_map(|part| {
        let value = part.strip_prefix("filename=")?;
        without_nzb(value.trim_matches('"'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_name_and_the_size() {
        let nzb = br#"<?xml version="1.0" encoding="UTF-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
 <head><meta type="title">T</meta><meta type="name">Big.Buck.Bunny.2008.1080p-MOCK</meta></head>
 <file poster="p" date="1" subject="s"><groups><group>a.b</group></groups>
  <segments><segment bytes="1000" number="1">a@b</segment><segment bytes="500" number="2">c@d</segment></segments>
 </file>
</nzb>"#;
        let read = read(nzb).unwrap();
        assert_eq!(read.name.as_deref(), Some("Big.Buck.Bunny.2008.1080p-MOCK"));
        assert_eq!(read.size, Some(1500));
    }

    #[test]
    fn reads_an_nzb_with_its_doctype() {
        let nzb = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
 <head><meta type="name">Sintel.2010.720p-MOCK</meta></head>
 <file poster="p" date="1" subject="s"><groups><group>a.b</group></groups>
  <segments><segment bytes="42" number="1">a@b</segment></segments>
 </file>
</nzb>"#;
        let read = read(nzb).unwrap();
        assert_eq!(read.name.as_deref(), Some("Sintel.2010.720p-MOCK"));
        assert_eq!(read.size, Some(42));
    }

    #[test]
    fn refuses_what_is_no_nzb() {
        assert!(read(b"<html/>").is_err());
        assert!(read(b"not xml").is_err());
        assert!(read(b"<nzb></nzb>").is_err(), "no files");
    }

    #[test]
    fn names_from_urls_and_headers() {
        assert_eq!(
            name_of_url("http://127.0.0.1:1/getnzb/Some%20Film.2010.nzb?apikey=x").as_deref(),
            Some("Some Film.2010")
        );
        assert_eq!(name_of_url("http://127.0.0.1:1/"), None);
        assert_eq!(
            disposition_name(r#"attachment; filename="Film.2010.NZB""#).as_deref(),
            Some("Film.2010")
        );
    }
}
