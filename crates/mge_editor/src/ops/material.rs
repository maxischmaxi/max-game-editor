//! Nodes and links of a graph material, changed one by one instead of as a whole.

use bevy::math::Vec2;
use mge_format::{GraphMaterialDef, MaterialDef, MaterialNode, MaterialNodeKind};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Reply, doc_edit::put, done, object, parse, patched};

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "material_graph_edit",
    group: "material",
    verb: "graph",
    title: "Change nodes and links of a graph material",
    description: "Changes the node graph of a material step by step, all steps are one step of \
                  undo and none stays when one fails. A material that is not a graph yet becomes \
                  one, its pbr values stay as the base. A step is an object with `do`: add {kind, \
                  at} adds a node, connect {from, output, to, input}, disconnect {to, input}, set \
                  {node, kind} changes what a node is or holds, remove {node} (the nodes after it \
                  move down one), base {patch} is a merge patch of the pbr base. Nodes are named \
                  by index, \"$2\" for the node step 2 added, and \"output\" for the output node; \
                  pins by index or name. A kind is a name like \"Multiply\", \"Uv\", \"Time\", or an \
                  object: {\"Number\": 0.5}, {\"Color\": [r, g, b, a]}, {\"Vector\": [x, y, z, w]}, \
                  {\"Parameter\": {\"name\": .., \"value\": [x, y, z, w]}}, {\"Texture\": {\"texture\": \
                  path, \"data\": false}}. Output inputs: base color, alpha, emissive, metallic, \
                  roughness, occlusion. The graph has to make a shader in the end, the answer \
                  lists the nodes with their pins.",
    input_schema: || {
        let node =
            json!({"type": ["integer", "string"], "description": "Index, \"$n\" or \"output\"."});
        let pin =
            json!({"type": ["integer", "string"], "description": "Index or name of the pin."});
        object(
            json!({
                "name": {"type": "string", "description": "The material."},
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {"type": "string", "enum": ["add", "connect", "disconnect", "set", "remove", "base"]},
                            "kind": {},
                            "at": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "Place on the canvas."},
                            "node": node,
                            "from": node,
                            "to": node,
                            "output": pin,
                            "input": pin,
                            "patch": {"type": "object"},
                        },
                        "required": ["do"],
                    },
                },
            }),
            &["name", "steps"],
        )
    },
    live_only: false,
    read_only: false,
    destructive: false,
    run: done!(material_graph_edit),
}];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphEdit {
    name: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Add {
        kind: Value,
        at: Option<[f32; 2]>,
    },
    Connect {
        from: Value,
        output: Option<Value>,
        to: Value,
        input: Value,
    },
    Disconnect {
        to: Value,
        input: Value,
    },
    Set {
        node: Value,
        kind: Value,
    },
    Remove {
        node: Value,
    },
    Base {
        patch: Value,
    },
}

fn kind_of(value: Value) -> Result<MaterialNodeKind, OpError> {
    serde_json::from_value(value.clone())
        .map_err(|error| OpError::invalid(format!("{value} is no kind of node: {error}")))
}

fn node_of(graph: &GraphMaterialDef, made: &[Option<u32>], value: &Value) -> Result<u32, OpError> {
    let index = match value {
        Value::Number(number) => number.as_u64().map(|index| index as u32),
        Value::String(text) if text == "output" => (graph.nodes.iter())
            .position(|node| node.kind == MaterialNodeKind::Output)
            .map(|index| index as u32),
        Value::String(text) => (text.strip_prefix('$'))
            .and_then(|step| step.parse::<usize>().ok())
            .and_then(|step| made.get(step).copied().flatten()),
        _ => None,
    };
    let index = index.ok_or_else(|| OpError::invalid(format!("{value} names no node")))?;
    match graph.nodes.get(index as usize) {
        Some(_) => Ok(index),
        None => Err(OpError::not_found(format!("the graph has no node {index}"))),
    }
}

