//! The editor as a server on stdin and stdout, the way an agent starts it.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use serde_json::{Value, json};

fn editor() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mge_editor"));
    command.current_dir(std::env::temp_dir());
    // the sessions of the tests are not the ones of whoever runs them
    command.env("XDG_CONFIG_HOME", config());
    command
}

fn config() -> PathBuf {
    std::env::temp_dir().join(format!("mge_mcp_config_{}", std::process::id()))
}

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("mge_mcp_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let made = editor()
        .args(["project", "create", "--path"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    root
}

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Client {
    fn start(args: &[&str]) -> Self {
        let mut child = editor()
            .arg("mcp")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the server starts");
        let mut client = Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            next: 0,
        };
        let hello = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"},
            }),
        );
        assert_eq!(hello["serverInfo"]["name"], "mge_editor", "{hello}");
        assert!(hello["capabilities"]["tools"].is_object(), "{hello}");
        client.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: &Value) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{message}").unwrap();
        input.flush().unwrap();
    }

    /// Sends a request and answers with its result.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            let read = self.output.read_line(&mut line).unwrap();
            assert!(read > 0, "the server closed before it answered {method}");
            // nothing but the protocol may be on stdout
            let message: Value = serde_json::from_str(&line)
                .unwrap_or_else(|error| panic!("stdout has {line:?}: {error}"));
            if message["id"] == id {
                assert!(message["error"].is_null(), "{method}: {message}");
                return message["result"].clone();
            }
        }
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": args}))
    }

    /// Closes stdin the way a client that is done does, and waits for the end.
    fn finish(mut self) -> Option<i32> {
        drop(self.input.take());
        self.child.wait().unwrap().code()
    }
}

/// How many entities with the name are in the files of the project.
fn find(root: &Path, name: &str) -> u64 {
    found(root, name, &["--headless"])
}

fn found(root: &Path, name: &str, flags: &[&str]) -> u64 {
    let found = editor()
        .args(["entity", "find", "--json", "--name", name, "--project"])
        .arg(root)
        .args(flags)
        .output()
        .unwrap();
    assert!(
        found.status.success(),
        "{}",
        String::from_utf8_lossy(&found.stderr)
    );
    let found: Value = serde_json::from_slice(&found.stdout).unwrap();
    found["total"].as_u64().unwrap()
}

