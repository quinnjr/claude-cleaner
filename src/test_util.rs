//! Shared filesystem helpers for tests across modules.

use std::path::Path;
use std::time::{Duration, SystemTime};

/// Write `contents` to `p`, creating parent directories as needed.
pub fn touch(p: &Path, contents: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, contents).unwrap();
}

/// Backdate the mtime of an existing file `p` by `age`.
pub fn set_age(p: &Path, age: Duration) {
    let t = SystemTime::now() - age;
    let f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
    f.set_times(std::fs::FileTimes::new().set_modified(t))
        .unwrap();
}

/// Backdate the mtime of an existing file `p` by `days` days.
pub fn old_time(p: &Path, days: u64) {
    set_age(p, Duration::from_secs(days * 86400));
}