fn pin_of(names: &[&str], value: &Value, what: &str) -> Result<u8, OpError> {
    let index = match value {
        Value::Number(number) => number.as_u64().map(|index| index as usize),
        Value::String(text) => names.iter().position(|name| name == text),
        _ => None,
    };
    match index.filter(|index| *index < names.len()) {
        Some(index) => Ok(index as u8),
        None => Err(OpError::invalid(format!(
            "{value} is no {what}, there are: {}",
            names.join(", ")
        ))),
    }
}

fn step(
    graph: &mut GraphMaterialDef,
    made: &mut [Option<u32>],
    step: Step,
) -> Result<Option<u32>, OpError> {
    Ok(match step {
        Step::Add { kind, at } => {
            let kind = kind_of(kind)?;
            if kind == MaterialNodeKind::Output {
                return Err(OpError::invalid("a graph has one output node"));
            }
            let position = match at {
                Some([x, y]) => Vec2::new(x, y),
                None => {
                    let last = graph.nodes.last().map(|node| node.position);
                    last.unwrap_or_default() + Vec2::new(-200.0, 40.0)
                }
            };
            graph.nodes.push(MaterialNode { kind, position });
            Some(graph.nodes.len() as u32 - 1)
        }
        Step::Connect {
            from,
            output,
            to,
            input,
        } => {
            let from = node_of(graph, made, &from)?;
            let to = node_of(graph, made, &to)?;
            let outputs = graph.nodes[from as usize].kind.info().outputs;
            let inputs: Vec<&str> = (graph.nodes[to as usize].kind.info().inputs.iter())
                .map(|(name, _)| *name)
                .collect();
            let output = pin_of(outputs, &output.unwrap_or(json!(0)), "output")?;
            let input = pin_of(&inputs, &input, "input")?;
            if !graph.connect(from, output, to, input) {
                return Err(OpError::invalid("that link would make a loop"));
            }
            None
        }
        Step::Disconnect { to, input } => {
            let to = node_of(graph, made, &to)?;
            let inputs: Vec<&str> = (graph.nodes[to as usize].kind.info().inputs.iter())
                .map(|(name, _)| *name)
                .collect();
            let input = pin_of(&inputs, &input, "input")?;
            graph
                .links
                .retain(|link| !(link.to == to && link.input == input));
            None
        }
        Step::Set { node, kind } => {
            let index = node_of(graph, made, &node)?;
            let kind = kind_of(kind)?;
            let node = &mut graph.nodes[index as usize];
            if (node.kind == MaterialNodeKind::Output) != (kind == MaterialNodeKind::Output) {
                return Err(OpError::invalid("the output node stays the output"));
            }
            node.kind = kind;
            // links to pins the node no longer has go
            let info = node.kind.info();
            graph.links.retain(|link| {
                (link.to != index || usize::from(link.input) < info.inputs.len())
                    && (link.from != index || usize::from(link.output) < info.outputs.len())
            });
            Some(index)
        }
        Step::Remove { node } => {
            let index = node_of(graph, made, &node)?;
            if graph.nodes[index as usize].kind == MaterialNodeKind::Output {
                return Err(OpError::invalid("the output node stays"));
            }
            graph.remove(index);
            for made in made.iter_mut() {
                *made = match *made {
                    Some(at) if at == index => None,
                    Some(at) if at > index => Some(at - 1),
                    other => other,
                };
            }
            None
        }
        Step::Base { patch } => {
            graph.base = patched(&graph.base, &patch, "base")?;
            None
        }
    })
}

/// The nodes as the answer shows them.
fn listed(graph: &GraphMaterialDef) -> Vec<Value> {
    (graph.nodes.iter().enumerate())
        .map(|(index, node)| {
            let info = node.kind.info();
            let inputs: Vec<Value> = (info.inputs.iter().enumerate())
                .map(|(pin, (name, _))| {
                    let from = (graph.links.iter())
                        .find(|link| link.to == index as u32 && usize::from(link.input) == pin)
                        .map(|link| json!([link.from, link.output]));
                    json!({"name": name, "from": from})
                })
                .collect();
            json!({"index": index, "kind": info.label, "inputs": inputs, "outputs": info.outputs})
        })
        .collect()
}

