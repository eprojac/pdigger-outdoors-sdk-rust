//! What `testing::use_fake` installs, so that code which makes its own `Yard`, client or `Replay` can be tested.

use std::cell::RefCell;
use std::sync::Arc;

use crate::error::Result;
use crate::settings::Sleep;
use crate::transport::{ReqwestTransport, Transport};

/// What is used where nothing else is given.
#[derive(Clone)]
pub(crate) struct Defaults {
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) sleep: Sleep,
    /// A seed for the random part of the waits.
    pub(crate) seed: u64,
}

thread_local! {
    static DEFAULTS: RefCell<Option<Defaults>> = const { RefCell::new(None) };
}

/// What is installed in this thread.
pub(crate) fn current() -> Option<Defaults> {
    DEFAULTS.with_borrow(Clone::clone)
}

/// Installs other defaults in this thread; what was installed before.
#[cfg(feature = "testing")]
pub(crate) fn install(defaults: Option<Defaults>) -> Option<Defaults> {
    DEFAULTS.replace(defaults)
}

/// What sends requests when nothing else is given.
pub(crate) fn transport() -> Result<Arc<dyn Transport>> {
    match current() {
        Some(defaults) => Ok(defaults.transport),
        None => Ok(Arc::new(ReqwestTransport::new()?)),
    }
}
