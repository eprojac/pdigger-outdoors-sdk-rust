//! The one error type, [`OutdoorsError`], and its codes.

use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use crate::json;

/// What every call of the SDK gives.
pub type Result<T, E = OutdoorsError> = std::result::Result<T, E>;

macro_rules! error_codes {
    ($($(#[$doc:meta])* $name:ident = $text:literal,)*) => {
        /// Every error code. The codes stay the same between versions, the words of a message may not: decide on the code.
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum ErrorCode {
            $($(#[$doc])* $name,)*
            /// A code of the unit that this version of the SDK does not know.
            Other(String),
        }

        impl ErrorCode {
            /// The code as the API writes it, such as `not_found`.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$name => $text,)*
                    Self::Other(code) => code,
                }
            }
        }

        impl From<&str> for ErrorCode {
            fn from(code: &str) -> Self {
                match code {
                    $($text => Self::$name,)*
                    _ => Self::Other(code.to_owned()),
                }
            }
        }
    };
}

error_codes! {
    /// A parameter is missing, unknown, repeated or out of range ([`OutdoorsError::field`] names it).
    InvalidParam = "invalid_param",
    /// There is no such stream, place, visit or page.
    NotFound = "not_found",
    /// Nothing is stored for what was asked.
    NoData = "no_data",
    /// The API has no such method.
    MethodNotAllowed = "method_not_allowed",
    /// Too many requests or open streams: wait [`OutdoorsError::retry_ms`].
    TooManyRequests = "too_many_requests",
    /// The unit failed.
    Internal = "internal",
    /// The unit is starting: wait [`OutdoorsError::retry_ms`].
    NotReady = "not_ready",
    /// The unit does not answer this address or token (HTTP 401 or 403).
    Forbidden = "forbidden",
    /// No usable HTTP reply: the connection failed, broke or took too long.
    Transport = "transport",
    /// A reply, or a recording, that is not what the API documents.
    Decode = "decode",
    /// A live stream gave up connecting again, or a closed client was used.
    StreamClosed = "stream_closed",
    /// `wait_for` waited in vain.
    Timeout = "timeout",
    /// There are several places: say which one.
    WhichPlace = "which_place",
    /// A file could not be read or written (only in Rust: other languages have an error of their own for it).
    Io = "io",
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<str> for ErrorCode {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for ErrorCode {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// An error of the unit's API or of the SDK.
#[derive(Clone)]
#[non_exhaustive]
pub struct OutdoorsError {
    /// The stable code.
    pub code: ErrorCode,
    /// What happened, in words.
    pub message: String,
    /// The HTTP status, when there was an HTTP reply.
    pub status: Option<u16>,
    /// The parameter at fault, if any.
    pub field: Option<String>,
    /// How long the unit asks to wait before the next try, in milliseconds.
    pub retry_ms: Option<u64>,
    /// The error reply's JSON object, when there was one.
    pub body: Option<Box<Value>>,
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
}

impl OutdoorsError {
    /// An error with this code and message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), status: None, field: None, retry_ms: None, body: None, source: None }
    }

    /// The same error about this parameter.
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// The same error of a reply with this status.
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    /// The same error of a unit that asks to wait this long.
    pub fn with_retry_ms(mut self, retry_ms: u64) -> Self {
        self.retry_ms = Some(retry_ms);
        self
    }

    /// The same error caused by `source`.
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Arc::new(source));
        self
    }

    /// Whether the same call may work a little later: no reply at all, or HTTP 429, 502, 503 or 504.
    pub fn is_retryable(&self) -> bool {
        self.code == ErrorCode::Transport || matches!(self.status, Some(429 | 502..=504))
    }

    pub(crate) fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidParam, message).with_field(field)
    }

    pub(crate) fn decode(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Decode, message)
    }

    pub(crate) fn no_data(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NoData, message)
    }

    /// A file that could not be read or written.
    pub(crate) fn io(path: &str, error: std::io::Error) -> Self {
        Self::from(error).about(path)
    }

    /// The same error, with what it is about before its words.
    pub(crate) fn about(mut self, what: &str) -> Self {
        self.message = format!("{what}: {}", self.message);
        self
    }

    /// The error of an HTTP error reply: its JSON error body when it has one, else a code from the status. The wait is the
    /// body's `retry_ms`, else the header `Retry-After` when it is a number of seconds.
    pub(crate) fn from_reply(status: u16, content: &[u8], retry_after: Option<&str>) -> Self {
        let wait = retry_after.and_then(retry_after_ms);
        let body = std::str::from_utf8(content).ok().and_then(|text| json::parse(text).ok());
        let mut error = match body.as_ref().and_then(|body| coded(body, wait)) {
            Some(error) => Self { body: body.map(|body| Box::new(body.to_value())), ..error },
            None => {
                let text: String = json::strip(&String::from_utf8_lossy(content)).chars().take(200).collect();
                let message = if text.is_empty() { format!("HTTP {status}") } else { text };
                Self { retry_ms: wait, ..Self::new(code_of(status), message) }
            }
        };
        error.status = Some(status);
        error
    }
}

