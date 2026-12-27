use super::*;

fn p(s: &str) -> PublicUrl {
    PublicUrl::parse(s).unwrap()
}

#[test]
fn feature_table() {
    // (url, rp_id set, secure, passkeys, oidc)
    let cases = [
        ("http://192.168.1.10:8080", false, false, false, false),
        ("http://media.lan", true, false, false, false),
        ("http://localhost:5174", true, true, true, true),
        ("http://app.localhost", true, true, true, true),
        ("http://127.0.0.1:8080", false, true, false, true),
        ("http://[::1]:8080", false, true, false, true),
        ("https://10.0.0.5", false, true, false, true),
    ];
    for (raw, rp, secure, passkeys, oidc) in cases {
        let u = p(raw);
        assert_eq!(u.rp_id().is_some(), rp, "{raw} rp_id");
        assert_eq!(u.is_secure_context(), secure, "{raw} secure");
        assert_eq!(u.features().passkeys, passkeys, "{raw} passkeys");
        assert_eq!(u.features().oidc_provider, oidc, "{raw} oidc");
    }
}

#[test]
fn a_refusal_is_a_sentence_for_the_person_who_typed_it() {
    use crate::config::setting::sentence;
    let wrong = "This is not a valid address:";
    for (raw, want) in [
        (
            "https://films.example.com:99999",
            format!("{wrong} the port number is wrong."),
        ),
        (
            "https://films.example.com:abc",
            format!("{wrong} the port number is wrong."),
        ),
        ("https://", format!("{wrong} the server name is missing.")),
        (
            "https://films example.com",
            format!("{wrong} the server name is wrong."),
        ),
        (
            "films.example.com",
            "This must start with https:// or http://.".to_string(),
        ),
        (
            "ftp://films.example.com",
            "This must start with https:// or http://.".to_string(),
        ),
        (
            "https://me:pw@example.com",
            "This must not contain a user name or password.".to_string(),
        ),
        (
            "https://example.com/?a=1",
            "This must not contain a ? or a #.".to_string(),
        ),
    ] {
        let error = PublicUrl::parse(raw).unwrap_err();
        assert_eq!(sentence(&error.to_string()), want, "{raw}");
    }
    assert_eq!(
        sentence("This cron schedule never runs."),
        "This cron schedule never runs."
    );
}
