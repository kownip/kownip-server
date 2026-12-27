use crate::{
    error::{Error, EOF},
    source, verr,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusError {
    pub code: u16,
    pub retry_after: u32,
}

fn status_error(
    code: u16,
    message: impl Into<String>,
    retry_after: u32,
    cause: Option<&Error>,
) -> Error {
    let message = message.into();
    let status = StatusError { code, retry_after };
    match (code == 404, cause) {
        (true, Some(cause)) if !cause.is(&source::ERR_NOT_FOUND) => {
            let combined = Error::wrap_all(
                message.clone(),
                &[cause.clone(), source::ERR_NOT_FOUND.clone()],
            );
            Error::value_wrap(message, status, &combined)
        }
        (true, Some(cause)) => Error::value_wrap(message, status, cause),
        (true, None) => Error::value_wrap(message, status, &source::ERR_NOT_FOUND),
        (false, Some(cause)) => Error::value_wrap(message, status, cause),
        (false, None) => Error::value(message, status),
    }
}
pub fn bad_request(message: impl Into<String>) -> Error {
    status_error(400, message, 0, None)
}
pub fn not_found(message: impl Into<String>) -> Error {
    status_error(404, message, 0, None)
}
pub fn unsupported_format(message: impl Into<String>) -> Error {
    status_error(404, message, 0, Some(&verr::ERR_UNSUPPORTED_FORMAT))
}
pub fn unsupported_transcode(message: impl Into<String>) -> Error {
    unsupported_format(message)
}
pub fn unsupported_codec_error(code: u16, message: impl Into<String>) -> Error {
    status_error(code, message, 0, Some(&verr::ERR_UNSUPPORTED_CODEC))
}
pub fn retryable(code: u16, seconds: u32, message: impl Into<String>) -> Error {
    status_error(code, message, seconds, None)
}
pub fn bad_gateway(message: impl Into<String>) -> Error {
    status_error(502, message, 0, None)
}
/// The film cannot be converted, now or later: a 502 like a passing failure of
/// the encoder, told apart by its cause.
pub fn conversion_refused(cause: &Error) -> Error {
    status_error(502, cause.message().to_string(), 0, Some(cause))
}
pub fn not_implemented(message: impl Into<String>) -> Error {
    status_error(501, message, 0, None)
}
pub fn range_not_satisfiable() -> Error {
    status_error(416, "requested range not satisfiable", 0, None)
}
pub fn unavailable(message: impl Into<String>) -> Error {
    status_error(503, message, 0, None)
}
/// A read that another request runs did not end in time: ask again.
pub fn still_reading(message: impl Into<String>) -> Error {
    status_error(503, message, 1, None)
}
/// One segment is over a cap. The rest of its track can be served.
pub fn segment_too_large(message: impl Into<String>) -> Error {
    status_error(413, message, 0, None)
}
/// The status for a source that failed to open, or failed to read bytes it
/// has. 404 when the source does not know the id, or when the bytes end
/// early (a truncated file, which the reference answers 404 too). 502 for
/// any other failure: the file exists but its bytes could not be fetched,
/// for example a disk error or an upstream (a Usenet provider) that refused
/// the connection. A client takes a 404 as "the file is gone", so a failure
/// that can pass must never answer it.
pub fn source_failed(message: impl Into<String>, cause: Option<&Error>) -> Error {
    match cause {
        Some(cause) if !cause.same(&EOF) && !cause.is(&source::ERR_NOT_FOUND) => {
            status_error(502, message, 0, Some(cause))
        }
        _ => not_found(message),
    }
}
pub fn status_code(error: &Error) -> u16 {
    error.direct_value::<StatusError>().map_or(500, |e| e.code)
}
pub fn retry_after(error: &Error) -> u32 {
    error
        .downcast_ref::<StatusError>()
        .map_or(0, |e| e.retry_after)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_failures_say_whose_fault() {
        let gone = source_failed("failed to open", Some(&source::ERR_NOT_FOUND));
        assert_eq!(status_code(&gone), 404);
        assert!(gone.is(&source::ERR_NOT_FOUND));
        let short = source_failed("failed to read", Some(&EOF));
        assert_eq!(status_code(&short), 404);
        assert_eq!(status_code(&source_failed("failed to read", None)), 404);
        let refused = Error::new("provider refused the connection");
        let upstream = source_failed("failed to open", Some(&refused));
        assert_eq!(status_code(&upstream), 502);
        assert_eq!(upstream.message(), "failed to open");
        assert!(upstream.is(&refused));
        assert!(!upstream.is(&source::ERR_NOT_FOUND));
    }
}
