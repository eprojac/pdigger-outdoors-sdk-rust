//! What sends requests, tries them again, and waits (SDK-DESIGN.md, 3.2).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use futures::stream::StreamExt;

use crate::calls::{Call, Fetch, JSON, Open, Reply, list_places, list_streams};
use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::json::strip;
use crate::settings::{Random, Sleep};
use crate::text::Names;
use crate::transport::{Body, Headers, Request, Response, Transport, within};

/// A unit that asks to wait longer than this is not waited for.
pub(crate) const MAX_WAIT_MS: u64 = 30_000;
/// The random part of a wait is at most this, doubled with every try.
const BASE_S: f64 = 0.25;
/// And never more than this.
const LONGEST_S: f64 = 5.0;

/// A connection to a unit.
pub(crate) struct Core {
    pub(crate) url: String,
    headers: Headers,
    timeout: Duration,
    stream_timeout: Duration,
    retries: u32,
    transport: Arc<dyn Transport>,
    sleep: Sleep,
    random: Random,
    closed: AtomicBool,
    names: Mutex<Option<Arc<Names>>>,
}

impl Core {
    pub(crate) fn new(
        url: String,
        headers: Headers,
        (timeout, stream_timeout): (Duration, Duration),
        retries: u32,
        transport: Arc<dyn Transport>,
        sleep: Sleep,
        random: Random,
    ) -> Self {
        let (closed, names) = (AtomicBool::new(false), Mutex::new(None));
        Self { url, headers, timeout, stream_timeout, retries, transport, sleep, random, closed, names }
    }

    /// What the SDK calls itself in its requests.
    pub(crate) fn user_agent(&self) -> &str {
        self.headers.get("User-Agent").unwrap_or_default()
    }

    /// Nothing more is sent.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    async fn send<R>(&self, call: &Call<R>, silence: Duration) -> Result<Response> {
        let operation = call.operation;
        if self.closed.load(Ordering::Relaxed) {
            return Err(OutdoorsError::new(ErrorCode::StreamClosed, format!("{operation}: the client is closed")));
        }
        let mut headers = self.headers.clone();
        headers.set("Accept", call.accept);
        if let Some(id) = call.last_event_id {
            headers.set("Last-Event-ID", &id.to_string());
        }
        let request = Request::new(format!("{}{}", self.url, call.target()), headers);
        let reply = within(silence, self.transport.send(request)).await.and_then(std::convert::identity);
        reply.map_err(|error| error.about(operation))
    }

    /// Sends a request once; the whole reply.
    async fn reply<T: 'static>(&self, call: &Fetch<T>) -> Result<Reply> {
        let Response { status, headers, body } = self.send(call, self.timeout).await?;
        let content = match body.whole(self.timeout).await {
            Ok(content) => content,
            Err(error) if status < 400 => return Err(error.about(call.operation)),
            Err(_) => Bytes::new(), // an error reply whose body broke has none
        };
        if status >= 400 {
            return Err(OutdoorsError::from_reply(status, &content, headers.get("Retry-After")));
        }
        documented(call, status, &headers)?;
        Ok(Reply { status, headers, content })
    }

    /// Opens a stream once.
    async fn open(&self, call: &Open) -> Result<Connection> {
        let Response { status, headers, body } = self.send(call, self.stream_timeout).await?;
        if status >= 400 {
            let content = body.whole(self.stream_timeout).await.unwrap_or_default();
            return Err(OutdoorsError::from_reply(status, &content, headers.get("Retry-After")));
        }
        documented(call, status, &headers)?;
        Ok(Connection { body, silence: self.stream_timeout })
    }

    /// Sends a call, trying again when that may help (no reply, 429, 502, 503, 504), and reads its reply.
    pub(crate) async fn fetch<T: 'static>(&self, call: &Fetch<T>) -> Result<T> {
        call.read(&self.tried(call.operation, self.retries, || self.reply(call)).await?)
    }

    /// Opens a stream, trying again like `fetch`, or only once.
    pub(crate) async fn connect(&self, call: &Open, again: bool) -> Result<Connection> {
        let retries = if again { self.retries } else { 0 };
        self.tried(call.operation, retries, || self.open(call)).await
    }

    async fn tried<T, F>(&self, operation: &str, retries: u32, attempt: impl Fn() -> F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        let mut tries = 0;
        loop {
            match attempt().await {
                Err(error) if error.is_retryable() && tries < retries && error.retry_ms <= Some(MAX_WAIT_MS) => {
                    let wait = self.delay(tries, Some(&error));
                    log::debug!("{operation}: {error}; trying again in {:.2} s", wait.as_secs_f64());
                    tries += 1;
                    self.wait(wait).await;
                }
                done => return done,
            }
        }
    }

    /// How long to wait before try number `attempt`: what the unit asks for, and a random time on top, so that those who
    /// were sent away together do not all come back together. A random number that is none (NaN, infinite) counts as 0.
    pub(crate) fn delay(&self, attempt: u32, error: Option<&OutdoorsError>) -> Duration {
        let asked = error.and_then(|error| error.retry_ms).unwrap_or(0);
        let ceiling = LONGEST_S.min(BASE_S * 2f64.powi(attempt.min(60) as i32));
        let share = (self.random)();
        let share = if share.is_finite() { share.clamp(0.0, 1.0) } else { 0.0 };
        Duration::from_millis(asked) + Duration::from_secs_f64(ceiling * share)
    }

    pub(crate) async fn wait(&self, wait: Duration) {
        (self.sleep)(wait).await;
    }

    /// What zones and gates are called. Reports only look nicer with it, so a unit that cannot tell is no error.
    pub(crate) async fn read_names(&self) -> Option<Arc<Names>> {
        let read = async {
            let places = self.fetch(&list_places()).await?;
            let streams = self.fetch(&list_streams(Default::default())).await?;
            Ok::<_, OutdoorsError>(Arc::new(Names::of(&places, &streams)))
        };
        read.await.inspect_err(|error| log::debug!("no names: {error}")).ok()
    }

    /// The same, read once; empty while the unit does not say. A read that fails keeps what another one read meanwhile.
    pub(crate) async fn names(&self) -> Arc<Names> {
        let known = self.names.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(names) = known {
            return names;
        }
        let read = self.read_names().await;
        let mut known = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(names) = read {
            *known = Some(names);
        }
        known.clone().unwrap_or_default()
    }
}

