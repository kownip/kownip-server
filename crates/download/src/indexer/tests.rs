use super::*;
use moss_platform::secrets::Secret;
use moss_release::Protocol;

const CAPS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<caps>
  <server version="1.0" title="Example Indexer" />
  <limits max="200" default="75" />
  <searching>
    <search available="yes" supportedParams="q" />
    <tv-search available="yes" supportedParams="q,tvdbid,season,ep" />
    <movie-search available="yes" supportedParams="q, imdbid ,TMDBID" />
    <audio-search available="no" supportedParams="q" />
  </searching>
  <categories>
    <category id="2000" name="Movies">
      <subcat id="2040" name="HD" />
      <subcat id="2045" name="UHD" />
    </category>
    <category id="5000" name="TV">
      <subcat id="5040" name="HD" />
    </category>
    <category id="junk" name="Broken" />
  </categories>
</caps>"#;

const NEWZNAB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
<channel>
  <title>example</title>
  <newznab:response offset="0" total="3" />
  <item>
    <title>The.Movie.2021.1080p.WEB-DL.DDP5.1.H.264-GRP</title>
    <guid isPermaLink="true">https://indexer.example/details/abc123</guid>
    <link>https://indexer.example/getnzb/abc123.nzb&amp;i=1&amp;r=key</link>
    <comments>https://indexer.example/details/abc123#comments</comments>
    <pubDate>Tue, 14 Nov 2023 22:13:20 +0000</pubDate>
    <category>Movies &gt; HD</category>
    <enclosure url="https://indexer.example/getnzb/abc123.nzb&amp;i=1&amp;r=key" length="4294967296" type="application/x-nzb" />
    <newznab:attr name="category" value="2000" />
    <newznab:attr name="category" value="2040" />
    <newznab:attr name="size" value="4294967296" />
    <newznab:attr name="grabs" value="17" />
    <newznab:attr name="imdb" value="0133093" />
    <newznab:attr name="tmdbid" value="603" />
  </item>
  <item>
    <title>No.Link.Item</title>
    <guid>nolink</guid>
  </item>
  <item>
    <title>   </title>
    <link>https://indexer.example/getnzb/untitled.nzb</link>
  </item>
  <item>
    <title>The.Show.S01E02.720p.HDTV.x264-GRP</title>
    <link>https://indexer.example/getnzb/def456.nzb</link>
    <size>1073741824</size>
    <newznab:attr name="tvdbid" value="81189" />
  </item>
</channel>
</rss>"#;

const TORZNAB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed">
<channel>
  <item>
    <title>The.Movie.2021.2160p.UHD.BluRay.x265-GRP</title>
    <guid>https://tracker.example/t/1</guid>
    <link>https://tracker.example/dl/1.torrent</link>
    <pubDate>Tue, 14 Nov 2023 22:13:20 GMT</pubDate>
    <enclosure url="https://tracker.example/dl/1.torrent" length="0" type="application/x-bittorrent" />
    <torznab:attr name="size" value="60000000000" />
    <torznab:attr name="seeders" value="12" />
    <torznab:attr name="leechers" value="3" />
    <torznab:attr name="infohash" value="ABCDEF0123456789ABCDEF0123456789ABCDEF01" />
    <torznab:attr name="downloadvolumefactor" value="0" />
    <torznab:attr name="uploadvolumefactor" value="2" />
    <torznab:attr name="tag" value="internal" />
    <torznab:attr name="imdbid" value="tt0133093" />
  </item>
  <item>
    <title>Magnet.Only.2020.1080p.WEB-DL-GRP</title>
    <torznab:attr name="magneturl" value="magnet:?xt=urn:btih:0123456789abcdef0123456789ABCDEF01234567&amp;dn=x" />
    <torznab:attr name="seeders" value="4" />
    <torznab:attr name="peers" value="9" />
    <torznab:attr name="downloadvolumefactor" value="0.5" />
  </item>
</channel>
</rss>"#;

