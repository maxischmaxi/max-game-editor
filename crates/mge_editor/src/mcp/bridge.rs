//! The client side of the pipe: how `mge_editor mcp` and the command line reach a process
//! that already has the project open.

use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};

use super::{
    discovery::Instance,
    handler::{Toolset, unbase64},
};
use crate::{
    cli,
    ops::{OpError, OpResult, Png, Reply},
};

const CONNECT: Duration = Duration::from_secs(2);
/// How long the other side may take to say that it knows the token.
const GREETING: Duration = Duration::from_secs(10);

/// Why a call did not come back.
#[derive(Debug)]
pub enum Lost {
    /// Nobody is there, or it does not take the token.
    Unreachable(String),
    TimedOut,
}

/// Connects and says who is there and what for.
fn open(instance: &Instance, mut hello: Value) -> Result<BufReader<TcpStream>, String> {
    let address = SocketAddr::from(([127, 0, 0, 1], instance.pipe_port));
    let mut stream =
        TcpStream::connect_timeout(&address, CONNECT).map_err(|error| error.to_string())?;
    let _ = stream.set_nodelay(true);
    hello["token"] = json!(instance.token);
    stream
        .write_all(format!("{hello}\n").as_bytes())
        .map_err(|error| error.to_string())?;
    Ok(BufReader::new(stream))
}

/// Reads one line of json.
fn line(reader: &mut BufReader<TcpStream>) -> std::io::Result<Value> {
    let mut text = String::new();
    if reader.read_line(&mut text)? == 0 {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    serde_json::from_str(&text).map_err(std::io::Error::other)
}

/// Reads the line that says whether the token was taken.
fn greeted(reader: &mut BufReader<TcpStream>) -> Result<(), String> {
    let _ = reader.get_ref().set_read_timeout(Some(GREETING));
    let answer = line(reader).map_err(|error| error.to_string())?;
    let _ = reader.get_ref().set_read_timeout(None);
    match answer["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(()),
    }
}

/// Carries stdin to the instance and its answers to stdout until one side ends, and
/// answers with the exit code.
pub fn relay(instance: &Instance, tools: &Toolset) -> i32 {
    let mut reader = match open(instance, json!({"role": "mcp", "tools": tools.text()})) {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("error: could not reach the editor: {error}");
            return cli::NO_PROJECT;
        }
    };
    if let Err(error) = greeted(&mut reader) {
        eprintln!("error: the editor did not let the client in: {error}");
        return cli::NO_PROJECT;
    }
    let Ok(mut out) = reader.get_ref().try_clone() else {
        eprintln!("error: could not use the connection to the editor");
        return cli::FAILED;
    };
    // set once the client itself is done
    let finished = Arc::new(AtomicBool::new(false));
    let client_done = finished.clone();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut chunk = [0u8; 16 << 10];
        loop {
            match stdin.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if out.write_all(&chunk[..read]).is_err() {
                        return;
                    }
                }
            }
        }
        client_done.store(true, Ordering::Relaxed);
        // the editor closes its end once it has answered everything
        let _ = out.shutdown(Shutdown::Write);
    });
    let mut stdout = std::io::stdout().lock();
    let mut chunk = [0u8; 16 << 10];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if stdout
                    .write_all(&chunk[..read])
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    return 0;
                }
            }
        }
    }
    if finished.load(Ordering::Relaxed) {
        return 0;
    }
    eprintln!("error: the editor closed the connection");
    cli::FAILED
}

/// The name of an error as the one the editor has for it.
fn code_of(name: &str) -> &'static str {
    const KNOWN: [&str; 8] = [
        OpError::INVALID,
        OpError::NOT_FOUND,
        OpError::FAILED,
        OpError::LIVE_ONLY,
        OpError::UNKNOWN,
        OpError::CANCELLED,
        OpError::PANIC,
        OpError::NO_PROJECT,
    ];
    KNOWN
        .into_iter()
        .find(|known| *known == name)
        .unwrap_or(OpError::FAILED)
}

/// Runs one operation in the instance.
pub fn call(
    instance: &Instance,
    op: &str,
    args: Value,
    timeout: Duration,
) -> Result<OpResult, Lost> {
    let hello = json!({"role": "call", "op": op, "args": args});
    let mut reader = open(instance, hello).map_err(Lost::Unreachable)?;
    // zero would mean no limit to the socket, it waits at least a moment
    let _ = (reader.get_ref()).set_read_timeout(Some(timeout.max(Duration::from_millis(1))));
    let answer = match line(&mut reader) {
        Ok(answer) => answer,
        // closing the connection tells the editor to stop
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            return Err(Lost::TimedOut);
        }
        Err(error) => return Err(Lost::Unreachable(error.to_string())),
    };
    if let Some(refused) = answer["error"].as_str() {
        return Err(Lost::Unreachable(refused.to_owned()));
    }
    if let Some(error) = answer.get("error") {
        return Ok(Err(OpError {
            code: code_of(error["code"].as_str().unwrap_or_default()),
            message: error["message"]
                .as_str()
                .unwrap_or("the editor gave no reason")
                .to_owned(),
        }));
    }
    let result = &answer["result"];
    let images = result["images"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(Ok(Reply {
        structured: result["structured"].clone(),
        text: result["text"].as_str().unwrap_or_default().to_owned(),
        images: images
            .iter()
            .filter_map(Value::as_str)
            .filter_map(unbase64)
            .map(Png)
            .collect(),
    }))
}

/// Asks a session without a window to save and end, and waits until it has.
pub fn retire(instance: &Instance) -> Result<(), String> {
    let mut reader = open(instance, json!({"role": "retire"}))?;
    let _ = reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(150)));
    let answer = line(&mut reader).map_err(|error| error.to_string())?;
    match answer["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(()),
    }
}
