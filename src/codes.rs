//! The error codes of the server: sign-in, outside providers and health (see `moss_platform::api::codes`).

moss_platform::error_codes! {
    // 400
    INVALID_CLIENT_FIELD = "invalid_client_field", BAD_REQUEST, "A client field is invalid; the message names it.";
    INVALID_DEVICE = "invalid_device", BAD_REQUEST, "A device field is empty, longer than 128 characters or has a control character; `details.field` names it.";
    INVALID_PASSKEY_NAME = "invalid_passkey_name", BAD_REQUEST, "The passkey name must be 1 to 64 characters.";
    INVALID_PASSWORD = "invalid_password", BAD_REQUEST, "The new password does not meet the rules.";
    INVALID_PROOF_REQUEST = "invalid_proof_request", BAD_REQUEST, "The challenge or the address of a proof is invalid; `details.field` names it.";
    INVALID_PROVIDER_FIELD = "invalid_provider_field", BAD_REQUEST, "A sign-in provider field is invalid; `details.field` names it and the message says why.";
    INVALID_TTL = "invalid_ttl", BAD_REQUEST, "ttl_minutes must be 1 to 10080.";
    INVALID_USERNAME = "invalid_username", BAD_REQUEST, "The username does not meet the rules.";
    PASSKEY_REJECTED = "passkey_rejected", BAD_REQUEST, "The authenticator response was not accepted.";
    // 401
    INVALID_CREDENTIALS = "invalid_credentials", UNAUTHORIZED, "The username or password is wrong.";
    INVALID_LOGIN_CODE = "invalid_login_code", UNAUTHORIZED, "The login code is invalid, used or expired.";
    // 403
    DAV_NEEDS_HTTPS = "dav_needs_https", FORBIDDEN, "HTTPS is on and WebDAV was asked for on the plain HTTP port; use the https address.";
    PASSWORD_SIGNIN_OFF = "password_signin_off", FORBIDDEN, "Password sign-in is off. Sign in with a passkey or a one-time code.";
    PROOF_REFUSED = "proof_refused", FORBIDDEN, "The proof is for an address inside a house, but the request came from the internet.";
    PUBLIC_URL_MISMATCH = "public_url_mismatch", FORBIDDEN, "Outside sign-ins start only from a page on KOWNIP_SERVER_PUBLIC_URL; `details.public_url` names it.";
    // 404
    DEVICE_SIGN_IN_NOT_FOUND = "device_sign_in_not_found", NOT_FOUND, "No device sign-in has the code or secret: it is unknown, denied or expired.";
    // 409
    ALREADY_SET_UP = "already_set_up", CONFLICT, "An administrator already exists.";
    CLIENT_IS_PUBLIC = "client_is_public", CONFLICT, "A public client has no secrets.";
    DEVICE_SIGN_IN_APPROVED = "device_sign_in_approved", CONFLICT, "The device sign-in is approved already.";
    DEVICE_SIGN_IN_PENDING = "device_sign_in_pending", CONFLICT, "Nobody approved the device sign-in yet; poll again.";
    ISSUER_HAS_LINKS = "issuer_has_links", CONFLICT, "People have linked accounts from the issuer, so it cannot change; add a new provider instead.";
    ISSUER_TAKEN = "issuer_taken", CONFLICT, "Another sign-in provider uses the issuer.";
    LAST_SIGN_IN_METHOD = "last_sign_in_method", CONFLICT, "The change would leave the account, or every administrator, with no way to sign in.";
    OIDC_UNAVAILABLE = "oidc_unavailable", CONFLICT, "Signing in to other apps needs KOWNIP_SERVER_PUBLIC_URL set to an https address.";
    PASSKEY_EXISTS = "passkey_exists", CONFLICT, "The passkey is already registered.";
    PASSKEYS_UNAVAILABLE = "passkeys_unavailable", CONFLICT, "Passkeys are off. They need KOWNIP_ACCOUNTS_SIGNIN_METHODS both or passkey and KOWNIP_SERVER_PUBLIC_URL set to an https address with a host name.";
    PROVIDER_HAS_DEPENDENTS = "provider_has_dependents", CONFLICT, "People can sign in only with this provider; `details.count` says how many. Retry with `?dependents=remove`.";
    PROVIDER_LABEL_TAKEN = "provider_label_taken", CONFLICT, "Another sign-in provider has the label.";
    PUBLIC_URL_REQUIRED = "public_url_required", CONFLICT, "Outside sign-in needs KOWNIP_SERVER_PUBLIC_URL: the provider sends people back to it.";
    REAUTHENTICATION_REQUIRED = "reauthentication_required", CONFLICT, "The app asked the user to sign in again; sign in and retry.";
    SIGNIN_PROVIDER_OFF = "signin_provider_off", CONFLICT, "The sign-in provider is turned off.";
    TOO_MANY_SECRETS = "too_many_secrets", CONFLICT, "The client keeps the most secrets allowed.";
    // 502
    SIGNIN_PROVIDER_UNREACHABLE = "signin_provider_unreachable", BAD_GATEWAY, "The sign-in provider could not be used; `details.class` says why.";
    // 503
    SIGNIN_BUSY = "signin_busy", SERVICE_UNAVAILABLE, "Too many outside sign-ins are in progress; retry in a minute.";
    UNHEALTHY = "unhealthy", SERVICE_UNAVAILABLE, "The database is unreachable.";
}