/// The error that an API error body tells of.
fn coded(body: &json::Json, wait: Option<u64>) -> Option<OutdoorsError> {
    let error = body.object()?.get("error")?.object()?;
    let code = error.get("code")?.text()?;
    let text = |key| error.get(key).and_then(json::Json::text).filter(|text| !text.is_empty() || key != "message");
    let retry_ms = error.get("retry_ms").and_then(json::Json::number).filter(|ms| (0.0..1e12).contains(ms));
    Some(OutdoorsError {
        field: text("field").map(str::to_owned),
        retry_ms: retry_ms.map(|ms| ms as u64).or(wait),
        ..OutdoorsError::new(ErrorCode::from(code), text("message").unwrap_or(code))
    })
}

/// The code of an error reply without the API's JSON error body (a proxy's page, say).
fn code_of(status: u16) -> ErrorCode {
    match status {
        400 => ErrorCode::InvalidParam,
        401 | 403 => ErrorCode::Forbidden,
        404 => ErrorCode::NotFound,
        405 => ErrorCode::MethodNotAllowed,
        429 => ErrorCode::TooManyRequests,
        503 => ErrorCode::NotReady,
        500..=599 => ErrorCode::Internal,
        _ => ErrorCode::Decode,
    }
}

/// `Retry-After: <seconds>` in milliseconds (an HTTP date there is not read).
fn retry_after_ms(text: &str) -> Option<u64> {
    let text = json::strip(text);
    let digits = (1..=6).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_digit());
    digits.then(|| text.parse::<u64>().unwrap_or_default() * 1000)
}

impl From<std::io::Error> for OutdoorsError {
    fn from(error: std::io::Error) -> Self {
        Self::new(ErrorCode::Io, error.to_string()).with_source(error)
    }
}

impl fmt::Display for OutdoorsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(status) = self.status {
            write!(f, "HTTP {status} ")?;
        }
        write!(f, "{}: {}", self.code, self.message)?;
        match self.field.as_deref() {
            None | Some("") => Ok(()),
            Some(field) => write!(f, " (field {field})"),
        }
    }
}

impl fmt::Debug for OutdoorsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OutdoorsError({self})")
    }
}

