use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Snapshot of a running import shown in the status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportProgress {
    pub current: String,
    pub done: usize,
    pub total: usize,
    pub rows: u64,
}

/// Thread-safe cancellation and progress for a database import.
#[derive(Debug, Default)]
pub struct ImportReporter {
    cancelled: AtomicBool,
    progress: Mutex<ImportProgress>,
}

impl ImportReporter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Returns an error once the user has cancelled the import.
    pub fn check(&self) -> Result<(), String> {
        if self.is_cancelled() {
            Err("导入已取消".into())
        } else {
            Ok(())
        }
    }

    pub fn progress(&self) -> ImportProgress {
        self.progress
            .lock()
            .map(|progress| progress.clone())
            .unwrap_or_default()
    }

    pub fn set_total(&self, total: usize) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.total = total;
        }
    }

    pub fn add_total(&self, add: usize) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.total += add;
        }
    }

    /// Marks one object / statement as started and sets the status text.
    pub fn object(&self, name: impl Into<String>) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.done += 1;
            progress.current = name.into();
        }
    }

    pub fn add_rows(&self, rows: u64) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.rows += rows;
        }
    }
}
