//! What `Yard` and `OutdoorsClient` have in common: the unit's address, headers, time limits, how often to try again.

use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::future::BoxFuture;

use crate::core::Core;
use crate::defaults;
use crate::error::{OutdoorsError, Result};
use crate::json::strip;
use crate::transport::{Headers, Transport};

/// Where a unit answers when nothing else is said.
pub(crate) const DEFAULT_URL: &str = "http://outdoors-orin.local:8130";
/// The environment variable with the unit's address.
const ENV_URL: &str = "PDIGGER_OUTDOORS_URL";
/// What a header's name may hold besides ASCII letters and digits (a token of RFC 9110).
const NAME_SIGNS: &[u8] = b"!#$%&'*+-.^_`|~";
/// What the SDK calls itself.
pub(crate) const USER_AGENT: &str = concat!("pdigger-outdoors-sdk-rust/", env!("CARGO_PKG_VERSION"));

/// What waits.
pub(crate) type Sleep = Arc<dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync>;
/// What gives a number from 0 to 1 for every random wait.
pub(crate) type Random = Arc<dyn Fn() -> f64 + Send + Sync>;

/// How [`Yard`](crate::Yard) and [`OutdoorsClient`](crate::OutdoorsClient) reach a unit. The address alone is enough, and
/// `()` is the usual one: the environment variable `PDIGGER_OUTDOORS_URL`, else `http://outdoors-orin.local:8130`.
///
/// ```
/// use std::time::Duration;
/// use pdigger_outdoors_sdk::{ClientOptions, Yard};
///
/// let yard = Yard::new("outdoors-orin.local:8130")?;
/// let yard = Yard::new(ClientOptions::new().token("secret").timeout(Duration::from_secs(5)))?;
/// # Ok::<(), pdigger_outdoors_sdk::OutdoorsError>(())
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct ClientOptions {
    url: Option<String>,
    token: Option<String>,
    timeout: Duration,
    stream_timeout: Duration,
    retries: u32,
    headers: Headers,
    transport: Option<Arc<dyn Transport>>,
    sleep: Option<Sleep>,
    seed: Option<u64>,
    random: Option<Random>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            url: None,
            token: None,
            timeout: Duration::from_secs(10),
            stream_timeout: Duration::from_secs(15),
            retries: 3,
            headers: Headers::default(),
            transport: None,
            sleep: None,
            seed: None,
            random: None,
        }
    }
}

impl ClientOptions {
    /// The usual ones.
    pub fn new() -> Self {
        Self::default()
    }

    /// The unit's address.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// A bearer token, when a proxy in front of the unit asks for one.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// The longest a request may take without any news (10 s when not given).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The longest a live stream may be silent before it counts as broken (15 s when not given).
    pub fn stream_timeout(mut self, timeout: Duration) -> Self {
        self.stream_timeout = timeout;
        self
    }

    /// How often a failed request is sent again (3 times when not given).
    pub fn retries(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }

    /// One more header to send. It may replace the SDK's `User-Agent`.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.set(name, value);
        self
    }

    /// What sends the requests, such as a `testing::FakeUnit`.
    pub fn transport(mut self, transport: impl Transport) -> Self {
        self.transport = Some(Arc::new(transport));
        self
    }

    /// What waits, in the place of the clock.
    pub fn sleep<F>(mut self, sleep: impl Fn(Duration) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.sleep = Some(Arc::new(move |wait| Box::pin(sleep(wait))));
        self
    }

    /// A seed for the random part of the waits.
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    /// What gives the random part of the waits: a number from 0 (nothing) to 1 (the longest) for each.
    pub fn random(mut self, random: impl Fn() -> f64 + Send + Sync + 'static) -> Self {
        self.random = Some(Arc::new(random));
        self
    }

    /// The connection they describe. The headers are checked in their order (a name, then its value), then the token.
    pub(crate) fn connect(self) -> Result<Arc<Core>> {
        let mut headers = Headers::default();
        for (name, value) in self.headers.iter() {
            if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || NAME_SIGNS.contains(&byte)) {
                return Err(OutdoorsError::invalid("headers", format!("headers: '{name}' is no name of a header")));
            }
            sendable(value, "headers")?;
            headers.set(name, without_blanks(value));
        }
        if headers.get("User-Agent").is_none() {
            headers.set("User-Agent", USER_AGENT);
        }
        if let Some(token) = &self.token {
            sendable(token, "token")?;
            let token = without_blanks(token);
            if !token.is_empty() {
                headers.set("Authorization", &format!("Bearer {token}"));
            }
        }
        let url = base_url(self.url.as_deref(), std::env::var(ENV_URL).ok().as_deref())?;
        let defaults = defaults::current();
        let transport = match self.transport {
            Some(transport) => transport,
            None => defaults::transport()?,
        };
        let clock: Sleep = Arc::new(|wait| Box::pin(tokio::time::sleep(wait)));
        let seed = self.seed.or(defaults.as_ref().map(|d| d.seed)).unwrap_or_else(any_seed);
        let sleep = self.sleep.or(defaults.map(|d| d.sleep)).unwrap_or(clock);
        let random = self.random.unwrap_or_else(|| seeded(seed));
        Ok(Arc::new(Core::new(
            url,
            headers,
            (self.timeout, self.stream_timeout),
            self.retries,
            transport,
            sleep,
            random,
        )))
    }
}

