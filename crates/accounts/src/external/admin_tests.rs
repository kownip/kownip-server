use super::*;
use crate::signin::SignIn;
use moss_platform::config::publicurl::PublicUrl;
use moss_platform::db::dbtest::{open_test_db, TestDb};

struct Fixture {
    _db: TestDb,
    service: Service,
}

async fn fixture(public_url: Option<&str>) -> Fixture {
    let db = open_test_db().await;
    let users = Arc::new(crate::users::Service::new(crate::users::Store::new(
        db.db().clone(),
    )));
    let signin = Arc::new(SignIn::fixed(
        &users,
        public_url.map(|u| PublicUrl::parse(u).unwrap()),
        None,
    ));
    Fixture {
        service: Service::new(
            db.db().clone(),
            signin,
            users,
            Arc::new(moss_platform::timestamp::Timestamp::now),
        ),
        _db: db,
    }
}

fn input(issuer: &str) -> Input {
    Input {
        label: "Pocket ID".into(),
        issuer: issuer.into(),
        client_id: "moss".into(),
        client_secret: Some(Secret::new("s3cret")),
        allow_http: true,
        ..Input::default()
    }
}

fn field_of(e: Error) -> &'static str {
    match e {
        Error::Invalid { field, .. } => field,
        e => panic!("not a field refusal: {e:?}"),
    }
}

#[tokio::test]
async fn provider_field_refusals() {
    let f = fixture(Some("https://media.example.com")).await;
    let ok = input("https://id.example.com");
    let cases: Vec<(&str, Input)> = vec![
        (
            "label",
            Input {
                label: "".into(),
                ..ok.clone()
            },
        ),
        (
            "label",
            Input {
                label: "x".repeat(41),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "id.example.com".into(),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "https://id.example.com/?a=b".into(),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "https://id.example.com/#x".into(),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "https://me:pw@id.example.com".into(),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "ftp://id.example.com".into(),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: format!("https://id.example.com/{}", "a".repeat(2048)),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "http://id.example.com".into(),
                allow_http: false,
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "http://203.0.113.5".into(),
                ..ok.clone()
            },
        ),
        (
            "issuer",
            Input {
                issuer: "https://169.254.169.254".into(),
                ..ok.clone()
            },
        ),
        (
            "client_id",
            Input {
                client_id: "x".repeat(256),
                ..ok.clone()
            },
        ),
        (
            "scopes",
            Input {
                scopes: Some("profile email".into()),
                ..ok.clone()
            },
        ),
        (
            "scopes",
            Input {
                scopes: Some("openid \"x\"".into()),
                ..ok.clone()
            },
        ),
        (
            "unknown_users",
            Input {
                unknown_users: Some("everyone".into()),
                ..ok.clone()
            },
        ),
        (
            "ca_cert",
            Input {
                ca_cert: Some("not a certificate".into()),
                ..ok.clone()
            },
        ),
        (
            "position",
            Input {
                position: Some(-1),
                ..ok.clone()
            },
        ),
        (
            "client_id",
            Input {
                client_id: "".into(),
                enabled: true,
                ..ok.clone()
            },
        ),
    ];
    for (field, case) in cases {
        let got = f.service.create(case.clone()).await.unwrap_err();
        assert_eq!(field_of(got), field, "{case:?}");
    }
    assert!(f.service.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_left_out_secret_is_kept_on_replace() {
    let f = fixture(Some("https://media.example.com")).await;
    let made = f
        .service
        .create(input("https://id.example.com"))
        .await
        .unwrap();
    let id = made.provider.id;
    f.service
        .replace(
            &id,
            Input {
                client_secret: None,
                label: "Home".into(),
                ..input("https://id.example.com")
            },
            "root",
        )
        .await
        .unwrap();
    let got = f.service.get(&id).await.unwrap();
    assert_eq!(got.provider.secret.reveal(), "s3cret");
    assert_eq!(got.provider.position, made.provider.position);
}

/// The stored secret goes only to the scheme, host and port of the issuer it
/// was saved with: a replace that moves the issuer with the secret left out is
/// refused and changes nothing; a path on the same host keeps the secret, and
/// a secret sent with the new issuer is stored.
#[tokio::test]
async fn a_left_out_secret_is_refused_when_the_issuer_moves() {
    let f = fixture(Some("https://media.example.com")).await;
    let made = f
        .service
        .create(input("https://id.example.com"))
        .await
        .unwrap();
    let id = made.provider.id;
    let left_out = |issuer: &str| Input {
        client_secret: None,
        ..input(issuer)
    };

    let got = f
        .service
        .replace(&id, left_out("https://other.example.com"), "root")
        .await;
    assert!(got.is_err(), "{got:?}");
    let kept = f.service.get(&id).await.unwrap().provider;
    assert_eq!(kept.issuer, "https://id.example.com");
    assert_eq!(kept.secret.reveal(), "s3cret");

    f.service
        .replace(
            &id,
            left_out("https://id.example.com:443/realms/home"),
            "root",
        )
        .await
        .unwrap();
    let kept = f.service.get(&id).await.unwrap().provider;
    assert_eq!(kept.secret.reveal(), "s3cret");

    f.service
        .replace(&id, input("https://other.example.com"), "root")
        .await
        .unwrap();
    let moved = f.service.get(&id).await.unwrap().provider;
    assert_eq!(moved.issuer, "https://other.example.com");
}
