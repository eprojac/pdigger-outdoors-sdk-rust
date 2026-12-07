//! Writing recordings to files.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;
use futures::future::BoxFuture;
use serde_json::{Value, json};

use crate::error::{OutdoorsError, Result};
use crate::json::{Json, Object};
use crate::recording::SCHEMA;
use crate::text;

/// A recording that was written.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Saved {
    /// The file.
    pub path: String,
    /// How many messages.
    pub messages: i64,
    /// How many messages of each kind.
    pub kinds: BTreeMap<String, i64>,
}

impl Saved {
    /// One line of plain English.
    pub fn describe(&self) -> String {
        text::describe_saved(&self.path, self.messages, &self.kinds)
    }

    /// The same as data.
    pub fn to_value(&self) -> Value {
        json!({"path": self.path, "messages": self.messages, "kinds": self.kinds})
    }
}

/// Writes the lines of a recording (gzip when the name ends in `.gz`). The file has its name only once it is whole: until
/// then it is `<name>.part`, unless it is written directly.
pub(crate) struct Writer {
    /// The file's name, as messages and the result say it.
    path: String,
    /// The file.
    file: PathBuf,
    /// Before `part`: the file is closed (and a gzip one ended) before a working file that is not whole goes.
    out: Out,
    kinds: BTreeMap<String, i64>,
    part: Part,
}

/// The file that is written until it is whole; when it is dropped before that, it goes.
struct Part {
    path: PathBuf,
    unfinished: bool,
}