impl fmt::Debug for ClientOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // not the token, the headers, and what the address may hide: they are nobody's business
        f.debug_struct("ClientOptions")
            .field("url", &self.url.as_deref().map(without_secrets))
            .field("timeout", &self.timeout)
            .field("stream_timeout", &self.stream_timeout)
            .field("retries", &self.retries)
            .finish_non_exhaustive()
    }
}

impl From<()> for ClientOptions {
    fn from(_: ()) -> Self {
        Self::default()
    }
}

impl From<&str> for ClientOptions {
    fn from(url: &str) -> Self {
        Self::new().url(url)
    }
}

impl From<String> for ClientOptions {
    fn from(url: String) -> Self {
        Self::new().url(url)
    }
}

/// The unit's address without a path: what was given, else what the environment says, else [`DEFAULT_URL`].
fn base_url(given: Option<&str>, environment: Option<&str>) -> Result<String> {
    let text = given.filter(|url| !url.is_empty()).or(environment.filter(|url| !url.is_empty())).unwrap_or(DEFAULT_URL);
    let text = strip(text);
    let text = if text.contains("://") { text.to_owned() } else { format!("http://{text}") };
    let text = text.trim_end_matches('/');
    let text = text.strip_suffix("/api/v3").unwrap_or(text);
    if text.split_once("://").is_some_and(|(_, rest)| rest.contains('@')) {
        return Err(OutdoorsError::invalid("url", "no user or password in the address: use token or headers"));
    }
    let host = text.split_once("://").map_or("", |(_, rest)| rest.split('/').next().unwrap_or_default());
    let parsed = reqwest::Url::parse(text).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
    // the parser would pass over a line end or a tab in silence: the rest would be another address
    let odd = |c: char| matches!(c, '?' | '#') || c.is_ascii_control();
    if parsed.is_none() || host.is_empty() || text.contains(odd) {
        let shown = without_secrets(text);
        return Err(OutdoorsError::invalid("url", format!("not an address like {DEFAULT_URL}: '{shown}'")));
    }
    Ok(text.to_owned())
}

/// An address as a message shows it (SDK-DESIGN.md, 3.2): of what follows `://` only what lies between the last `@` and
/// the first `?` or `#`; nothing of it when that `@` comes later (a `?` or a `#` may stand in a password).
pub(crate) fn without_secrets(address: &str) -> String {
    let start = address.find("://").map_or(0, |at| at + 3);
    let (scheme, rest) = address.split_at(start);
    let cut = rest.find(['?', '#']).unwrap_or(rest.len());
    match rest.rfind('@') {
        None => format!("{scheme}{}", &rest[..cut]),
        Some(at) if at < cut => format!("{scheme}{}", &rest[at + 1..cut]),
        Some(_) => scheme.to_owned(),
    }
}

