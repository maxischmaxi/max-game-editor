//! What differs between a desktop and a browser: where small files of the
//! player are kept, how the process ends and what the page tells the game.

use std::io;
use std::path::Path;

/// The entry of a file in the storage of the page.
#[cfg(target_arch = "wasm32")]
fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// A small text file of the player, `None` when there is none. In a browser
/// the path is the key of an entry in the storage of the page.
pub fn read_text(path: &Path) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read_to_string(path).ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        storage()?.get_item(&key(path)).ok().flatten()
    }
}

/// Writes a small text file of the player, never leaving half of it behind.
pub fn write_text(path: &Path, text: &str) -> io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(folder) = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        {
            std::fs::create_dir_all(folder)?;
        }
        let mut unfinished = path.as_os_str().to_owned();
        unfinished.push(".tmp");
        std::fs::write(&unfinished, text)?;
        std::fs::rename(unfinished, path)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let storage = storage().ok_or_else(|| io::Error::other("the page has no storage"))?;
        (storage.set_item(&key(path), text))
            .map_err(|_| io::Error::other("the browser refused to store the text"))
    }
}

/// Ends the process. A page cannot end, there nothing happens.
pub fn exit(code: i32) {
    #[cfg(not(target_arch = "wasm32"))]
    std::process::exit(code);
    #[cfg(target_arch = "wasm32")]
    let _ = code;
}

/// Whether the game can close itself. A page is closed by the player.
pub fn can_quit() -> bool {
    cfg!(not(target_arch = "wasm32"))
}

/// Whether the game runs in a page, drawn with webgl2.
pub fn is_web() -> bool {
    cfg!(target_arch = "wasm32")
}

/// A variable of the environment. A page has none.
pub fn var(name: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var(name).ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        None
    }
}

/// The language the system or the browser is set to, like `de_AT.UTF-8` or
/// `de-AT`.
pub fn system_language() -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if cfg!(windows) {
            return None;
        }
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.is_empty())
    }
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()?.navigator().language()
    }
}

/// Waits on the thread of the game. A page must not block, there the browser
/// paces the frames.
pub fn sleep(time: std::time::Duration) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::sleep(time);
    #[cfg(target_arch = "wasm32")]
    let _ = time;
}

/// The list of files the page of the game loaded before it started the game:
/// `window.mgeManifest`, or `data/manifest.txt` asked for now.
#[cfg(target_arch = "wasm32")]
pub fn page_manifest(folder: &str) -> Option<String> {
    let window = web_sys::window()?;
    let given = js_sys::Reflect::get(&window, &"mgeManifest".into())
        .ok()
        .and_then(|text| text.as_string());
    if given.is_some() {
        return given;
    }
    // blocks the page for one small file, only when the page did not load it
    let request = web_sys::XmlHttpRequest::new().ok()?;
    let url = format!("{folder}/{}", crate::launch::MANIFEST_FILE);
    request.open_with_async("GET", &url, false).ok()?;
    request.send().ok()?;
    if request.status().ok()? != 200 {
        return None;
    }
    request.response_text().ok().flatten()
}
