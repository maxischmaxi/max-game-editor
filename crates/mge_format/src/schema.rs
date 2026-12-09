//! What the game tells the editor about its own components.

use serde::{Deserialize, Serialize};

use crate::PropertyValue;

/// The components a game registers. File: `game.schema.ron` in the project
/// folder, written by the game and read by the editor, never exported.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SchemaDef {
    pub components: Vec<ComponentSchema>,
    /// Types the rows of tables are read into.
    pub rows: Vec<ComponentSchema>,
    /// The input actions of the game with what they are bound to.
    pub actions: Vec<ActionSchema>,
    /// What action nodes of behavior trees can ask of the game.
    pub behavior_actions: Vec<BehaviorActionSchema>,
}

/// An action of the game a behavior tree can start.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorActionSchema {
    pub name: String,
    /// What it does, may be empty.
    pub doc: String,
}

/// An input action as interfaces show it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionSchema {
    pub name: String,
    pub label: String,
    /// The binding as text on keyboard and mouse, and on a gamepad.
    pub keyboard: String,
    pub gamepad: String,
    /// Names of the glyphs, empty when the binding has none.
    pub keyboard_glyph: String,
    pub gamepad_glyph: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ComponentSchema {
    /// Short type name, unique among the components.
    pub name: String,
    /// Full type path, for messages only.
    pub path: String,
    /// Doc comment of the type, may be empty.
    pub doc: String,
    pub fields: Vec<FieldSchema>,
    /// Fields the editor cannot show, as `name: Type`. They keep the default of the type.
    pub hidden: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSchema {
    pub name: String,
    #[serde(default)]
    pub doc: String,
    pub kind: FieldKind,
    pub default: PropertyValue,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FieldKind {
    Bool,
    Int,
    Float,
    String,
    Vec2,
    Vec3,
    Color,
    Asset,
    Entity,
    /// The names of the variants.
    Enum(Vec<String>),
    List(Box<FieldKind>),
    Struct(Vec<FieldSchema>),
    Big,
    Growth,
    Modifier,
}

impl FieldKind {
    /// The value a field of this kind starts with when nothing else is known.
    pub fn default_value(&self) -> PropertyValue {
        match self {
            FieldKind::Bool => PropertyValue::Bool(false),
            FieldKind::Int => PropertyValue::Int(0),
            FieldKind::Float => PropertyValue::Float(0.0),
            FieldKind::String => PropertyValue::String(String::new()),
            FieldKind::Vec2 => PropertyValue::Vec2(Default::default()),
            FieldKind::Vec3 => PropertyValue::Vec3(Default::default()),
            FieldKind::Color => PropertyValue::Color(Default::default()),
            FieldKind::Asset => PropertyValue::Asset(crate::AssetRef(String::new())),
            FieldKind::Entity => PropertyValue::Entity(None),
            FieldKind::Enum(names) => {
                PropertyValue::Enum(names.first().cloned().unwrap_or_default())
            }
            FieldKind::List(_) => PropertyValue::List(Vec::new()),
            FieldKind::Big => PropertyValue::Big(mge_num::Big::ZERO),
            FieldKind::Growth => PropertyValue::Growth(mge_num::Growth::Constant {
                value: mge_num::Big::ZERO,
            }),
            FieldKind::Modifier => PropertyValue::Modifier(Default::default()),
            FieldKind::Struct(fields) => PropertyValue::Struct(
                fields
                    .iter()
                    .map(|field| (field.name.clone(), field.default.clone()))
                    .collect(),
            ),
        }
    }

    /// Whether `value` is of this kind, lists and structs are checked all the way down.
    pub fn fits(&self, value: &PropertyValue) -> bool {
        match (self, value) {
            (FieldKind::Bool, PropertyValue::Bool(_))
            | (FieldKind::Int, PropertyValue::Int(_))
            | (FieldKind::Float, PropertyValue::Float(_))
            | (FieldKind::String, PropertyValue::String(_))
            | (FieldKind::Vec2, PropertyValue::Vec2(_))
            | (FieldKind::Vec3, PropertyValue::Vec3(_))
            | (FieldKind::Color, PropertyValue::Color(_))
            | (FieldKind::Asset, PropertyValue::Asset(_))
            | (FieldKind::Entity, PropertyValue::Entity(_))
            | (FieldKind::Big, PropertyValue::Big(_))
            | (FieldKind::Growth, PropertyValue::Growth(_))
            | (FieldKind::Modifier, PropertyValue::Modifier(_)) => true,
            (FieldKind::Enum(names), PropertyValue::Enum(name)) => names.contains(name),
            (FieldKind::List(kind), PropertyValue::List(items)) => {
                items.iter().all(|item| kind.fits(item))
            }
            // missing and unknown fields are fine, they follow the defaults
            (FieldKind::Struct(fields), PropertyValue::Struct(values)) => {
                fields.iter().all(|field| {
                    values
                        .get(&field.name)
                        .is_none_or(|value| field.kind.fits(value))
                })
            }
            _ => false,
        }
    }
}

impl SchemaDef {
    pub const FILE: &str = "game.schema.ron";

    pub fn component(&self, name: &str) -> Option<&ComponentSchema> {
        self.components
            .iter()
            .find(|component| component.name == name)
    }

    /// A type table rows are read into.
    pub fn row(&self, name: &str) -> Option<&ComponentSchema> {
        self.rows.iter().find(|row| row.name == name)
    }

    pub fn from_ron(text: &str) -> Result<Self, ron::error::SpannedError> {
        ron::from_str(text)
    }

    pub fn to_ron(&self) -> String {
        let config = ron::ser::PrettyConfig::default();
        ron::ser::to_string_pretty(self, config).expect("a schema is plain data")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_schema_survives_a_round_trip() {
        let schema = SchemaDef {
            components: vec![ComponentSchema {
                name: "Generator".to_owned(),
                path: "game::Generator".to_owned(),
                doc: "Makes coins.".to_owned(),
                hidden: vec!["timer: Timer".to_owned()],
                fields: vec![
                    FieldSchema {
                        name: "rate".to_owned(),
                        doc: String::new(),
                        kind: FieldKind::Float,
                        default: PropertyValue::Float(1.5),
                        min: Some(0.0),
                        max: None,
                    },
                    FieldSchema {
                        name: "targets".to_owned(),
                        doc: String::new(),
                        kind: FieldKind::List(Box::new(FieldKind::Entity)),
                        default: PropertyValue::List(Vec::new()),
                        min: None,
                        max: None,
                    },
                ],
            }],
            rows: Vec::new(),
            behavior_actions: vec![BehaviorActionSchema {
                name: "howl".to_owned(),
                doc: "Calls the pack.".to_owned(),
            }],
            actions: vec![ActionSchema {
                name: "jump".to_owned(),
                label: "Jump".to_owned(),
                keyboard: "Space".to_owned(),
                gamepad: "A".to_owned(),
                keyboard_glyph: "key_space".to_owned(),
                gamepad_glyph: "pad_south".to_owned(),
            }],
        };
        let back = SchemaDef::from_ron(&schema.to_ron()).unwrap();
        assert_eq!(back, schema);
        assert!(back.component("Generator").is_some());
        assert!(back.component("Door").is_none());
        // an empty or older file is fine
        assert_eq!(SchemaDef::from_ron("()").unwrap(), SchemaDef::default());
    }

    #[test]
    fn kinds_know_their_values() {
        let kind = FieldKind::List(Box::new(FieldKind::Enum(vec!["A".into(), "B".into()])));
        assert!(kind.fits(&kind.default_value()));
        assert!(kind.fits(&PropertyValue::List(vec![PropertyValue::Enum("B".into())])));
        assert!(!kind.fits(&PropertyValue::List(vec![PropertyValue::Enum("C".into())])));
        assert!(!FieldKind::Int.fits(&PropertyValue::Float(1.0)));
        let first = FieldKind::Enum(vec!["A".into(), "B".into()]).default_value();
        assert_eq!(first, PropertyValue::Enum("A".into()));
    }
}
