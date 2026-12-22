//! A service over a test database, with one provider that is the mock
//! provider, for the flow, callback and resolve tests.

use std::sync::Arc;

use serde_json::Value;

use super::admin::Input;
use super::callback::{Checked, Kind, Params, Refusal};
use super::flow::Started;
use super::store::UnknownUsers;
use super::Service;
use crate::signin::SignIn;
use crate::users;
use kownip_mocks::oidc::Provider as MockProvider;
use moss_platform::config::publicurl::PublicUrl;
use moss_platform::db::dbtest::{open_test_db, TestDb};
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;

/// The public URL of the test server.
pub const PUBLIC: &str = "https://media.example.com";

pub struct Kit {
    pub db: TestDb,
    pub users: Arc<users::Service>,
    pub service: Service,
    pub mock: MockProvider,
    pub provider_id: String,
}

/// A kit whose provider has the rule `unknown` and is on.
pub async fn kit(unknown: UnknownUsers) -> Kit {
    let db = open_test_db().await;
    let users = Arc::new(users::Service::new(users::Store::new(db.db().clone())));
    let signin = Arc::new(SignIn::fixed(
        &users,
        Some(PublicUrl::parse(PUBLIC).unwrap()),
        None,
    ));
    let service = Service::new(
        db.db().clone(),
        signin,
        Arc::clone(&users),
        Arc::new(Timestamp::now),
    );
    let mock = MockProvider::start("moss", "s3cret").await;
    let made = service
        .create(Input {
            label: "Home ID".into(),
            enabled: true,
            issuer: mock.issuer.clone(),
            client_id: "moss".into(),
            client_secret: Some(Secret::new("s3cret")),
            unknown_users: Some(unknown.as_str().into()),
            allow_http: true,
            ..Input::default()
        })
        .await
        .unwrap();
    Kit {
        db,
        users,
        service,
        mock,
        provider_id: made.provider.id,
    }
}

impl Kit {
    /// Starts a sign-in from a page on the public URL.
    pub async fn start(&self) -> Started {
        self.service
            .start_sign_in(&self.provider_id, Some(PUBLIC), None, Some("/library"))
            .await
            .unwrap()
    }

    /// The callback parameters after `sub` signs in at the provider.
    pub fn at_provider(&self, started: &Started, sub: &str, claims: Value) -> Params {
        let back = self.mock.authorize(&started.redirect_to, sub, claims);
        Params {
            code: Some(back.code),
            state: Some(back.state),
            iss: Some(self.mock.issuer.clone()),
            ..Params::default()
        }
    }

    /// Runs the callback of `params` from the browser that started `started`.
    pub async fn callback(
        &self,
        started: &Started,
        params: &Params,
    ) -> (Kind, Result<Checked, Refusal>) {
        self.service
            .check_callback(&self.provider_id, params, Some(&started.binding))
            .await
    }

    /// A whole sign-in of `sub` up to the checked account.
    pub async fn checked(&self, sub: &str, claims: Value) -> Result<Checked, Refusal> {
        let started = self.start().await;
        let params = self.at_provider(&started, sub, claims);
        self.callback(&started, &params).await.1
    }
}