impl Drop for Part {
    fn drop(&mut self) {
        if self.unfinished {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

enum Out {
    Plain(BufWriter<File>),
    Zip(GzEncoder<BufWriter<File>>),
}

impl Out {
    fn write(&mut self, line: &str) -> std::io::Result<()> {
        match self {
            Out::Plain(out) => out.write_all(line.as_bytes()),
            Out::Zip(out) => out.write_all(line.as_bytes()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Out::Plain(out) => out.flush(),
            Out::Zip(out) => out.flush(),
        }
    }

    fn finish(&mut self) -> std::io::Result<()> {
        match self {
            Out::Plain(out) => out.flush(),
            Out::Zip(out) => {
                out.try_finish()?;
                out.get_mut().flush()
            }
        }
    }
}

impl Writer {
    pub(crate) fn new(path: &Path, direct: bool) -> Result<Self> {
        let file = path.to_path_buf();
        let mut part = file.clone().into_os_string();
        if !direct {
            part.push(".part");
        }
        let part = PathBuf::from(part);
        // only one save at a time writes the working file
        let opened = if direct { File::create(&part) } else { File::create_new(&part) };
        let opened = opened.map_err(|error| OutdoorsError::io(&part.to_string_lossy(), error))?;
        Ok(Self::over(file, part, opened, direct))
    }

    /// A writer of a file that is open already.
    fn over(file: PathBuf, part: PathBuf, opened: File, direct: bool) -> Self {
        let path = file.to_string_lossy().into_owned();
        let opened = BufWriter::new(opened);
        let zip = path.ends_with(".gz");
        let out = if zip { Out::Zip(GzEncoder::new(opened, Compression::best())) } else { Out::Plain(opened) };
        Self { path, file, out, kinds: BTreeMap::new(), part: Part { path: part, unfinished: !direct } }
    }

    /// One line: the header, or a message, counted by its kind (one that is no text as `None`).
    pub(crate) fn write(&mut self, line: Object) -> Result<()> {
        if line.get("schema").and_then(Json::text) != Some(SCHEMA) {
            let kind = line.get("kind").and_then(Json::text).unwrap_or("None");
            *self.kinds.entry(kind.to_owned()).or_default() += 1;
        }
        let mut text = Json::from(line).to_line();
        text.push('\n');
        self.out.write(&text).map_err(|error| OutdoorsError::io(&self.path, error))
    }

    /// Hands what was written to the system.
    pub(crate) fn flush(&mut self) -> Result<()> {
        self.out.flush().map_err(|error| OutdoorsError::io(&self.path, error))
    }

    /// The file is whole: it is closed, then it gets its name.
    fn finish(self) -> Result<Saved> {
        let Self { path, file, mut out, kinds, mut part } = self;
        let named = |error| OutdoorsError::io(&path, error);
        let ended = out.finish();
        drop(out);
        ended.map_err(named)?;
        if part.unfinished {
            std::fs::rename(&part.path, &file).map_err(named)?;
            part.unfinished = false;
        }
        Ok(Saved { messages: kinds.values().sum(), kinds, path })
    }
}

/// A file stays with its blocking operation until that operation finishes. A live deadline may end
/// while one packet is being written: finishing still waits for that packet and its possible error.
pub(crate) struct RecordingWriter {
    file: Arc<Mutex<Option<Writer>>>,
    working: Arc<Mutex<Option<Part>>>,
    pending: Option<BoxFuture<'static, Result<()>>>,
    cancelled: Arc<AtomicBool>,
    device: Arc<AtomicBool>,
    direct: bool,
    closed: bool,
    path: String,
}

fn still_writing(cancelled: &AtomicBool, path: &str) -> Result<()> {
    if cancelled.load(Ordering::Acquire) {
        Err(OutdoorsError::io(path, std::io::ErrorKind::Interrupted.into()))
    } else {
        Ok(())
    }
}

impl RecordingWriter {
    pub(crate) async fn open(path: &Path, direct: bool) -> Result<Self> {
        let target = path.to_path_buf();
        let mut writer = Self {
            file: Arc::default(),
            working: Arc::default(),
            pending: None,
            cancelled: Arc::default(),
            device: Arc::default(),
            direct,
            closed: false,
            path: path.to_string_lossy().into_owned(),
        };
        let (working, cancelled, device) =
            (Arc::clone(&writer.working), Arc::clone(&writer.cancelled), Arc::clone(&writer.device));
        writer.pending = Some(writer.operation(move |slot| {
            if direct {
                device.store(std::fs::metadata(&target).is_ok_and(|m| !m.is_file()), Ordering::Release);
                *slot = Some(Writer::new(&target, true)?);
                return Ok(());
            }
            // Creation, cancellation and publication agree about ownership of this exact working name.
            let mut owned = working.lock().unwrap_or_else(PoisonError::into_inner);
            still_writing(&cancelled, &target.to_string_lossy())?;
            let mut file = Writer::new(&target, false)?;
            *owned = Some(Part { path: file.part.path.clone(), unfinished: true });
            file.part.unfinished = false;
            *slot = Some(file);
            Ok(())
        }));
        writer.wait().await?;
        Ok(writer)
    }

    fn operation<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Option<Writer>) -> Result<T> + Send + 'static,
    ) -> BoxFuture<'static, Result<T>> {
        let (file, cancelled, path) = (Arc::clone(&self.file), Arc::clone(&self.cancelled), self.path.clone());
        Box::pin(async move {
            let reported_path = path.clone();
            let work = move || {
                let mut slot = file.lock().unwrap_or_else(PoisonError::into_inner);
                still_writing(&cancelled, &path)?;
                operation(&mut slot)
            };
            match tokio::runtime::Handle::try_current() {
                Ok(runtime) => runtime
                    .spawn_blocking(work)
                    .await
                    .map_err(|e| OutdoorsError::io(&reported_path, std::io::Error::other(e)))?,
                Err(_) => work(),
            }
        })
    }

    async fn wait(&mut self) -> Result<()> {
        if let Some(pending) = &mut self.pending {
            let result = pending.await;
            self.pending = None;
            result?;
        }
        Ok(())
    }

    pub(crate) async fn write(&mut self, line: Object) -> Result<()> {
        let direct = self.direct;
        self.pending = Some(self.operation(move |slot| {
            let writer = slot.as_mut().expect("the recording file is open");
            writer.write(line)?;
            if direct {
                writer.flush()?;
            }
            Ok(())
        }));
        self.wait().await
    }

    pub(crate) async fn finish(mut self, produced: Result<()>) -> Result<Saved> {
        let result = produced.and(self.wait().await);
        let (cancelled, working) = (Arc::clone(&self.cancelled), Arc::clone(&self.working));
        let saved = self
            .operation(move |slot| {
                let writer = slot.take().expect("the recording file is open");
                let target = writer.file.clone();
                let saved = result.and_then(|()| writer.finish());
                let mut owned = working.lock().unwrap_or_else(PoisonError::into_inner);
                let part = owned.take();
                let saved = saved?;
                if let Some(mut part) = part {
                    still_writing(&cancelled, &saved.path)?;
                    std::fs::rename(&part.path, target).map_err(|error| OutdoorsError::io(&saved.path, error))?;
                    part.unfinished = false;
                }
                Ok(saved)
            })
            .await;
        self.closed = true;
        saved
    }
}

impl Drop for RecordingWriter {
    fn drop(&mut self) {
        if !self.closed {
            self.cancelled.store(true, Ordering::Release);
            let file = Arc::clone(&self.file);
            let mut owned = self.working.lock().unwrap_or_else(PoisonError::into_inner);
            // Unlink only our own working file. Its writer can finish a pending syscall on the old handle.
            let unlinked = owned.as_mut().is_none_or(|part| match std::fs::remove_file(&part.path) {
                Ok(()) => {
                    part.unfinished = false;
                    !cfg!(windows) // Windows can retain the name until the open handle closes.
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    part.unfinished = false;
                    true
                }
                Err(_) => false, // Some filesystems first require that all open handles close.
            });
            drop(owned);
            let working = Arc::clone(&self.working);
            let close = move || {
                drop(file.lock().unwrap_or_else(PoisonError::into_inner).take());
                drop(working.lock().unwrap_or_else(PoisonError::into_inner).take());
            };
            if (!self.direct && unlinked) || self.device.load(Ordering::Acquire) {
                thread::spawn(close);
            } else {
                // A direct regular file, including its gzip trailer, is readable as soon as its public future is dropped.
                thread::scope(|scope| {
                    scope.spawn(close);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn a_file_can_be_written_without_a_tokio_runtime() {
        let path = std::env::temp_dir().join(format!("outside-{}.ndjson", std::process::id()));
        let work = async {
            let mut writer = RecordingWriter::open(&path, false).await.unwrap();
            writer.write(crate::json::object([("kind", "event".into())])).await.unwrap();
            writer.finish(Ok(())).await.unwrap()
        };
        let poll = std::pin::pin!(work).poll(&mut std::task::Context::from_waker(std::task::Waker::noop()));
        assert!(matches!(poll,std::task::Poll::Ready(saved) if saved.messages==1));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_writer_reports_a_failed_or_cancelled_operation() {
        use futures::FutureExt;

        let path = std::env::temp_dir().join(format!("job-{}.ndjson", std::process::id()));
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let writer = runtime.block_on(RecordingWriter::open(&path, false)).unwrap();
        type Operation = fn(&mut Option<Writer>) -> Result<()>;
        let inspect: Operation = |slot| {
            assert!(slot.is_some());
            Ok(())
        };
        let fail: Operation = |_| panic!("a failed blocking job");
        writer.operation(inspect).now_or_never().expect("ready without a runtime").unwrap();
        let error = runtime.block_on(writer.operation(fail)).unwrap_err();
        assert_eq!(error.code, crate::ErrorCode::Io);
        assert!(error.message.contains(&*path.to_string_lossy()));
        runtime.block_on(writer.operation(inspect)).unwrap();
        writer.cancelled.store(true, Ordering::Release);
        let error = runtime.block_on(writer.operation(inspect)).unwrap_err();
        assert_eq!(error.code, crate::ErrorCode::Io);
        drop(writer);
        assert!(!path.with_extension("ndjson.part").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancellation_handles_a_working_name_removed_or_replaced_from_outside() {
        let folder = std::env::temp_dir().join(format!("working-name-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (path, part) = (folder.join("x.ndjson"), folder.join("x.ndjson.part"));
        for directory in [false, true] {
            let writer = RecordingWriter::open(&path, false).await.unwrap();
            std::fs::remove_file(&part).unwrap();
            if directory {
                std::fs::create_dir(&part).unwrap();
            }
            drop(writer);
            assert_eq!(part.is_dir(), directory);
            if directory {
                std::fs::remove_dir(&part).unwrap();
            }
        }
        std::fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn a_read_only_output_reports_write_flush_and_finish_failures() {
        let path = std::env::temp_dir().join(format!("read-only-{}.ndjson", std::process::id()));
        std::fs::write(&path, "unchanged").unwrap();
        let opened = || Writer::over(path.clone(), path.clone(), File::open(&path).unwrap(), true);
        let line = |n| crate::json::object([("text", "x".repeat(n).into())]);
        assert_eq!(opened().write(line(32 * 1024)).unwrap_err().code, crate::ErrorCode::Io);
        let mut writer = opened();
        writer.write(line(2)).unwrap();
        assert_eq!(writer.flush().unwrap_err().code, crate::ErrorCode::Io);
        assert_eq!(writer.finish().unwrap_err().code, crate::ErrorCode::Io);
        assert_eq!(std::fs::read(&path).unwrap(), b"unchanged");
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn a_cancelled_save_can_be_retried_while_its_old_file_is_still_busy() {
        let folder = std::env::temp_dir().join(format!("cancel-busy-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (path, part) = (folder.join("x.ndjson.gz"), folder.join("x.ndjson.gz.part"));
        std::fs::write(&path, b"previous").unwrap();
        let mut old = RecordingWriter::open(&path, false).await.unwrap();
        let (entered, started) = futures::channel::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let (done, finished) = futures::channel::oneshot::channel();
        old.pending = Some(old.operation(move |_| {
            let _ = entered.send(());
            let responsive = wait.recv_timeout(std::time::Duration::from_secs(3)).is_ok();
            let _ = done.send(responsive);
            Ok(())
        }));
        assert!(matches!(
            futures::future::select(Box::pin(old.wait()), started).await,
            futures::future::Either::Right((Ok(()), _))
        ));
        drop(old);
        assert!(!part.exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"previous");
        let mut replacement = RecordingWriter::open(&path, false).await.unwrap();
        let _ = release.send(());
        assert!(finished.await.unwrap());
        assert!(part.exists());
        replacement.write(crate::json::object([("kind", "event".into())])).await.unwrap();
        assert_eq!(replacement.finish(Ok(())).await.unwrap().messages, 1);
        assert!(!part.exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Linux's device that is always full: what does not fit is an error, and the working file goes.
    #[test]
    fn a_full_disk_leaves_nothing_behind() {
        for name in ["x.ndjson", "x.ndjson.gz"] {
            let Ok(full) = std::fs::OpenOptions::new().write(true).open("/dev/full") else { return };
            let folder = std::env::temp_dir().join(format!("full-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let part = folder.join(format!("{name}.part"));
            std::fs::write(&part, "").unwrap();
            let mut writer = Writer::over(folder.join(name), part, full, false);
            let line = crate::json::object([("kind", "visit".into()), ("text", "x".repeat(100_000).into())]);
            let error = writer.write(line).and_then(|()| writer.finish()).unwrap_err();
            assert!(error.message.contains("No space left"), "{error}");
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
            std::fs::remove_dir(&folder).unwrap();
        }
    }

    /// The working file is closed before it gets its name, or before it goes: here, gzip's end is in the file.
    #[test]
    fn a_file_is_closed_before_it_is_named_or_removed() {
        let folder = std::env::temp_dir().join(format!("closed-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (file, part) = (folder.join("x.ndjson.gz"), folder.join("x.ndjson.gz.part"));
        let mut writer = Writer::new(&file, false).unwrap();
        writer.write(crate::json::object([("kind", 5_i64.into())])).unwrap();
        let saved = writer.finish().unwrap();
        assert_eq!((saved.messages, saved.kinds.get("None")), (1, Some(&1)));
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&file).unwrap()).read_to_string(&mut text).unwrap();
        assert_eq!(text, "{\"kind\":5}\n");
        drop(Writer::new(&file, false).unwrap());
        assert!(!part.exists() && file.exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
