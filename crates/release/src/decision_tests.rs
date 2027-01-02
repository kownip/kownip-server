//! Tests of the decision engine, the release profile terms and the ranking,
//! on a list of fake releases. No network, no clock.

use super::Quality::{Bluray1080p, Sdtv, WebDl1080p, WebDl720p, WebRip1080p};
use super::*;

const GB: u64 = 1_073_741_824;

const WEB: &str = "The.Movie.2020.1080p.WEB-DL.DDP5.1.H.264-GRP";
const BLURAY: &str = "The.Movie.2020.1080p.BluRay.x264-GRP";

fn item(q: Quality, allowed: bool) -> Item {
    Item {
        name: None,
        qualities: vec![q],
        allowed,
    }
}

fn custom(name: &str, kind: Kind) -> CustomFormat {
    CustomFormat {
        name: name.into(),
        conditions: vec![Condition {
            name: String::new(),
            kind,
            negate: false,
            required: false,
        }],
        include_in_name: false,
    }
}

/// Everything a context borrows, owned in one place.
struct Fixture {
    profile: Profile,
    formats: FormatSet,
    terms: TermSet,
    limits: Vec<(Quality, SizeLimits)>,
    blocklist: Vec<Blocked>,
    held: Option<Held>,
    propers: Propers,
    preferred_protocol: Option<Protocol>,
    prefer_indexer_flags: bool,
    anime: bool,
    release_limits: ReleaseLimits,
    protocols: Protocols,
}

impl Fixture {
    /// SDTV (not allowed), 720p WEB, a 1080p WEB group, 1080p Blu-ray; the
    /// cutoff is the WEB group. Two custom formats: `hdr` (+30) and `bad` (-100).
    fn new() -> Fixture {
        let hdr = custom(
            "HDR",
            Kind::Title {
                pattern: r"\bHDR\b".into(),
            },
        );
        let bad = custom(
            "Bad group",
            Kind::Group {
                pattern: "^BAD$".into(),
            },
        );
        Fixture {
            profile: Profile {
                name: "HD".into(),
                items: vec![
                    item(Sdtv, false),
                    item(WebDl720p, true),
                    Item {
                        name: Some("WEB 1080p".into()),
                        qualities: vec![WebDl1080p, WebRip1080p],
                        allowed: true,
                    },
                    item(Bluray1080p, true),
                ],
                cutoff: 2,
                upgrade_allowed: true,
                formats: FormatScores::default(),
                scores: vec![
                    FormatScore {
                        format: "hdr".into(),
                        score: 30,
                    },
                    FormatScore {
                        format: "bad".into(),
                        score: -100,
                    },
                ],
                sizes: Vec::new(),
            },
            formats: CompiledFormats::new([("hdr", &hdr), ("bad", &bad)]).for_title(None),
            terms: TermSet::default(),
            limits: Vec::new(),
            release_limits: ReleaseLimits::default(),
            protocols: Protocols::default(),
            blocklist: Vec::new(),
            held: None,
            propers: Propers::default(),
            preferred_protocol: None,
            prefer_indexer_flags: false,
            anime: false,
        }
    }

    fn ctx(&self) -> Context<'_> {
        Context {
            profile: &self.profile,
            formats: &self.formats,
            terms: &self.terms,
            limits: &self.limits,
            release_limits: self.release_limits,
            protocols: self.protocols,
            runtime_minutes: Some(100.0),
            blocklist: &self.blocklist,
            held: self.held,
            propers: self.propers,
            preferred_protocol: self.preferred_protocol,
            prefer_indexer_flags: self.prefer_indexer_flags,
            anime: self.anime,
        }
    }

    fn decide(&self, name: &str) -> Decision {
        decide(&self.ctx(), &Release::new(name, Protocol::Usenet))
    }
}

fn profile_of(name: &str, required: &[&str], ignored: &[&str]) -> ReleaseProfile {
    ReleaseProfile {
        name: name.into(),
        enabled: true,
        required: required.iter().map(|s| s.to_string()).collect(),
        ignored: ignored.iter().map(|s| s.to_string()).collect(),
    }
}

// --- accepted --------------------------------------------------------------------

// --- group 1: parse --------------------------------------------------------------

// --- group 2: content ------------------------------------------------------------

// --- group 3: source, and the limits of every release ----------------------------

/// The WEB release, `age` minutes old and `size` bytes large.
fn aged(protocol: Protocol, age: u64, size: u64) -> Release {
    let mut r = Release::new(WEB, protocol);
    r.age_minutes = Some(age);
    r.size_bytes = Some(size);
    r
}

