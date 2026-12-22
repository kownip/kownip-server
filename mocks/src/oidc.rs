//! A fake OpenID Connect provider for the outside sign-in tests
//! (`accounts::external`): discovery, keys, token and userinfo on a real
//! listener on 127.0.0.1, with a switch for each fault the tests need.
//!
//! The browser part is [`Provider::authorize`]: it reads the authorization
//! URL moss built, remembers the request as a sign-in of `sub`, and answers
//! the callback query the provider would send the browser back with. The ID
//! token is signed with ES256 (moss's own provider signs RS256, so the two
//! tests between them cover both kinds of key).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair as _, ECDSA_P256_SHA256_FIXED_SIGNING};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use serde_json::{json, Map, Value};
use sha2::{Digest as _, Sha256};

/// Changes the claims of the next ID tokens.
pub type ClaimsFn = Arc<dyn Fn(&mut Map<String, Value>) + Send + Sync>;

/// What the provider does wrong, all off by default.
#[derive(Clone, Default)]
pub struct Faults {
    /// Discovery answers this status.
    pub discovery_status: Option<u16>,
    /// Discovery names this issuer.
    pub discovery_issuer: Option<String>,
    /// The keys answer carries this `Cache-Control`.
    pub jwks_cache_control: Option<String>,
    /// Discovery says the answer carries `iss` (RFC 9207).
    pub iss_parameter_supported: bool,
    /// Discovery lists these token endpoint auth methods (default basic and
    /// post).
    pub auth_methods: Option<Vec<String>>,
    /// Discovery lists no userinfo endpoint.
    pub no_userinfo: bool,
    /// The token endpoint answers this status.
    pub token_status: Option<u16>,
    /// The ID token's claims are changed by this.
    pub claims: Option<ClaimsFn>,
    /// The ID token's `alg` header: `none` (no signature) or `HS256`
    /// (signed with the client secret).
    pub alg: Option<&'static str>,
    /// The ID token is signed with a key that is not in the key set.
    pub foreign_key: bool,
    /// The ID token names this key id.
    pub kid: Option<String>,
    /// The key set holds a second key with the same key id.
    pub duplicate_kid: bool,
    /// Userinfo answers this.
    pub userinfo: Option<Value>,
}

struct Grant {
    client_id: String,
    redirect_uri: String,
    nonce: Option<String>,
    challenge: String,
    sub: String,
    claims: Map<String, Value>,
}

struct Inner {
    issuer: String,
    client_id: String,
    secret: String,
    key: EcdsaKeyPair,
    other_key: EcdsaKeyPair,
    kid: String,
    faults: Faults,
    grants: HashMap<String, Grant>,
    access: HashMap<String, (String, Map<String, Value>)>,
    hits: HashMap<&'static str, usize>,
    token_auth: Vec<&'static str>,
}

type Shared = Arc<Mutex<Inner>>;

/// A running fake provider. The listener stops when it is dropped.
pub struct Provider {
    /// The issuer: `http://127.0.0.1:<port>`.
    pub issuer: String,
    inner: Shared,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Provider {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The query a provider sends the browser back with.
#[derive(Debug, Clone)]
pub struct Callback {
    /// The code.
    pub code: String,
    /// The state moss sent.
    pub state: String,
}

impl Provider {
    /// Starts a provider that knows the client `client_id` with `secret`.
    pub async fn start(client_id: &str, secret: &str) -> Provider {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock oidc: bind");
        let port = listener.local_addr().expect("mock oidc: address").port();
        let issuer = format!("http://127.0.0.1:{port}");
        let inner = Arc::new(Mutex::new(Inner {
            issuer: issuer.clone(),
            client_id: client_id.to_string(),
            secret: secret.to_string(),
            key: EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).expect("key"),
            other_key: EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).expect("key"),
            kid: "k1".to_string(),
            faults: Faults::default(),
            grants: HashMap::new(),
            access: HashMap::new(),
            hits: HashMap::new(),
            token_auth: Vec::new(),
        }));
        let router = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/jwks", get(jwks))
            .route("/token", post(token))
            .route("/userinfo", get(userinfo))
            .with_state(Arc::clone(&inner));
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Provider {
            issuer,
            inner,
            task,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sets the faults.
    pub fn set_faults(&self, faults: Faults) {
        self.lock().faults = faults;
    }

    /// Changes the faults in place.
    pub fn faults(&self, change: impl FnOnce(&mut Faults)) {
        change(&mut self.lock().faults);
    }

    /// Replaces the signing key (and its key id), as a key rotation does.
    pub fn rotate_key(&self, kid: &str) {
        let mut inner = self.lock();
        inner.key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).expect("key");
        inner.kid = kid.to_string();
    }

    /// How many requests `path` got (`discovery`, `jwks`, `token`,
    /// `userinfo`).
    pub fn hits(&self, path: &str) -> usize {
        self.lock().hits.get(path).copied().unwrap_or(0)
    }

    /// The client authentication of each token request: `basic` or `post`.
    pub fn token_auth(&self) -> Vec<&'static str> {
        self.lock().token_auth.clone()
    }

