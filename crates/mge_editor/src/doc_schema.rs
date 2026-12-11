//! The shape of every kind of document as a json schema, read from the types
//! themselves by tracing how they deserialize.

use std::collections::BTreeSet;

use mge_format::MaterialNodeKind;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use serde_reflection::{
    ContainerFormat, Error, Format, Named, Registry, Samples, Tracer, TracerConfig, VariantFormat,
};

/// The schema of a kind of document, `None` for a kind there is not.
pub fn of(kind: &str) -> Option<Result<Value, String>> {
    use mge_format::*;
    let traced = match kind {
        "world" => schema::<WorldDef>("WorldDef"),
        "map" | "prefab" => schema::<MapDef>("MapDef"),
        "material" => schema::<MaterialDef>("MaterialDef"),
        "table" => schema::<TableDef>("TableDef"),
        "text" => schema::<TextDef>("TextDef"),
        "cue" => schema::<CueDef>("CueDef"),
        "effect" => schema::<EffectDef>("EffectDef"),
        "sheet" => schema::<SpriteSheetDef>("SpriteSheetDef"),
        "interface" => schema::<UiDef>("UiDef"),
        "animator" => schema::<AnimatorDef>("AnimatorDef"),
        "behavior" => schema::<BehaviorDef>("BehaviorDef"),
        "clip" => schema::<AnimClipDef>("AnimClipDef"),
        "collider" => schema::<ColliderAssetDef>("ColliderAssetDef"),
        "lod" => schema::<LodAssetDef>("LodAssetDef"),
        "rig" => schema::<RigDef>("RigDef"),
        _ => return None,
    };
    Some(traced.map_err(|error| error.to_string()))
}

/// What a kind of document is made of beyond its shape.
pub fn vocabulary(kind: &str) -> Option<Value> {
    match kind {
        "material" => {
            let mut kinds = vec![("Output", MaterialNodeKind::Output)];
            kinds.extend(MaterialNodeKind::all());
            let nodes: Vec<Value> = kinds
                .into_iter()
                .map(|(group, kind)| {
                    let info = kind.info();
                    json!({
                        "kind": serde_json::to_value(kind).unwrap_or_default(),
                        "group": group,
                        "label": info.label,
                        "inputs": info.inputs.iter().map(|(name, _)| name).collect::<Vec<_>>(),
                        "outputs": info.outputs,
                    })
                })
                .collect();
            Some(json!({
                "graph_nodes": nodes,
                "graph_links": "from and to are indices into nodes, output and input indices \
                                into the outputs and inputs of those nodes",
            }))
        }
        _ => None,
    }
}

fn schema<T: DeserializeOwned>(root: &str) -> Result<Value, Error> {
    let registry = trace::<T>()?;
    let defs: Map<String, Value> = registry
        .iter()
        .map(|(name, container)| (name.clone(), container_schema(container)))
        .collect();
    Ok(json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$ref": format!("#/$defs/{root}"),
        "$defs": defs,
    }))
}

/// Traces until every variant of every enum was seen.
fn trace<T: DeserializeOwned>() -> Result<Registry, Error> {
    let samples = Samples::new();
    let mut enums: BTreeSet<String> = BTreeSet::new();
    loop {
        let mut tracer = Tracer::new(TracerConfig::default().is_human_readable(false));
        for _ in 0..1000 {
            tracer.trace_type_once::<T>(&samples)?;
            let mut busy = false;
            for name in &enums {
                busy |= tracer.check_incomplete_enum(name).is_some();
            }
            if !busy {
                break;
            }
        }
        match tracer.registry() {
            Err(Error::MissingVariants(more)) => {
                let before = enums.len();
                enums.extend(more);
                if enums.len() == before {
                    return Err(Error::MissingVariants(enums.into_iter().collect()));
                }
            }
            done => return done,
        }
    }
}

