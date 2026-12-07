//! One stream's interpreted frames and raw packets, live and from history (SDK-DESIGN.md, 4.4).

use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use crate::api::{GetStreamPicture, ListStreamFrames, ListStreams};
use crate::calls::{self, Picture};
use crate::core::Core;
use crate::error::Result;
use crate::live::{self, Pages};
use crate::models::{Frame, Stream};
use crate::queries::{FrameHistory, FramesQuery, PacketsQuery, read_every, read_limit, read_times};
use crate::stream::AsyncStream;

/// What single cameras and recordings see: `client.streams`.
#[derive(Clone)]
pub struct Streams {
    core: Arc<Core>,
}

impl fmt::Debug for Streams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Streams({})", self.core.url)
    }
}

impl Streams {
    pub(crate) fn new(core: &Arc<Core>) -> Self {
        Self { core: Arc::clone(core) }
    }

    /// The streams.
    pub async fn list(&self, query: impl Into<ListStreams>) -> Result<Vec<Stream>> {
        self.core.fetch(&calls::list_streams(query.into())).await
    }

    /// A stream's frames as they are interpreted, with `since` the stored ones from then on first.
    ///
    /// When the connection breaks it is opened again, and the frames in between are read from the unit's history, so none is
    /// missing and none comes twice. `every` keeps at least that many seconds between frames: from 0 (every frame) to
    /// 86400 (a day); any other is an `invalid_param` error before anything is asked.
    pub fn frames(&self, stream: &str, query: impl Into<FramesQuery>) -> AsyncStream<Frame> {
        let (core, stream, query) = (Arc::clone(&self.core), stream.to_owned(), query.into());
        AsyncStream::new(|out| async move {
            let (since, _) = read_times(query.since, None)?;
            let every = read_every(query.every)?;
            live::frames(core, stream, FramesQuery { since, every, ..query }, Some, out).await
        })
    }

    /// A stream's stored frames, oldest first, page by page.
    pub fn history(&self, stream: &str, query: impl Into<FrameHistory>) -> AsyncStream<Frame> {
        let (core, stream, q) = (Arc::clone(&self.core), stream.to_owned(), query.into());
        AsyncStream::new(|out| async move {
            let limit = read_limit(q.limit)?;
            let (from_, to) = read_times(q.since, q.until)?;
            let (layers, every) = (q.layers, q.every);
            let query = ListStreamFrames { from_, to, layers, every, ..ListStreamFrames::default() };
            Pages::new(calls::list_stream_frames(&stream, query)?, limit).emit(&core, &out).await
        })
    }

    /// The model's raw packets (`om1l1`) of a stream, like [`frames`](Self::frames).
    pub fn packets(&self, stream: &str, query: impl Into<PacketsQuery>) -> AsyncStream<Value> {
        let (core, stream, q) = (Arc::clone(&self.core), stream.to_owned(), query.into());
        let layers = Some(["clean", "raw"].into());
        let PacketsQuery { since, resume, max_reconnects } = q;
        AsyncStream::new(|out| async move {
            let (since, _) = read_times(since, None)?;
            let query = FramesQuery { since, layers, every: None, resume, max_reconnects };
            live::frames(core, stream, query, live::packet, out).await
        })
    }

    /// A picture of a stream: the newest, or the one nearest to a time.
    pub async fn picture(&self, stream: &str, query: impl Into<GetStreamPicture>) -> Result<Picture> {
        self.core.fetch(&calls::get_stream_picture(stream, query.into().at)?).await
    }
}
