//! The entry of the editor in the mcp settings of an agent.

use std::path::Path;

use indexmap::IndexMap;
use serde_json::{Value, json, value::RawValue};

use super::{SERVER, Status};

/// How an agent writes its mcp servers down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `mcpServers` with the type, `command` and `args`.
    Claude,
    /// `mcpServers` with `command` and `args`, like Gemini and Cursor.
    Servers,
    /// Like `Servers`, with the type and the tools Copilot wants.
    Copilot,
    /// `mcp` with the command as one list, like opencode.
    Opencode,
    /// `[mcp_servers.<name>]` in toml, like Codex.
    Toml,
}

impl Format {
    fn key(self) -> &'static str {
        match self {
            Format::Opencode => "mcp",
            _ => "mcpServers",
        }
    }

    fn entry(self, command: &str, args: &[&str]) -> Value {
        match self {
            Format::Claude => json!({"type": "stdio", "command": command, "args": args}),
            Format::Servers => json!({"command": command, "args": args}),
            Format::Copilot => {
                json!({"type": "local", "command": command, "args": args, "tools": ["*"]})
            }
            Format::Opencode => {
                let mut line = vec![command];
                line.extend(args);
                json!({"type": "local", "command": line, "enabled": true})
            }
            Format::Toml => Value::Null,
        }
    }

    /// The command and its arguments in an entry.
    fn read(self, entry: &Value) -> Option<Vec<String>> {
        let strings = |value: &Value| -> Option<Vec<String>> {
            (value.as_array()?.iter())
                .map(|part| part.as_str().map(str::to_owned))
                .collect()
        };
        match self {
            Format::Opencode => strings(&entry["command"]),
            _ => {
                let mut line = vec![entry["command"].as_str()?.to_owned()];
                line.extend(strings(&entry["args"]).unwrap_or_default());
                Some(line)
            }
        }
    }
}

/// Whether the file has the entry, and the one wanted.
pub fn status(file: &Path, format: Format, command: &str, args: &[&str]) -> Status {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Status::Missing,
        Err(error) => return Status::Broken(error.to_string()),
    };
    let found = match format {
        Format::Toml => toml_line(&text),
        _ => json_line(&text, format),
    };
    let wanted: Vec<String> = std::iter::once(command)
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    match found {
        Err(error) => Status::Broken(error),
        Ok(None) => Status::Missing,
        Ok(Some(line)) if line == wanted => Status::Current,
        Ok(Some(_)) => Status::Outdated,
    }
}

/// Puts the entry in, or takes it out with `None`. The rest of the file stays as it is.
pub fn write(file: &Path, format: Format, command: Option<(&str, &[&str])>) -> Result<(), String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if command.is_none() {
                return Ok(());
            }
            String::new()
        }
        Err(error) => return Err(error.to_string()),
    };
    let after = match format {
        Format::Toml => toml_with(&text, command)?,
        _ => json_with(&text, format, command)?,
    };
    if after == text {
        return Ok(());
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    if !text.is_empty() {
        let mut backup = file.as_os_str().to_owned();
        backup.push(".bak");
        std::fs::write(&backup, &text).map_err(|error| error.to_string())?;
    }
    super::write_atomic(file, after.as_bytes()).map_err(|error| error.to_string())
}

type Top = IndexMap<String, Box<RawValue>>;

fn json_line(text: &str, format: Format) -> Result<Option<Vec<String>>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let top: Top = serde_json::from_str(text).map_err(|error| unreadable(&error))?;
    let Some(servers) = top.get(format.key()) else {
        return Ok(None);
    };
    let servers: Value = serde_json::from_str(servers.get()).map_err(|error| error.to_string())?;
    Ok(servers.get(SERVER).and_then(|entry| format.read(entry)))
}

fn json_with(
    text: &str,
    format: Format,
    command: Option<(&str, &[&str])>,
) -> Result<String, String> {
    let mut top: Top = if text.trim().is_empty() {
        Top::new()
    } else {
        serde_json::from_str(text).map_err(|error| unreadable(&error))?
    };
    let key = format.key();
    let failed = |error: serde_json::Error| error.to_string();
    // the other servers stay the text they are
    let mut servers: Top = match top.get(key) {
        Some(raw) => serde_json::from_str(raw.get()).map_err(failed)?,
        None if command.is_none() => return Ok(text.to_owned()),
        None => Top::new(),
    };
    match command {
        Some((command, args)) => {
            let entry =
                serde_json::to_string_pretty(&format.entry(command, args)).map_err(failed)?;
            let entry = RawValue::from_string(entry.replace('\n', "\n    ")).map_err(failed)?;
            servers.insert(SERVER.into(), entry);
        }
        None => {
            if servers.shift_remove(SERVER).is_none() {
                return Ok(text.to_owned());
            }
        }
    }
    let servers = if servers.is_empty() {
        "{}".to_owned()
    } else {
        let lines: Vec<String> = (servers.iter())
            .map(|(name, value)| format!("    {}: {}", Value::from(name.as_str()), value.get()))
            .collect();
        format!("{{\n{}\n  }}", lines.join(",\n"))
    };
    let servers = RawValue::from_string(servers).map_err(failed)?;
    top.insert(key.into(), servers);
    let mut after = serde_json::to_string_pretty(&top).map_err(|error| error.to_string())?;
    after.push('\n');
    Ok(after)
}