fn material_graph_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: GraphEdit = parse(args)?;
    super::docs::load(&mut ctx.editor.project, "material", &args.name);
    let doc = (ctx.editor.project.materials.iter())
        .find(|doc| doc.name == args.name)
        .ok_or_else(|| OpError::not_found(format!("there is no material {:?}", args.name)))?;
    let mut graph = match &doc.def {
        MaterialDef::Graph(graph) => graph.clone(),
        other => GraphMaterialDef {
            base: other.base().clone(),
            ..Default::default()
        },
    };
    let mut made: Vec<Option<u32>> = Vec::new();
    for (number, next) in args.steps.into_iter().enumerate() {
        let id = step(&mut graph, &mut made, next).map_err(|mut error| {
            error.message = format!("step {number}: {}", error.message);
            error
        })?;
        made.push(id);
    }
    let compiled = graph
        .compile()
        .map_err(|error| OpError::invalid(format!("the graph makes no shader: {error}")))?;
    let nodes = listed(&graph);
    let value = serde_json::to_value(MaterialDef::Graph(graph))
        .map_err(|error| OpError::failed(format!("the material could not be written: {error}")))?;
    let changed = put(ctx.editor, "material", &args.name, value)?;
    let text = format!(
        "{} the material {:?}, {} nodes, {} parameters, {} textures, added {made:?}",
        if changed {
            "changed"
        } else {
            "nothing changed in"
        },
        args.name,
        nodes.len(),
        compiled.params.len(),
        compiled.textures.len(),
    );
    Ok(Reply::said(
        text,
        json!({"name": args.name, "changed": changed, "made": made, "nodes": nodes}),
    ))
}

#[cfg(test)]
mod tests {
    use mge_format::{MaterialDef, MaterialNodeKind};
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn a_material_becomes_a_graph_and_is_wired() {
        let (mut editor, root) = editor("material_graph_edit");
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "material", "name": "glow"}),
        )
        .unwrap();
        let steps = json!([
            {"do": "add", "kind": "Time"},
            {"do": "add", "kind": "Sin"},
            {"do": "add", "kind": {"Color": [1.0, 0.5, 0.0, 1.0]}},
            {"do": "add", "kind": "Multiply"},
            {"do": "connect", "from": "$0", "to": "$1", "input": "x"},
            {"do": "connect", "from": "$1", "to": "$3", "input": "a"},
            {"do": "connect", "from": "$2", "to": "$3", "input": 1},
            {"do": "connect", "from": "$3", "to": "output", "input": "emissive"},
            {"do": "base", "patch": {"metallic": 0.25}},
        ]);
        let reply = run(
            &mut editor,
            "material_graph_edit",
            json!({"name": "glow", "steps": steps}),
        )
        .unwrap();
        assert_eq!(reply.structured["made"][3], 4);
        let doc = editor
            .project
            .materials
            .iter()
            .find(|d| d.name == "glow")
            .unwrap();
        let MaterialDef::Graph(graph) = &doc.def else {
            panic!("no graph")
        };
        assert_eq!(graph.nodes.len(), 5);
        assert_eq!(graph.links.len(), 4);
        assert_eq!(graph.base.metallic, 0.25);

        // a loop is refused and nothing stays
        let wrong = json!([
            {"do": "remove", "node": 3},
            {"do": "connect", "from": 3, "to": 2, "input": "x"},
        ]);
        assert!(
            run(
                &mut editor,
                "material_graph_edit",
                json!({"name": "glow", "steps": wrong})
            )
            .is_err()
        );
        let doc = editor
            .project
            .materials
            .iter()
            .find(|d| d.name == "glow")
            .unwrap();
        let MaterialDef::Graph(graph) = &doc.def else {
            panic!("no graph")
        };
        assert_eq!(graph.nodes.len(), 5);
        assert!(matches!(graph.nodes[3].kind, MaterialNodeKind::Color(_)));
        let _ = std::fs::remove_dir_all(root);
    }
}
