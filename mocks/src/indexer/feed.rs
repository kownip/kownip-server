//! The documents the mock sends: caps, result feeds, error documents, NZB
//! and torrent files.

use std::fmt::Write as _;

use super::catalogue::MockRelease;
use super::{IndexerTitle, Protocol, TitleKind};

const NEWZNAB_NS: &str = "http://www.newznab.com/DTD/2010/feeds/attributes/";
const TORZNAB_NS: &str = "http://torznab.com/schemas/2015/feed";

/// `text` escaped for XML text and attribute values.
pub(super) fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// A Newznab error document (`<error code=".." description=".."/>`).
pub(super) fn error(code: u32, description: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<error code=\"{code}\" description=\"{}\"/>\n",
        esc(description)
    )
}

/// A top-level Newznab category: its id, name and subcategories.
type Category = (u32, &'static str, &'static [(u32, &'static str)]);

/// The Newznab category names, top level first.
const CATEGORIES: &[Category] = &[
    (
        2000,
        "Movies",
        &[
            (2010, "Foreign"),
            (2020, "Other"),
            (2030, "SD"),
            (2040, "HD"),
            (2045, "UHD"),
            (2050, "BluRay"),
            (2060, "3D"),
        ],
    ),
    (
        5000,
        "TV",
        &[
            (5020, "Foreign"),
            (5030, "SD"),
            (5040, "HD"),
            (5045, "UHD"),
            (5050, "Other"),
            (5060, "Sport"),
            (5070, "Anime"),
            (5080, "Documentary"),
        ],
    ),
];

/// `Movies > HD` for 2040.
fn category_name(id: u32) -> String {
    for (top, name, subs) in CATEGORIES {
        if *top == id {
            return name.to_string();
        }
        if let Some((_, sub)) = subs.iter().find(|(s, _)| *s == id) {
            return format!("{name} > {sub}");
        }
    }
    id.to_string()
}

/// The `t=caps` answer.
pub(super) fn caps(protocol: Protocol, base: &str, page: u32) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<caps>\n");
    let _ = writeln!(
        out,
        "  <server version=\"1.0\" title=\"kownip mock {}\" strapline=\"A stand-in indexer for tests\" url=\"{}/\"/>",
        protocol.path(),
        esc(base)
    );
    let _ = writeln!(out, "  <limits max=\"{page}\" default=\"{page}\"/>");
    if protocol == Protocol::Newznab {
        out.push_str("  <retention days=\"5000\"/>\n");
    }
    out.push_str("  <registration available=\"no\" open=\"no\"/>\n");
    out.push_str("  <searching>\n");
    out.push_str("    <search available=\"yes\" supportedParams=\"q\"/>\n");
    out.push_str(
        "    <tv-search available=\"yes\" supportedParams=\"q,tvdbid,tmdbid,imdbid,season,ep\"/>\n",
    );
    out.push_str("    <movie-search available=\"yes\" supportedParams=\"q,imdbid,tmdbid\"/>\n");
    out.push_str("    <audio-search available=\"no\" supportedParams=\"q\"/>\n");
    out.push_str("    <book-search available=\"no\" supportedParams=\"q\"/>\n");
    out.push_str("  </searching>\n  <categories>\n");
    for (id, name, subs) in CATEGORIES {
        let _ = writeln!(out, "    <category id=\"{id}\" name=\"{name}\">");
        for (sub, sub_name) in *subs {
            let _ = writeln!(out, "      <subcat id=\"{sub}\" name=\"{sub_name}\"/>");
        }
        out.push_str("    </category>\n");
    }
    out.push_str("  </categories>\n</caps>\n");
    out
}

/// `Tue, 14 Nov 2023 22:13:20 +0000`.
pub(super) fn rfc2822(unix: i64) -> String {
    let http = moss_platform::timestamp::http_time(moss_platform::timestamp::Timestamp(
        unix.saturating_mul(1000),
    ));
    http.trim_end_matches(" GMT").to_string() + " +0000"
}

/// How one page of results is written.
pub(super) struct Page<'a> {
    pub protocol: Protocol,
    /// `http://host:port/newznab`.
    pub base: &'a str,
    pub api_key: &'a str,
    pub offset: usize,
    pub total: usize,
    /// Every attribute (`extended=1`, always for Torznab), else only
    /// `category` and `size`, as Newznab servers do.
    pub extended: bool,
}

/// A result feed with `items` (one page of `total`).
pub(super) fn results(page: &Page<'_>, items: &[&MockRelease], titles: &[IndexerTitle]) -> String {
    let (prefix, ns) = match page.protocol {
        Protocol::Newznab => ("newznab", NEWZNAB_NS),
        Protocol::Torznab => ("torznab", TORZNAB_NS),
    };
    let base = esc(page.base);
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\" xmlns:{prefix}=\"{ns}\">"
    );
    out.push_str("<channel>\n");
    let _ = writeln!(
        out,
        "<atom:link href=\"{base}/api\" rel=\"self\" type=\"application/rss+xml\"/>"
    );
    let _ = writeln!(out, "<title>kownip mock {}</title>", page.protocol.path());
    out.push_str("<description>kownip mock indexer feed</description>\n");
    let _ = writeln!(out, "<link>{base}/</link>");
    out.push_str("<language>en-gb</language>\n");
    let _ = writeln!(
        out,
        "<{prefix}:response offset=\"{}\" total=\"{}\"/>",
        page.offset, page.total
    );
    for release in items {
        item(&mut out, page, prefix, release, &titles[release.title]);
    }
    out.push_str("</channel>\n</rss>\n");
    out
}

