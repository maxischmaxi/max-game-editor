//! Keeps what a panic said, a shipped game has no terminal to show it.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Name of the file in the data folder of the game.
pub const CRASH_LOG: &str = "crash.log";

/// Appends every panic to `crash.log` in the data folder of the game, next to
/// its saves. The panic is still printed as before.
pub fn install_panic_log(game: &str) {
    match crate::file::data_dir("", game) {
        Some(folder) => install_panic_log_in(folder),
        None => eprintln!("no folder for the crash log of {game}"),
    }
}

/// Like [`install_panic_log`], into a folder of your choice.
pub fn install_panic_log_in(folder: impl Into<PathBuf>) {
    let folder = folder.into();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let trace = std::backtrace::Backtrace::force_capture();
        let seconds = crate::platform::unix_now();
        let _ = append(
            &folder,
            &entry(seconds, &info.to_string(), &trace.to_string()),
        );
        before(info);
    }));
}

fn entry(seconds: u64, message: &str, trace: &str) -> String {
    format!("--- unix time {seconds}\n{message}\n{trace}\n")
}

fn append(folder: &Path, text: &str) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(CRASH_LOG))?;
    file.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crashes_are_added_to_the_log() {
        let folder = std::env::temp_dir().join(format!("mge_crash_{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        append(&folder, &entry(1, "first", "trace")).unwrap();
        append(&folder, &entry(2, "second", "trace")).unwrap();
        let text = fs::read_to_string(folder.join(CRASH_LOG)).unwrap();
        assert!(text.starts_with("--- unix time 1\nfirst\n"));
        assert!(text.contains("--- unix time 2\nsecond\n"));
        let _ = fs::remove_dir_all(&folder);
    }
}
