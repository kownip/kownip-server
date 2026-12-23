//! Contract tests of the layer, through its router: what the apps send and
//! what they need back.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use moss_accounts::{auth, devicesignin, users};
use moss_platform::config::publicurl::PublicUrl;
use moss_platform::db::dbtest;
use moss_platform::http::client_addr::TrustedProxies;
use moss_platform::http::LocalAddr;
use moss_platform::timestamp::{Duration, Timestamp};
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::*;

const PASSWORD: &str = "correct horse battery";
const SERVER_ID: &str = "0123456789abcdef0123456789abcdef";
const DEVICE_ID: &str = "8d0f8f0e-4c1e-4d6a-9f4f-1b9e2f6c7a10";
/// What Infuse sends.
const INFUSE: &str = "MediaBrowser Client=\"Infuse-Direct\", Device=\"Apple TV\", \
    DeviceId=\"8d0f8f0e-4c1e-4d6a-9f4f-1b9e2f6c7a10\", Version=\"7.8.1\"";

pub(crate) struct Harness {
    pub(crate) context: Context,
    pub(crate) users: Arc<users::Service>,
    clock: Arc<Mutex<Timestamp>>,
    /// The catalog of the test database.
    pub(crate) store: Arc<moss_catalog::Store>,
    /// The libraries each user may see; an administrator sees every one.
    pub(crate) grants: Arc<Grants>,
    /// The data folder the art is stored under.
    pub(crate) data_dir: tempfile::TempDir,
    pub(crate) db: dbtest::TestDb,
}

/// The WebVTT document [`TestEngine`] answers for every subtitle track.
pub(crate) const TEST_VTT: &str =
    "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nOne\n\n00:00:03.000 --> 00:00:04.500\n<i>Two</i>\n";

/// The engine of the tests: the canned engine of kownip-mocks, which also answers
/// the whole WebVTT and ASS documents of every subtitle track.
pub(crate) struct TestEngine(kownip_mocks::vod::Engine);

