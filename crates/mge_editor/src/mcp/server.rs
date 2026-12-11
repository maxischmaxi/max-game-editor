//! The two doors of a server, both on this machine only and both behind the token: http
//! for clients that speak it, and a pipe for `mge_editor mcp` and the command line.

use std::{
    convert::Infallible,
    net::{Ipv4Addr, TcpListener},
    sync::{Arc, OnceLock},
    time::Duration,
};

use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{
    Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header,
};
use hyper_util::rt::TokioIo;
use rmcp::{
    ServiceExt,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::oneshot,
};
use tokio_util::sync::CancellationToken;

use super::{
    discovery,
    handler::{Control, Handler, Toolset},
};
use crate::ops::{OpError, Reply};

/// Where clients post to.
pub const PATH: &str = "/mcp";
/// The longest first line of the pipe: the arguments of one command.
const HELLO_LIMIT: u64 = 64 << 20;
/// How long a client may take to say who it is.
const HELLO_TIME: Duration = Duration::from_secs(10);

/// The threads all servers of this process run on.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("mcp")
            .enable_all()
            .build()
            .expect("threads for the server")
    })
}

/// A server that listens. It stops when this is dropped.
pub struct Running {
    pub http_port: Option<u16>,
    pub pipe_port: u16,
    pub token: String,
    cancel: CancellationToken,
}