/// A library's words with every address in them cut as [`without_secrets`] does: a scheme (a letter, then letters,
/// digits, `+`, `-` and `.`) and `://`, up to a blank, `'`, `"`, `<` or `>`.
pub(crate) fn scrub(words: &str) -> String {
    let in_scheme = |byte: u8| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte);
    let ends = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0b' | '\x0c' | '\'' | '"' | '<' | '>');
    let (mut out, mut rest) = (String::with_capacity(words.len()), words);
    while let Some(at) = rest.find("://") {
        let run = rest.as_bytes()[..at].iter().rev().take_while(|byte| in_scheme(**byte)).count();
        let letter = rest.as_bytes()[at - run..at].iter().position(u8::is_ascii_alphabetic);
        let Some(begin) = letter.map(|first| at - run + first) else {
            out.push_str(&rest[..at + 3]);
            rest = &rest[at + 3..];
            continue;
        };
        let end = rest[at..].find(ends).map_or(rest.len(), |end| at + end);
        out.push_str(&rest[..begin]);
        out.push_str(&without_secrets(&rest[begin..end]));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// An error unless a header takes this value: printable ASCII and blanks. The error does not show the value, because it may
/// be a secret.
fn sendable(value: &str, field: &str) -> Result<()> {
    if value.bytes().all(|byte| matches!(byte, b'\t' | b' '..=b'~')) {
        return Ok(());
    }
    Err(OutdoorsError::invalid(field, format!("{field}: a line end or a character no header takes")))
}

/// A header's value as it is sent: without blanks and tabs at its ends.
fn without_blanks(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}

/// A seed that is another one every time.
fn any_seed() -> u64 {
    static MADE: AtomicU64 = AtomicU64::new(0);
    RandomState::new().hash_one(MADE.fetch_add(1, Ordering::Relaxed))
}

/// Numbers from 0 to 1 that look random (SplitMix64).
pub(crate) fn seeded(seed: u64) -> Random {
    let state = Mutex::new(seed);
    Arc::new(move || {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) as f64 / u64::MAX as f64
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (given, url) in [
            ("http://unit:8130", "http://unit:8130"),
            ("unit:8130", "http://unit:8130"),
            (" https://unit/api/v3/ ", "https://unit"),
            ("http://unit/yard/api/v3", "http://unit/yard"),
            ("http://unit//", "http://unit"),
            ("http://[::1]:8130", "http://[::1]:8130"),
        ] {
            assert_eq!(base_url(Some(given), None).unwrap(), url);
            assert_eq!(base_url(None, Some(given)).unwrap(), url);
            assert_eq!(base_url(Some(given), Some("other")).unwrap(), url);
        }
        assert_eq!(base_url(Some(""), Some("")).unwrap(), DEFAULT_URL);
        for given in [
            " ",
            "ftp://unit",
            "http://",
            "http:///x",
            "http://unit?",
            "http://unit?x=1",
            "http://unit/#",
            "http://a b",
            "http://un\nit",
            "http://un\tit",
            "http://unit/a\u{1}b",
            "http://unit/\u{7f}",
        ] {
            let error = base_url(Some(given), None).unwrap_err();
            assert_eq!((error.code.as_str(), error.field.as_deref()), ("invalid_param", Some("url")), "{given}");
            assert!(error.message.starts_with("not an address like http://outdoors-orin.local:8130: '"), "{error}");
        }
        for secret in [
            "http://me:hidden@unit",
            "me:hidden@unit:8130",
            "http://hidden@uni t:port/x",
            "ftp://me:hid@den@x",
            "http://%zz:hidden@unit",
            "http://me:hid/den@unit:8130",
            "http://unit/a@b",
            "http://unit/?me=hid@den",
        ] {
            let words = "invalid_param: no user or password in the address: use token or headers (field url)";
            assert_eq!(base_url(Some(secret), None).unwrap_err().to_string(), words, "{secret}");
        }
        for (wrong, shown) in [
            ("http://unit:abc/x?key=hidden", "http://unit:abc/x"),
            ("ftp://unit#hidden", "ftp://unit"),
            ("http://uni t", "http://uni t"),
        ] {
            let words = format!("not an address like http://outdoors-orin.local:8130: '{shown}'");
            assert_eq!(base_url(Some(wrong), None).unwrap_err().message, words, "{wrong}");
        }
        assert_eq!(without_secrets("no address"), "no address");
    }

    #[test]
    fn the_random_part() {
        let numbers = |seed| {
            let random = seeded(seed);
            [random(), random(), random()]
        };
        assert_eq!(numbers(7), numbers(7));
        assert_ne!(numbers(7), numbers(8));
        assert!(numbers(7).iter().all(|x| (0.0..=1.0).contains(x)));
        // the numbers everybody's SplitMix64 gives
        let known = [0xe220_a839_7b1d_cdaf_u64, 0x6e78_9e6a_a1b9_65f4, 0x06c4_5d18_8009_454f];
        assert_eq!(numbers(0), known.map(|number| number as f64 / u64::MAX as f64));
        assert_ne!(any_seed(), any_seed());
    }

    #[test]
    fn what_no_header_takes() {
        for value in ["", "two\twords and ~"] {
            sendable(value, "token").unwrap();
        }
        for value in ["secret\n", "sec\r\nX-Other: 1", "\u{441}ecret", "secret\u{7f}", "secret\0"] {
            let error = sendable(value, "token").unwrap_err();
            assert_eq!(
                error.to_string(),
                "invalid_param: token: a line end or a character no header takes (field token)"
            );
        }
    }

    #[test]
    fn secrets_are_not_shown() {
        let options = ClientOptions::from("http://unit".to_owned()).token("secret").header("X-Key", "secret");
        let shown = format!("{options:?}");
        assert!(shown.contains("http://unit") && !shown.contains("secret"), "{shown}");
        let shown = format!("{:?}", ClientOptions::from("https://me:hidden@unit/?key=hidden#hidden"));
        assert!(shown.contains(r#"url: Some("https://unit/")"#) && !shown.contains("hidden"), "{shown}");
    }

    /// The shared vectors (`inputs.json`): what a message shows of an address, and of a library's words.
    #[test]
    fn what_messages_show_of_addresses() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/vectors/inputs.json");
        let inputs: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for (table, cut) in [("secrets", without_secrets as fn(&str) -> String), ("scrub", scrub)] {
            let rows = inputs[table].as_array().unwrap();
            assert!(rows.len() >= 4, "{table}");
            for row in rows {
                let (given, shown) = (row[0].as_str().unwrap(), row[1].as_str().unwrap());
                assert_eq!(cut(given), shown, "{table}: {given}");
            }
        }
        // a scheme begins with a letter; one that is none leaves the words as they are
        assert_eq!(scrub("1://me:hidden@x and 2a+b.c://me:hidden@y?z"), "1://me:hidden@x and 2a+b.c://y");
    }
}