#[async_trait::async_trait]
impl moss_vodengine::Engine for TestEngine {
    async fn serve(&self, request: moss_vodengine::VodRequest) -> moss_vodengine::VodResponse {
        let body = if request.path.starts_with("/dash/") && request.path.ends_with(".vtt") {
            TEST_VTT.as_bytes().to_vec()
        } else if request.path.starts_with("/hls/") && request.path.ends_with(".ass") {
            b"[Script Info]\nTitle: test\n".to_vec()
        } else {
            return self.0.serve(request).await;
        };
        moss_vodengine::VodResponse {
            status: 200,
            body,
            ..moss_vodengine::VodResponse::default()
        }
    }
    async fn probe(
        &self,
        id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> moss_vodengine::Result<moss_vodengine::MediaInfo> {
        self.0.probe(id, cancel).await
    }
    async fn capabilities(&self) -> moss_vodengine::Capabilities {
        self.0.capabilities().await
    }
    async fn can_serve(
        &self,
        info: &moss_vodengine::MediaInfo,
        target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<moss_vodengine::Verdict> {
        self.0.can_serve(info, target).await
    }
    async fn location(
        &self,
        id: &str,
        target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<String> {
        self.0.location(id, target).await
    }
    async fn with_engine(
        &self,
        task: moss_vodengine::EngineTask,
    ) -> moss_vodengine::Result<moss_vodengine::TaskOutput> {
        self.0.with_engine(task).await
    }
    async fn invalidate(&self, id: &str) {
        self.0.invalidate(id).await
    }
    async fn release(&self, viewer: &str) {
        self.0.release(viewer).await
    }
    async fn set_hardware(
        &self,
        settings: &moss_vodengine::HWSettings,
    ) -> moss_vodengine::Result<()> {
        self.0.set_hardware(settings).await
    }
    async fn close(&self) -> moss_vodengine::Result<()> {
        self.0.close().await
    }
}

/// Opens a registry session for each playback start, as the app does.
struct RegistrySessions(Arc<moss_playback::sessions::Registry>);

#[async_trait::async_trait]
impl moss_playback::start::Sessions for RegistrySessions {
    async fn open(
        &self,
        opened: moss_playback::start::OpenedSession,
        now: Timestamp,
    ) -> Result<String, String> {
        use moss_playback::sessions;
        let mut session = sessions::Session::default();
        session.user = sessions::User {
            id: opened.user_id,
            name: String::new(),
        };
        session.item = sessions::Item {
            id: opened.item_id,
            kind: opened.kind,
            ..sessions::Item::default()
        };
        session.file_id = opened.file_id;
        session.mode = opened.mode;
        session.expires_at = opened.expires_at;
        session.client_name = opened.client_name;
        Ok(self.0.start(session, now))
    }
}

/// Library grants a test sets.
#[derive(Default)]
pub(crate) struct Grants(std::sync::Mutex<std::collections::HashMap<String, Vec<String>>>);

impl Grants {
    pub(crate) fn set(&self, user: &str, libraries: &[&str]) {
        self.0.lock().unwrap().insert(
            user.to_string(),
            libraries.iter().map(|l| l.to_string()).collect(),
        );
    }
}

#[async_trait::async_trait]
impl moss_platform::identity::Access for Grants {
    async fn libraries(
        &self,
        user_id: &str,
    ) -> Result<Vec<String>, moss_platform::identity::Error> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(user_id)
            .cloned()
            .unwrap_or_default())
    }
}

/// An answer: status, headers and the body.
pub(crate) struct Answer {
    pub(crate) status: StatusCode,
    pub(crate) headers: http::HeaderMap,
    pub(crate) body: String,
    pub(crate) bytes: Vec<u8>,
}

impl Answer {
    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
}

impl Harness {
    pub(crate) async fn new(public_url: Option<&str>) -> Harness {
        let db = dbtest::open_test_db().await;
        let clock = Arc::new(Mutex::new(Timestamp::now()));
        let read = Arc::clone(&clock);
        let now: users::Clock = Arc::new(move || *read.lock().expect("clock"));
        let store = Arc::new(moss_catalog::Store::new(db.db().clone()));
        let grants = Arc::new(Grants::default());
        let access = Arc::clone(&grants) as Arc<dyn moss_platform::identity::Access>;
        let data_dir = tempfile::tempdir().expect("data dir");
        let progress = moss_playback::progress::Service::new(
            Arc::new(moss_playback::progress::Store::new(db.db().clone(), None)),
            Arc::new(moss_playback::progress::items::CatalogItems::new(
                Arc::clone(&store),
            )),
        )
        .with_access(
            Arc::clone(&access),
            Arc::clone(&store) as Arc<dyn moss_playback::progress::http::OwnerLibraries>,
        );
        let media = Arc::new(Media {
            reads: moss_catalog::reads::Reads::new(Arc::clone(&store), Some(access)),
            progress,
            db: db.db().clone(),
            data_dir: data_dir.path().to_path_buf(),
        });
        let users = Arc::new(users::Service::with_clock(
            users::Store::new(db.db().clone()),
            Arc::clone(&now),
        ));
        let auth = Arc::new(auth::Service::new(
            Arc::clone(&users),
            auth::Config {
                now: Arc::clone(&now),
                ..auth::Config::default()
            },
        ));
        let device_signin = Arc::new(devicesignin::Service::new(
            db.db().clone(),
            Arc::clone(&users),
            Arc::clone(&auth),
            now,
        ));
        let url = public_url.map(|u| PublicUrl::parse(u).expect("url"));
        let server = Server::new(
            SERVER_ID.to_string(),
            Arc::new(|| "Living room".to_string()),
            Arc::new(move || url.clone()),
        );
        let engine = Arc::new(TestEngine(
            kownip_mocks::vod::new(std::collections::BTreeMap::new()).build(),
        ));
        let signer = Arc::new(
            moss_playback::signedlink::Signer::new(&moss_platform::secrets::Secret::new(
                "test-signing-key-0123456789",
            ))
            .expect("signer"),
        );
        let registry = Arc::new(moss_playback::sessions::Registry::new(
            Duration(60 * 1_000_000_000),
            Duration(600 * 1_000_000_000),
        ));
        let ttl = Duration(3600 * 1_000_000_000);
        let start = moss_playback::start::Service::new(
            Arc::clone(&store) as Arc<dyn moss_playback::start::Items>,
            Arc::clone(&engine) as Arc<dyn moss_playback::start::Engine>,
            Arc::clone(&signer) as Arc<dyn moss_playback::start::Signer>,
            ttl,
        )
        .with_access(
            Arc::clone(&grants) as Arc<dyn moss_platform::identity::Access>,
            Arc::clone(&store) as Arc<dyn moss_playback::start::OwnerLibraries>,
        )
        .with_sessions(Arc::new(RegistrySessions(Arc::clone(&registry))));
        let downloads =
            moss_files::download::Downloads::new(Arc::clone(&store), signer, Arc::new(move || ttl))
                .with_access(Arc::clone(&grants) as Arc<dyn moss_platform::identity::Access>);
        let playback = Arc::new(Playback {
            start,
            downloads,
            sessions: Arc::clone(&registry),
            stopper: moss_playback::sessions::Stopper::new(
                Arc::clone(&registry),
                Arc::clone(&engine) as Arc<dyn moss_vodengine::Engine>,
            ),
            engine: Arc::clone(&engine) as Arc<dyn moss_vodengine::Engine>,
            counter: moss_playback::mediabytes::Counter::new(None),
        });
        let context = Context {
            auth,
            users: Arc::clone(&users),
            device_signin,
            server: Arc::new(server),
            trusted_proxies: Arc::new(TrustedProxies::from_text("")),
            media,
            playback,
        };
        Harness {
            context,
            users,
            clock,
            store,
            grants,
            data_dir,
            db,
        }
    }

    fn advance(&self, by: Duration) {
        let mut now = self.clock.lock().expect("clock");
        *now = now.add(by);
    }

    pub(crate) async fn user(&self, name: &str, admin: bool) -> users::User {
        self.users
            .create(name, "", PASSWORD, admin)
            .await
            .expect("create user")
    }

    /// Sends `request` from the client `from`.
    pub(crate) async fn send_from(&self, mut request: Request<Body>, from: &str) -> Answer {
        let peer: SocketAddr = format!("{from}:50000").parse().expect("peer");
        request.extensions_mut().insert(ConnectInfo(peer));
        request
            .extensions_mut()
            .insert(LocalAddr("192.168.1.2:8096".parse().expect("local")));
        let response = router(self.context.clone())
            .oneshot(request)
            .await
            .expect("infallible");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        Answer {
            status,
            headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
            bytes: bytes.to_vec(),
        }
    }