fn codes(f: &Fixture, release: &Release) -> Vec<RejectionCode> {
    decide(&f.ctx(), release)
        .rejections
        .iter()
        .map(|r| r.code)
        .collect()
}

#[test]
fn the_retention_refuses_old_usenet_posts_only() {
    let mut f = Fixture::new();
    f.release_limits.retention_days = 10;
    let day = 24 * 60;
    let usenet = |age| codes(&f, &aged(Protocol::Usenet, age, GB));
    assert_eq!(usenet(10 * day), Vec::new());
    assert_eq!(usenet(10 * day + 1), vec![RejectionCode::PastRetention]);
    assert_eq!(
        codes(&f, &aged(Protocol::Torrent, 900 * day, GB)),
        Vec::new()
    );
    // A post without a date passes.
    assert_eq!(codes(&f, &Release::new(WEB, Protocol::Usenet)), Vec::new());
}

#[test]
fn the_minimum_age_refuses_new_usenet_posts_only() {
    let mut f = Fixture::new();
    f.release_limits.minimum_age_minutes = 30;
    let usenet = |age| codes(&f, &aged(Protocol::Usenet, age, GB));
    assert_eq!(usenet(29), vec![RejectionCode::BelowMinimumAge]);
    assert_eq!(usenet(30), Vec::new());
    assert_eq!(codes(&f, &aged(Protocol::Torrent, 0, GB)), Vec::new());
    assert_eq!(codes(&f, &Release::new(WEB, Protocol::Usenet)), Vec::new());
}

#[test]
fn the_largest_size_refuses_bigger_releases_of_both_protocols() {
    let mut f = Fixture::new();
    f.release_limits.maximum_size_mb = 2048;
    for protocol in [Protocol::Usenet, Protocol::Torrent] {
        assert_eq!(codes(&f, &aged(protocol, 60, 2 * GB)), Vec::new());
        assert_eq!(
            codes(&f, &aged(protocol, 60, 2 * GB + 1)),
            vec![RejectionCode::AboveSizeLimit]
        );
    }
    // An unknown size passes.
    assert_eq!(codes(&f, &Release::new(WEB, Protocol::Usenet)), Vec::new());
}

#[test]
fn a_protocol_that_is_switched_off_is_refused() {
    let mut f = Fixture::new();
    f.protocols.torrent = false;
    assert_eq!(codes(&f, &aged(Protocol::Usenet, 60, GB)), Vec::new());
    assert_eq!(
        codes(&f, &aged(Protocol::Torrent, 60, GB)),
        vec![RejectionCode::ProtocolNotAllowed]
    );
}

// --- group 4: the file the title has ---------------------------------------------

fn held(quality: Quality) -> Held {
    Held {
        quality,
        ..Held::default()
    }
}

#[test]
fn a_score_that_is_not_higher_names_both_scores() {
    let mut f = Fixture::new();
    f.held = Some(Held {
        format_score: 25,
        ..held(WebDl1080p)
    });
    let d = decide(&f.ctx(), &usenet("The.Movie.2020.1080p.WEB-DL.H.264-GRP"));
    assert_eq!(d.upgrade, Some(Reason::FormatScoreNotHigher));
    assert_eq!(
        d.rejections[0].text,
        "The format score 0 is not higher than the file's 25."
    );
}

// --- every code is reachable -----------------------------------------------------

