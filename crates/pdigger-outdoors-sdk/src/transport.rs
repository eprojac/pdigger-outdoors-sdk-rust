//! How requests are sent: the trait every request goes through, and the usual one, on `reqwest`.
//!
//! Tests put another one in its place (see the `testing` module), so they need no network.

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures::future::BoxFuture;
use futures::stream::{self, Stream, StreamExt};

use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::settings::scrub;

/// The longest time to connect.
const CONNECT: Duration = Duration::from_secs(5);

/// One HTTP request. It is always a `GET`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Request {
    /// The whole address, with the query.
    pub url: String,
    /// The headers.
    pub headers: Headers,
}

impl Request {
    /// A request for this address with these headers.
    pub fn new(url: impl Into<String>, headers: Headers) -> Self {
        Self { url: url.into(), headers }
    }
}

/// The headers of a request or of a reply.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Headers(Vec<(String, String)>);

impl Headers {
    /// The value of a header, whatever case its name is written in.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value)
    }

    /// Gives a header this value.
    pub fn set(&mut self, name: &str, value: &str) {
        self.0.retain(|(key, _)| !key.eq_ignore_ascii_case(name));
        self.0.push((name.to_owned(), value.to_owned()));
    }

    /// All names and values.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value.as_str()))
    }
}

impl<K: Into<String>, V: Into<String>> FromIterator<(K, V)> for Headers {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(headers: I) -> Self {
        Self(headers.into_iter().map(|(key, value)| (key.into(), value.into())).collect())
    }
}

/// An HTTP reply.
#[derive(Debug)]
#[non_exhaustive]
pub struct Response {
    /// The status.
    pub status: u16,
    /// The headers.
    pub headers: Headers,
    /// The body.
    pub body: Body,
}

impl Response {
    /// A reply with this status, these headers and this body.
    pub fn new(status: u16, headers: Headers, body: Body) -> Self {
        Self { status, headers, body }
    }
}

/// The body of a reply, piece by piece. The connection closes when it is dropped.
pub struct Body(Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>);

impl Body {
    /// A body that is there at once.
    pub fn of_bytes(bytes: impl Into<Bytes>) -> Self {
        let bytes: Bytes = bytes.into();
        Self::of_pieces(stream::iter((!bytes.is_empty()).then_some(Ok(bytes))))
    }

    /// A body that comes in pieces; an error is a connection that broke.
    pub fn of_pieces(pieces: impl Stream<Item = Result<Bytes>> + Send + 'static) -> Self {
        Self(Box::pin(pieces))
    }

    /// The whole body; an error when it breaks off, or when nothing comes for so long.
    pub(crate) async fn whole(self, silence: Duration) -> Result<Bytes> {
        self.first(usize::MAX, silence).await
    }

    /// At most the first `most` bytes of the body: what follows is not read. Errors as of [`Body::whole`].
    pub(crate) async fn first(mut self, most: usize, silence: Duration) -> Result<Bytes> {
        let mut all = BytesMut::new();
        while all.len() < most
            && let Some(piece) = within(silence, self.next()).await?.transpose()?
        {
            all.extend_from_slice(&piece);
        }
        all.truncate(most);
        Ok(all.freeze())
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Body")
    }
}

impl Stream for Body {
    type Item = Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.as_mut().poll_next(cx)
    }
}

/// What comes, or a `transport` error when it takes longer than this.
pub(crate) async fn within<T>(silence: Duration, what: impl Future<Output = T>) -> Result<T> {
    let late = |_| OutdoorsError::new(ErrorCode::Transport, format!("nothing came for {} s", silence.as_secs_f64()));
    tokio::time::timeout(silence, what).await.map_err(late)
}

/// Sends requests. Implement it to put the SDK on another HTTP library.
///
/// A reply of any status is `Ok`, redirects too. An error is a request without a reply, with the code
/// [`ErrorCode::Transport`]. How long a reply may take is watched by the SDK, which drops the future then.
pub trait Transport: Send + Sync + 'static {
    /// Sends a request.
    fn send(&self, request: Request) -> BoxFuture<'static, Result<Response>>;
}

