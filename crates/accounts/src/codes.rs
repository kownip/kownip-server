//! The error codes of accounts (see `moss_platform::api::codes`).

moss_platform::error_codes! {
    // 400
    INVALID_PREFERENCE = "invalid_preference", BAD_REQUEST, "The preference value is invalid.";
    // 404
    NO_PREFERENCE = "no_preference", NOT_FOUND | NORMAL, "Nothing is stored for the preference.";
    UNKNOWN_PREFERENCE = "unknown_preference", NOT_FOUND, "No preference has that name.";
    // 429
    TOO_MANY_ATTEMPTS = "too_many_attempts", TOO_MANY_REQUESTS, "Too many failed sign-ins; wait for Retry-After.";
}
