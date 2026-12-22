use super::*;

fn url(s: &str) -> Option<Destination> {
    Destination::of_url(s)
}

#[test]
fn a_path_or_a_default_port_is_the_same_destination() {
    assert_eq!(
        url("https://id.example.com"),
        url("https://ID.example.com:443/realms/home")
    );
    assert_eq!(
        url("http://10.0.0.2:8080/a"),
        url("http://10.0.0.2:8080/b/c")
    );
}

#[test]
fn another_scheme_host_or_port_is_another_destination() {
    let home = url("https://id.example.com");
    assert_ne!(home, url("http://id.example.com"));
    assert_ne!(home, url("https://other.example.com"));
    assert_ne!(home, url("https://id.example.com:8443"));
}

#[test]
fn the_host_is_the_one_an_http_client_reaches() {
    // A user name in front of the host does not make it the user's host.
    assert_eq!(
        url("https://id.example.com@evil.example"),
        url("https://evil.example")
    );
    assert_eq!(url("not a url"), None);
}

#[test]
fn a_host_and_port_read_as_a_url_host() {
    assert_eq!(
        Destination::new("nntps", "News.Example.com", 563),
        Destination::new("NNTPS", "news.example.com", 563)
    );
    assert_eq!(
        Destination::new("nntp", "::1", 119),
        Destination::new("nntp", "[::1]", 119)
    );
    assert_ne!(
        Destination::new("nntp", "news.example.com", 119),
        Destination::new("nntps", "news.example.com", 119)
    );
    assert_eq!(Destination::new("nntp", "", 119), None);
}

#[test]
fn a_stored_secret_is_kept_only_for_its_destination() {
    let saved = Secret::new("k3y");
    let home = url("https://a.example");
    let other = url("https://b.example");
    let required = Err(SecretRequired {
        field: "api_key".into(),
    });
    assert_eq!(
        kept(&saved, home.as_ref(), home.as_ref(), "api_key"),
        Ok(saved.clone())
    );
    assert_eq!(
        kept(&saved, home.as_ref(), other.as_ref(), "api_key"),
        required
    );
    assert_eq!(kept(&saved, None, None, "api_key"), required);
    assert_eq!(kept(&saved, home.as_ref(), None, "api_key"), required);
    // Nothing stored: nothing to send anywhere.
    let none = Secret::default();
    assert_eq!(
        kept(&none, home.as_ref(), other.as_ref(), "api_key"),
        Ok(none)
    );
}