#[test]
fn every_rejection_code_is_reachable_and_has_text() {
    // One scenario per code: the code a scenario must produce.
    let mut seen = std::collections::HashSet::new();
    let mut run = |setup: &dyn Fn(&mut Fixture), name: &str| {
        let mut f = Fixture::new();
        setup(&mut f);
        for r in f.decide(name).rejections {
            assert!(!r.text.is_empty(), "{:?}", r.code);
            assert!(!r.code.code().is_empty());
            seen.insert(r.code);
        }
    };
    run(&|_| {}, "...");
    run(&|_| {}, "The.Movie.2020.DVD.x264-GRP");
    run(&|_| {}, "The.Movie.2020.1080p.WEB-DL.H.264-BAD");
    run(
        &|f| {
            f.limits = vec![(
                WebDl1080p,
                SizeLimits {
                    min: 1.0,
                    preferred: None,
                    max: Some(2.0),
                },
            )];
        },
        WEB,
    ); // unknown size passes; the next two set the size on the release instead
    run(
        &|f| f.terms = TermSet::new(&[profile_of("r", &["zzz"], &["web-dl"])]),
        WEB,
    );
    run(
        &|f| {
            f.blocklist = vec![Blocked {
                title: WEB.into(),
                info_hash: None,
            }];
        },
        WEB,
    );
    run(&|f| f.held = Some(held(Bluray1080p)), WEB);
    run(
        &|f| {
            f.profile.upgrade_allowed = false;
            f.held = Some(held(WebDl1080p));
        },
        WEB,
    );
    run(
        &|f| {
            f.held = Some(Held {
                revision: Revision {
                    version: 2,
                    real: 0,
                    repack: true,
                },
                ..held(WebDl1080p)
            })
        },
        WEB,
    );
    run(&|f| f.held = Some(held(WebDl1080p)), BLURAY);
    run(&|f| f.held = Some(held(WebDl1080p)), WEB);
    run(
        &|f| {
            f.profile.formats.cutoff = 20;
            f.held = Some(Held {
                format_score: 25,
                ..held(WebDl1080p)
            });
        },
        "The.Movie.2020.1080p.WEB-DL.HDR.H.264-GRP",
    );
    run(
        &|f| {
            f.profile.formats.min_upgrade = 40;
            f.held = Some(held(WebDl1080p));
        },
        "The.Movie.2020.1080p.WEB-DL.HDR.H.264-GRP",
    );
    // The two size codes need a size on the release.
    let mut f = Fixture::new();
    f.limits = vec![(
        WebDl1080p,
        SizeLimits {
            min: 10.0,
            preferred: None,
            max: Some(50.0),
        },
    )];
    for size in [GB / 2, 10 * GB] {
        let mut r = Release::new(WEB, Protocol::Usenet);
        r.size_bytes = Some(size);
        for x in decide(&f.ctx(), &r).rejections {
            seen.insert(x.code);
        }
    }
    // The limits of every release need an age or a size too.
    let mut f = Fixture::new();
    f.release_limits = ReleaseLimits {
        minimum_age_minutes: 30,
        retention_days: 10,
        maximum_size_mb: 1000,
    };
    f.protocols.usenet = false;
    for (age, size) in [(5, GB / 2), (20_000, GB / 2), (60, 10 * GB)] {
        for x in decide(&f.ctx(), &aged(Protocol::Usenet, age, size)).rejections {
            assert!(!x.text.is_empty());
            seen.insert(x.code);
        }
    }
    for code in RejectionCode::all() {
        assert!(seen.contains(&code), "no test reaches {code:?}");
    }
    // Codes are unique and the upgrade codes are the refusing reasons.
    let all = RejectionCode::all();
    let codes: std::collections::HashSet<_> = all.iter().map(|c| c.code()).collect();
    assert_eq!(codes.len(), all.len());
    assert_eq!(
        all.len(),
        12 + Reason::ALL.iter().filter(|r| !r.accepts()).count()
    );
}

// --- release profile terms -------------------------------------------------------

#[test]
fn bad_release_profiles_are_refused_with_a_code_and_text() {
    let bad = |p: ReleaseProfile| CompiledProfile::new(&p).unwrap_err();
    assert_eq!(bad(profile_of(" ", &[], &[])), TermError::EmptyName);
    assert_eq!(
        bad(profile_of("x", &[" "], &[])),
        TermError::EmptyTerm("required", 0)
    );
    assert_eq!(
        bad(profile_of("x", &[], &["ok", "//"])),
        TermError::EmptyTerm("ignored", 1)
    );
    assert!(matches!(
        bad(profile_of("x", &["/(/"], &[])),
        TermError::BadPattern("required", 0, _)
    ));
    assert_eq!(
        bad(profile_of("x", &[], &["/a/g"])),
        TermError::UnknownFlag("ignored", 0, 'g')
    );
    let long = format!("/{}/", "a".repeat(MAX_PATTERN + 1));
    assert!(matches!(
        bad(profile_of("x", &[&long], &[])),
        TermError::BadPattern(..)
    ));
    let many: Vec<String> = (0..=MAX_TERMS).map(|i| format!("t{i}")).collect();
    let too_many = ReleaseProfile {
        name: "x".into(),
        enabled: true,
        required: many,
        ignored: Vec::new(),
    };
    assert_eq!(bad(too_many), TermError::TooManyTerms);
    for e in [
        TermError::EmptyName,
        TermError::TooManyTerms,
        TermError::EmptyTerm("required", 0),
        TermError::BadPattern("required", 0, "x".into()),
        TermError::UnknownFlag("required", 0, 'g'),
    ] {
        assert!(!e.to_string().is_empty());
        assert!(!e.code().is_empty());
    }
    // A stored profile that is not valid is skipped, not fatal.
    let set = TermSet::new(&[
        profile_of("bad", &["/(/"], &[]),
        profile_of("good", &[], &["zzz"]),
    ]);
    assert!(set.check("has zzz").missing.is_empty());
    assert_eq!(set.check("has zzz").ignored.len(), 1);
}