/// The link to a release's file.
pub(super) fn download_url(page: &Page<'_>, guid: &str) -> String {
    match page.protocol {
        Protocol::Newznab => format!("{}/getnzb/{guid}.nzb?apikey={}", page.base, page.api_key),
        Protocol::Torznab => format!(
            "{}/download/{guid}.torrent?apikey={}",
            page.base, page.api_key
        ),
    }
}

/// The magnet link of a release.
pub(super) fn magnet(base: &str, release: &MockRelease) -> String {
    let name =
        percent_encoding::utf8_percent_encode(&release.name, percent_encoding::NON_ALPHANUMERIC);
    let announce = format!("{base}/announce");
    let tracker =
        percent_encoding::utf8_percent_encode(&announce, percent_encoding::NON_ALPHANUMERIC);
    format!(
        "magnet:?xt=urn:btih:{}&dn={name}&tr={tracker}",
        release.info_hash
    )
}

fn item(
    out: &mut String,
    page: &Page<'_>,
    prefix: &str,
    release: &MockRelease,
    title: &IndexerTitle,
) {
    let link = esc(&download_url(page, &release.guid));
    let date = rfc2822(release.published);
    out.push_str("<item>\n");
    let _ = writeln!(out, "  <title>{}</title>", esc(&release.name));
    let _ = writeln!(
        out,
        "  <guid isPermaLink=\"false\">{}</guid>",
        esc(&release.guid)
    );
    let _ = writeln!(out, "  <link>{link}</link>");
    let _ = writeln!(
        out,
        "  <comments>{}/details/{}#comments</comments>",
        esc(page.base),
        esc(&release.guid)
    );
    let _ = writeln!(out, "  <pubDate>{date}</pubDate>");
    let _ = writeln!(
        out,
        "  <category>{}</category>",
        esc(&category_name(release.category))
    );
    let _ = writeln!(out, "  <description>{}</description>", esc(&release.name));
    let enclosure_type = match page.protocol {
        Protocol::Newznab => "application/x-nzb",
        Protocol::Torznab => {
            let _ = writeln!(out, "  <size>{}</size>", release.size);
            "application/x-bittorrent"
        }
    };
    let _ = writeln!(
        out,
        "  <enclosure url=\"{link}\" length=\"{}\" type=\"{enclosure_type}\"/>",
        release.size
    );

    let mut attrs: Vec<(&str, String)> = vec![
        ("category", release.parent_category().to_string()),
        ("category", release.category.to_string()),
        ("size", release.size.to_string()),
    ];
    if page.extended {
        attrs.push(("guid", release.guid.clone()));
        attrs.push(("files", release.files.len().to_string()));
        attrs.push(("grabs", release.grabs.to_string()));
        if page.protocol == Protocol::Newznab {
            attrs.push(("poster", "kownip-mock <mock@kownip.invalid>".into()));
            attrs.push(("usenetdate", date.clone()));
        }
        if let Some(language) = release.language() {
            attrs.push(("language", language.into()));
        }
        if let Some(imdb) = title
            .imdb_id
            .as_deref()
            .and_then(super::catalogue::imdb_number)
        {
            // Newznab writes the digits without `tt`, seven at least.
            attrs.push(("imdb", format!("{imdb:07}")));
        }
        if let Some(tmdb) = title.tmdb_id {
            attrs.push(("tmdbid", tmdb.to_string()));
        }
        match title.kind {
            TitleKind::Movie => {
                attrs.push(("imdbtitle", title.title.clone()));
                attrs.push(("imdbyear", title.year.to_string()));
            }
            TitleKind::Show => {
                if let Some(tvdb) = title.tvdb_id {
                    attrs.push(("tvdbid", tvdb.to_string()));
                }
                attrs.push(("tvtitle", title.title.clone()));
                if let Some(season) = release.season {
                    attrs.push(("season", format!("S{season:02}")));
                }
                if let Some(episode) = release.episode {
                    attrs.push(("episode", format!("E{episode:02}")));
                }
            }
        }
    }
    if page.protocol == Protocol::Torznab {
        attrs.push(("seeders", release.seeders.to_string()));
        attrs.push(("leechers", release.leechers.to_string()));
        attrs.push(("peers", (release.seeders + release.leechers).to_string()));
        attrs.push(("infohash", release.info_hash.clone()));
        attrs.push(("magneturl", magnet(page.base, release)));
        attrs.push(("downloadvolumefactor", "1".into()));
        attrs.push(("uploadvolumefactor", "1".into()));
        attrs.push(("minimumratio", "1".into()));
        attrs.push(("minimumseedtime", "172800".into()));
    }
    for (name, value) in attrs {
        let _ = writeln!(
            out,
            "  <{prefix}:attr name=\"{name}\" value=\"{}\"/>",
            esc(&value)
        );
    }
    out.push_str("</item>\n");
}

