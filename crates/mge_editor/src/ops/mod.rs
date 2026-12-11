//! The operations of the editor by name. An agent, the command line and the
//! interface call the same table, and all of them run on the main thread.

pub mod animator;
pub mod assets;
pub mod behavior;
pub mod check;
pub mod doc_edit;
pub mod docs;
pub mod effect;
pub mod entity;
pub mod game;
pub mod history;
pub mod interface;
pub mod live;
pub mod map;
pub mod material;
pub mod meta;
pub mod place;
pub mod project;
pub mod read;
pub mod scene;
pub mod special;
pub mod table;
pub mod text;
pub mod work;

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use bevy::prelude::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::{project::MapDoc, state::Editor};

/// Longest text an answer carries, what is beyond is cut with a mark.
const MAX_TEXT: usize = 60_000;

/// Whether a window shows what the operations do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Live,
    Headless,
}

/// What an operation works on.
pub struct Ctx<'a> {
    pub editor: &'a mut Editor,
    /// The world without the editor, which is taken out while operations run.
    #[allow(dead_code)]
    pub world: &'a mut World,
    pub mode: Mode,
    /// Inside of `batch` the edits are grouped by the batch.
    pub batch: bool,
}

impl Ctx<'_> {
    /// Runs edits that become one step of undo.
    pub fn grouped<T>(&mut self, edits: impl FnOnce(&mut Editor) -> T) -> T {
        if self.batch {
            return edits(self.editor);
        }
        self.editor.begin_group();
        let result = edits(self.editor);
        self.editor.end_group();
        result
    }
}

/// Why an operation did nothing, with a code clients can branch on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpError {
    pub code: &'static str,
    pub message: String,
}

impl OpError {
    pub const INVALID: &'static str = "invalid_args";
    pub const NOT_FOUND: &'static str = "not_found";
    pub const FAILED: &'static str = "failed";
    pub const LIVE_ONLY: &'static str = "live_only";
    pub const UNKNOWN: &'static str = "unknown_op";
    pub const CANCELLED: &'static str = "cancelled";
    pub const PANIC: &'static str = "panic";
    pub const NO_PROJECT: &'static str = "no_project";

    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: Self::INVALID,
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: Self::NOT_FOUND,
            message: message.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            code: Self::FAILED,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

pub type OpResult = Result<Reply, OpError>;

/// A picture an operation answers with.
pub struct Png(pub Vec<u8>);

/// The answer of an operation.
#[derive(Default)]
pub struct Reply {
    /// For programs.
    pub structured: Value,
    /// For people.
    pub text: String,
    pub images: Vec<Png>,
}

impl Reply {
    /// Data that is its own text.
    pub fn data(structured: Value) -> Self {
        let text = serde_json::to_string_pretty(&structured).unwrap_or_default();
        Self {
            text: capped(text),
            structured,
            images: Vec::new(),
        }
    }

    /// A sentence for people next to the data.
    pub fn said(text: impl Into<String>, structured: Value) -> Self {
        Self {
            text: text.into(),
            structured,
            images: Vec::new(),
        }
    }
}

/// Cuts a text that is too long for an answer, and says so.
pub fn capped(mut text: String) -> String {
    if text.len() <= MAX_TEXT {
        return text;
    }
    let mut end = MAX_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let rest = text.len() - end;
    text.truncate(end);
    text.push_str(&format!(
        "\n… cut here, {rest} more bytes: ask for less at once"
    ));
    text
}

/// Asked every frame until it answers.
pub type Poll = Box<dyn FnMut(&mut Ctx) -> Option<OpResult> + Send>;

pub enum Outcome {
    Done(OpResult),
    /// Work that takes frames: saving, importing, building.
    Pending(Poll),
}

/// One operation of the table.
pub struct OpSpec {
    /// Name of the tool, unique.
    pub name: &'static str,
    /// First word on the command line.
    pub group: &'static str,
    /// Second word on the command line.
    pub verb: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// Json schema of the arguments, an object.
    pub input_schema: fn() -> Value,
    /// Needs the window.
    pub live_only: bool,
    pub read_only: bool,
    pub destructive: bool,
    pub run: fn(&mut Ctx, Value) -> Outcome,
}

/// Every operation, in the order help lists them.
pub fn all() -> impl Iterator<Item = &'static OpSpec> {
    [
        read::OPS,
        docs::OPS,
        doc_edit::OPS,
        assets::OPS,
        entity::OPS,
        place::OPS,
        scene::OPS,
        table::OPS,
        interface::OPS,
        material::OPS,
        behavior::OPS,
        animator::OPS,
        effect::OPS,
        text::OPS,
        history::OPS,
        map::OPS,
        project::OPS,
        game::OPS,
        work::OPS,
        live::OPS,
        special::OPS,
        check::OPS,
        meta::OPS,
    ]
    .into_iter()
    .flatten()
}

