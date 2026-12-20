//! Live previews: small screenshots taken between steps while someone is
//! watching, so a task manager can show every running browser.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long one request to watch keeps previews coming.
const WATCH: Duration = Duration::from_secs(10);
/// At most one frame this often.
const EVERY: Duration = Duration::from_millis(1000);
/// Frame width in pixels.
pub const WIDTH: u32 = 480;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub jpeg: Vec<u8>,
    /// Milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The step that had just run.
    pub step: String,
}

/// One job's preview slot, shared between the runner and whoever shows it.
#[derive(Debug, Default)]
pub struct Preview {
    watched_until: AtomicU64,
    frame: Mutex<Option<PreviewFrame>>,
}

impl Preview {
    /// Someone is looking: take frames for the next few seconds.
    pub fn watch(&self) {
        self.watched_until
            .store(now_ms() + WATCH.as_millis() as u64, Ordering::Relaxed);
    }

    pub fn frame(&self) -> Option<PreviewFrame> {
        self.frame.lock().expect("preview").clone()
    }

    /// Whether the runner should take a frame now.
    pub(crate) fn due(&self) -> bool {
        let now = now_ms();
        if self.watched_until.load(Ordering::Relaxed) < now {
            return false;
        }
        match &*self.frame.lock().expect("preview") {
            Some(f) => now.saturating_sub(f.at_ms) >= EVERY.as_millis() as u64,
            None => true,
        }
    }

    pub(crate) fn set(&self, jpeg: Vec<u8>, step: &str) {
        *self.frame.lock().expect("preview") = Some(PreviewFrame {
            jpeg,
            at_ms: now_ms(),
            step: step.to_owned(),
        });
    }
}