/// The NZB of a release: valid, small (two segments a file, whatever the
/// size), with the release name in `<head><meta type="name">` so a mock
/// download client can tell which release it was given.
pub(super) fn nzb(release: &MockRelease) -> String {
    let group = match release.kind {
        TitleKind::Movie => "alt.binaries.moovee",
        TitleKind::Show => "alt.binaries.teevee",
    };
    let mut files = release.files.clone();
    files.push((format!("{}.par2", release.name), 40_000));
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE nzb PUBLIC \"-//newzBin//DTD NZB 1.1//EN\" \"http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd\">\n\
         <nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\">\n <head>\n",
    );
    let _ = writeln!(
        out,
        "  <meta type=\"name\">{}</meta>\n  <meta type=\"category\">{}</meta>\n </head>",
        esc(&release.name),
        esc(&category_name(release.category))
    );
    let count = files.len();
    for (n, (file, bytes)) in files.iter().enumerate() {
        let segment = (*bytes / 2).clamp(1, 716_800);
        let _ = writeln!(
            out,
            " <file poster=\"kownip-mock &lt;mock@kownip.invalid&gt;\" date=\"{}\" subject=\"{} [{}/{count}] - &quot;{}&quot; yEnc (1/2)\">",
            release.published,
            esc(&release.name),
            n + 1,
            esc(file)
        );
        let _ = writeln!(
            out,
            "  <groups>\n   <group>{group}</group>\n  </groups>\n  <segments>"
        );
        for part in 1..=2 {
            let _ = writeln!(
                out,
                "   <segment bytes=\"{segment}\" number=\"{part}\">{}.{n}.{part}@kownip.mock</segment>",
                esc(&release.guid)
            );
        }
        out.push_str("  </segments>\n </file>\n");
    }
    out.push_str("</nzb>\n");
    out
}

/// Bencodes a byte string.
fn bytes(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(value.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(value);
}

fn int(out: &mut Vec<u8>, value: u64) {
    out.push(b'i');
    out.extend_from_slice(value.to_string().as_bytes());
    out.push(b'e');
}

/// The bencoded `info` dictionary of a release's torrent: a folder named
/// for the release with its files. Its SHA-1 is the info hash.
pub(super) fn torrent_info(release: &MockRelease) -> Vec<u8> {
    let (piece_length, pieces) = release.pieces();
    let mut out = Vec::new();
    // Keys in sorted order: files, name, piece length, pieces.
    out.push(b'd');
    bytes(&mut out, b"files");
    out.push(b'l');
    for (name, length) in &release.files {
        out.push(b'd');
        bytes(&mut out, b"length");
        int(&mut out, *length);
        bytes(&mut out, b"path");
        out.push(b'l');
        bytes(&mut out, name.as_bytes());
        out.push(b'e');
        out.push(b'e');
    }
    out.push(b'e');
    bytes(&mut out, b"name");
    bytes(&mut out, release.name.as_bytes());
    bytes(&mut out, b"piece length");
    int(&mut out, piece_length);
    bytes(&mut out, b"pieces");
    bytes(&mut out, &pieces);
    out.push(b'e');
    out
}

/// The `.torrent` file of a release, its tracker on the mock.
pub(super) fn torrent(base: &str, release: &MockRelease) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(b'd');
    bytes(&mut out, b"announce");
    bytes(&mut out, format!("{base}/announce").as_bytes());
    bytes(&mut out, b"created by");
    bytes(&mut out, b"kownip-mocks");
    bytes(&mut out, b"creation date");
    int(&mut out, u64::try_from(release.published).unwrap_or(0));
    bytes(&mut out, b"info");
    out.extend_from_slice(&torrent_info(release));
    out.push(b'e');
    out
}

/// A malformed answer of kind `n` (0 to 2) in place of `good`: cut off
/// half way, an HTML error page with HTTP 200, or a bare `&` in the text.
pub(super) fn malformed(good: &str, n: u64) -> String {
    match n {
        0 => {
            let mut half = good.len() / 2;
            while !good.is_char_boundary(half) {
                half -= 1;
            }
            good[..half].to_string()
        }
        1 => "<!DOCTYPE html>\n<html><head><title>502 Bad Gateway</title></head>\
              <body><h1>Bad Gateway</h1></body></html>\n"
            .into(),
        _ => good.replacen("</", " & </", 1),
    }
}