fn container_schema(container: &ContainerFormat) -> Value {
    match container {
        ContainerFormat::UnitStruct => json!({"type": "null"}),
        ContainerFormat::NewTypeStruct(inner) => format_schema(inner),
        ContainerFormat::TupleStruct(items) => tuple(items),
        ContainerFormat::Struct(fields) => fields_schema(fields),
        ContainerFormat::Enum(variants) => {
            let mut words = Vec::new();
            let mut others = Vec::new();
            for Named { name, value } in variants.values() {
                let inner = match value {
                    VariantFormat::Unit | VariantFormat::Variable(_) => {
                        words.push(name.clone());
                        continue;
                    }
                    VariantFormat::NewType(inner) => format_schema(inner),
                    VariantFormat::Tuple(items) => tuple(items),
                    VariantFormat::Struct(fields) => fields_schema(fields),
                };
                others.push(json!({
                    "type": "object",
                    "properties": {name: inner},
                    "required": [name],
                    "additionalProperties": false,
                }));
            }
            if !words.is_empty() {
                others.insert(0, json!({"enum": words}));
            }
            if others.len() == 1 {
                others.remove(0)
            } else {
                json!({"oneOf": others})
            }
        }
    }
}

/// Fields with a default may be left out, the schema does not know which.
fn fields_schema(fields: &[Named<Format>]) -> Value {
    let properties: Map<String, Value> = fields
        .iter()
        .map(|Named { name, value }| (name.clone(), format_schema(value)))
        .collect();
    json!({"type": "object", "properties": properties, "additionalProperties": false})
}

fn tuple(items: &[Format]) -> Value {
    let items: Vec<Value> = items.iter().map(format_schema).collect();
    json!({"type": "array", "prefixItems": items, "minItems": items.len(), "maxItems": items.len()})
}

fn format_schema(format: &Format) -> Value {
    match format {
        Format::TypeName(name) => json!({"$ref": format!("#/$defs/{name}")}),
        Format::Unit => json!({"type": "null"}),
        Format::Bool => json!({"type": "boolean"}),
        Format::I8
        | Format::I16
        | Format::I32
        | Format::I64
        | Format::I128
        | Format::U8
        | Format::U16
        | Format::U32
        | Format::U64
        | Format::U128 => json!({"type": "integer"}),
        Format::F32 | Format::F64 => json!({"type": "number"}),
        Format::Char => json!({"type": "string", "minLength": 1, "maxLength": 1}),
        Format::Str => json!({"type": "string"}),
        Format::Bytes => json!({"type": "array", "items": {"type": "integer"}}),
        Format::Option(inner) => json!({"anyOf": [format_schema(inner), {"type": "null"}]}),
        Format::Seq(inner) => json!({"type": "array", "items": format_schema(inner)}),
        Format::Map { value, .. } => {
            json!({"type": "object", "additionalProperties": format_schema(value)})
        }
        // a big number is written as text like "1.5e308"
        Format::Tuple(items) if matches!(items.as_slice(), [Format::F64, Format::I64]) => {
            json!({"type": ["string", "number"], "description": "a big number like \"1.5e308\""})
        }
        Format::Tuple(items) => tuple(items),
        Format::TupleArray { content, size } => json!({
            "type": "array",
            "items": format_schema(content),
            "minItems": size,
            "maxItems": size,
        }),
        Format::Variable(_) => json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::docs::KINDS;

    #[test]
    fn every_kind_has_a_schema() {
        for kind in KINDS {
            let schema = of(kind).unwrap().unwrap();
            let root = schema["$ref"].as_str().unwrap();
            let name = root.trim_start_matches("#/$defs/");
            assert!(schema["$defs"].get(name).is_some(), "{kind}");
        }
        let material = of("material").unwrap().unwrap();
        let text = material.to_string();
        assert!(text.contains("GraphMaterialDef") && text.contains("Standard"));
        let nodes = vocabulary("material").unwrap()["graph_nodes"].clone();
        assert!(nodes.as_array().unwrap().len() > 10);
    }

    /// What doc_get shows of a new document fits its schema.
    #[test]
    fn defaults_fit_their_schema() {
        let value = serde_json::to_value(mge_format::MaterialDef::default()).unwrap();
        let schema = of("material").unwrap().unwrap();
        let root = &schema["$defs"]["MaterialDef"];
        let variant = value.as_object().unwrap().keys().next().unwrap().clone();
        assert!(
            root.to_string().contains(&format!("\"{variant}\"")),
            "{root}"
        );
    }
}