impl Running {
    pub fn http_url(&self) -> Option<String> {
        self.http_port
            .map(|port| format!("http://127.0.0.1:{port}{PATH}"))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Binds the port asked for, or any when it is taken or zero.
fn bind(port: u16) -> std::io::Result<TcpListener> {
    let listener = match port {
        0 => TcpListener::bind((Ipv4Addr::LOCALHOST, 0)),
        // a server that was just stopped lets go of the port a moment later
        port => (0..20)
            .find_map(|attempt| {
                if attempt > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok()
            })
            .map_or_else(|| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)), Ok),
    }?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Starts to listen. `http` is the port wished for, none leaves that door closed.
pub fn start(handler: Handler, token: String, http: Option<u16>) -> std::io::Result<Running> {
    let cancel = CancellationToken::new();
    let runtime = runtime();
    let _inside = runtime.enter();

    let pipe = bind(0)?;
    let pipe_port = pipe.local_addr()?.port();
    let pipe = tokio::net::TcpListener::from_std(pipe)?;
    let mut http_port = None;
    if let Some(port) = http {
        let listener = bind(port)?;
        http_port = Some(listener.local_addr()?.port());
        let listener = tokio::net::TcpListener::from_std(listener)?;
        runtime.spawn(serve_http(
            listener,
            handler.clone(),
            token.clone(),
            cancel.clone(),
        ));
    }
    runtime.spawn(serve_pipe(pipe, handler, token.clone(), cancel.clone()));
    Ok(Running {
        http_port,
        pipe_port,
        token,
        cancel,
    })
}

type Body = BoxBody<Bytes, Infallible>;

fn refusal(status: StatusCode, text: &'static str) -> Response<Body> {
    let mut response = Response::new(Full::new(Bytes::from_static(text.as_bytes())).boxed());
    *response.status_mut() = status;
    response
}

/// Whether a request shows the token.
fn allowed(request: &Request<Incoming>, token: &str) -> bool {
    let shown = request
        .headers()
        .get(header::AUTHORIZATION)
        .map(|value| value.as_bytes());
    let shown = shown.and_then(|value| {
        let (scheme, secret) = value.split_at_checked(7)?;
        scheme.eq_ignore_ascii_case(b"bearer ").then_some(secret)
    });
    shown.is_some_and(|secret| discovery::same_secret(secret, token.as_bytes()))
}

async fn serve_http(
    listener: tokio::net::TcpListener,
    handler: Handler,
    token: String,
    cancel: CancellationToken,
) {
    // only names of this machine are answered, and no page of a browser
    let config = StreamableHttpServerConfig::default()
        .with_cancellation_token(cancel.child_token())
        .enforce_origin_validation();
    let service = StreamableHttpService::new(
        move || Ok(handler.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let token: Arc<str> = token.into();
    loop {
        let accepted = tokio::select! {
            () = cancel.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, _)) = accepted else {
            // out of files or the like, not worth a busy loop
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let (service, token, cancel) = (service.clone(), token.clone(), cancel.clone());
        tokio::spawn(async move {
            let answer = hyper::service::service_fn(move |request: Request<Incoming>| {
                let (service, token) = (service.clone(), token.clone());
                async move {
                    let response = if request.uri().path() != PATH {
                        refusal(StatusCode::NOT_FOUND, "the server is at /mcp")
                    } else if !allowed(&request, &token) {
                        let mut response =
                            refusal(StatusCode::UNAUTHORIZED, "show the token of the editor");
                        let scheme = header::HeaderValue::from_static("Bearer");
                        response
                            .headers_mut()
                            .insert(header::WWW_AUTHENTICATE, scheme);
                        response
                    } else {
                        service.handle(request).await
                    };
                    Ok::<_, Infallible>(response)
                }
            });
            let connection = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), answer);
            tokio::select! {
                _ = connection => {}
                () = cancel.cancelled() => {}
            }
        });
    }
}

/// The first line a client of the pipe writes.
#[derive(Deserialize)]
struct Hello {
    token: String,
    #[serde(default)]
    role: Role,
    #[serde(default)]
    op: String,
    #[serde(default)]
    args: Value,
    /// The tools an mcp client is shown.
    #[serde(default)]
    tools: Option<String>,
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Role {
    /// The protocol follows, one message a line.
    #[default]
    Mcp,
    /// One operation, answered in one line.
    Call,
    /// A window opens on the project: save and end. Only a session without a window does.
    Retire,
}

async fn serve_pipe(
    listener: tokio::net::TcpListener,
    handler: Handler,
    token: String,
    cancel: CancellationToken,
) {
    let token: Arc<str> = token.into();
    loop {
        let accepted = tokio::select! {
            () = cancel.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, _)) = accepted else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let (handler, token, cancel) = (handler.clone(), token.clone(), cancel.clone());
        tokio::spawn(async move {
            tokio::select! {
                () = pipe(stream, handler, &token, cancel.child_token()) => {}
                () = cancel.cancelled() => {}
            }
        });
    }
}

async fn pipe(stream: TcpStream, handler: Handler, token: &str, cancel: CancellationToken) {
    let _ = stream.set_nodelay(true);
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let hello = {
        let mut first = (&mut reader).take(HELLO_LIMIT);
        let read = tokio::time::timeout(HELLO_TIME, first.read_until(b'\n', &mut line));
        match read.await {
            Ok(Ok(_)) => serde_json::from_slice::<Hello>(&line).ok(),
            _ => None,
        }
    };
    let hello =
        hello.filter(|hello| discovery::same_secret(hello.token.as_bytes(), token.as_bytes()));
    let Some(hello) = hello else {
        let _ = writer
            .write_all(b"{\"error\":\"the token is wrong\"}\n")
            .await;
        return;
    };
    let say = |answer: Value| format!("{answer}\n").into_bytes();
    match hello.role {
        Role::Mcp => {
            let tools = match hello.tools.as_deref().map(Toolset::parse).transpose() {
                Ok(tools) => tools.unwrap_or_default(),
                Err(why) => {
                    let _ = writer.write_all(&say(json!({"error": why}))).await;
                    return;
                }
            };
            if writer.write_all(&say(json!({"ok": true}))).await.is_err() {
                return;
            }
            let handler = handler.with_tools(tools);
            if let Ok(service) = handler.serve_with_ct((reader, writer), cancel).await {
                let _ = service.waiting().await;
            }
        }
        Role::Call => {
            // a client that gives up closes its end
            let gone = async {
                let mut rest = [0u8; 64];
                while reader.read(&mut rest).await.is_ok_and(|read| read > 0) {}
            };
            let answer = match handler.run(&hello.op, hello.args, gone).await {
                Ok(Reply {
                    structured,
                    text,
                    images,
                }) => {
                    let images: Vec<String> = images
                        .iter()
                        .map(|picture| super::handler::base64(&picture.0))
                        .collect();
                    json!({"result": {"structured": structured, "text": text, "images": images}})
                }
                Err(OpError { code, message }) => {
                    json!({"error": {"code": code, "message": message}})
                }
            };
            let _ = writer.write_all(&say(answer)).await;
        }
        Role::Retire => {
            let answer = match handler.control() {
                Some(control) => {
                    let (saved, done) = oneshot::channel();
                    let sent = control.send(Control::Retire(saved)).is_ok();
                    handler.wake();
                    match done.await {
                        Ok(Ok(())) if sent => json!({"ok": true}),
                        Ok(Err(error)) => json!({"error": error}),
                        _ => json!({"error": "the session is closing"}),
                    }
                }
                None => json!({"error": "an editor with a window stays open"}),
            };
            let _ = writer.write_all(&say(answer)).await;
            let _ = writer.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        sync::{RwLock, mpsc},
    };

    use super::*;
    use crate::{
        headless::Session,
        mcp::{bridge, discovery::Instance},
        ops::Mode,
    };

    /// A session that serves, and what its server asks of the thread that owns it.
    fn served(name: &str, http: bool) -> (Session, Running, mpsc::Receiver<Control>, Instance) {
        let (editor, root) = crate::ops::tests::editor(name);
        let session = Session::new(editor);
        let sender = Arc::new(RwLock::new(Some(session.sender())));
        let (control, controls) = mpsc::channel();
        let handler = Handler::headless(sender, control);
        let running = start(handler, "secret".repeat(8), http.then_some(0)).unwrap();
        let instance = Instance {
            pipe_port: running.pipe_port,
            token: running.token.clone(),
            ..Instance::here(&root, true)
        };
        (session, running, controls, instance)
    }

    /// Runs the session until what runs next to it is done.
    fn beside<T: Send + 'static>(
        session: &mut Session,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let work = std::thread::spawn(work);
        session.run_until(|| work.is_finished().then_some(()));
        work.join().unwrap()
    }

    /// One request, and the status with the start of the answer.
    fn post(port: u16, token: Option<&str>, path: &str, body: &str) -> (u16, String) {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let token = token
            .map(|token| format!("Authorization: Bearer {token}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\n{token}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        // the answer may be a stream that stays open: read until the result is there
        let mut answer = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = stream.read(&mut chunk).unwrap_or(0);
            answer.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&answer);
            let whole = text.contains("\"result\"")
                || (text.contains("\r\n\r\n") && !text.starts_with("HTTP/1.1 200"));
            if read == 0 || whole {
                break;
            }
        }
        let text = String::from_utf8_lossy(&answer).into_owned();
        let status = text
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (status, text)
    }

    #[test]
    fn http_wants_the_token() {
        let (mut session, running, _controls, instance) = served("http_token", true);
        let port = running.http_port.unwrap();
        let token = running.token.clone();
        let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"},
        }})
        .to_string();
        let answers = beside(&mut session, move || {
            [
                post(port, None, PATH, &hello),
                post(port, Some("wrong"), PATH, &hello),
                post(port, Some(&token), "/elsewhere", &hello),
                post(port, Some(&token), PATH, &hello),
            ]
        });
        assert_eq!(answers[0].0, 401, "{}", answers[0].1);
        assert!(
            answers[0]
                .1
                .to_lowercase()
                .contains("www-authenticate: bearer")
        );
        assert_eq!(answers[1].0, 401);
        assert_eq!(answers[2].0, 404);
        assert_eq!(answers[3].0, 200, "{}", answers[3].1);
        assert!(answers[3].1.contains("mge_editor"), "{}", answers[3].1);
        let _ = std::fs::remove_dir_all(instance.project_root);
    }

    #[test]
    fn a_command_runs_in_the_session_that_has_the_project() {
        let (mut session, _running, _controls, instance) = served("pipe_call", false);
        let there = instance.clone();
        let made = beside(&mut session, move || {
            bridge::call(
                &there,
                "entity_create",
                json!({"name": "over the pipe"}),
                Duration::from_secs(20),
            )
        });
        let made = made.ok().unwrap().unwrap();
        assert!(made.structured["id"].is_u64());
        assert_eq!(
            session
                .editor()
                .map()
                .def
                .entities
                .iter()
                .filter(|entity| entity.name == "over the pipe")
                .count(),
            1
        );

        let there = instance.clone();
        let wrong = beside(&mut session, move || {
            bridge::call(
                &there,
                "entity_get",
                json!({"id": 424242}),
                Duration::from_secs(20),
            )
        });
        assert_eq!(wrong.ok().unwrap().err().unwrap().code, OpError::NOT_FOUND);

        let stranger = Instance {
            token: "not the secret".to_owned(),
            ..instance.clone()
        };
        let refused = beside(&mut session, move || {
            bridge::call(
                &stranger,
                "editor_state",
                json!({}),
                Duration::from_secs(20),
            )
        });
        assert!(matches!(refused, Err(bridge::Lost::Unreachable(_))));
        let _ = std::fs::remove_dir_all(instance.project_root);
    }

    #[test]
    fn a_session_is_asked_to_make_room() {
        let (mut session, _running, controls, instance) = served("pipe_retire", false);
        let there = instance.clone();
        let asking = std::thread::spawn(move || bridge::retire(&there));
        let answer = session.run_until(|| match controls.try_recv() {
            Ok(Control::Retire(answer)) => Some(answer),
            _ => None,
        });
        answer.send(Ok(())).unwrap();
        assert_eq!(asking.join().unwrap(), Ok(()));

        // an editor with a window is not sent away
        let (sender, _queue) = crate::ops::channel(Mode::Live, || {});
        let live = start(Handler::live(sender), instance.token.clone(), None).unwrap();
        let window = Instance {
            pipe_port: live.pipe_port,
            ..instance.clone()
        };
        assert!(bridge::retire(&window).is_err());
        let _ = std::fs::remove_dir_all(instance.project_root);
    }
}
