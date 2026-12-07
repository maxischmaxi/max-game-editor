//! Serves a web build on this machine, a page does not load its game from a
//! file. Only what a build needs: GET, no folders, no ranges.

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

/// The ports tried in turn. The saves of a page belong to its address, so
/// the first one that is free is kept as long as the editor runs.
const PORTS: std::ops::Range<u16> = 8370..8380;
/// A request is only its head, more than this is not one.
const HEAD_LIMIT: usize = 16 * 1024;

/// The server of this editor: its port and the folder it serves.
static RUNNING: Mutex<Option<(u16, Arc<Mutex<PathBuf>>)>> = Mutex::new(None);

/// What a browser is told a file is.
pub fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("txt") => "text/plain; charset=utf-8",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

/// Turns `%20` and the like back into what they stand for.
fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let pair = [rest.next()?, rest.next()?];
        let pair = std::str::from_utf8(&pair).ok()?;
        bytes.push(u8::from_str_radix(pair, 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

/// The file a request asks for. `None` for what is not below `root`.
pub fn resolve(root: &Path, target: &str) -> Option<PathBuf> {
    let path = target.split(['?', '#']).next()?;
    let path = decoded(path)?;
    if path.contains('\\') || path.contains('\0') {
        return None;
    }
    let relative = Path::new(path.trim_start_matches('/'));
    let inside = (relative.components()).all(|part| matches!(part, Component::Normal(_)));
    if !inside {
        return None;
    }
    let file = root.join(relative);
    Some(if path.ends_with('/') || path.is_empty() {
        file.join("index.html")
    } else {
        file
    })
}

/// The answer to the first line of a request: status, kind and content.
pub fn answer(root: &Path, request: &str) -> (&'static str, &'static str, Vec<u8>) {
    let plain = "text/plain; charset=utf-8";
    let mut parts = request.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return ("400 Bad Request", plain, b"not a request".to_vec());
    };
    if method != "GET" {
        return ("405 Method Not Allowed", plain, b"only GET".to_vec());
    }
    let Some(file) = resolve(root, target) else {
        return ("403 Forbidden", plain, b"not in the build".to_vec());
    };
    match fs::read(&file) {
        Ok(content) if file.is_file() => ("200 OK", mime(&file), content),
        _ => ("404 Not Found", plain, b"no such file".to_vec()),
    }
}

fn handle(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut head = Vec::new();
    let mut chunk = [0; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") && head.len() < HEAD_LIMIT {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        head.extend_from_slice(&chunk[..read]);
    }
    let head = String::from_utf8_lossy(&head);
    let (status, kind, content) = answer(root, head.lines().next().unwrap_or_default());
    // a build changes between two runs, nothing of it may be kept
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        content.len()
    );
    stream.write_all(reply.as_bytes())?;
    stream.write_all(&content)?;
    stream.flush()
}

/// Serves `folder` to this machine and gives the address of its page. A
/// server that already runs serves the new folder from then on.
pub fn serve(folder: PathBuf) -> std::io::Result<String> {
    let mut running = RUNNING.lock().unwrap_or_else(|lock| lock.into_inner());
    if let Some((port, root)) = running.as_ref() {
        *root.lock().unwrap_or_else(|lock| lock.into_inner()) = folder;
        return Ok(address(*port));
    }
    let listener = (PORTS.clone())
        .find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .map_or_else(|| TcpListener::bind(("127.0.0.1", 0)), Ok)?;
    let port = listener.local_addr()?.port();
    let root = Arc::new(Mutex::new(folder));
    *running = Some((port, root.clone()));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let root = root.lock().unwrap_or_else(|lock| lock.into_inner()).clone();
            // a page asks for many files at once
            std::thread::spawn(move || {
                let _ = handle(stream, &root);
            });
        }
    });
    Ok(address(port))
}

fn address(port: u16) -> String {
    format!("http://localhost:{port}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_serve_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("build/data")).unwrap();
        fs::write(dir.join("secret.txt"), b"secret").unwrap();
        fs::write(dir.join("build/index.html"), b"<html>").unwrap();
        fs::write(dir.join("build/game_bg.wasm"), b"\0asm").unwrap();
        fs::write(dir.join("build/data/a b.bin"), b"data").unwrap();
        dir.join("build")
    }

    #[test]
    fn the_server_refuses_parent_paths() {
        let root = build("parents");
        for target in [
            "/../secret.txt",
            "/data/../../secret.txt",
            "/%2e%2e/secret.txt",
            "/..%2fsecret.txt",
            "//etc/passwd",
            "/data\\..\\..\\secret.txt",
        ] {
            let (status, _, content) = answer(&root, &format!("GET {target} HTTP/1.1"));
            assert_ne!(status, "200 OK", "{target}");
            assert_ne!(content, b"secret", "{target}");
        }
        assert_eq!(answer(&root, "POST / HTTP/1.1").0, "405 Method Not Allowed");
        assert_eq!(answer(&root, "GET /none.js HTTP/1.1").0, "404 Not Found");
        assert_eq!(answer(&root, "GET /data HTTP/1.1").0, "404 Not Found");
    }

    #[test]
    fn wasm_is_served_with_its_mime_type() {
        let root = build("mime");
        let (status, kind, content) = answer(&root, "GET /game_bg.wasm?v=2 HTTP/1.1");
        assert_eq!((status, kind), ("200 OK", "application/wasm"));
        assert_eq!(content, b"\0asm");
        let (status, kind, _) = answer(&root, "GET / HTTP/1.1");
        assert_eq!((status, kind), ("200 OK", "text/html; charset=utf-8"));
        let (status, kind, content) = answer(&root, "GET /data/a%20b.bin HTTP/1.1");
        assert_eq!((status, kind), ("200 OK", "application/octet-stream"));
        assert_eq!(content, b"data");
    }

    #[test]
    fn a_page_is_fetched_over_the_wire() {
        let root = build("wire");
        let address = serve(root).unwrap();
        let host = address
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .replace("localhost", "127.0.0.1");
        let mut stream = TcpStream::connect(host).unwrap();
        stream
            .write_all(b"GET /index.html HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
        assert!(reply.ends_with("\r\n\r\n<html>"), "{reply}");
    }
}
