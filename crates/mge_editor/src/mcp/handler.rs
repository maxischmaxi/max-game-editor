//! The operations of the editor as tools of a model context protocol server.

use std::sync::{
    Arc, RwLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
        GetPromptRequestParams, GetPromptResponse, GetPromptResult, Implementation,
        InitializeResult, ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult,
        ListToolsResult, PaginatedRequestParams, PromptMessage, ReadResourceRequestParams,
        ReadResourceResponse, ReadResourceResult, ResourceContents, Role, ServerCapabilities, Tool,
        ToolAnnotations,
    },
    service::RequestContext,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::ops::{self, Mode, OpError, OpResult, OpSpec, Reply, Request};

use super::extras;

const INSTRUCTIONS: &str = "\
Tools of the max game editor: they read and change a project of maps, prefabs and assets.

Start with editor_state and hierarchy. Entities are named by their id, and by the document \
they are in (\"map:<name>\" or \"prefab:<name>\") when that is not the open one. \
entity_update takes a json merge patch of what entity_get shows. Every change is a step of \
undo, batch makes several one step and takes all of them back when one fails. Changes are \
in memory until save.

doc_schema shows how a kind of document is built before doc_create or doc_update, \
project_check lists what is wrong after a change of many steps. When only some tools are \
listed, ops_list shows all of them and ops_call runs one that is not.";

/// What a server asks of the thread that owns the project.
pub enum Control {
    /// Open another project in place of the one that is open.
    Switch(std::path::PathBuf, oneshot::Sender<OpResult>),
    /// A window opens on the project: save, say how that went, and end.
    Retire(oneshot::Sender<Result<(), String>>),
    /// The client is gone.
    Quit,
}

/// The groups of operations a server lists as tools, the others stay callable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toolset(Option<Vec<String>>);

impl Toolset {
    /// Reads `all`, `core` or a list of groups like `core,terrain`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut groups = Vec::new();
        for word in text
            .split(',')
            .map(str::trim)
            .filter(|word| !word.is_empty())
        {
            match word {
                "all" => return Ok(Self(None)),
                "core" => groups.extend(ops::meta::CORE.iter().map(|group| (*group).to_owned())),
                group if ops::groups().contains(&group) => groups.push(group.to_owned()),
                _ => {
                    return Err(format!(
                        "there is no group of tools {word:?}, there are all, core, {}",
                        ops::groups().join(", ")
                    ));
                }
            }
        }
        if groups.is_empty() {
            return Err("name some groups of tools, or all".to_owned());
        }
        Ok(Self(Some(groups)))
    }

    fn allows(&self, spec: &OpSpec) -> bool {
        // the way to the others is always there
        spec.group == ops::meta::GROUP
            || self
                .0
                .as_ref()
                .is_none_or(|groups| groups.iter().any(|group| group == spec.group))
    }

    /// What `parse` reads back to this.
    pub fn text(&self) -> String {
        match &self.0 {
            None => "all".to_owned(),
            Some(groups) => groups.join(","),
        }
    }
}

/// One server, clones share what it talks to.
#[derive(Clone)]
pub struct Handler {
    /// The way to the project that is open, none without one.
    sender: Arc<RwLock<Option<ops::Sender>>>,
    /// Set when the server itself opens projects, without a window.
    control: Option<mpsc::Sender<Control>>,
    mode: Mode,
    tools: Toolset,
}

impl Handler {
    /// A server on a project without a window, `sender` changes when it opens another.
    pub fn headless(
        sender: Arc<RwLock<Option<ops::Sender>>>,
        control: mpsc::Sender<Control>,
    ) -> Self {
        Self {
            sender,
            control: Some(control),
            mode: Mode::Headless,
            tools: Toolset::default(),
        }
    }

    /// A server in the editor.
    pub fn live(sender: ops::Sender) -> Self {
        Self {
            sender: Arc::new(RwLock::new(Some(sender))),
            control: None,
            mode: Mode::Live,
            tools: Toolset::default(),
        }
    }

    /// The same server, listing only these tools.
    pub fn with_tools(mut self, tools: Toolset) -> Self {
        self.tools = tools;
        self
    }

    /// The way to the thread that owns the project, when the server opens projects itself.
    pub fn control(&self) -> Option<&mpsc::Sender<Control>> {
        self.control.as_ref()
    }

    /// Makes the thread that owns the project look at what it was sent.
    pub fn wake(&self) {
        if let Some(sender) = self.sender() {
            sender.wake();
        }
    }

    fn offers(&self, spec: &OpSpec) -> bool {
        (!spec.live_only || self.mode == Mode::Live) && self.tools.allows(spec)
    }