#[test]
fn page_url_keeps_only_http_and_https() {
    assert_eq!(
        page_url("https://indexer.example/details/abc123#comments").as_deref(),
        Some("https://indexer.example/details/abc123#comments")
    );
    assert_eq!(
        page_url("  HTTP://Indexer.Example/details/1 ").as_deref(),
        Some("http://indexer.example/details/1")
    );
    for raw in [
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        " javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox",
        "ftp://indexer.example/x",
        "//indexer.example/details/1",
        "/details/1",
        "details",
        "",
    ] {
        assert_eq!(page_url(raw), None, "{raw:?}");
    }
}

#[test]
fn the_password_in_a_title_is_not_shown_and_the_nzb_name_gives_it() {
    let xml = NEWZNAB.replace(
        "<title>The.Movie.2021.1080p.WEB-DL.DDP5.1.H.264-GRP</title>",
        "<title>The.Movie.2021{{secret}}</title>",
    );
    assert_eq!(parse_results(&xml).unwrap()[0].title, "The.Movie.2021");

    let named = |disposition: &str, title: &str| {
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CONTENT_DISPOSITION,
            disposition.parse().unwrap(),
        );
        super::nzb_password(&headers, title)
    };
    let quoted = "attachment; filename=\"The.Movie.2021{{se cret}}.nzb\"";
    assert_eq!(named(quoted, "The.Movie").as_deref(), Some("se cret"));
    let encoded = "attachment; filename*=UTF-8''The.Movie%7B%7Bs%C3%A9cret%7D%7D.nzb";
    assert_eq!(named(encoded, "The.Movie").as_deref(), Some("s\u{e9}cret"));
    let plain = "attachment; filename=\"The.Movie.nzb\"";
    assert_eq!(named(plain, "The.Movie"), None);
    assert_eq!(named(plain, "The.Movie{{t}}").as_deref(), Some("t"));
}

#[test]
fn a_feed_item_keeps_only_a_web_page_as_its_info_url() {
    let items = parse_results(NEWZNAB).unwrap();
    assert_eq!(
        items[0].info_url.as_deref(),
        Some("https://indexer.example/details/abc123#comments")
    );
    let hostile = NEWZNAB.replace(
        "<comments>https://indexer.example/details/abc123#comments</comments>",
        "<comments>javascript:alert(document.cookie)</comments>",
    );
    let items = parse_results(&hostile).unwrap();
    assert_eq!(items[0].info_url, None);
}

