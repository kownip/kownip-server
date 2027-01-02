//! Error codes. Every `error.code` the API sends is one constant, declared by
//! `error_codes!` with its status and a one-line meaning. The spec's
//! `ErrorCode` enum is generated from them (moss's
//! `server/spec_error_codes_tests.rs`).

use std::fmt;

/// For `error_codes!`, so a crate that declares codes needs no `http`.
#[doc(hidden)]
pub use ::http::StatusCode;

/// A stable, machine-readable error code. Clients branch on its slug. Declared
/// only with `error_codes!`; a reference, so an error that carries one stays
/// small.
#[derive(Clone, Copy)]
pub struct ErrorCode(&'static Def);

/// What `error_codes!` declares of a code.
#[doc(hidden)]
pub struct Def {
    pub slug: &'static str,
    pub status: StatusCode,
    pub meaning: &'static str,
    pub normal: bool,
}

/// For `error_codes!`: marks a 404 that is a normal answer, for a thing a
/// client asks about without knowing that it exists.
#[doc(hidden)]
pub const NORMAL: bool = true;

impl ErrorCode {
    /// For `error_codes!` only: a code made elsewhere is in no list, so the
    /// spec would not have it (a test in moss finds one).
    #[doc(hidden)]
    pub const fn from_macro(def: &'static Def) -> ErrorCode {
        ErrorCode(def)
    }

    /// The slug sent as `error.code`.
    pub const fn as_str(self) -> &'static str {
        self.0.slug
    }

    /// The status this code is sent with.
    pub const fn status(self) -> StatusCode {
        self.0.status
    }

    /// What the code means, in one line.
    pub const fn meaning(self) -> &'static str {
        self.0.meaning
    }

    /// Whether the answer is a normal one ("nothing is stored"), not a failed
    /// request. The request log does not warn about it.
    pub const fn is_normal(self) -> bool {
        self.0.normal
    }
}

impl PartialEq for ErrorCode {
    fn eq(&self, other: &ErrorCode) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for ErrorCode {}

impl PartialEq<&str> for ErrorCode {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<str> for ErrorCode {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether `name` is `slug` in upper case, for `error_codes!`.
#[doc(hidden)]
pub const fn is_upper_case_of(name: &str, slug: &str) -> bool {
    let (name, slug) = (name.as_bytes(), slug.as_bytes());
    if name.len() != slug.len() {
        return false;
    }
    let mut i = 0;
    while i < name.len() {
        if name[i] != slug[i].to_ascii_uppercase() || slug[i].is_ascii_uppercase() {
            return false;
        }
        i += 1;
    }
    true
}

/// Declares a crate's error codes, once, in its `codes` module: a constant for
/// each (its slug in upper case, else it does not compile), and `ALL`, the
/// list of them. `NOT_FOUND | NORMAL` marks a normal answer
/// ([`ErrorCode::is_normal`]); only a 404 can be one, else it does not compile.
///
/// ```text
/// moss_platform::error_codes! {
///     INVALID_YEAR = "invalid_year", BAD_REQUEST, "The year is not a four-digit year.";
///     NO_PROGRESS = "no_progress", NOT_FOUND | NORMAL, "No progress is stored for the item.";
/// }
/// ```
#[macro_export]
macro_rules! error_codes {
    ($($name:ident = $slug:literal, $status:ident $(| $normal:ident)?, $meaning:literal;)*) => {
        $(
            #[doc = $meaning]
            pub const $name: $crate::api::ErrorCode =
                $crate::api::ErrorCode::from_macro({
                    static DEF: $crate::api::codes::Def = $crate::api::codes::Def {
                        slug: $slug,
                        status: $crate::api::codes::StatusCode::$status,
                        meaning: $meaning,
                        normal: false $(|| $crate::api::codes::$normal)?,
                    };
                    &DEF
                });
            const _: () = assert!(
                !$name.is_normal() || $name.status().as_u16() == 404,
                concat!(stringify!($name), " is a normal answer, but not a 404"),
            );
            const _: () = assert!(
                $crate::api::codes::is_upper_case_of(stringify!($name), $slug),
                concat!(stringify!($name), " is not its slug in upper case: ", $slug),
            );
        )*

        /// Every code declared here.
        pub const ALL: &[$crate::api::ErrorCode] = &[$($name,)*];
    };
}

error_codes! {
    // 400
    BODY_INCOMPLETE = "body_incomplete", BAD_REQUEST, "The request body did not arrive in full.";
    INVALID_CURSOR = "invalid_cursor", BAD_REQUEST, "The pagination cursor is malformed.";
    INVALID_JSON = "invalid_json", BAD_REQUEST, "The JSON body is malformed or has unknown fields.";
    INVALID_KIND = "invalid_kind", BAD_REQUEST, "The kind is not one of the allowed values.";
    INVALID_LIMIT = "invalid_limit", BAD_REQUEST, "The page size is out of range.";
    INVALID_NAME = "invalid_name", BAD_REQUEST, "The name is empty or too long.";
    INVALID_QUERY = "invalid_query", BAD_REQUEST, "The search query is invalid.";
    INVALID_QUERY_STRING = "invalid_query_string", BAD_REQUEST, "The query string is malformed.";
    INVALID_USER = "invalid_user", BAD_REQUEST, "A user field is invalid.";
    SECRET_REQUIRED = "secret_required", BAD_REQUEST, "The secret was left out, but the stored one was saved for another scheme, host or port: send it again. `details.field` names it.";
    // 401
    UNAUTHENTICATED = "unauthenticated", UNAUTHORIZED, "No valid session was sent.";
    // 403
    FORBIDDEN = "forbidden", FORBIDDEN, "The operation needs an administrator.";
    RECENT_SIGN_IN_REQUIRED = "recent_sign_in_required", FORBIDDEN, "The action (adding a passkey, creating a user, an access key or a login code, making a user an admin, setting a password, changing or verifying an email, changing a setting that controls access, adding or changing an app or its secrets, linking an outside account, changing a sign-in provider, approving or refusing a waiting account, unlinking a user's outside account) needs a sign-in in the last 10 minutes; confirm with POST /api/v1/auth/reauthenticate and retry.";
    // 404
    NOT_FOUND = "not_found", NOT_FOUND, "The resource does not exist; `details` names it.";
    // 408
    BODY_TIMEOUT = "body_timeout", REQUEST_TIMEOUT, "The request body did not arrive in time.";
    // 409
    EXPORT_OFF = "export_off", CONFLICT, "The .strm export is off; turn on KOWNIP_EXPORT_STRM_ENABLED first.";
    // 413
    BODY_TOO_LARGE = "body_too_large", PAYLOAD_TOO_LARGE, "The request body is too large.";
    // 415
    UNSUPPORTED_MEDIA_TYPE = "unsupported_media_type", UNSUPPORTED_MEDIA_TYPE, "The request body is not sent as application/json.";
    // 429
    RATE_LIMITED = "rate_limited", TOO_MANY_REQUESTS, "Too many requests; wait for Retry-After.";
    // 500
    INTERNAL = "internal", INTERNAL_SERVER_ERROR, "An internal error; the cause is in the server log.";
    // 501
    NOT_IMPLEMENTED = "not_implemented", NOT_IMPLEMENTED, "The feature is not configured on this server.";
}