impl std::error::Error for OutdoorsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_ref().map(|source| source.as_ref() as _)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reply (its status, body, and `Retry-After`) and the error it is: its code, its wait, and whether trying again helps.
    type Case<'a> = (u16, &'a [u8], Option<&'a str>, &'a str, Option<u64>, bool);

    #[test]
    fn error_replies() {
        let deep = "[".repeat(100_000);
        let cases: [Case<'_>; 25] = [
            (
                503,
                br#"{"error": {"code": "not_ready", "message": "m", "retry_ms": 1500}}"#,
                None,
                "not_ready",
                Some(1500),
                true,
            ),
            (429, br#"{"error": {"code": "too_many_requests"}}"#, Some("2"), "too_many_requests", Some(2000), true),
            (429, br#"{"error": {"code": "x", "retry_ms": true}}"#, Some("soon"), "x", None, true),
            (429, br#"{"error": {"code": "x", "retry_ms": -1}}"#, Some(" 3 "), "x", Some(3000), true),
            (404, br#"{"error": {"code": 5}}"#, None, "not_found", None, false),
            (404, br#"{"error": "x"}"#, None, "not_found", None, false),
            (404, br#"{"error": {"code": "x", "a": NaN}}"#, None, "not_found", None, false),
            (400, b"[]", None, "invalid_param", None, false),
            (401, b"", None, "forbidden", None, false),
            (403, b"", None, "forbidden", None, false),
            (405, b"", None, "method_not_allowed", None, false),
            (429, b"", None, "too_many_requests", None, true),
            (500, b"\xff", None, "internal", None, false),
            (502, b"<html>", Some("1234567"), "internal", None, true),
            (503, b"", Some(""), "not_ready", None, true),
            (410, b"gone", None, "decode", None, false),
            (599, b"", None, "internal", None, false),
            (600, b"", None, "decode", None, false),
            (500, deep.as_bytes(), None, "internal", None, false),
            (503, b"<html>", Some(" 7 "), "not_ready", Some(7000), true),
            (429, br#"{"error": {"code": "x"}}"#, Some("\u{b2}"), "x", None, true),
            (429, br#"{"error": {"code": "x", "retry_ms": 1e12}}"#, Some("999999"), "x", Some(999_999_000), true),
            (429, br#"{"error": {"code": "x", "retry_ms": 999999999999.9}}"#, None, "x", Some(999_999_999_999), true),
            (429, br#"{"error": {"code": "x", "retry_ms": 0}}"#, Some("5"), "x", Some(0), true),
            (429, br#"{"error": {"code": "x"}}"#, Some("+5"), "x", None, true),
        ];
        for (status, content, retry_after, code, retry_ms, retryable) in cases {
            let error = OutdoorsError::from_reply(status, content, retry_after);
            let got = (error.code.as_str(), error.status, error.retry_ms, error.is_retryable());
            assert_eq!(got, (code, Some(status), retry_ms, retryable));
            assert!(!error.message.is_empty());
        }
    }

    #[test]
    fn words_of_replies() {
        let message = |status, content: &[u8]| OutdoorsError::from_reply(status, content, None).message;
        assert_eq!(message(404, b" "), "HTTP 404");
        assert_eq!(message(410, " gone\u{2003}".as_bytes()), "gone");
        assert_eq!(message(500, "\u{436}".repeat(300).as_bytes()), "\u{436}".repeat(200));
        assert_eq!(message(418, br#"{"error": {"code": "teapot", "message": ""}}"#), "teapot");
        let error = OutdoorsError::from_reply(400, br#"{"error": {"code": "x", "message": "m", "field": ""}}"#, None);
        assert_eq!((error.field.as_deref(), error.to_string().as_str()), (Some(""), "HTTP 400 x: m"));
        assert_eq!(error.body.unwrap()["error"]["message"], "m");
        let body = serde_json::json!({"error": {"code": "x", "message": "m", "field": "f", "more": [1]}});
        let error = OutdoorsError::from_reply(400, body.to_string().as_bytes(), None);
        assert_eq!((error.field.as_deref(), error.body), (Some("f"), Some(Box::new(body))));
        let error = OutdoorsError::from_reply(500, &[b" \n", "x".repeat(300).as_bytes()].concat(), None);
        assert_eq!((error.message, error.body), ("x".repeat(200), None));
    }
}