    pub(crate) async fn send(&self, request: Request<Body>) -> Answer {
        self.send_from(request, "192.0.2.10").await
    }

    pub(crate) async fn get(&self, path: &str) -> Answer {
        self.send(request(Method::GET, path).body(Body::empty()).unwrap())
            .await
    }

    /// Signs in as `name` with `password` from the device `device`, with
    /// `field` as the password field.
    async fn sign_in_as(&self, name: &str, password: &str, field: &str, device: &str) -> Answer {
        let auth = format!(
            "MediaBrowser Client=\"Infuse-Direct\", Device=\"Apple TV\", DeviceId=\"{device}\", Version=\"7.8.1\""
        );
        self.send(
            request(Method::POST, "/Users/AuthenticateByName")
                .header("X-Emby-Authorization", auth)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"Username": name, field: password}).to_string(),
                ))
                .unwrap(),
        )
        .await
    }

    /// A token of `name`, from Infuse's device.
    pub(crate) async fn token(&self, name: &str) -> String {
        let answer = self.sign_in_as(name, PASSWORD, "Pw", DEVICE_ID).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        answer.json()["AccessToken"]
            .as_str()
            .expect("token")
            .to_string()
    }
}

pub(crate) fn request(method: Method, path: &str) -> http::request::Builder {
    Request::builder().method(method).uri(path)
}

// --- routes ------------------------------------------------------------

#[test]
fn the_route_list_matches_the_golden_file() {
    let want = include_str!("../testdata/routes.txt");
    let want: Vec<&str> = want
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    assert_eq!(routes().list(), want, "update testdata/routes.txt");
}