    /// The person signs in as `sub` at the authorization URL `url` moss
    /// built; `claims` go into the ID token and userinfo (email, name, ...).
    /// Answers the query the browser comes back with. Panics on a URL that
    /// is not a code flow with PKCE S256.
    pub fn authorize(&self, url: &str, sub: &str, claims: Value) -> Callback {
        let url = url::Url::parse(url).expect("authorization URL");
        let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(q.get("response_type").map(String::as_str), Some("code"));
        assert_eq!(
            q.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        let code = URL_SAFE_NO_PAD.encode(moss_platform::random::bytes::<16>());
        let state = q.get("state").cloned().unwrap_or_default();
        let claims = match claims {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        self.lock().grants.insert(
            code.clone(),
            Grant {
                client_id: q.get("client_id").cloned().unwrap_or_default(),
                redirect_uri: q.get("redirect_uri").cloned().unwrap_or_default(),
                nonce: q.get("nonce").cloned(),
                challenge: q.get("code_challenge").cloned().unwrap_or_default(),
                sub: sub.to_string(),
                claims,
            },
        );
        Callback { code, state }
    }
}

fn hit(inner: &mut Inner, path: &'static str) {
    *inner.hits.entry(path).or_default() += 1;
}

fn status(code: u16) -> Response {
    (
        StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        "provider error",
    )
        .into_response()
}

async fn discovery(State(inner): State<Shared>) -> Response {
    let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
    hit(&mut inner, "discovery");
    if let Some(code) = inner.faults.discovery_status {
        return status(code);
    }
    let base = inner.issuer.clone();
    let issuer = inner
        .faults
        .discovery_issuer
        .clone()
        .unwrap_or_else(|| base.clone());
    let methods = inner
        .faults
        .auth_methods
        .clone()
        .unwrap_or_else(|| vec!["client_secret_basic".into(), "client_secret_post".into()]);
    let mut doc = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "userinfo_endpoint": format!("{base}/userinfo"),
        "jwks_uri": format!("{base}/jwks"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256", "RS256", "HS256", "none"],
        "token_endpoint_auth_methods_supported": methods,
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": inner.faults.iss_parameter_supported,
    });
    if inner.faults.no_userinfo {
        doc.as_object_mut()
            .expect("object")
            .remove("userinfo_endpoint");
    }
    Json(doc).into_response()
}

fn jwk(key: &EcdsaKeyPair, kid: &str) -> Value {
    let point = key.public_key().as_ref();
    json!({
        "kty": "EC",
        "crv": "P-256",
        "use": "sig",
        "alg": "ES256",
        "kid": kid,
        "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
        "y": URL_SAFE_NO_PAD.encode(&point[33..65]),
    })
}

async fn jwks(State(inner): State<Shared>) -> Response {
    let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
    hit(&mut inner, "jwks");
    let mut keys = vec![jwk(&inner.key, &inner.kid)];
    if inner.faults.duplicate_kid {
        keys.push(jwk(&inner.other_key, &inner.kid));
    }
    let mut response = Json(json!({ "keys": keys })).into_response();
    if let Some(cc) = &inner.faults.jwks_cache_control {
        if let Ok(value) = cc.parse() {
            response
                .headers_mut()
                .insert(axum::http::header::CACHE_CONTROL, value);
        }
    }
    response
}

fn now_s() -> i64 {
    moss_platform::timestamp::Timestamp::now().0 / 1000
}

fn sign(inner: &Inner, claims: &Value) -> String {
    let alg = inner.faults.alg.unwrap_or("ES256");
    let kid = inner
        .faults
        .kid
        .clone()
        .unwrap_or_else(|| inner.kid.clone());
    let header = json!({"alg": alg, "kid": kid, "typ": "JWT"});
    let input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let signature = match alg {
        "none" => Vec::new(),
        "HS256" => {
            use hmac::Mac as _;
            let mut mac =
                hmac::Hmac::<Sha256>::new_from_slice(inner.secret.as_bytes()).expect("hmac key");
            mac.update(input.as_bytes());
            mac.finalize().into_bytes().to_vec()
        }
        _ => {
            let key = if inner.faults.foreign_key {
                &inner.other_key
            } else {
                &inner.key
            };
            key.sign(&SystemRandom::new(), input.as_bytes())
                .expect("sign")
                .as_ref()
                .to_vec()
        }
    };
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn token_error(error: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response()
}

async fn token(State(inner): State<Shared>, headers: HeaderMap, body: String) -> Response {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
    hit(&mut inner, "token");
    if let Some(code) = inner.faults.token_status {
        return status(code);
    }
    let basic = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|v| STANDARD.decode(v).ok())
        .and_then(|v| String::from_utf8(v).ok());
    let (client_id, secret, how) = match basic {
        Some(pair) => {
            let (id, secret) = pair.split_once(':').unwrap_or((&pair, ""));
            let decode = |s: &str| {
                percent_encoding::percent_decode_str(s)
                    .decode_utf8_lossy()
                    .into_owned()
            };
            (decode(id), decode(secret), "basic")
        }
        None => (
            form.get("client_id").cloned().unwrap_or_default(),
            form.get("client_secret").cloned().unwrap_or_default(),
            "post",
        ),
    };
    inner.token_auth.push(how);
    if client_id != inner.client_id || secret != inner.secret {
        return token_error("invalid_client");
    }
    if form.get("grant_type").map(String::as_str) != Some("authorization_code") {
        return token_error("unsupported_grant_type");
    }
    let code = form.get("code").cloned().unwrap_or_default();
    let Some(grant) = inner.grants.remove(&code) else {
        return token_error("invalid_grant");
    };
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    if grant.client_id != client_id
        || form.get("redirect_uri") != Some(&grant.redirect_uri)
        || challenge != grant.challenge
    {
        return token_error("invalid_grant");
    }
    let now = now_s();
    let mut claims = Map::new();
    claims.insert("iss".into(), json!(inner.issuer));
    claims.insert("sub".into(), json!(grant.sub));
    claims.insert("aud".into(), json!(inner.client_id));
    claims.insert("exp".into(), json!(now + 300));
    claims.insert("iat".into(), json!(now));
    if let Some(nonce) = &grant.nonce {
        claims.insert("nonce".into(), json!(nonce));
    }
    for (k, v) in &grant.claims {
        claims.insert(k.clone(), v.clone());
    }
    if let Some(change) = inner.faults.claims.clone() {
        change(&mut claims);
    }
    let id_token = sign(&inner, &Value::Object(claims));
    let access = URL_SAFE_NO_PAD.encode(moss_platform::random::bytes::<16>());
    inner
        .access
        .insert(access.clone(), (grant.sub.clone(), grant.claims.clone()));
    Json(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": 300,
        "id_token": id_token,
    }))
    .into_response()
}

async fn userinfo(State(inner): State<Shared>, headers: HeaderMap) -> Response {
    let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
    hit(&mut inner, "userinfo");
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_string();
    let Some((sub, claims)) = inner.access.get(&token).cloned() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if let Some(answer) = inner.faults.userinfo.clone() {
        return Json(answer).into_response();
    }
    let mut body = claims;
    body.insert("sub".into(), json!(sub));
    Json(Value::Object(body)).into_response()
}
