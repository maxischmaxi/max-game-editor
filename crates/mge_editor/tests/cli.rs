//! The editor as a command: exit codes, json and what ends up in the files.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};

fn editor(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mge_editor"))
        .args(args)
        // a command far from any project
        .current_dir(std::env::temp_dir())
        .env(
            "XDG_CONFIG_HOME",
            std::env::temp_dir().join(format!("mge_cli_config_{}", std::process::id())),
        )
        .output()
        .expect("the editor starts")
}

fn folder(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("mge_cli_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn project(name: &str) -> PathBuf {
    let root = folder(name);
    let made = editor(&["project", "create", "--path", root.to_str().unwrap()]);
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    root
}

/// Runs a command on a project and reads its answer.
fn json_of(root: &Path, args: &[&str]) -> Value {
    let mut all = args.to_vec();
    all.extend(["--project", root.to_str().unwrap(), "--json"]);
    let output = editor(&all);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{args:?} printed {text:?}: {error}"))
}

#[test]
fn an_entity_is_created_and_still_there_in_the_next_run() {
    let root = project("entity");
    let created = json_of(
        &root,
        &[
            "entity",
            "create",
            "--name",
            "lamp",
            "--tags",
            "lit,warm",
            "--transform",
            r#"{"translation": [1, 2, 3]}"#,
        ],
    );
    let id = created["id"].as_u64().unwrap().to_string();
    // every run opens the files again
    let read = json_of(&root, &["entity", "get", "--id", &id]);
    assert_eq!(read["entity"]["name"], "lamp");
    assert_eq!(read["entity"]["tags"], json!(["lit", "warm"]));
    assert_eq!(
        read["entity"]["transform"]["translation"],
        json!([1.0, 2.0, 3.0])
    );

    let found = json_of(&root, &["entity", "find", "--tag", "warm"]);
    assert_eq!(found["total"], 1);
    let state = json_of(&root, &["state", "editor"]);
    assert_eq!(state["unsaved"], false);
    assert_eq!(state["mode"], "headless");

    // without a window an unsaved change is gone
    let lost = json_of(&root, &["entity", "delete", "--ids", &id, "--no-save"]);
    assert_eq!(lost["removed"], 1);
    assert_eq!(
        json_of(&root, &["entity", "find", "--name", "lamp"])["total"],
        1
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_batch_from_a_file_is_one_command() {
    let root = project("batch");
    let file = root.with_extension("json");
    let ops = json!({"ops": [
        {"op": "entity_create", "args": {"name": "house"}},
        {"op": "entity_create", "args": {"name": "door", "parent": "$0"}},
    ]});
    std::fs::write(&file, ops.to_string()).unwrap();
    let reply = json_of(
        &root,
        &[
            "history",
            "batch",
            "--args",
            &format!("@{}", file.display()),
        ],
    );
    let house = &reply["results"][0]["id"];
    let tree = json_of(&root, &["entity", "tree", "--filter", "door"]);
    assert_eq!(&tree["entities"][0]["parent"], house);
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_exit_code_says_what_went_wrong() {
    let root = project("codes");
    let path = root.to_str().unwrap();
    let code = |args: &[&str]| editor(args).status.code();
    assert_eq!(code(&["help"]), Some(0));
    assert_eq!(code(&["entity"]), Some(0));
    assert_eq!(code(&["entity", "get", "--help"]), Some(0));
    assert_eq!(
        code(&["entity", "get", "--id", "424242", "--project", path]),
        Some(1)
    );
    assert_eq!(code(&["entity", "nope"]), Some(2));
    // the other way round it is not a project to open
    assert_eq!(code(&["editor", "state"]), Some(2));
    assert!(!std::env::temp_dir().join("editor").exists());
    assert_eq!(
        code(&["entity", "get", "--nope", "1", "--project", path]),
        Some(2)
    );
    assert_eq!(code(&["entity", "get", "--id", "1"]), Some(3));
    let missing = folder("missing");
    assert_eq!(
        code(&["state", "editor", "--project", missing.to_str().unwrap()]),
        Some(3)
    );
    assert!(!missing.exists());

    let failed = editor(&[
        "entity",
        "get",
        "--id",
        "424242",
        "--project",
        path,
        "--json",
    ]);
    assert!(failed.stdout.is_empty());
    let error: Value = serde_json::from_slice(&failed.stderr).unwrap();
    assert_eq!(error["error"]["code"], "not_found");
    let _ = std::fs::remove_dir_all(root);
}