pub fn find(name: &str) -> Option<&'static OpSpec> {
    all().find(|spec| spec.name == name)
}

/// The groups in the order of the table, each once.
pub fn groups() -> Vec<&'static str> {
    let mut groups = Vec::new();
    for spec in all() {
        if !groups.contains(&spec.group) {
            groups.push(spec.group);
        }
    }
    groups
}

/// Starts an operation by name. Nothing an operation does unwinds further.
pub fn start(ctx: &mut Ctx, name: &str, args: Value) -> Outcome {
    let Some(spec) = find(name) else {
        return Outcome::Done(Err(OpError {
            code: OpError::UNKNOWN,
            message: format!("there is no operation named {name:?}"),
        }));
    };
    if spec.live_only && ctx.mode == Mode::Headless {
        return Outcome::Done(Err(OpError {
            code: OpError::LIVE_ONLY,
            message: format!("{name} needs an editor with a window on this project"),
        }));
    }
    if let Err(error) = finite(&args) {
        return Outcome::Done(Err(error));
    }
    let args = if args.is_null() { json!({}) } else { args };
    let outcome = match catch_unwind(AssertUnwindSafe(|| (spec.run)(ctx, args))) {
        Ok(outcome) => outcome,
        Err(panic) => Outcome::Done(Err(panicked(name, panic))),
    };
    if !spec.read_only && !ctx.batch {
        // what the user does next is a step of its own
        ctx.editor.seal_history();
    }
    outcome
}

fn panicked(name: &str, panic: Box<dyn std::any::Any + Send>) -> OpError {
    let text = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("no message");
    OpError {
        code: OpError::PANIC,
        message: format!("{name} panicked: {text}"),
    }
}

/// Who gets the answer.
pub type Answer = Box<dyn FnOnce(OpResult) + Send>;

/// One call from outside of the main thread.
pub struct Request {
    pub op: String,
    pub args: Value,
    pub answer: Answer,
    /// Set by the caller to give up on work that is still running.
    pub cancel: Arc<AtomicBool>,
}