#[test]
fn an_error_document_is_an_indexer_error() {
    let err = parse_results(r#"<error code="100" description="Incorrect user credentials"/>"#)
        .unwrap_err();
    assert_eq!(
        err,
        ParseError::Indexer {
            code: 100,
            description: "Incorrect user credentials".into()
        }
    );
    assert!(err.is_auth());
    let err = parse_caps(r#"<error code="300" description="Missing parameter"/>"#).unwrap_err();
    assert!(!err.is_auth());
    for code in [101, 102] {
        let err = parse_results(&format!(r#"<error code="{code}" description="x"/>"#)).unwrap_err();
        assert!(err.is_auth(), "code {code}");
    }
    let err = parse_results(r#"<error code="109" description="Invalid User Agent"/>"#).unwrap_err();
    assert!(!err.is_auth());
    assert_eq!(
        FetchError::from(err).to_string(),
        "indexer: error 109: Invalid User Agent"
    );
}

#[test]
fn an_item_becomes_a_release() {
    let items = parse_results(NEWZNAB).unwrap();
    let now = Timestamp(1_700_000_000_000 + 90 * 60_000);
    let r = items[0].to_release(Protocol::Usenet, 3, now);
    assert_eq!(r.name, items[0].title);
    assert_eq!(r.size_bytes, Some(4_294_967_296));
    assert_eq!(r.indexer_priority, 3);
    assert_eq!(r.age_minutes, Some(90));
    assert_eq!(r.seeders, None);

    let items = parse_results(TORZNAB).unwrap();
    let r = items[0].to_release(Protocol::Torrent, 25, now);
    assert_eq!(r.seeders, Some(12));
    assert_eq!(r.peers, Some(15));
    assert_eq!(r.age_minutes, None, "torrents are not aged");
    assert_eq!(r.flags, ["internal", "freeleech", "doubleupload"]);
    assert_eq!(
        r.info_hash.as_deref(),
        Some("abcdef0123456789abcdef0123456789abcdef01")
    );
}

fn feed() -> Feed {
    Feed {
        base_url: "https://indexer.example/".into(),
        api_path: "api".into(),
        api_key: Secret::new("k3y"),
        categories: vec![2000, 2040],
        extra_query: None,
        // The tests point the base URL at a stub on loopback.
        base_local: true,
    }
}

#[test]
fn an_episode_search_sends_season_and_episode() {
    let caps = parse_caps(CAPS).unwrap();
    let query = Query::Episode {
        title: "The Show".into(),
        tvdb_id: Some(81189),
        tmdb_id: Some(1396),
        imdb_id: Some("tt0903747".into()),
        season: Some(1),
        episode: Some(2),
        absolute: None,
    };
    let url = search_url(&feed(), &caps, &query, 0).unwrap();
    assert!(
        url.starts_with("https://indexer.example/api?t=tvsearch&tvdbid=81189&season=1&ep=2&"),
        "only tvdbid is supported: {url}"
    );

    let mut text_only = caps.clone();
    text_only.tv_search.available = false;
    let url = search_url(&feed(), &text_only, &query, 0).unwrap();
    assert!(url.contains("t=search&q=The%20Show%20S01E02&"), "{url}");

    let season = Query::Episode {
        title: "The Show".into(),
        tvdb_id: None,
        tmdb_id: None,
        imdb_id: None,
        season: Some(3),
        episode: None,
        absolute: None,
    };
    let url = search_url(&feed(), &caps, &season, 0).unwrap();
    assert!(url.contains("t=tvsearch&q=The%20Show&season=3&"), "{url}");

    // An anime episode's text search names the absolute number.
    let anime = Query::Episode {
        title: "The Show".into(),
        tvdb_id: None,
        tmdb_id: None,
        imdb_id: None,
        season: Some(1),
        episode: Some(5),
        absolute: Some(5),
    };
    let url = search_url(&feed(), &text_only, &anime, 0).unwrap();
    assert!(url.contains("t=search&q=The%20Show%2005&"), "{url}");
}

#[test]
fn url_details() {
    let mut f = feed();
    f.api_key = Secret::default();
    f.categories.clear();
    f.api_path = String::new();
    f.extra_query = Some("&attrs=poster".into());
    let url = search_url(&f, &Caps::default(), &Query::Recent, 0).unwrap();
    assert_eq!(
        url,
        "https://indexer.example/api?t=search&extended=1&limit=100&attrs=poster"
    );

    let caps = parse_caps(CAPS).unwrap();
    let url = search_url(&f, &caps, &Query::Text("a&b=c ü".into()), 0).unwrap();
    assert!(url.contains("q=a%26b%3Dc%20%C3%BC"), "{url}");

    for bad in [
        "indexer.example",
        "ftp://x",
        "https://",
        "https://x/?a=1",
        "http://a b",
    ] {
        f.base_url = bad.into();
        assert_eq!(
            search_url(&f, &caps, &Query::Caps, 0),
            Err(UrlError::BadBaseUrl),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn indexer_calls_send_the_kownip_user_agent() {
    let server = kownip_mocks::http::FakeHttp::start(|_| {
        kownip_mocks::http::ok(r#"<error code="109" description="Invalid User Agent"/>"#)
    })
    .await;
    let feed = Feed {
        base_url: server.url(),
        ..feed()
    };
    let err = fetch_caps(&crate::indexer::Outbound::new(), &feed)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "indexer: error 109: Invalid User Agent");
    let seen = server.seen();
    assert_eq!(
        seen[0]
            .headers
            .get("user-agent")
            .and_then(|v| v.to_str().ok()),
        Some(moss_platform::USER_AGENT)
    );
    assert!(moss_platform::USER_AGENT.starts_with("kownip/"));
}

/// A result feed of `n` items numbered from `from`.
fn page_of(from: usize, n: usize) -> String {
    page_with_total(from, n, None)
}

/// As [`page_of`], with `<newznab:response>` giving `total` when set.
fn page_with_total(from: usize, n: usize, total: Option<usize>) -> String {
    let items: String = (from..from + n)
        .map(|i| {
            format!(
                "<item><title>Release.{i}.1080p-GRP</title><guid>g{i}</guid>\
                 <link>https://indexer.example/get/{i}</link></item>"
            )
        })
        .collect();
    let response = total
        .map(|t| format!(r#"<newznab:response offset="{from}" total="{t}"/>"#))
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0"?><rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel>{response}{items}</channel></rss>"#
    )
}

/// An indexer with `total` results that serves at most `per_page` a page,
/// whatever limit moss asks for.
async fn paged_indexer(total: usize, per_page: usize) -> kownip_mocks::http::FakeHttp {
    paged_indexer_with(total, per_page, false).await
}

/// As [`paged_indexer`]; with `tell`, each page says the total.
async fn paged_indexer_with(
    total: usize,
    per_page: usize,
    tell: bool,
) -> kownip_mocks::http::FakeHttp {
    kownip_mocks::http::FakeHttp::start(move |seen| {
        let offset: usize = seen.q("offset").parse().unwrap_or(0);
        let n = total.saturating_sub(offset).min(per_page);
        kownip_mocks::http::ok(page_with_total(offset, n, tell.then_some(total)))
    })
    .await
}

fn text_caps(limit_max: Option<u32>) -> Caps {
    Caps {
        limit_max,
        search: SearchMode {
            available: true,
            params: vec!["q".into()],
        },
        ..Caps::default()
    }
}

async fn read_pages(
    server: &kownip_mocks::http::FakeHttp,
    caps: &Caps,
    pages: u32,
) -> (Vec<IndexerRelease>, u32) {
    let feed = Feed {
        base_url: server.url(),
        ..feed()
    };
    let mut calls = 0;
    let items = fetch_results(
        &crate::indexer::Outbound::new(),
        &feed,
        caps,
        &Query::Text("release".into()),
        pages,
        &mut calls,
    )
    .await
    .unwrap();
    (items, calls)
}

fn offsets(server: &kownip_mocks::http::FakeHttp) -> Vec<String> {
    server
        .seen()
        .iter()
        .map(|s| s.q("offset").to_string())
        .collect()
}

#[tokio::test]
async fn without_a_caps_limit_paging_goes_on_while_pages_are_full() {
    // 50 a page although moss asks for 100, and no total: page 2 and 3 are
    // read, and the short third page ends it.
    let server = paged_indexer(120, 50).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 5).await;
    assert_eq!(calls, 3);
    assert_eq!(offsets(&server), ["", "50", "100"]);
    assert_eq!(items.len(), 120);
    let guids: std::collections::HashSet<&str> = items.iter().map(|i| i.guid.as_str()).collect();
    assert_eq!(guids.len(), 120, "no result twice");
}

#[tokio::test]
async fn the_total_an_indexer_gives_ends_paging_exactly() {
    // 37 results, and the answer says so: one request.
    let server = paged_indexer_with(37, 50, true).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 5).await;
    assert_eq!((items.len(), calls), (37, 1));
    // 120 at 50 a page: three requests, the last one short.
    let server = paged_indexer_with(120, 50, true).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 5).await;
    assert_eq!((items.len(), calls), (120, 3));
    // 100 at 50 a page: two requests, not a third (empty) one.
    let server = paged_indexer_with(100, 50, true).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 5).await;
    assert_eq!((items.len(), calls), (100, 2));
}

#[test]
fn the_total_is_read_from_the_response_element() {
    assert_eq!(parse_total(&page_with_total(0, 2, Some(37))), Some(37));
    assert_eq!(parse_total(&page_of(0, 2)), None);
    assert_eq!(parse_total("not xml"), None);
}

#[tokio::test]
async fn an_empty_page_ends_paging() {
    let server = paged_indexer(100, 50).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 5).await;
    assert_eq!(items.len(), 100);
    assert_eq!(calls, 3, "the third page is empty");
}

#[tokio::test]
async fn paging_stays_within_the_page_budget() {
    let server = paged_indexer(500, 50).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 2).await;
    assert_eq!(calls, 2);
    assert_eq!(items.len(), 100);
}

#[tokio::test]
async fn a_caps_limit_is_the_full_page() {
    // The caps say 40 a page: 40 is full, the next 40 too, 20 is short.
    let server = paged_indexer(100, 40).await;
    let (items, calls) = read_pages(&server, &text_caps(Some(40)), 5).await;
    assert_eq!(calls, 3);
    assert_eq!(offsets(&server), ["", "40", "80"]);
    assert!(server.seen().iter().all(|s| s.q("limit") == "40"));
    assert_eq!(items.len(), 100);
    // A page shorter than the caps limit ends paging at once.
    let server = paged_indexer(100, 30).await;
    let (items, calls) = read_pages(&server, &text_caps(Some(40)), 5).await;
    assert_eq!((items.len(), calls), (30, 1));
}

#[tokio::test]
async fn an_indexer_that_ignores_the_offset_is_read_once() {
    // The same 50 for every offset: the second page adds nothing new.
    let server =
        kownip_mocks::http::FakeHttp::start(|_| kownip_mocks::http::ok(page_of(0, 50))).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 5).await;
    assert_eq!(calls, 2);
    assert_eq!(items.len(), 50, "each result once");
}

#[tokio::test]
async fn results_without_a_guid_are_kept_once_by_their_link() {
    // No guids, and the offset is ignored: the links tell the repeats.
    let page = || {
        let items: String = (0..50)
            .map(|i| {
                format!(
                    "<item><title>Release.{i}.1080p-GRP</title>\
                     <link>https://indexer.example/get/{i}</link></item>"
                )
            })
            .collect();
        format!(r#"<?xml version="1.0"?><rss version="2.0"><channel>{items}</channel></rss>"#)
    };
    let server = kownip_mocks::http::FakeHttp::start(move |_| kownip_mocks::http::ok(page())).await;
    let (items, calls) = read_pages(&server, &text_caps(None), 5).await;
    assert_eq!(calls, 2, "the second page adds nothing new");
    assert_eq!(items.len(), 50, "each result once");
    assert!(items
        .iter()
        .all(|i| Some(&i.guid) == i.download_url.as_ref()));
}

#[tokio::test]
async fn an_endless_answer_is_too_large_not_buffered() {
    // A chunked body that never ends: the read stops at the limit.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new().fallback(|| async {
        let chunk = bytes::Bytes::from(vec![b'<'; 256 * 1024]);
        axum::body::Body::from_stream(futures_util::stream::repeat_with(move || {
            Ok::<_, std::convert::Infallible>(chunk.clone())
        }))
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let feed = Feed {
        base_url: format!("http://127.0.0.1:{port}"),
        ..feed()
    };
    let err = fetch_caps(&crate::indexer::Outbound::new(), &feed)
        .await
        .unwrap_err();
    assert!(matches!(err, FetchError::TooLarge), "{err:?}");
}

#[test]
fn the_languages_an_indexer_gives_have_the_names_custom_formats_use() {
    let item = |inner: &str| {
        let text = format!(
            r#"<rss xmlns:newznab="x"><channel><language>en-gb</language><item><title>Some.Release</title>
            <link>https://feed.example/1</link>{inner}</item></channel></rss>"#
        );
        parse_results(&text).unwrap().remove(0)
    };
    let attr = |value: &str| format!(r#"<newznab:attr name="language" value="{value}"/>"#);
    for (inner, want) in [
        (attr("French"), vec!["French"]),
        (attr("English, German"), vec!["English", "German"]),
        (
            attr("fr") + &attr("ger") + &attr("French"),
            vec!["French", "German"],
        ),
        (
            "<language>pt-BR</language>".into(),
            vec!["Portuguese (Brazil)"],
        ),
        // One that nobody knows says nothing. The language of the channel is
        // not the one of a release.
        (attr("Klingon, , N/A"), vec![]),
        (String::new(), vec![]),
    ] {
        let found = item(&inner);
        assert_eq!(found.languages, want, "{inner}");
        let release = found.to_release(Protocol::Usenet, 1, Timestamp(0));
        assert_eq!(release.languages, want);
    }
}
