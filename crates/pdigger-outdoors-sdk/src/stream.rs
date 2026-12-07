//! What the live methods give: a stream of items, made by an async function that hands them out one by one.

use std::fmt;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};

use futures::future::BoxFuture;
use futures::stream::Stream;
use tokio::task::coop;

use crate::error::Result;

/// Items as they come, each a `Result`. After an error nothing more comes. The connection closes when the stream is dropped.
///
/// It is a [`futures::Stream`](Stream), and has [`next`](AsyncStream::next) of its own, so no other crate is needed:
///
/// ```no_run
/// # async fn example() -> pdigger_outdoors_sdk::Result<()> {
/// use pdigger_outdoors_sdk::{LiveQuery, OutdoorsClient};
///
/// let unit = OutdoorsClient::new(())?;
/// let mut messages = unit.live(LiveQuery::new().place("weighbridge"));
/// while let Some(message) = messages.next().await {
///     println!("{}", message?.describe());
/// }
/// # Ok(())
/// # }
/// ```
pub struct AsyncStream<T> {
    making: Option<BoxFuture<'static, Result<()>>>,
    out: Emitter<T>,
}

/// Where the function that makes a stream puts its items.
pub(crate) struct Emitter<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Emitter<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Emitter<T> {
    /// Hands out an item, and goes on when the next one is wanted.
    pub(crate) async fn emit(&self, item: T) {
        self.put(Some(item));
        let mut handed_out = false;
        poll_fn(|_| if std::mem::replace(&mut handed_out, true) { Poll::Ready(()) } else { Poll::Pending }).await;
    }

    fn put(&self, item: Option<T>) -> Option<T> {
        std::mem::replace(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner), item)
    }
}

impl<T: Send + 'static> AsyncStream<T> {
    /// A stream of what this function emits.
    pub(crate) fn new<F>(make: impl FnOnce(Emitter<T>) -> F) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let out = Emitter(Arc::default());
        Self { making: Some(Box::pin(make(out.clone()))), out }
    }

    /// The next item; none at the end.
    pub async fn next(&mut self) -> Option<Result<T>> {
        poll_fn(|cx| Pin::new(&mut *self).poll_next(cx)).await
    }

    /// The next `n` items (fewer when the stream ends before), and the end of the stream.
    pub async fn take_vec(mut self, n: usize) -> Result<Vec<T>> {
        let mut items = Vec::new();
        while items.len() < n
            && let Some(item) = self.next().await
        {
            items.push(item?);
        }
        Ok(items)
    }

    /// All items to the end.
    pub async fn all(self) -> Result<Vec<T>> {
        self.take_vec(usize::MAX).await
    }
}

impl<T> Stream for AsyncStream<T> {
    type Item = Result<T>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(making) = self.making.as_mut() else { return Poll::Ready(None) };
        // items that come without a pause let the rest of the program go on from time to time, such as a time limit
        let turn = ready!(coop::poll_proceed(cx));
        match making.as_mut().poll(cx) {
            Poll::Pending => match self.out.put(None) {
                Some(item) => {
                    turn.made_progress();
                    Poll::Ready(Some(Ok(item)))
                }
                None => Poll::Pending,
            },
            Poll::Ready(end) => {
                self.making = None;
                Poll::Ready(end.err().map(Err))
            }
        }
    }
}

impl<T> fmt::Debug for AsyncStream<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AsyncStream")
    }
}
