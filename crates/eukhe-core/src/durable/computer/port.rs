//! Where a session's desktop calls go: this machine's desktop, opened at
//! the session's first computer call and kept for its refs and frames, or
//! (in tests) a fake. Every call blocks, so it runs on a blocking thread;
//! a cancelled tool call cancels the desktop's running call.

use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_desktop::{
    ActReport, Desktop, Error, FindQuery, FoundNode, Observation, ObserveOptions, SessionOptions,
    Step, Takeover, Window, WindowFilter, WindowSelector,
};
use tokio::sync::OnceCell;

#[cfg(test)]
use super::fake::FakeDesktop;

/// The desktop a session's computer tools reach.
#[derive(Clone, Default)]
pub enum DesktopPort {
    /// This machine's desktop.
    #[default]
    System,
    #[cfg(test)]
    Fake(Arc<FakeDesktop>),
}

/// An open desktop. Calls block; `cancel` must interrupt a running call
/// from another thread.
pub(super) trait Screen: Send + Sync {
    fn windows(&self, filter: WindowFilter) -> Result<Vec<Window>, Error>;
    fn window(&self, selector: WindowSelector) -> Result<Window, Error>;
    fn observe(
        &self,
        selector: WindowSelector,
        options: ObserveOptions,
    ) -> Result<Observation, Error>;
    fn find(&self, selector: WindowSelector, query: FindQuery) -> Result<Vec<FoundNode>, Error>;
    fn act(
        &self,
        takeover: Takeover,
        selector: WindowSelector,
        steps: Vec<Step>,
    ) -> Result<ActReport, Error>;
    fn cancel(&self);
}

/// Why a desktop call has no answer.
#[derive(Debug, thiserror::Error)]
pub(super) enum PortError {
    #[error(transparent)]
    Desktop(#[from] Error),
    #[error("the desktop call stopped: {0}")]
    Worker(#[from] tokio::task::JoinError),
}

/// A session's desktop, opened once at its first call; an open that
/// fails is tried again at the next call.
pub(super) struct Desktops {
    port: DesktopPort,
    /// The name other sessions see while this one holds input.
    holder: String,
    opened: OnceCell<Arc<dyn Screen>>,
}

impl Desktops {
    pub(super) fn new(port: DesktopPort, session_id: &str) -> Self {
        Self {
            port,
            holder: format!("eukhe session {session_id}"),
            opened: OnceCell::new(),
        }
    }

    async fn screen(&self) -> Result<&Arc<dyn Screen>, PortError> {
        self.opened
            .get_or_try_init(|| async {
                match &self.port {
                    DesktopPort::System => {
                        let holder = self.holder.clone();
                        let desktop = tokio::task::spawn_blocking(move || {
                            Desktop::open(SessionOptions {
                                input_lock: eukhe_desktop::default_input_lock()?,
                                holder,
                            })
                        })
                        .await??;
                        Ok(Arc::new(desktop) as Arc<dyn Screen>)
                    }
                    #[cfg(test)]
                    DesktopPort::Fake(fake) => Ok(Arc::clone(fake) as Arc<dyn Screen>),
                }
            })
            .await
    }

    /// Run `work` on the session's desktop on a blocking thread; when `cx`
    /// is cancelled first, the desktop's call is cancelled and its answer
    /// awaited.
    pub(super) async fn run<T, F>(&self, cx: &Context, work: F) -> Result<T, PortError>
    where
        T: Send + 'static,
        F: FnOnce(&dyn Screen) -> Result<T, Error> + Send + 'static,
    {
        let screen = self.screen().await?;
        let owned = Arc::clone(screen);
        let mut job = tokio::task::spawn_blocking(move || work(owned.as_ref()));
        let joined = match cx.abort_signal() {
            None => job.await,
            Some(signal) => tokio::select! {
                joined = &mut job => joined,
                _ = signal.cancelled() => {
                    screen.cancel();
                    job.await
                }
            },
        };
        Ok(joined??)
    }
}

impl Screen for Desktop {
    fn windows(&self, filter: WindowFilter) -> Result<Vec<Window>, Error> {
        self.read().windows(filter)
    }

    fn window(&self, selector: WindowSelector) -> Result<Window, Error> {
        self.read().window(selector)
    }

    fn observe(
        &self,
        selector: WindowSelector,
        options: ObserveOptions,
    ) -> Result<Observation, Error> {
        self.read().observe(selector, options)
    }

    fn find(&self, selector: WindowSelector, query: FindQuery) -> Result<Vec<FoundNode>, Error> {
        self.read().find(selector, query)
    }

    fn act(
        &self,
        takeover: Takeover,
        selector: WindowSelector,
        steps: Vec<Step>,
    ) -> Result<ActReport, Error> {
        self.exec(takeover).act(selector, steps)
    }

    fn cancel(&self) {
        Desktop::cancel(self);
    }
}
