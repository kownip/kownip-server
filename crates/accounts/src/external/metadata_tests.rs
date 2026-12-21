use std::sync::atomic::{AtomicI64, Ordering};

use super::*;
use crate::external::store::UnknownUsers;
use kownip_mocks::oidc::Provider as MockProvider;
use moss_platform::secrets::Secret;

pub(crate) fn provider_for(issuer: &str) -> Provider {
    Provider {
        id: "p1".into(),
        label: "Home".into(),
        enabled: true,
        issuer: issuer.into(),
        client_id: "moss".into(),
        secret: Secret::new("s3cret"),
        secret_unreadable: false,
        scopes: "openid profile email".into(),
        unknown_users: UnknownUsers::Refuse,
        allow_http: true,
        ca_cert: None,
        position: 1,
        created_at: Timestamp(1),
        updated_at: Timestamp(1),
    }
}

struct Clocked {
    at: Arc<AtomicI64>,
    metadata: Metadata,
}

impl Clocked {
    fn new() -> Clocked {
        let at = Arc::new(AtomicI64::new(1_000_000));
        let read = Arc::clone(&at);
        Clocked {
            metadata: Metadata::new(Arc::new(move || Timestamp(read.load(Ordering::SeqCst)))),
            at,
        }
    }

    fn advance(&self, d: Duration) {
        self.at.fetch_add(d.0 / 1_000_000, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn keys_follow_max_age_and_discovery_lasts_a_day() {
    let mock = MockProvider::start("moss", "s3cret").await;
    mock.faults(|f| f.jwks_cache_control = Some("public, max-age=600".into()));
    let c = Clocked::new();
    let p = provider_for(&mock.issuer);
    c.metadata.get(&p).await.unwrap();
    c.advance(Duration(9 * MINUTE.0));
    c.metadata.get(&p).await.unwrap();
    assert_eq!(mock.hits("jwks"), 1);
    c.advance(Duration(2 * MINUTE.0));
    c.metadata.get(&p).await.unwrap();
    assert_eq!((mock.hits("discovery"), mock.hits("jwks")), (1, 2));
    c.advance(DISCOVERY_TTL);
    c.metadata.get(&p).await.unwrap();
    assert_eq!((mock.hits("discovery"), mock.hits("jwks")), (2, 3));
}
