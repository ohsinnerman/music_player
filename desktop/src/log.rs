//! A small diagnostics log: `%LOCALAPPDATA%\Aura\aura.log` (kept under ~1 MB).

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;

static FILE: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();

pub fn path() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("Aura").join("aura.log")
}

fn open() -> Option<std::fs::File> {
    let p = path();
    std::fs::create_dir_all(p.parent()?).ok()?;
    if std::fs::metadata(&p).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_extension("old.log"));
    }
    std::fs::OpenOptions::new().create(true).append(true).open(p).ok()
}

/// Appends one line with a UTC timestamp. Never fails loudly.
pub fn line(msg: impl AsRef<str>) {
    let f = FILE.get_or_init(|| Mutex::new(open()));
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let day = secs % 86_400.0;
    let stamp = format!("{:02}:{:02}:{:06.3}Z", (day / 3600.0) as u32, ((day % 3600.0) / 60.0) as u32, day % 60.0);
    if let Some(file) = f.lock().as_mut() {
        let _ = writeln!(file, "{stamp} {}", msg.as_ref());
    }
    #[cfg(debug_assertions)]
    eprintln!("{stamp} {}", msg.as_ref());
}