#[test]
fn an_agent_edits_a_project_over_stdio() {
    let root = project("stdio");
    let mut client = Client::start(&["--project", root.to_str().unwrap()]);

    let tools = client.request("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    let named = |name: &str| tools.iter().find(|tool| tool["name"] == name);
    let create = named("entity_create").expect("entity_create is a tool");
    assert_eq!(create["inputSchema"]["type"], "object");
    assert_eq!(
        named("hierarchy").unwrap()["annotations"]["readOnlyHint"],
        true
    );
    assert_eq!(
        named("entity_delete").unwrap()["annotations"]["destructiveHint"],
        true
    );

    let created = client.call("entity_create", json!({"name": "made_by_an_agent"}));
    assert_eq!(created["isError"], false, "{created}");
    let id = created["structuredContent"]["id"].as_u64().unwrap();
    assert!(
        created["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("made_by_an_agent")
    );

    let read = client.call("entity_get", json!({"id": id}));
    assert_eq!(
        read["structuredContent"]["entity"]["name"],
        "made_by_an_agent"
    );
    let wrong = client.call("entity_get", json!({"id": 424242}));
    assert_eq!(wrong["isError"], true);
    assert_eq!(wrong["structuredContent"]["error"]["code"], "not_found");

    // not in the files before it is saved
    assert_eq!(find(&root, "made_by_an_agent"), 0);
    // a command finds the session that has the project open and asks there
    assert_eq!(found(&root, "made_by_an_agent", &[]), 1);
    // and so does a second client
    let mut second = Client::start(&["--project", root.to_str().unwrap()]);
    let seen = second.call("entity_find", json!({"name": "made_by_an_agent"}));
    assert_eq!(seen["structuredContent"]["total"], 1, "{seen}");
    assert_eq!(second.finish(), Some(0));
    let saved = client.call("save", json!({}));
    assert_eq!(saved["structuredContent"]["saved"], true, "{saved}");
    assert_eq!(find(&root, "made_by_an_agent"), 1);

    // what can be read by an address
    let listed = client.request("resources/list", json!({}));
    assert!(
        listed["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["uri"] == "mge://project"),
        "{listed}"
    );
    let shapes = client.request("resources/templates/list", json!({}));
    assert_eq!(
        shapes["resourceTemplates"].as_array().unwrap().len(),
        2,
        "{shapes}"
    );
    let about = client.request("resources/read", json!({"uri": "mge://project"}));
    let text = about["contents"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{about}"));
    assert!(serde_json::from_str::<Value>(text).is_ok(), "{text}");
    let world = client.request("resources/read", json!({"uri": "mge://doc/world"}));
    assert!(world["contents"][0]["text"].is_string(), "{world}");

    // and the ready requests
    let prompts = client.request("prompts/list", json!({}));
    assert_eq!(prompts["prompts"].as_array().unwrap().len(), 3, "{prompts}");
    let scene = json!({"name": "build_scene", "arguments": {"description": "a harbour at night"}});
    let prompt = client.request("prompts/get", scene);
    let asked = prompt["messages"][0]["content"]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{prompt}"));
    assert!(asked.contains("a harbour at night"));

    // what is unsaved when the client leaves is written
    client.call("entity_create", json!({"name": "left_unsaved"}));
    assert_eq!(client.finish(), Some(0));
    assert_eq!(find(&root, "left_unsaved"), 1);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_server_without_a_project_makes_and_opens_one() {
    let root = std::env::temp_dir().join(format!("mge_mcp_made_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut client = Client::start(&[]);
    let none = client.call("editor_state", json!({}));
    assert_eq!(
        none["structuredContent"]["error"]["code"], "no_project",
        "{none}"
    );

    let made = client.call(
        "project_create",
        json!({"path": root, "template": "blank_2d"}),
    );
    assert_eq!(made["isError"], false, "{made}");
    let opened = client.call("project_switch", json!({"path": root}));
    assert_eq!(opened["isError"], false, "{opened}");
    let state = client.call("editor_state", json!({}));
    assert_eq!(state["structuredContent"]["project"], json!(root));
    assert_eq!(state["structuredContent"]["mode"], "headless");

    let missing = client.call(
        "project_switch",
        json!({"path": root.with_extension("nope")}),
    );
    assert_eq!(missing["isError"], true);
    // the one that was open still is
    assert_eq!(client.call("editor_state", json!({}))["isError"], false);
    assert_eq!(client.finish(), Some(0));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_server_lists_some_tools_and_calls_the_others_by_name() {
    let root = project("toolset");
    let mut client = Client::start(&["--project", root.to_str().unwrap(), "--tools", "core"]);
    let listed = client.request("tools/list", json!({}));
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"entity_create"), "{names:?}");
    assert!(names.contains(&"ops_call"), "{names:?}");
    assert!(!names.contains(&"terrain_edit"), "{names:?}");

    let found = client.call("ops_list", json!({"group": "terrain"}));
    assert_eq!(found["isError"], false, "{found}");
    let made = client.call(
        "ops_call",
        json!({"name": "map_create", "arguments": {"name": "second"}}),
    );
    assert_eq!(made["isError"], false, "{made}");
    // a tool that is not listed answers when it is named
    let maps = client.call("doc_list", json!({"kind": "map"}));
    assert!(maps.to_string().contains("second"), "{maps}");
    assert_eq!(client.finish(), Some(0));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_server_without_a_project_explains_its_operations() {
    let mut client = Client::start(&[]);
    let described = client.call("ops_describe", json!({"name": "terrain_edit"}));
    assert_eq!(described["isError"], false, "{described}");
    assert_eq!(
        described["structuredContent"]["input_schema"]["type"],
        "object"
    );
    assert_eq!(client.finish(), Some(0));
}