    fn sender(&self) -> Option<ops::Sender> {
        self.sender
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Runs an operation and waits for its answer.
    pub async fn run(
        &self,
        name: &str,
        args: Value,
        cancelled: impl Future<Output = ()>,
    ) -> OpResult {
        let (name, args) = ops::meta::unwrap(name, args)?;
        let name = name.as_str();
        if ops::meta::standalone(name) {
            return ops::meta::answer(name, self.mode, args);
        }
        if name == ops::project::CREATE {
            // touches no open project
            let made = tokio::task::spawn_blocking(move || ops::project::create(args)).await;
            return made.unwrap_or_else(|error| Err(OpError::failed(error.to_string())));
        }
        if let (ops::project::SWITCH, Some(control)) = (name, &self.control) {
            let path = ops::project::switch_target(args)?;
            let (answer, answered) = oneshot::channel();
            let gone = || OpError::failed("the editor is closing");
            control
                .send(Control::Switch(path, answer))
                .map_err(|_| gone())?;
            if let Some(sender) = self.sender() {
                sender.wake();
            }
            return answered.await.map_err(|_| gone())?;
        }
        let Some(sender) = self.sender() else {
            return Err(OpError {
                code: OpError::NO_PROJECT,
                message: "no project is open: open one with project_switch, or make one with \
                          project_create first"
                    .to_owned(),
            });
        };
        let (answer, answered) = oneshot::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let sent = sender.send(Request {
            op: name.to_owned(),
            args,
            answer: Box::new(move |result| {
                let _ = answer.send(result);
            }),
            cancel: cancel.clone(),
        });
        if !sent {
            return Err(OpError::failed("the editor is closing"));
        }
        tokio::pin!(answered);
        tokio::pin!(cancelled);
        let result = tokio::select! {
            result = &mut answered => result,
            () = &mut cancelled => {
                // the editor answers that it stopped
                cancel.store(true, Ordering::Relaxed);
                sender.wake();
                answered.await
            }
        };
        result.unwrap_or_else(|_| Err(OpError::failed("the editor closed before it answered")))
    }
}

fn tool(spec: &OpSpec) -> Tool {
    let schema = match (spec.input_schema)() {
        Value::Object(schema) => schema,
        _ => serde_json::Map::new(),
    };
    let notes = ToolAnnotations::new()
        .read_only(spec.read_only)
        .destructive(spec.destructive)
        .open_world(false);
    Tool::new(spec.name, spec.description, schema)
        .with_title(spec.title)
        .with_annotations(notes)
}

/// An answer of an operation as the answer of a tool.
pub fn result_of(result: OpResult) -> CallToolResult {
    match result {
        Ok(Reply {
            structured,
            text,
            images,
        }) => {
            let mut content = vec![ContentBlock::text(text)];
            for picture in images {
                content.push(ContentBlock::image(base64(&picture.0), "image/png"));
            }
            let mut result = CallToolResult::success(content);
            if structured.is_object() {
                result.structured_content = Some(structured);
            }
            result
        }
        Err(error) => {
            let text = format!("{}: {}", error.code, error.message);
            let mut result = CallToolResult::error(vec![ContentBlock::text(text)]);
            result.structured_content =
                Some(json!({"error": {"code": error.code, "message": error.message}}));
            result
        }
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
        for index in 0..4 {
            match index <= chunk.len() {
                true => text.push(LETTERS[(bits >> (18 - 6 * index) & 63) as usize] as char),
                false => text.push('='),
            }
        }
    }
    text
}

/// Reads what [`base64`] wrote.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut held) = (0u32, 0);
    for letter in text.bytes() {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    Some(bytes)
}

impl ServerHandler for Handler {
    fn get_info(&self) -> InitializeResult {
        InitializeResult::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .build(),
        )
        .with_server_info(
            Implementation::new("mge_editor", env!("CARGO_PKG_VERSION"))
                .with_title("Max Game Editor"),
        )
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = ops::all()
            .filter(|spec| self.offers(spec))
            .map(tool)
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        // tools that are not listed still answer when called by name
        ops::find(name)
            .filter(|spec| !spec.live_only || self.mode == Mode::Live)
            .map(tool)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if ops::find(&request.name).is_none() {
            let text = format!("there is no tool named {:?}", request.name);
            return Err(ErrorData::invalid_params(text, None));
        }
        let args = Value::Object(request.arguments.unwrap_or_default());
        let result = self.run(&request.name, args, context.ct.cancelled()).await;
        Ok(result_of(result).into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(extras::resources()))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::with_all_items(
            extras::templates(),
        ))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let Some((op, args)) = extras::route(&request.uri) else {
            let text = format!("there is nothing to read at {:?}", request.uri);
            return Err(ErrorData::resource_not_found(text, None));
        };
        match self.run(op, args, context.ct.cancelled()).await {
            Ok(reply) => {
                let text = serde_json::to_string_pretty(&reply.structured).unwrap_or(reply.text);
                let contents =
                    ResourceContents::text(text, request.uri).with_mime_type("application/json");
                Ok(ReadResourceResult::new(vec![contents]).into())
            }
            Err(error) if error.code == OpError::NOT_FOUND => {
                Err(ErrorData::resource_not_found(error.message, None))
            }
            Err(error) if error.code == OpError::INVALID => {
                Err(ErrorData::invalid_params(error.message, None))
            }
            Err(error) => Err(ErrorData::internal_error(
                format!("{}: {}", error.code, error.message),
                None,
            )),
        }
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(extras::prompts()))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        match extras::prompt(&request.name, &args) {
            Ok(Some((about, text))) => {
                let message = PromptMessage::new_text(Role::User, text);
                Ok(GetPromptResult::new(vec![message])
                    .with_description(about)
                    .into())
            }
            Ok(None) => {
                let text = format!("there is no prompt named {:?}", request.name);
                Err(ErrorData::invalid_params(text, None))
            }
            Err(why) => Err(ErrorData::invalid_params(why, None)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_written_as_base64() {
        for (bytes, text) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(bytes.as_bytes()), text);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
        for bytes in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            &[0xfb, 0xff, 0xfe, 0x00, 0x80],
        ] {
            assert_eq!(unbase64(&base64(bytes)).as_deref(), Some(bytes));
        }
        assert_eq!(unbase64("a b"), None);
    }

    #[test]
    fn every_operation_is_a_tool() {
        for spec in ops::all() {
            let tool = tool(spec);
            assert_eq!(tool.input_schema["type"], "object", "{}", spec.name);
            assert!(tool.description.is_some_and(|text| !text.is_empty()));
        }
        let failed = result_of(Err(OpError::not_found("gone")));
        assert_eq!(failed.is_error, Some(true));
        assert_eq!(
            failed.structured_content.unwrap()["error"]["code"],
            "not_found"
        );
    }
}