/// Hands requests to the main thread and wakes it.
#[derive(Clone)]
pub struct Sender {
    sender: mpsc::Sender<Request>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Sender {
    /// Answers false when the editor is gone.
    pub fn send(&self, request: Request) -> bool {
        let sent = self.sender.send(request).is_ok();
        (self.wake)();
        sent
    }

    /// Makes the main thread run a frame soon.
    pub fn wake(&self) {
        (self.wake)();
    }

    /// Sends a call, the answer arrives in the receiver.
    pub fn call(&self, op: &str, args: Value) -> (mpsc::Receiver<OpResult>, Arc<AtomicBool>) {
        let (answer, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.send(Request {
            op: op.to_owned(),
            args,
            answer: Box::new(move |result| {
                let _ = answer.send(result);
            }),
            cancel: cancel.clone(),
        });
        (receiver, cancel)
    }
}

struct Running {
    poll: Poll,
    answer: Answer,
    cancel: Arc<AtomicBool>,
    name: String,
    read_only: bool,
}

struct Inner {
    receiver: mpsc::Receiver<Request>,
    /// Work that takes frames, what came after it waits its turn.
    running: Option<Running>,
    /// Requests that came while work ran, in order.
    held: std::collections::VecDeque<Request>,
}

/// Ops that run beside work that takes frames instead of waiting behind
/// it: stopping a job must not wait for the wait on that job.
const BESIDE: &[&str] = &["job_cancel"];

/// The requests the main thread has not run yet.
#[derive(Resource)]
pub struct Queue {
    inner: Mutex<Inner>,
    mode: Mode,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// A way into the main thread. `wake` makes it run a frame soon.
pub fn channel(mode: Mode, wake: impl Fn() + Send + Sync + 'static) -> (Sender, Queue) {
    let (sender, receiver) = mpsc::channel();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
    let queue = Queue {
        inner: Mutex::new(Inner {
            receiver,
            running: None,
            held: Default::default(),
        }),
        mode,
        wake: wake.clone(),
    };
    (Sender { sender, wake }, queue)
}

/// Runs what was asked for from outside, in the order it came.
pub fn pump(world: &mut World) {
    if !world.contains_resource::<Queue>() || !world.contains_resource::<Editor>() {
        return;
    }
    world.resource_scope::<Queue, _>(|world, mut queue| {
        world.resource_scope::<Editor, _>(|world, mut editor| {
            let mode = queue.mode;
            let wake = queue.wake.clone();
            let inner = queue
                .inner
                .get_mut()
                .unwrap_or_else(|poison| poison.into_inner());
            let mut ctx = Ctx {
                editor: &mut editor,
                world,
                mode,
                batch: false,
            };
            loop {
                if let Some(mut running) = inner.running.take() {
                    if running.cancel.load(Ordering::Relaxed) {
                        (running.answer)(Err(OpError {
                            code: OpError::CANCELLED,
                            message: format!("{} was cancelled", running.name),
                        }));
                        continue;
                    }
                    let polled = catch_unwind(AssertUnwindSafe(|| (running.poll)(&mut ctx)));
                    let result = match polled {
                        Ok(None) => {
                            inner.running = Some(running);
                            // what may run beside it runs now, the rest waits
                            while let Ok(request) = inner.receiver.try_recv() {
                                if !BESIDE.contains(&request.op.as_str()) {
                                    inner.held.push_back(request);
                                    continue;
                                }
                                match start(&mut ctx, &request.op, request.args) {
                                    Outcome::Done(result) => (request.answer)(result),
                                    Outcome::Pending(_) => (request.answer)(Err(OpError::failed(
                                        format!("{} cannot run beside other work", request.op),
                                    ))),
                                }
                            }
                            // frames have to go on while it works
                            wake();
                            return;
                        }
                        Ok(Some(result)) => result,
                        Err(panic) => Err(panicked(&running.name, panic)),
                    };
                    if !running.read_only {
                        ctx.editor.seal_history();
                    }
                    (running.answer)(result);
                    continue;
                }
                let Some(request) =
                    (inner.held.pop_front()).or_else(|| inner.receiver.try_recv().ok())
                else {
                    return;
                };
                // given up on while it waited, it must not happen after all
                if request.cancel.load(Ordering::Relaxed) {
                    (request.answer)(Err(OpError {
                        code: OpError::CANCELLED,
                        message: format!("{} was cancelled", request.op),
                    }));
                    continue;
                }
                match start(&mut ctx, &request.op, request.args) {
                    Outcome::Done(result) => (request.answer)(result),
                    Outcome::Pending(poll) => {
                        inner.running = Some(Running {
                            poll,
                            answer: request.answer,
                            cancel: request.cancel,
                            read_only: find(&request.op).is_none_or(|spec| spec.read_only),
                            name: request.op,
                        });
                    }
                }
            }
        });
    });
}

/// Reads the arguments of an operation.
pub fn parse<T: DeserializeOwned>(args: Value) -> Result<T, OpError> {
    let args = if args.is_null() { json!({}) } else { args };
    serde_json::from_value(args).map_err(|error| OpError::invalid(error.to_string()))
}

/// The schema of arguments: an object with these properties.
pub fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

/// The property every operation on entities takes.
pub fn doc_property() -> Value {
    json!({
        "type": "string",
        "description": "\"map:<name>\" or \"prefab:<name>\". Default: the document that is open.",
    })
}

/// Json merge patch, rfc 7386: objects merge, null removes, the rest replaces.
pub fn merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let Value::Object(target) = target else {
        return;
    };
    for (key, value) in patch {
        if value.is_null() {
            target.remove(key);
        } else {
            merge_patch(target.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}

/// `base` with a merge patch applied, read back into its type.
pub fn patched<T: Serialize + DeserializeOwned>(
    base: &T,
    patch: &Value,
    what: &str,
) -> Result<T, OpError> {
    let mut value =
        serde_json::to_value(base).map_err(|error| OpError::failed(error.to_string()))?;
    merge_patch(&mut value, patch);
    serde_json::from_value(value).map_err(|error| OpError::invalid(format!("{what}: {error}")))
}

/// Numbers that are no finite `f32` would poison transforms and meshes.
pub fn finite(value: &Value) -> Result<(), OpError> {
    match value {
        Value::Number(number) => match number.as_f64() {
            Some(float) if float.is_finite() && float.abs() <= f64::from(f32::MAX) => Ok(()),
            _ => Err(OpError::invalid(format!("{number} is no finite number"))),
        },
        Value::Array(values) => values.iter().try_for_each(finite),
        Value::Object(fields) => fields.values().try_for_each(finite),
        _ => Ok(()),
    }
}

/// A map or a prefab of the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocAddr {
    Map(usize),
    Prefab(usize),
}

/// The document an address names, the open one without an address.
pub fn resolve(editor: &Editor, doc: Option<&str>) -> Result<DocAddr, OpError> {
    let Some(doc) = doc else {
        return Ok(match editor.active_prefab {
            Some(index) => DocAddr::Prefab(index),
            None => DocAddr::Map(editor.active_map),
        });
    };
    let found = match doc.split_once(':') {
        Some(("map", name)) => {
            let at = editor.project.maps.iter().position(|map| map.name == name);
            at.map(DocAddr::Map)
        }
        Some(("prefab", name)) => {
            let at = editor
                .project
                .prefabs
                .iter()
                .position(|prefab| prefab.name == name);
            at.map(DocAddr::Prefab)
        }
        _ => {
            return Err(OpError::invalid(format!(
                "{doc:?} names no document, write \"map:<name>\" or \"prefab:<name>\""
            )));
        }
    };
    found.ok_or_else(|| OpError::not_found(format!("the project has no {doc}")))
}

pub fn doc_at(editor: &Editor, addr: DocAddr) -> &MapDoc {
    match addr {
        DocAddr::Map(index) => &editor.project.maps[index],
        DocAddr::Prefab(index) => &editor.project.prefabs[index],
    }
}

/// How an address is written.
pub fn label(editor: &Editor, addr: DocAddr) -> String {
    match addr {
        DocAddr::Map(index) => format!("map:{}", editor.project.maps[index].name),
        DocAddr::Prefab(index) => format!("prefab:{}", editor.project.prefabs[index].name),
    }
}

/// Makes a document the open one, edits always go to that.
pub fn open(editor: &mut Editor, addr: DocAddr) {
    match addr {
        DocAddr::Map(index) => editor.switch_map(index),
        DocAddr::Prefab(index) => editor.open_prefab(index),
    }
}

/// Resolves the address of an edit and opens its document.
/// Fails when an instance of `prefab` in `doc` would make a prefab hold itself.
pub fn no_loop(editor: &Editor, doc: &str, prefab: &mge_format::AssetRef) -> Result<(), OpError> {
    let Some(name) = doc.strip_prefix("prefab:") else {
        return Ok(());
    };
    let outer = editor.project.prefabs.iter().find(|p| p.name == name);
    match outer {
        Some(outer) if editor.project.prefab_reaches(prefab, &outer.path) => Err(OpError::invalid(
            "a prefab cannot hold itself, not even inside another",
        )),
        _ => Ok(()),
    }
}

pub fn open_for_edit(editor: &mut Editor, doc: Option<&str>) -> Result<String, OpError> {
    let addr = resolve(editor, doc)?;
    open(editor, addr);
    Ok(label(editor, addr))
}

/// Wraps a function that answers at once.
macro_rules! done {
    ($run:path) => {
        |ctx, args| $crate::ops::Outcome::Done($run(ctx, args))
    };
}
pub(crate) use done;

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::project::Project;

    /// An editor on a fresh project in the temp folder.
    pub fn editor(name: &str) -> (Editor, PathBuf) {
        let root = std::env::temp_dir().join(format!("mge_ops_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::templates::create(crate::templates::Template::Blank3d, &root).unwrap();
        (Editor::new(Project::open(&root).unwrap()), root)
    }

    /// Runs an operation that answers at once.
    pub fn run(editor: &mut Editor, name: &str, args: Value) -> OpResult {
        let mut world = World::new();
        let mut ctx = Ctx {
            editor,
            world: &mut world,
            mode: Mode::Headless,
            batch: false,
        };
        match start(&mut ctx, name, args) {
            Outcome::Done(result) => result,
            Outcome::Pending(mut poll) => loop {
                if let Some(result) = poll(&mut ctx) {
                    break result;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            },
        }
    }

    #[test]
    fn a_merge_patch_keeps_what_it_does_not_name() {
        let mut value = json!({"a": {"b": 1, "c": 2}, "d": [1, 2], "e": 5});
        merge_patch(&mut value, &json!({"a": {"b": 7}, "d": [3], "e": null}));
        assert_eq!(value, json!({"a": {"b": 7, "c": 2}, "d": [3]}));
    }

    #[test]
    fn numbers_have_to_be_finite() {
        assert!(finite(&json!({"a": [1.5, -3, 1e30]})).is_ok());
        assert!(finite(&json!({"a": [1e39]})).is_err());
    }

    #[test]
    fn names_and_words_are_unique() {
        let mut names = std::collections::HashSet::new();
        let mut words = std::collections::HashSet::new();
        for spec in all() {
            assert!(names.insert(spec.name), "{}", spec.name);
            assert!(
                words.insert((spec.group, spec.verb)),
                "{} {}",
                spec.group,
                spec.verb
            );
            let schema = (spec.input_schema)();
            assert_eq!(schema["type"], "object", "{}", spec.name);
            assert!(schema["properties"].is_object(), "{}", spec.name);
            assert!(!spec.description.is_empty() && !spec.title.is_empty());
        }
    }

    #[test]
    fn an_unknown_operation_is_an_error() {
        let (mut editor, root) = editor("unknown");
        let error = run(&mut editor, "no_such_thing", Value::Null)
            .err()
            .unwrap();
        assert_eq!(error.code, OpError::UNKNOWN);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn requests_run_in_order_through_the_pump() {
        let (editor, root) = editor("pump");
        let mut world = World::new();
        world.insert_resource(editor);
        let (sender, queue) = channel(Mode::Headless, || {});
        world.insert_resource(queue);
        let (first, _) = sender.call("entity_create", json!({"name": "one"}));
        let (second, _) = sender.call("entity_get", json!({"id": "$last"}));
        pump(&mut world);
        let id = first.try_recv().unwrap().unwrap().structured["id"].clone();
        assert!(id.is_u64());
        // the second came after the first and has its own answer
        assert_eq!(
            second.try_recv().unwrap().err().unwrap().code,
            OpError::INVALID
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_request_given_up_on_while_queued_never_runs() {
        let (editor, root) = editor("queued_cancel");
        let mut world = World::new();
        world.insert_resource(editor);
        let (sender, queue) = channel(Mode::Headless, || {});
        world.insert_resource(queue);
        let (answer, cancel) = sender.call("map_create", json!({"name": "never"}));
        cancel.store(true, Ordering::Relaxed);
        pump(&mut world);
        // Reply has no Debug, so the error is taken out by hand
        let Err(error) = answer.try_recv().unwrap() else {
            panic!("a cancelled request ran");
        };
        assert_eq!(error.code, OpError::CANCELLED);
        assert!(!root.join("maps/never.map.ron").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_job_is_stopped_while_something_waits_for_it() {
        let (editor, root) = editor("cancel_beside");
        let mut world = World::new();
        world.insert_resource(editor);
        let (sender, queue) = channel(Mode::Headless, || {});
        world.insert_resource(queue);
        let job = crate::jobs::Job::start("Waiting on a cancel", |context| {
            while !context.cancel().load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Ok(())
        })
        .stoppable();
        let id = crate::jobs::running()
            .into_iter()
            .find(|job| job.label == "Waiting on a cancel")
            .unwrap()
            .id;
        let (waited, _) = sender.call("job_wait", json!({"id": id, "seconds": 20}));
        pump(&mut world);
        // the wait goes on, the cancel does not queue up behind it
        let (stopped, _) = sender.call("job_cancel", json!({"id": id}));
        pump(&mut world);
        assert!(matches!(stopped.try_recv(), Ok(Ok(_))));
        assert!(job.wait().is_ok());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let answer = loop {
            pump(&mut world);
            if let Ok(answer) = waited.try_recv() {
                break answer;
            }
            assert!(std::time::Instant::now() < deadline, "the wait never ended");
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        let Ok(reply) = answer else {
            panic!("the wait failed")
        };
        assert_eq!(reply.structured["finished"], true);
        let _ = std::fs::remove_dir_all(root);
    }
}
