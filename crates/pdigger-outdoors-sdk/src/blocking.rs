//! Simple mode in code that is not async: the calls of [`crate::Yard`], each of which waits for its result (feature
//! `blocking`, on by default).
//!
//! ```no_run
//! use pdigger_outdoors_sdk::VisitsQuery;
//! use pdigger_outdoors_sdk::blocking::Yard;
//!
//! let yard = Yard::new(())?;
//! println!("{}", yard.visits(VisitsQuery::new().last("2h"))?.describe());
//! for report in yard.follow(()) {
//!     println!("{}", report?.describe());
//! }
//! # Ok::<(), pdigger_outdoors_sdk::OutdoorsError>(())
//! ```
//!
//! Every [`Yard`] has a small runtime of its own. In async code these calls panic: use [`crate::Yard`] there.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use tokio::runtime::{Builder, Handle, Runtime};

use crate::calls::Picture;
use crate::error::Result;
use crate::models::{Alignment, Counts, Event, Now, Place, Root, Stream};
use crate::queries::{CountsQuery, EventsQuery, FollowQuery, NowQuery, PictureQuery, SaveQuery, VisitsQuery};
use crate::report::{Results, VisitReport, Visits};
use crate::save::Saved;
use crate::settings::ClientOptions;
use crate::stream::AsyncStream;
use crate::times::When;

/// A unit: what is in the yard now, and what was there before.
///
/// Clones, and yards narrowed to a place or a stream, share one connection.
#[derive(Clone)]
pub struct Yard {
    yard: crate::Yard,
    runtime: Arc<Background>,
}

impl fmt::Debug for Yard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "blocking::{:?}", self.yard)
    }
}

/// What goes on: an iterator that waits for the next item. After an error nothing more comes. The connection closes when the
/// iterator is dropped.
pub struct Items<T> {
    stream: AsyncStream<T>,
    runtime: Arc<Background>,
}

/// A runtime of its own, on a thread of its own: so a connection that is not wanted any more closes at once, and one that the
/// unit closed is not used again, also while nobody waits for anything.
struct Background {
    handle: Handle,
    runtime: Option<Runtime>,
}

impl Background {
    fn start() -> Result<Arc<Self>> {
        let runtime = Builder::new_multi_thread().worker_threads(1).thread_name("pdigger-yard").enable_all().build()?;
        Ok(Arc::new(Self { handle: runtime.handle().clone(), runtime: Some(runtime) }))
    }

    fn wait<T>(&self, what: impl Future<Output = T>) -> T {
        self.handle.block_on(what)
    }
}

impl Drop for Background {
    /// Without waiting for the thread, which would panic in async code.
    fn drop(&mut self) {
        self.runtime.take().into_iter().for_each(Runtime::shutdown_background);
    }
}

impl<T> fmt::Debug for Items<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Items")
    }
}

impl<T: Send + 'static> Iterator for Items<T> {
    type Item = Result<T>;

    fn next(&mut self) -> Option<Self::Item> {
        self.runtime.wait(self.stream.next())
    }
}

impl Yard {
    /// The yard of the unit at an address (`()`: the usual one), or with other [`ClientOptions`]. Nothing is sent yet.
    pub fn new(options: impl Into<ClientOptions>) -> Result<Self> {
        Ok(Self { yard: crate::Yard::new(options)?, runtime: Background::start()? })
    }

    fn wait<T>(&self, call: impl Future<Output = T>) -> T {
        self.runtime.wait(call)
    }

    fn items<T>(&self, stream: AsyncStream<T>) -> Items<T> {
        Items { stream, runtime: Arc::clone(&self.runtime) }
    }

    /// The unit's address.
    pub fn url(&self) -> &str {
        self.yard.url()
    }

    /// Nothing more is sent, by clones and narrowed yards neither; what is open stays open until it is dropped.
    pub fn close(&self) {
        self.yard.close();
    }

    // ---- narrowing --------------------------------------------------------------------------------------------------
    /// The same yard, narrowed to one place: every call is about it.
    pub fn place(&self, place: &str) -> Self {
        Self { yard: self.yard.place(place), runtime: Arc::clone(&self.runtime) }
    }

    /// The same yard, narrowed to one camera or recording: every call is about what it saw.
    pub fn stream(&self, stream: &str) -> Self {
        Self { yard: self.yard.stream(stream), runtime: Arc::clone(&self.runtime) }
    }

    // ---- what there is ----------------------------------------------------------------------------------------------
    /// What the unit is.
    pub fn about(&self) -> Result<Root> {
        self.wait(self.yard.about())
    }

    /// The cameras and recordings.
    pub fn streams(&self) -> Result<Results<Stream>> {
        self.wait(self.yard.streams())
    }

    /// The places.
    pub fn places(&self) -> Result<Results<Place>> {
        self.wait(self.yard.places())
    }

    /// How a place's cameras are tied together.
    pub fn alignment<'a>(&self, place: impl Into<Option<&'a str>>) -> Result<Alignment> {
        self.wait(self.yard.alignment(place))
    }

    // ---- one moment -------------------------------------------------------------------------------------------------
    /// What is at a place now.
    pub fn now(&self, query: impl Into<NowQuery>) -> Result<Now> {
        self.wait(self.yard.now(query))
    }

    /// What was at a place at a time, such as `"2026-11-06T09:30:00Z"`, `"-15m"` or a [`DateTime`](crate::DateTime).
    pub fn at(&self, time: impl Into<When>, query: impl Into<NowQuery>) -> Result<Now> {
        self.wait(self.yard.at(time, query))
    }

    /// What is at a place, about once a second, for as long as you read on.
    pub fn watch(&self, query: impl Into<NowQuery>) -> Items<Now> {
        self.items(self.yard.watch(query))
    }

    // ---- visits -----------------------------------------------------------------------------------------------------
    /// The visits of a stretch of time, oldest first (see [`Yard::visits`](crate::Yard::visits)).
    pub fn visits(&self, query: impl Into<VisitsQuery>) -> Result<Visits> {
        self.wait(self.yard.visits(query))
    }

    /// One visit.
    pub fn visit(&self, id: &str) -> Result<VisitReport> {
        self.wait(self.yard.visit(id))
    }

    /// A report of every visit as it closes (see [`Yard::follow`](crate::Yard::follow)).
    pub fn follow(&self, query: impl Into<FollowQuery>) -> Items<VisitReport> {
        self.items(self.yard.follow(query))
    }

    // ---- events and counts ------------------------------------------------------------------------------------------
    /// What happened in a stretch of time, oldest first.
    pub fn events(&self, query: impl Into<EventsQuery>) -> Result<Results<Event>> {
        self.wait(self.yard.events(query))
    }

    /// How many came and left, in all and by the hour (by the day when asked, or when there would be over 1000 hours).
    pub fn counts(&self, query: impl Into<CountsQuery>) -> Result<Counts> {
        self.wait(self.yard.counts(query))
    }

    // ---- pictures and recordings ------------------------------------------------------------------------------------
    /// A picture: of a stream, the newest or the one nearest to `at`; or of a visit.
    pub fn picture(&self, query: impl Into<PictureQuery>) -> Result<Picture> {
        self.wait(self.yard.picture(query))
    }

    /// Writes the history of a stretch of time to a file that [`Replay::open`](crate::Replay::open) reads (gzip when it ends
    /// in `.gz`).
    pub fn save(&self, path: impl AsRef<Path>, query: impl Into<SaveQuery>) -> Result<Saved> {
        self.wait(self.yard.save(path, query))
    }
}