/// The usual transport: HTTP/1.1 with `reqwest`, TLS with `rustls`. It honours `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`.
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    /// A transport with connections of its own.
    pub fn new() -> Result<Self> {
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT)
            .tcp_keepalive(Duration::from_secs(30));
        Ok(Self { client: builder.build().map_err(no_reply)? })
    }
}

impl Transport for ReqwestTransport {
    fn send(&self, request: Request) -> BoxFuture<'static, Result<Response>> {
        let mut builder = self.client.get(&request.url);
        for (name, value) in request.headers.iter() {
            builder = builder.header(name, value);
        }
        Box::pin(async move {
            let reply = builder.send().await.map_err(no_reply)?;
            let status = reply.status().as_u16();
            let text = |value: &[u8]| String::from_utf8_lossy(value).into_owned();
            let headers = reply.headers().iter().map(|(name, value)| (name.as_str(), text(value.as_bytes()))).collect();
            let pieces = stream::try_unfold(reply, |mut reply| async move {
                Ok(reply.chunk().await.map_err(no_reply)?.map(|piece| (piece, reply)))
            });
            Ok(Response::new(status, headers, Body::of_pieces(pieces)))
        })
    }
}

/// The error of a request that got no usable reply, with all that `reqwest` says about it but the address (it may hold
/// secrets; whoever asked names what was asked).
fn no_reply(error: reqwest::Error) -> OutdoorsError {
    cut(error.without_url())
}

/// A `transport` error in the words of this error and of all it wraps, every address in them cut (3.2). It keeps the
/// error as its source only when cutting changed nothing.
fn cut(error: impl std::error::Error + Send + Sync + 'static) -> OutdoorsError {
    let mut said = Vec::new();
    let mut level: Option<&(dyn std::error::Error + 'static)> = Some(&error);
    while let Some(now) = level {
        said.push(now.to_string());
        level = now.source();
    }
    let shown: Vec<String> = said.iter().map(String::as_str).map(scrub).collect();
    let failure = OutdoorsError::new(ErrorCode::Transport, shown.join(": "));
    if shown == said { failure.with_source(error) } else { failure }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library's error: its words, and what it wraps.
    #[derive(Debug)]
    struct Library(&'static str, Option<std::io::Error>);

    impl fmt::Display for Library {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    impl std::error::Error for Library {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1.as_ref().map(|deeper| deeper as _)
        }
    }

    #[test]
    fn a_library_error_is_kept_only_when_it_names_no_secret() {
        let secret = "connect to https://me:hidden@files.example/x?sig=SECRET refused";
        for library in [Library("error sending request", Some(std::io::Error::other(secret))), Library(secret, None)] {
            let failure = cut(library);
            assert_eq!(failure.code, ErrorCode::Transport);
            assert!(failure.message.ends_with("connect to https://files.example/x refused"), "{failure}");
            assert!(std::error::Error::source(&failure).is_none());
        }
        let clean = cut(Library("error sending request", Some(std::io::Error::other("connection refused"))));
        assert_eq!(clean.message, "error sending request: connection refused");
        assert!(std::error::Error::source(&clean).is_some());
    }

    #[tokio::test]
    async fn the_first_bytes_of_a_body() {
        let pieces = || futures::stream::iter([Ok(Bytes::from("abc")), Ok(Bytes::from("def"))]);
        let silence = Duration::from_secs(1);
        assert_eq!(Body::of_pieces(pieces()).first(4, silence).await.unwrap(), "abcd");
        assert_eq!(Body::of_pieces(pieces()).whole(silence).await.unwrap(), "abcdef");
        // what follows the first bytes is not read: here, a connection that broke
        let broken =
            futures::stream::iter([Ok(Bytes::from("abc")), Err(OutdoorsError::new(ErrorCode::Transport, "x"))]);
        assert_eq!(Body::of_pieces(broken).first(3, silence).await.unwrap(), "abc");
    }
}
