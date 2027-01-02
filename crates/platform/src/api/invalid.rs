//! The `details` of a validation error (`invalid_*` and the other 400s that
//! name one field). The shape is `{ field, expected, got_kind }` plus the
//! limits that apply (`min`, `max`, `allowed`). The bad value itself is never
//! sent back: a field can hold a secret, and the client already has it.

use std::borrow::Cow;

use serde::Serialize;

use super::{bad_request, Error, ErrorCode};

/// The longest field name sent back. A longer one (an unknown JSON key the
/// client sent) is cut.
const MAX_FIELD_CHARS: usize = 64;

/// The kind of value a field takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Expected {
    /// Text; `min` and `max` bound its length.
    String,
    /// A whole number; `min` and `max` bound its value.
    Integer,
    /// A four-digit year.
    Year,
    /// A calendar date such as `2026-01-31`.
    Date,
    /// A duration such as `30s` or `1h`.
    Duration,
    /// An RFC 3339 time such as `2026-01-02T15:04:05Z`.
    Time,
    /// A cursor from an earlier page.
    Cursor,
    /// An absolute file system path.
    AbsolutePath,
    /// An existing directory.
    Directory,
    /// One of the values in `allowed`.
    OneOf,
    /// A list; `min` and `max` bound its length.
    List,
    /// A JSON object.
    Object,
    /// The same id as the one in the path.
    PathId,
}

/// What was wrong with the value sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Got {
    /// Not sent, or empty or blank.
    Missing,
    /// Longer, or with more items, than `max`.
    TooLong,
    /// A number outside `min` and `max`.
    OutOfRange,
    /// Not a whole number.
    NotANumber,
    /// Could not be decoded.
    Malformed,
    /// Not one of `allowed`, or a field the server does not know.
    Unknown,
    /// Does not match another value (the path, or another field).
    Mismatch,
    /// Breaks another rule; the message says which.
    Invalid,
}

impl Got {
    /// `OutOfRange` when `raw` is a whole number, else `NotANumber`.
    pub fn of_integer(raw: &str) -> Got {
        if raw.trim().parse::<i64>().is_ok() {
            Got::OutOfRange
        } else {
            Got::NotANumber
        }
    }
}

/// The `details` of a validation error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Invalid {
    field: Cow<'static, str>,
    expected: Expected,
    got_kind: Got,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed: Option<Vec<Cow<'static, str>>>,
}

impl Invalid {
    /// `field` broke the rule for `expected`, as `got` says.
    pub fn new(field: impl Into<Cow<'static, str>>, expected: Expected, got: Got) -> Invalid {
        let mut field = field.into();
        if field.chars().count() > MAX_FIELD_CHARS {
            field = Cow::Owned(field.chars().take(MAX_FIELD_CHARS).collect());
        }
        Invalid {
            field,
            expected,
            got_kind: got,
            min: None,
            max: None,
            allowed: None,
        }
    }

    /// The lowest value or length allowed.
    pub fn min(mut self, min: impl TryInto<i64>) -> Invalid {
        self.min = min.try_into().ok();
        self
    }

    /// The highest value or length allowed.
    pub fn max(mut self, max: impl TryInto<i64>) -> Invalid {
        self.max = max.try_into().ok();
        self
    }

    /// Both bounds.
    pub fn range(self, min: impl TryInto<i64>, max: impl TryInto<i64>) -> Invalid {
        self.min(min).max(max)
    }

    /// The values the field takes.
    pub fn allowed<T: Into<Cow<'static, str>>>(
        mut self,
        allowed: impl IntoIterator<Item = T>,
    ) -> Invalid {
        self.allowed = Some(allowed.into_iter().map(Into::into).collect());
        self
    }

    /// A 400 with `code`, `message` and these details.
    pub fn error(self, code: ErrorCode, message: impl Into<String>) -> Error {
        bad_request(code, message).with_details(self)
    }
}

/// A 400 `invalid_cursor` for a `cursor` query value that does not decode.
pub fn invalid_cursor() -> Error {
    Invalid::new("cursor", Expected::Cursor, Got::Malformed)
        .error(super::codes::INVALID_CURSOR, "cursor is malformed")
}
