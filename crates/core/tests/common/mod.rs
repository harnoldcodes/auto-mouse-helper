// Shared by the integration tests.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, Once};

/// Sends the log to /dev/null rather than ~/Library/Logs. Call first in every test that may
/// log (tests/log.rs sets its own file instead).
#[allow(dead_code)]
pub fn setup() {
    static INIT: Once = Once::new();
    INIT.call_once(|| std::env::set_var("DYGMA_AUTO_MOUSE_HELPER_LOG", "/dev/null"));
}

/// A new empty folder under the temp folder, deleted when dropped.
#[allow(dead_code)]
pub struct TempDir(PathBuf);

impl Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[allow(dead_code)]
pub fn temp_dir(name: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("helper-core-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

/// Held by tests that change process-wide state (the log's verbose switch), so they don't
/// run at the same time.
#[allow(dead_code)]
pub fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