// --- ranking ---------------------------------------------------------------------

/// The names of the accepted releases, best first.
fn ranked(f: &Fixture, releases: &[Release]) -> Vec<String> {
    let ctx = f.ctx();
    let decisions: Vec<Decision> = releases.iter().map(|r| decide(&ctx, r)).collect();
    let items: Vec<Decided<'_>> = releases
        .iter()
        .zip(&decisions)
        .map(|(release, decision)| Decided { release, decision })
        .collect();
    rank(&ctx, &items)
        .into_iter()
        .map(|i| releases[i].name.clone())
        .collect()
}

fn usenet(name: &str) -> Release {
    Release::new(name, Protocol::Usenet)
}

#[test]
fn ranking_prefers_the_size_nearest_the_preferred_size_of_the_profile() {
    let mut f = Fixture::new();
    // Globally 30 MB per minute (3000 MB for 100 minutes) is the target.
    f.limits = vec![(
        WebDl1080p,
        SizeLimits {
            min: 0.0,
            preferred: Some(30.0),
            max: None,
        },
    )];
    let sized = |s: &str, mb: u64| {
        let mut r = usenet(&format!("{WEB}.{s}"));
        r.size_bytes = Some(mb * 1_048_576);
        r
    };
    let name = |s: &str| format!("{WEB}.{s}");
    let releases = [sized("low", 3000), sized("high", 6000)];
    assert_eq!(ranked(&f, &releases), vec![name("low"), name("high")]);
    // The profile's own target is 60 MB per minute: the order turns over.
    f.profile.sizes = vec![QualitySize {
        quality: WebDl1080p,
        limits: SizeLimits {
            min: 0.0,
            preferred: Some(60.0),
            max: None,
        },
    }];
    assert_eq!(ranked(&f, &releases), vec![name("high"), name("low")]);
}

// --- the whole run on a list of fake releases ------------------------------------

#[test]
fn a_list_of_fake_releases_is_decided_and_ranked() {
    let mut f = Fixture::new();
    f.terms = TermSet::new(&[profile_of("No hard subs", &[], &["hardcoded"])]);
    f.held = Some(held(WebDl720p));
    f.blocklist = vec![Blocked {
        title: "The.Movie.2020.1080p.BluRay.x264-BLOCKED".into(),
        info_hash: None,
    }];
    let list = [
        ("The.Movie.2020.1080p.WEB-DL.H.264-GRP", true),
        ("The.Movie.2020.1080p.BluRay.x264-GRP", true),
        ("The.Movie.2020.1080p.BluRay.x264-BLOCKED", false),
        ("The.Movie.2020.720p.WEB-DL.H.264-OTHER", false), // not better than the file
        ("The.Movie.2020.SDTV.XviD-GRP", false),
        ("The.Movie.2020.1080p.WEB-DL.Hardcoded.H.264-GRP", false),
        ("a1b2c3d4e5f6a7b8c9d0e1f2", false),
    ];
    let releases: Vec<Release> = list.iter().map(|(n, _)| usenet(n)).collect();
    let ctx = f.ctx();
    let decisions: Vec<Decision> = releases.iter().map(|r| decide(&ctx, r)).collect();
    for ((name, want), d) in list.iter().zip(&decisions) {
        assert_eq!(d.accepted(), *want, "{name}: {:?}", d.rejections);
    }
    let items: Vec<Decided<'_>> = releases
        .iter()
        .zip(&decisions)
        .map(|(release, decision)| Decided { release, decision })
        .collect();
    assert_eq!(rank(&ctx, &items), vec![1, 0], "Blu-ray, then WEB-DL");
}

#[test]
fn a_name_says_how_many_episodes_it_holds_but_not_for_a_whole_season() {
    let count = |name: &str| Release::new(name, Protocol::Usenet).episode_count;
    assert_eq!(count("The.Movie.2021.1080p.WEB-DL.H.264-GRP"), Some(1));
    assert_eq!(count("Show.S01E01.1080p.WEB-DL.H.264-GRP"), Some(1));
    assert_eq!(count("Show.S01E01E02.1080p.WEB-DL.H.264-GRP"), Some(2));
    assert_eq!(count("Show.S01.1080p.WEB-DL.H.264-GRP"), None);
    assert_eq!(count("Show.S01-S03.1080p.WEB-DL.H.264-GRP"), None);
}