fn unreadable(error: &serde_json::Error) -> String {
    format!("is not plain json, add the entry by hand ({error})")
}

fn toml_line(text: &str) -> Result<Option<Vec<String>>, String> {
    let document: toml_edit::DocumentMut = text.parse().map_err(|error| format!("{error}"))?;
    let Some(entry) = document
        .get("mcp_servers")
        .and_then(|servers| servers.get(SERVER))
    else {
        return Ok(None);
    };
    let Some(command) = entry.get("command").and_then(|item| item.as_str()) else {
        return Ok(Some(Vec::new()));
    };
    let mut line = vec![command.to_owned()];
    if let Some(args) = entry.get("args").and_then(|item| item.as_array()) {
        line.extend(
            args.iter()
                .filter_map(|arg| arg.as_str())
                .map(str::to_owned),
        );
    }
    Ok(Some(line))
}

fn toml_with(text: &str, command: Option<(&str, &[&str])>) -> Result<String, String> {
    use toml_edit::{Array, DocumentMut, Item, Table, value};
    let mut document: DocumentMut = text.parse().map_err(|error| format!("{error}"))?;
    match command {
        Some((command, args)) => {
            if document.get("mcp_servers").is_none() {
                let mut servers = Table::new();
                servers.set_implicit(true);
                document.insert("mcp_servers", Item::Table(servers));
            }
            let servers =
                (document["mcp_servers"].as_table_mut()).ok_or("mcp_servers is not a table")?;
            let mut entry = Table::new();
            entry.insert("command", value(command));
            entry.insert("args", value(args.iter().copied().collect::<Array>()));
            servers.insert(SERVER, Item::Table(entry));
        }
        None => {
            if let Some(servers) = document.get_mut("mcp_servers").and_then(Item::as_table_mut) {
                servers.remove(SERVER);
            }
        }
    }
    Ok(document.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = r#"{
  "numStartups": 3,
  "tipsHistory": {
    "a": 1,
    "b": [
      1,
      2
    ]
  },
  "mcpServers": {
    "zeta": {
      "command": "z",
      "args": []
    },
    "alpha": {
      "type": "http",
      "url": "http://x"
    }
  },
  "after": "end"
}
"#;

    #[test]
    fn a_json_file_keeps_all_but_the_entry() {
        let args: &[&str] = &["mcp"];
        let after = json_with(CLAUDE, Format::Servers, Some(("/bin/mge", args))).unwrap();
        let entry = after.find(&format!("\"{SERVER}\"")).unwrap();
        assert!(after.find("\"zeta\"").unwrap() < after.find("\"alpha\"").unwrap());
        assert!(after.find("\"alpha\"").unwrap() < entry);
        // what is not the servers is the same text
        let without = json_with(&after, Format::Servers, None).unwrap();
        assert_eq!(without, CLAUDE);
        let line = json_line(&after, Format::Servers).unwrap().unwrap();
        assert_eq!(line, ["/bin/mge", "mcp"]);
    }

    #[test]
    fn opencode_and_copilot_have_their_own_shape() {
        let args: &[&str] = &["mcp"];
        let after = json_with("", Format::Opencode, Some(("mge_editor", args))).unwrap();
        let value: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(
            value["mcp"][SERVER]["command"],
            json!(["mge_editor", "mcp"])
        );
        assert_eq!(
            json_line(&after, Format::Opencode).unwrap().unwrap(),
            ["mge_editor", "mcp"]
        );
        let after = json_with("{}", Format::Copilot, Some(("mge_editor", args))).unwrap();
        let value: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(value["mcpServers"][SERVER]["tools"], json!(["*"]));
    }

    #[test]
    fn json_with_comments_is_left_alone() {
        let args: &[&str] = &["mcp"];
        let text = "{\n  // mine\n  \"mcp\": {}\n}\n";
        assert!(json_with(text, Format::Opencode, Some(("x", args))).is_err());
    }

    #[test]
    fn codex_gets_a_table_and_keeps_its_comments() {
        let text = "# my settings\nmodel = \"o\"\n\n[mcp_servers.other]\ncommand = \"o\"\n";
        let args: &[&str] = &["mcp", "--tools", "core"];
        let after = toml_with(text, Some(("/bin/mge", args))).unwrap();
        assert!(after.starts_with(text), "{after}");
        assert!(
            after.contains(&format!("[mcp_servers.{SERVER}]")),
            "{after}"
        );
        assert_eq!(
            toml_line(&after).unwrap().unwrap(),
            ["/bin/mge", "mcp", "--tools", "core"]
        );
        assert_eq!(toml_with(&after, None).unwrap().trim_end(), text.trim_end());
        let fresh = toml_with("", Some(("/bin/mge", args))).unwrap();
        assert!(
            fresh.starts_with(&format!("[mcp_servers.{SERVER}]")),
            "{fresh}"
        );
    }
}