#[tokio::test]
async fn prefixes_case_and_slashes_reach_the_same_route() {
    let h = Harness::new(None).await;
    for path in [
        "/System/Info/Public",
        "/system/info/public",
        "/SYSTEM/INFO/PUBLIC/",
        "/emby/System/Info/Public",
        "/Jellyfin/system/Info/public",
        "/EMBY/system/info/public/",
    ] {
        let answer = h.get(path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        assert_eq!(answer.json()["Id"], json!(SERVER_ID), "{path}");
    }
    for path in ["/", "/emby", "/jellyfin/"] {
        assert_eq!(h.get(path).await.status, StatusCode::OK, "{path}");
        let head = h
            .send(request(Method::HEAD, path).body(Body::empty()).unwrap())
            .await;
        assert_eq!(head.status, StatusCode::OK, "HEAD {path}");
    }
    for path in ["/Nope", "/System/Info/Public/Extra", "/embyx/System/Ping"] {
        assert_eq!(h.get(path).await.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn plugins_and_packages_are_empty_lists() {
    let h = Harness::new(None).await;
    for path in [
        "/Plugins",
        "/plugins",
        "/emby/Plugins/",
        "/Packages",
        "/PACKAGES",
        "/jellyfin/packages",
    ] {
        let answer = h.get(path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        assert_eq!(answer.json(), json!([]), "{path}");
    }
}

#[tokio::test]
async fn cors_is_open() {
    let h = Harness::new(None).await;
    let answer = h
        .send(
            request(Method::OPTIONS, "/Users/AuthenticateByName")
                .header(header::ORIGIN, "http://app.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "x-emby-authorization",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT);
    assert_eq!(answer.headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert_eq!(answer.headers[header::ACCESS_CONTROL_ALLOW_METHODS], "POST");
    let answer = h.get("/System/Ping").await;
    assert_eq!(answer.headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
}

// --- system ------------------------------------------------------------

#[tokio::test]
async fn public_info_names_the_server() {
    let h = Harness::new(Some("https://media.example.com")).await;
    let info = h.get("/System/Info/Public").await.json();
    assert_eq!(
        info,
        json!({
            "LocalAddress": "http://media.example.com:8096",
            "ServerName": "Living room",
            "Version": VERSION,
            "ProductName": "Jellyfin Server",
            "OperatingSystem": "",
            "Id": SERVER_ID,
            "StartupWizardCompleted": true,
        })
    );
    // Without a public URL the address is the host the app asked.
    let h = Harness::new(None).await;
    let answer = h
        .send(
            request(Method::GET, "/System/Info/Public")
                .header(header::HOST, "192.168.1.2:8096")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(
        answer.json()["LocalAddress"],
        json!("http://192.168.1.2:8096")
    );
}

#[tokio::test]
async fn system_info_needs_a_session() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    assert_eq!(h.get("/System/Info").await.status, StatusCode::UNAUTHORIZED);
    let token = h.token("alice").await;
    let answer = h
        .send(
            request(Method::GET, "/System/Info")
                .header("X-Emby-Token", &token)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let info = answer.json();
    assert_eq!(info["Id"], json!(SERVER_ID));
    assert_eq!(info["ProductName"], json!("Jellyfin Server"));
    assert_eq!(info["CompletedInstallations"], json!([]));
    assert_eq!(info["CastReceiverApplications"], json!([]));
    assert_eq!(info["ProgramDataPath"], json!(""));
}

#[tokio::test]
async fn ping_branding_and_cultures() {
    let h = Harness::new(None).await;
    for method in [Method::GET, Method::POST] {
        let answer = h
            .send(
                request(method.clone(), "/System/Ping")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(answer.status, StatusCode::OK, "{method}");
        assert_eq!(answer.body, "\"Jellyfin Server\"", "{method}");
    }
    let head = h
        .send(
            request(Method::HEAD, "/system/ping")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(head.status, StatusCode::OK);

    let branding = h.get("/Branding/Configuration").await.json();
    assert!(branding["LoginDisclaimer"].is_string());
    assert_eq!(branding["SplashscreenEnabled"], json!(false));
    for path in ["/Branding/Css", "/Branding/Css.css", "/branding/css.css"] {
        let answer = h.get(path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        assert_eq!(
            answer.headers[header::CONTENT_TYPE],
            "text/css; charset=utf-8"
        );
        assert_eq!(answer.body, "", "{path}");
    }

    let cultures = h.get("/Localization/Cultures").await.json();
    let english = cultures
        .as_array()
        .expect("list")
        .iter()
        .find(|c| c["TwoLetterISOLanguageName"] == json!("en"))
        .expect("English");
    assert_eq!(english["DisplayName"], json!("English"));
    assert_eq!(english["ThreeLetterISOLanguageName"], json!("eng"));
    let german = cultures
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["TwoLetterISOLanguageName"] == json!("de"))
        .expect("German");
    assert_eq!(german["ThreeLetterISOLanguageNames"], json!(["deu", "ger"]));
}

// --- auth --------------------------------------------------------------

#[test]
fn header_values_are_read_like_jellyfin() {
    let parts = crate::auth::parts(
        "Client=\"Infuse, Direct\", Device=\"Apple%20TV\", DeviceId=\"a=b\", Version=7.8, Token=\"t+1\"",
    );
    let get = |k: &str| {
        parts
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("Client"), Some("Infuse, Direct"));
    assert_eq!(get("Device"), Some("Apple TV"));
    assert_eq!(get("DeviceId"), Some("a=b"));
    assert_eq!(get("Version"), Some("7.8"));
    assert_eq!(get("Token"), Some("t 1"));
}

#[test]
fn every_token_form_is_read() {
    let read = |headers: &[(&str, &str)], query: Option<&str>| {
        let mut map = http::HeaderMap::new();
        for (name, value) in headers {
            map.insert(
                http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        ClientInfo::read(&map, query)
    };
    // Headers, then the query.
    type Case = (Vec<(&'static str, &'static str)>, Option<&'static str>);
    let cases: Vec<Case> = vec![
        (
            vec![("authorization", "MediaBrowser Token=\"tok\", Client=\"x\"")],
            None,
        ),
        (vec![("authorization", "Emby Token=\"tok\"")], None),
        (vec![("authorization", "mediabrowser token=tok")], None),
        (vec![("authorization", "Bearer tok")], None),
        (
            vec![(
                "x-emby-authorization",
                "MediaBrowser Client=\"x\", Token=\"tok\"",
            )],
            None,
        ),
        (vec![("x-emby-token", "tok")], None),
        (vec![("x-mediabrowser-token", "tok")], None),
        (vec![], Some("ApiKey=tok")),
        (vec![], Some("apikey=tok")),
        (vec![], Some("api_key=tok")),
        (vec![], Some("API_KEY=tok&static=true")),
        (vec![], Some("Static=true&Api_Key=tok")),
    ];
    for (headers, query) in cases {
        assert_eq!(read(&headers, query).token, "tok", "{headers:?} {query:?}");
    }
    // The fields come from either header.
    let info = read(
        &[("x-emby-authorization", INFUSE), ("x-emby-token", "tok")],
        None,
    );
    assert_eq!(info.client, "Infuse-Direct");
    assert_eq!(info.device, "Apple TV");
    assert_eq!(info.device_id, DEVICE_ID);
    assert_eq!(info.version, "7.8.1");
    assert_eq!(info.token, "tok");
    // An unknown scheme gives nothing.
    assert_eq!(
        read(&[("authorization", "Basic abc")], None),
        ClientInfo::default()
    );
}

#[tokio::test]
async fn every_token_form_signs_in() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    let token = h.token("alice").await;
    let with = |name: &str, value: String| {
        request(Method::GET, "/Users/Me")
            .header(name, value)
            .body(Body::empty())
            .unwrap()
    };
    let requests = vec![
        with("Authorization", format!("{INFUSE}, Token=\"{token}\"")),
        with("Authorization", format!("Emby Token=\"{token}\"")),
        with("Authorization", format!("Bearer {token}")),
        with(
            "X-Emby-Authorization",
            format!("{INFUSE}, Token=\"{token}\""),
        ),
        with("X-Emby-Token", token.clone()),
        with("X-MediaBrowser-Token", token.clone()),
        request(Method::GET, &format!("/Users/Me?ApiKey={token}"))
            .body(Body::empty())
            .unwrap(),
        request(Method::GET, &format!("/Users/Me?api_key={token}"))
            .body(Body::empty())
            .unwrap(),
        request(Method::GET, &format!("/users/me?APIKEY={token}"))
            .body(Body::empty())
            .unwrap(),
    ];
    for request in requests {
        let what = format!("{:?} {:?}", request.uri(), request.headers());
        let answer = h.send(request).await;
        assert_eq!(answer.status, StatusCode::OK, "{what}: {}", answer.body);
        assert_eq!(answer.json()["Name"], json!("alice"));
    }
    assert_eq!(h.get("/Users/Me").await.status, StatusCode::UNAUTHORIZED);
    let wrong = h.send(with("X-Emby-Token", "nope".to_string())).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
}

// --- users -------------------------------------------------------------

/// The keys of every list field Jellyfin sends in a user, and in its policy
/// and configuration.
const POLICY_LISTS: [&str; 10] = [
    "BlockedTags",
    "AllowedTags",
    "AccessSchedules",
    "BlockUnratedItems",
    "EnableContentDeletionFromFolders",
    "EnabledDevices",
    "EnabledChannels",
    "EnabledFolders",
    "BlockedMediaFolders",
    "BlockedChannels",
];
const CONFIGURATION_LISTS: [&str; 4] = [
    "GroupedFolders",
    "OrderedViews",
    "LatestItemsExcludes",
    "MyMediaExcludes",
];

fn assert_user(user: &Value, name: &str, id: &str, admin: bool) {
    assert_eq!(user["Name"], json!(name));
    assert_eq!(user["Id"], json!(id));
    assert_eq!(user["ServerId"], json!(SERVER_ID));
    assert_eq!(user["HasPassword"], json!(true));
    assert_eq!(user["HasConfiguredPassword"], json!(true));
    assert_eq!(user["HasConfiguredEasyPassword"], json!(false));
    assert_eq!(user["EnableAutoLogin"], json!(false));
    for date in ["LastLoginDate", "LastActivityDate"] {
        let text = user[date].as_str().unwrap_or_else(|| panic!("{date}"));
        assert_eq!(
            text.len(),
            "2006-01-02T15:04:05.0000000Z".len(),
            "{date}: {text}"
        );
        assert!(text.ends_with('Z'), "{date}: {text}");
    }
    let policy = &user["Policy"];
    assert_eq!(policy["IsAdministrator"], json!(admin));
    assert_eq!(policy["EnableContentDownloading"], json!(true));
    assert_eq!(policy["SyncPlayAccess"], json!("None"));
    for list in POLICY_LISTS {
        assert_eq!(policy[list], json!([]), "Policy.{list}");
    }
    for list in CONFIGURATION_LISTS {
        assert_eq!(
            user["Configuration"][list],
            json!([]),
            "Configuration.{list}"
        );
    }
}

#[tokio::test]
async fn authenticate_by_name_takes_pw_or_password() {
    let h = Harness::new(None).await;
    let alice = h.user("alice", true).await;
    for field in ["Pw", "Password", "pw"] {
        let answer = h.sign_in_as("alice", PASSWORD, field, DEVICE_ID).await;
        assert_eq!(answer.status, StatusCode::OK, "{field}: {}", answer.body);
        let body = answer.json();
        assert!(body["AccessToken"].as_str().is_some_and(|t| !t.is_empty()));
        assert_eq!(body["ServerId"], json!(SERVER_ID));
        assert_user(&body["User"], "alice", &alice.id, true);
        let session = &body["SessionInfo"];
        assert_eq!(session["UserId"], json!(alice.id));
        assert_eq!(session["UserName"], json!("alice"));
        assert_eq!(session["Client"], json!("Infuse-Direct"));
        assert_eq!(session["DeviceName"], json!("Apple TV"));
        assert_eq!(session["DeviceId"], json!(DEVICE_ID));
        assert_eq!(session["ApplicationVersion"], json!("7.8.1"));
        assert_eq!(session["ServerId"], json!(SERVER_ID));
        assert_eq!(session["RemoteEndPoint"], json!("192.0.2.10"));
        for list in [
            "AdditionalUsers",
            "PlayableMediaTypes",
            "NowPlayingQueue",
            "NowPlayingQueueFullItems",
            "SupportedCommands",
        ] {
            assert_eq!(session[list], json!([]), "SessionInfo.{list}");
        }
        assert_eq!(session["Capabilities"]["PlayableMediaTypes"], json!([]));
    }
}

#[tokio::test]
async fn a_failed_sign_in_is_jellyfins_401() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    for (name, password) in [
        ("alice", "wrong password!!"),
        ("nobody", PASSWORD),
        ("alice", ""),
    ] {
        let answer = h.sign_in_as(name, password, "Pw", DEVICE_ID).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{name}");
        let body = answer.json();
        assert_eq!(body["Error"], json!("InvalidUsernameOrPassword"), "{name}");
        assert!(body["Message"].is_string(), "{name}");
    }
    // A malformed or too large body.
    let bad = h
        .send(
            request(Method::POST, "/Users/AuthenticateByName")
                .body(Body::from("not json"))
                .unwrap(),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let large = json!({"Username": "alice", "Pw": "x".repeat(70 * 1024)}).to_string();
    let answer = h
        .send(
            request(Method::POST, "/Users/AuthenticateByName")
                .body(Body::from(large))
                .unwrap(),
        )
        .await;
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn users_show_the_caller_alone() {
    let h = Harness::new(None).await;
    let alice = h.user("alice", false).await;
    let bob = h.user("bob", false).await;
    let token = h.token("alice").await;
    let get = |path: String| {
        request(Method::GET, &path)
            .header("X-Emby-Token", &token)
            .body(Body::empty())
            .unwrap()
    };
    let public = h.get("/Users/Public").await;
    assert_eq!(public.status, StatusCode::OK);
    assert_eq!(public.json(), json!([]));

    let list = h.send(get("/Users".to_string())).await.json();
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");
    assert_user(&list[0], "alice", &alice.id, false);

    let me = h.send(get("/Users/Me".to_string())).await.json();
    assert_user(&me, "alice", &alice.id, false);

    let dashed = format!(
        "{}-{}-{}-{}-{}",
        &alice.id[..8],
        &alice.id[8..12],
        &alice.id[12..16],
        &alice.id[16..20],
        &alice.id[20..]
    );
    for id in [alice.id.clone(), alice.id.to_uppercase(), dashed] {
        let answer = h.send(get(format!("/Users/{id}"))).await;
        assert_eq!(answer.status, StatusCode::OK, "{id}");
        assert_user(&answer.json(), "alice", &alice.id, false);
    }
    let other = h.send(get(format!("/Users/{}", bob.id))).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_device_keeps_one_session() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    let first = h.token("alice").await;
    let second = h.token("alice").await;
    let me = |token: &str| {
        request(Method::GET, "/Users/Me")
            .header("X-Emby-Token", token)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(h.send(me(&first)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(h.send(me(&second)).await.status, StatusCode::OK);
    // Another device has its own session.
    let other = h.sign_in_as("alice", PASSWORD, "Pw", "other-device").await;
    let other = other.json()["AccessToken"].as_str().unwrap().to_string();
    assert_eq!(h.send(me(&second)).await.status, StatusCode::OK);
    assert_eq!(h.send(me(&other)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_known_device_is_not_rate_limited() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    h.token("alice").await;
    // Strangers lock the account with wrong passwords.
    for _ in 0..10 {
        let answer = h
            .sign_in_as("alice", "wrong password!!", "Pw", "stranger")
            .await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    }
    let locked = h.sign_in_as("alice", PASSWORD, "Pw", "new-device").await;
    assert_eq!(
        locked.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        locked.body
    );
    assert!(locked.headers.contains_key(header::RETRY_AFTER));
    // Infuse's device signs in, several times at once.
    let answers = futures_util::future::join_all(
        (0..4).map(|_| h.sign_in_as("alice", PASSWORD, "Pw", DEVICE_ID)),
    )
    .await;
    for answer in answers {
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    }
    // Wrong passwords from it still count, and in the end block it too.
    for _ in 0..10 {
        let answer = h
            .sign_in_as("alice", "wrong password!!", "Pw", DEVICE_ID)
            .await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{}", answer.body);
    }
    let blocked = h.sign_in_as("alice", PASSWORD, "Pw", DEVICE_ID).await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
}

// --- sessions ----------------------------------------------------------

#[tokio::test]
async fn logout_ends_the_session_and_capabilities_are_accepted() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    let token = h.token("alice").await;
    let post = |path: &str, token: &str| {
        request(Method::POST, path)
            .header("X-Emby-Token", token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap()
    };
    for path in [
        "/Sessions/Capabilities",
        "/Sessions/Capabilities/Full",
        "/sessions/capabilities/full?PlayableMediaTypes=Video",
    ] {
        assert_eq!(
            h.send(post(path, &token)).await.status,
            StatusCode::NO_CONTENT,
            "{path}"
        );
    }
    assert_eq!(
        h.send(post("/Sessions/Capabilities", "nope")).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.send(post("/Sessions/Logout", &token)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.send(post("/Sessions/Logout", &token)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let me = h
        .send(
            request(Method::GET, "/Users/Me")
                .header("X-Emby-Token", &token)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
}

// --- quick connect -----------------------------------------------------

impl Harness {
    /// Starts a Quick Connect sign-in as Infuse on `device`.
    async fn initiate(&self, device: &str) -> Answer {
        let auth = format!(
            "MediaBrowser Client=\"Infuse-Direct\", Device=\"Apple TV\", DeviceId=\"{device}\", Version=\"7.8.1\""
        );
        self.send(
            request(Method::POST, "/QuickConnect/Initiate")
                .header("X-Emby-Authorization", auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    /// The secret and code of a new Quick Connect sign-in on `device`.
    async fn started(&self, device: &str) -> (String, String) {
        let answer = self.initiate(device).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        let body = answer.json();
        (
            body["Secret"].as_str().expect("secret").to_string(),
            body["Code"].as_str().expect("code").to_string(),
        )
    }

    async fn poll(&self, secret: &str) -> Answer {
        self.get(&format!("/QuickConnect/Connect?secret={secret}"))
            .await
    }

    async fn authorize(&self, token: &str, query: &str) -> Answer {
        self.send(
            request(Method::POST, &format!("/QuickConnect/Authorize?{query}"))
                .header("X-Emby-Token", token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    async fn redeem(&self, secret: &str) -> Answer {
        self.send(
            request(Method::POST, "/Users/AuthenticateWithQuickConnect")
                .header("X-Emby-Authorization", INFUSE)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"Secret": secret}).to_string()))
                .unwrap(),
        )
        .await
    }

    /// A token of `name` from a phone, the app that approves codes.
    async fn phone_token(&self, name: &str) -> String {
        let answer = self.sign_in_as(name, PASSWORD, "Pw", "phone").await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        answer.json()["AccessToken"]
            .as_str()
            .expect("token")
            .to_string()
    }

    async fn status_of(&self, token: &str) -> StatusCode {
        self.send(
            request(Method::GET, "/Users/Me")
                .header("X-Emby-Token", token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .status
    }
}

#[tokio::test]
async fn quick_connect_signs_in_a_device() {
    let h = Harness::new(None).await;
    let alice = h.user("alice", false).await;
    let phone = h.phone_token("alice").await;
    // Infuse signed in on the device with a password before.
    let old = h.token("alice").await;

    let enabled = h.get("/QuickConnect/Enabled").await;
    assert_eq!(enabled.status, StatusCode::OK);
    assert_eq!(enabled.body, "true");

    let started = h.initiate(DEVICE_ID).await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.body);
    assert_eq!(started.headers[header::CACHE_CONTROL], "no-store");
    let body = started.json();
    assert_eq!(body["Authenticated"], json!(false));
    assert_eq!(body["DeviceId"], json!(DEVICE_ID));
    assert_eq!(body["DeviceName"], json!("Apple TV"));
    assert_eq!(body["AppName"], json!("Infuse-Direct"));
    assert_eq!(body["AppVersion"], json!("7.8.1"));
    assert!(body["DateAdded"].as_str().is_some_and(|d| d.ends_with('Z')));
    let secret = body["Secret"].as_str().expect("secret").to_string();
    let code = body["Code"].as_str().expect("code").to_string();
    assert_eq!(code.len(), 6);

    let pending = h.poll(&secret).await;
    assert_eq!(pending.status, StatusCode::OK);
    assert_eq!(pending.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(pending.json()["Authenticated"], json!(false));
    assert_eq!(pending.json()["Code"], json!(code));
    assert_eq!(h.redeem(&secret).await.status, StatusCode::NOT_FOUND);

    let authorized = h.authorize(&phone, &format!("code={code}")).await;
    assert_eq!(authorized.status, StatusCode::OK, "{}", authorized.body);
    assert_eq!(authorized.body, "true");

    for _ in 0..2 {
        let approved = h.poll(&secret).await.json();
        assert_eq!(approved["Authenticated"], json!(true));
        assert_eq!(approved["Code"], json!(code));
        assert_eq!(approved["Secret"], json!(secret));
    }

    let answer = h.redeem(&secret).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let body = answer.json();
    assert_user(&body["User"], "alice", &alice.id, false);
    assert_eq!(body["ServerId"], json!(SERVER_ID));
    let session = &body["SessionInfo"];
    assert_eq!(session["UserId"], json!(alice.id));
    assert_eq!(session["Client"], json!("Infuse-Direct"));
    assert_eq!(session["DeviceName"], json!("Apple TV"));
    assert_eq!(session["DeviceId"], json!(DEVICE_ID));
    assert_eq!(session["ApplicationVersion"], json!("7.8.1"));
    let token = body["AccessToken"].as_str().expect("token").to_string();
    assert_eq!(h.status_of(&token).await, StatusCode::OK);

    // A retry gets the same session.
    let again = h.redeem(&secret).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.body);
    assert_eq!(again.json()["AccessToken"], json!(token));

    // The device keeps one session: the password session ended, and the
    // phone's session did not.
    assert_eq!(h.status_of(&old).await, StatusCode::UNAUTHORIZED);
    assert_eq!(h.status_of(&phone).await, StatusCode::OK);
    // A second Quick Connect from the device ends the first one's session.
    let (secret, code) = h.started(DEVICE_ID).await;
    assert_eq!(
        h.authorize(&phone, &format!("code={code}")).await.status,
        StatusCode::OK
    );
    let next = h.redeem(&secret).await.json()["AccessToken"]
        .as_str()
        .expect("token")
        .to_string();
    assert_ne!(next, token);
    assert_eq!(h.status_of(&token).await, StatusCode::UNAUTHORIZED);
    assert_eq!(h.status_of(&next).await, StatusCode::OK);
}

#[tokio::test]
async fn quick_connect_reads_paths_and_names_like_jellyfin() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    let phone = h.phone_token("alice").await;
    // Older apps initiate with GET.
    let answer = h
        .send(
            request(Method::GET, "/emby/quickconnect/initiate")
                .header("Authorization", INFUSE)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let secret = answer.json()["Secret"].as_str().unwrap().to_string();
    let code = answer.json()["Code"].as_str().unwrap().to_string();
    let polled = h
        .get(&format!("/jellyfin/QuickConnect/Connect?Secret={secret}"))
        .await;
    assert_eq!(polled.status, StatusCode::OK, "{}", polled.body);
    let alice = h.users.by_username("alice").await.unwrap();
    let dashed = format!(
        "{}-{}-{}-{}-{}",
        &alice.id[..8],
        &alice.id[8..12],
        &alice.id[12..16],
        &alice.id[16..20],
        &alice.id[20..]
    );
    let answer = h
        .authorize(
            &phone,
            &format!("Code={code}&UserId={}", dashed.to_uppercase()),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    // The query and the body need their values.
    assert_eq!(
        h.get("/QuickConnect/Connect").await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        h.authorize(&phone, "userId=").await.status,
        StatusCode::BAD_REQUEST
    );
    let empty = h
        .send(
            request(Method::POST, "/Users/AuthenticateWithQuickConnect")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    // An app that does not name itself cannot start one.
    let nameless = h
        .send(
            request(Method::POST, "/QuickConnect/Initiate")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(nameless.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_denied_expired_or_unknown_sign_in_is_not_found() {
    let h = Harness::new(None).await;
    let alice = h.user("alice", false).await;
    let (denied, code) = h.started(DEVICE_ID).await;
    h.context
        .device_signin
        .deny(&alice.id, &code)
        .await
        .expect("deny");
    let (expired, _) = h.started(DEVICE_ID).await;
    h.advance(devicesignin::TTL);
    for secret in [denied.as_str(), expired.as_str(), "unknown"] {
        let polled = h.poll(secret).await;
        assert_eq!(polled.status, StatusCode::NOT_FOUND, "{secret}");
        assert_eq!(polled.json()["Error"], json!("NotFound"), "{secret}");
        assert_eq!(
            h.redeem(secret).await.status,
            StatusCode::NOT_FOUND,
            "{secret}"
        );
    }
}

#[tokio::test]
async fn authorize_is_for_the_callers_own_session() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    let bob = h.user("bob", true).await;
    let alice_token = h.phone_token("alice").await;
    let bob_token = h.phone_token("bob").await;
    let (secret, code) = h.started(DEVICE_ID).await;

    // Another user's id, even for an admin, is refused.
    let other = h
        .authorize(&alice_token, &format!("code={code}&userId={}", bob.id))
        .await;
    assert_eq!(other.status, StatusCode::FORBIDDEN, "{}", other.body);
    let unknown = h
        .authorize(&bob_token, &format!("code={code}&userId=0123"))
        .await;
    assert_eq!(unknown.status, StatusCode::FORBIDDEN);
    // No session, or a token that is not a session, is refused.
    let none = h
        .send(
            request(
                Method::POST,
                &format!("/QuickConnect/Authorize?code={code}"),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(none.status, StatusCode::UNAUTHORIZED);
    for token in [secret.as_str(), "0123456789abcdef0123456789abcdef"] {
        let answer = h.authorize(token, &format!("code={code}")).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{token}");
    }
    assert_eq!(h.poll(&secret).await.json()["Authenticated"], json!(false));

    // An unknown code is not found; an approved one is a conflict.
    let wrong = if code == "000000" { "000001" } else { "000000" };
    assert_eq!(
        h.authorize(&alice_token, &format!("code={wrong}"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.authorize(&bob_token, &format!("code={code}"))
            .await
            .status,
        StatusCode::OK
    );
    let twice = h.authorize(&alice_token, &format!("code={code}")).await;
    assert_eq!(twice.status, StatusCode::CONFLICT);
    // The session is bob's, who approved it.
    let body = h.redeem(&secret).await.json();
    assert_eq!(body["User"]["Name"], json!("bob"));
}

#[tokio::test]
async fn quick_connect_is_rate_limited() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    let phone = h.phone_token("alice").await;
    // Starts per client address.
    let mut code = String::new();
    for _ in 0..devicesignin::STARTS_PER_WINDOW {
        code = h.started(DEVICE_ID).await.1;
    }
    let limited = h.initiate(DEVICE_ID).await;
    assert_eq!(
        limited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        limited.body
    );
    assert!(limited.headers.contains_key(header::RETRY_AFTER));
    // Wrong codes per user; then even the right code waits.
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..10 {
        let answer = h.authorize(&phone, &format!("code={wrong}")).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND);
    }
    let blocked = h.authorize(&phone, &format!("code={code}")).await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(blocked.headers.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn a_late_approval_gives_two_minutes() {
    let h = Harness::new(None).await;
    h.user("alice", false).await;
    let phone = h.phone_token("alice").await;
    let (secret, code) = h.started(DEVICE_ID).await;
    let second = Duration(1_000_000_000);
    h.advance(Duration(devicesignin::TTL.0 - second.0));
    assert_eq!(
        h.authorize(&phone, &format!("code={code}")).await.status,
        StatusCode::OK
    );
    h.advance(Duration(devicesignin::REDEEM_TIME.0 - second.0));
    assert_eq!(h.poll(&secret).await.json()["Authenticated"], json!(true));
    let answer = h.redeem(&secret).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    h.advance(second);
    assert_eq!(h.poll(&secret).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_user_name_signs_in_in_any_case() {
    let h = Harness::new(None).await;
    let alice = h.user("alice", false).await;
    for name in ["Alice", "ALICE", " alice "] {
        let answer = h.sign_in_as(name, PASSWORD, "Pw", DEVICE_ID).await;
        assert_eq!(answer.status, StatusCode::OK, "{name}: {}", answer.body);
        assert_user(&answer.json()["User"], "alice", &alice.id, false);
    }
}