/// A `decode` error when a reply's status and type are not what the API documents. A redirect is not, nor is a web page in
/// the place of a picture or a stream (JSON is what reads as JSON, whatever its type).
fn documented<R>(call: &Call<R>, status: u16, headers: &Headers) -> Result<()> {
    let (operation, accept) = (call.operation, call.accept);
    let kind = headers.get("Content-Type").unwrap_or_default();
    let kind = strip(kind.split(';').next().unwrap_or_default()).to_lowercase();
    let words = if !matches!(status, 200 | 203) {
        format!("{operation}: this is no reply of the API")
    } else if !kind.is_empty() && kind != accept && accept != JSON {
        format!("{operation}: {accept} is expected, not {kind}")
    } else {
        return Ok(());
    };
    Err(OutdoorsError::decode(words).with_status(status))
}

/// A stream that is open. Dropping it closes it.
pub(crate) struct Connection {
    body: Body,
    silence: Duration,
}

impl Connection {
    /// The next piece; none at the end.
    pub(crate) async fn receive(&mut self) -> Result<Option<Bytes>> {
        within(self.silence, self.body.next()).await?.transpose()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use futures::future::BoxFuture;
    use tokio::sync::Notify;

    use super::*;
    use crate::settings::ClientOptions;

    /// Holds the first request until it is let go and refuses it then; answers the others at once with no items.
    struct Held(Arc<(Notify, Notify)>, AtomicUsize);

    impl Transport for Held {
        fn send(&self, _: Request) -> BoxFuture<'static, Result<Response>> {
            let (gate, first) = (Arc::clone(&self.0), self.1.fetch_add(1, Ordering::SeqCst) == 0);
            Box::pin(async move {
                if first {
                    gate.0.notify_one();
                    gate.1.notified().await;
                    return Ok(Response::new(404, Headers::default(), Body::of_bytes("")));
                }
                Ok(Response::new(200, Headers::default(), Body::of_bytes(r#"{"items":[]}"#)))
            })
        }
    }

    #[tokio::test]
    async fn names_that_cannot_be_read_keep_those_read_meanwhile() {
        let gate = Arc::new((Notify::new(), Notify::new()));
        let core = ClientOptions::from("http://unit").transport(Held(Arc::clone(&gate), AtomicUsize::new(0)));
        let core = core.connect().unwrap();
        let (slow, fast) = tokio::join!(core.names(), async {
            gate.0.notified().await;
            let fast = core.names().await;
            gate.1.notify_one();
            fast
        });
        assert!(Arc::ptr_eq(&slow, &fast));
        assert!(Arc::ptr_eq(&core.names().await, &fast));
    }

    #[test]
    fn a_random_number_that_is_none_counts_as_nothing() {
        for (random, wait) in [(f64::NAN, 0), (f64::INFINITY, 0), (-1.0, 0), (0.5, 125), (7.0, 250)] {
            let core = ClientOptions::from("http://unit").random(move || random).connect().unwrap();
            assert_eq!(core.delay(0, None), Duration::from_millis(wait), "{random}");
        }
    }
}
