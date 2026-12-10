//! Components of the game that the editor can put on entities.
//!
//! The Rust type is the source of truth. A game registers it and the editor
//! learns its fields from the schema the game writes:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! /// Makes money over time.
//! #[derive(Component, Reflect, Default)]
//! #[reflect(Component, Default)]
//! struct Generator {
//!     /// Units per second.
//!     rate: f64,
//!     /// Where the money goes.
//!     target: Option<Entity>,
//! }
//!
//! # let mut app = App::new();
//! app.add_plugins(MgePlugin::default())
//!     .register_game_component::<Generator>();
//! ```
//!
//! Fields may be `bool`, integers, floats, `String`, `Vec2`, `Vec3`, `Color`,
//! [`FileRef`], `Entity`, `Option<Entity>`, [`Big`], [`Growth`], [`Modifier`], enums without
//! data, `Vec`s of these and structs made of these only. A field of another type keeps its default.
//!
//! A range for the editor: `#[reflect(@0.0..=1.0_f64)]` on a number field.
//!
//! Started with `MGE_SCHEMA=<file>` the game writes the schema and exits, see
//! [`Launch`](crate::launch::Launch).

use std::any::TypeId;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::ops::RangeInclusive;
use std::path::Path;

use bevy::ecs::reflect::{AppTypeRegistry, ReflectComponent};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::reflect::enums::{DynamicEnum, DynamicVariant, VariantType};
use bevy::reflect::structs::StructInfo;
use bevy::reflect::{
    GetTypeRegistration, NamedField, PartialReflect, ReflectMut, ReflectRef, TypeInfo,
    TypeRegistry, Typed,
};
use mge_format::{
    AssetRef, ComponentSchema, EntityId, FieldKind, FieldSchema, PropertyValue, Rgba, SchemaDef,
};

use mge_num::{Big, Growth, Modifier};

use crate::assets::color_of;

/// A file of the project, as path relative to the project folder. Empty when unset.
#[derive(Reflect, Debug, Clone, Default, PartialEq, Eq, Hash)]
#[reflect(Default)]
pub struct FileRef(pub String);

/// The entities of a spawned document by the id the editor gave them.
/// Sits on map roots, prefab roots and prefab instances.
#[derive(Component, Debug, Clone, Default)]
pub struct MgeIndex(pub HashMap<EntityId, Entity>);

impl MgeIndex {
    pub fn get(&self, id: EntityId) -> Option<Entity> {
        self.0.get(&id).copied()
    }
}

/// The components the game registered, by their name: the short type name,
/// or the whole path when another component has the short one, see
/// [`GameComponentsExt::register_game_component`].
#[derive(Resource, Default)]
pub struct GameComponents {
    by_name: HashMap<String, TypeId>,
    names: HashMap<TypeId, String>,
    paths: HashMap<TypeId, String>,
    /// Registered by the engine, they keep their short names.
    engine: Vec<TypeId>,
    order: Vec<TypeId>,
    /// Row types of tables with a way to make their default.
    rows: Vec<(TypeId, fn() -> Box<dyn Reflect>)>,
}

impl GameComponents {
    pub fn get(&self, name: &str) -> Option<TypeId> {
        self.by_name.get(name).copied()
    }

    /// The name the editor and the files know a component by.
    pub fn name_of(&self, type_id: TypeId) -> Option<&str> {
        self.names.get(&type_id).map(String::as_str)
    }

    /// Gives `type_id` a name: the short one if it is free, else the whole
    /// path. The engine keeps its short names, a component of the game that
    /// had one of them first gets its path instead, so files stay right
    /// whatever order the plugins come in.
    fn name(&mut self, type_id: TypeId, short: &str, path: &str, engine: bool) {
        if self.names.contains_key(&type_id) {
            return;
        }
        let name = match self.by_name.get(short).copied() {
            None => short.to_owned(),
            Some(other) if engine && !self.engine.contains(&other) => {
                let moved = self.paths.get(&other).cloned().unwrap_or_default();
                self.by_name.insert(moved.clone(), other);
                self.names.insert(other, moved);
                short.to_owned()
            }
            Some(_) => path.to_owned(),
        };
        self.by_name.insert(name.clone(), type_id);
        self.names.insert(type_id, name);
        self.paths.insert(type_id, path.to_owned());
        if engine {
            self.engine.push(type_id);
        }
        self.order.push(type_id);
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

pub trait GameComponentsExt {
    /// Lets the editor put `T` on entities. `T` needs
    /// `#[derive(Component, Reflect, Default)]` and `#[reflect(Component, Default)]`.
    ///
    /// The editor and the files know it by its short type name, `Health`.
    /// When another component already has that name it is known by its whole
    /// path, `my_game::combat::Health`; the components of the engine always
    /// keep their short names.
    ///
    /// Panics when the reflect data is missing.
    fn register_game_component<T>(&mut self) -> &mut Self
    where
        T: Component + Reflect + Default + GetTypeRegistration + Typed;

    /// Tells the editor that the rows of a table are read as `T`, so it can
    /// set up the columns. `T` needs `#[derive(Reflect, Default)]`.
    fn register_table_row<T>(&mut self) -> &mut Self
    where
        T: Reflect + Default + GetTypeRegistration + Typed;
}

/// A component of the engine for the editor: it keeps its short name even
/// when the game has a component of that name.
#[cfg_attr(not(feature = "avian3d"), allow(dead_code))]
pub(crate) fn register_engine_component<T>(app: &mut App) -> &mut App
where
    T: Component + Reflect + Default + GetTypeRegistration + Typed,
{
    register(app, true, PhantomData::<T>)
}

fn register<T>(app: &mut App, engine: bool, _: PhantomData<T>) -> &mut App
where
    T: Component + Reflect + Default + GetTypeRegistration + Typed,
{
    app.register_type::<T>();
    let name = T::short_type_path();
    {
        let registry = app.world().resource::<AppTypeRegistry>().read();
        let registration = registry.get(TypeId::of::<T>()).unwrap();
        assert!(
            registration.data::<ReflectDefault>().is_some()
                && registration.data::<ReflectComponent>().is_some(),
            "the game component {name} needs #[reflect(Component, Default)]"
        );
        assert!(
            matches!(T::type_info(), TypeInfo::Struct(_)),
            "the game component {name} has to be a struct with named fields"
        );
    }
    let mut components = app
        .world_mut()
        .get_resource_or_insert_with(GameComponents::default);
    components.name(TypeId::of::<T>(), name, T::type_path(), engine);
    app
}

impl GameComponentsExt for App {
    fn register_game_component<T>(&mut self) -> &mut Self
    where
        T: Component + Reflect + Default + GetTypeRegistration + Typed,
    {
        register(self, false, PhantomData::<T>)
    }

    fn register_table_row<T>(&mut self) -> &mut Self
    where
        T: Reflect + Default + GetTypeRegistration + Typed,
    {
        self.register_type::<T>();
        assert!(
            matches!(T::type_info(), TypeInfo::Struct(_)),
            "the table row {} has to be a struct with named fields",
            T::short_type_path()
        );
        let mut components = self
            .world_mut()
            .get_resource_or_insert_with(GameComponents::default);
        if !components
            .rows
            .iter()
            .any(|(id, _)| *id == TypeId::of::<T>())
        {
            components
                .rows
                .push((TypeId::of::<T>(), || Box::new(T::default())));
        }
        self
    }
}

/// A new value of the registered type with `fields` written into its defaults.
pub fn instance(
    type_id: TypeId,
    fields: &BTreeMap<String, PropertyValue>,
    registry: &TypeRegistry,
    ids: &HashMap<EntityId, Entity>,
) -> Option<Box<dyn Reflect>> {
    let mut value = registry.get_type_data::<ReflectDefault>(type_id)?.default();
    if let ReflectMut::Struct(target) = value.reflect_mut() {
        for (name, field) in fields {
            if let Some(target) = target.field_mut(name) {
                apply(target, field, registry, ids);
            }
        }
    }
    Some(value)
}

/// Writes `value` into `target`. What does not fit is left as it was, lists
/// and structs take what fits. False when nothing was written.
pub fn apply(
    target: &mut dyn PartialReflect,
    value: &PropertyValue,
    registry: &TypeRegistry,
    ids: &HashMap<EntityId, Entity>,
) -> bool {
    let Some(info) = target.get_represented_type_info() else {
        return false;
    };
    if let Some(plain) = plain(value, info.type_id(), ids) {
        return target.try_apply(&*plain).is_ok();
    }
    match (target.reflect_mut(), value) {
        (ReflectMut::Struct(target), PropertyValue::Struct(fields)) => {
            for (name, field) in fields {
                if let Some(target) = target.field_mut(name) {
                    apply(target, field, registry, ids);
                }
            }
            true
        }
        (ReflectMut::Enum(target), PropertyValue::Enum(name)) => {
            let TypeInfo::Enum(info) = info else {
                return false;
            };
            let unit = info
                .variant(name)
                .is_some_and(|variant| variant.variant_type() == VariantType::Unit);
            unit && target
                .try_apply(&DynamicEnum::new(name.clone(), DynamicVariant::Unit))
                .is_ok()
        }
        (ReflectMut::List(target), PropertyValue::List(items)) => {
            let TypeInfo::List(info) = info else {
                return false;
            };
            let item_type = info.item_ty().id();
            target.drain();
            for item in items {
                if let Some(plain) = plain(item, item_type, ids) {
                    target.push(plain);
                } else if let Some(default) = registry.get_type_data::<ReflectDefault>(item_type) {
                    let mut new = default.default();
                    apply(new.as_partial_reflect_mut(), item, registry, ids);
                    target.push(new.into_partial_reflect());
                }
            }
            true
        }
        _ => false,
    }
}

/// Values of the types that are not taken apart any further.
fn plain(
    value: &PropertyValue,
    target: TypeId,
    ids: &HashMap<EntityId, Entity>,
) -> Option<Box<dyn PartialReflect>> {
    macro_rules! int {
        ($($ty:ty),*) => {
            $(if target == TypeId::of::<$ty>() {
                let PropertyValue::Int(value) = value else {
                    return None;
                };
                let clamped = (*value as i128).clamp(<$ty>::MIN as i128, <$ty>::MAX as i128);
                return Some(Box::new(clamped as $ty));
            })*
        };
    }
    int!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);
    let is = |id: TypeId| target == id;
    Some(match value {
        PropertyValue::Bool(value) if is(TypeId::of::<bool>()) => Box::new(*value),
        PropertyValue::Float(value) if is(TypeId::of::<f64>()) => Box::new(*value),
        PropertyValue::Float(value) if is(TypeId::of::<f32>()) => Box::new(*value as f32),
        // tables are loose about their number columns
        PropertyValue::Int(value) if is(TypeId::of::<f64>()) => Box::new(*value as f64),
        PropertyValue::Int(value) if is(TypeId::of::<f32>()) => Box::new(*value as f32),
        PropertyValue::Big(value) if is(TypeId::of::<Big>()) => Box::new(*value),
        PropertyValue::Float(value) if is(TypeId::of::<Big>()) => Box::new(Big::from(*value)),
        PropertyValue::Int(value) if is(TypeId::of::<Big>()) => Box::new(Big::from(*value)),
        PropertyValue::Growth(value) if is(TypeId::of::<Growth>()) => Box::new(*value),
        PropertyValue::Modifier(value) if is(TypeId::of::<Modifier>()) => Box::new(value.clone()),
        PropertyValue::String(value) if is(TypeId::of::<String>()) => Box::new(value.clone()),
        PropertyValue::Vec2(value) if is(TypeId::of::<Vec2>()) => Box::new(*value),
        PropertyValue::Vec3(value) if is(TypeId::of::<Vec3>()) => Box::new(*value),
        PropertyValue::Color(value) if is(TypeId::of::<Color>()) => Box::new(color_of(*value)),
        PropertyValue::Asset(value) if is(TypeId::of::<FileRef>()) => {
            Box::new(FileRef(value.0.clone()))
        }
        PropertyValue::Entity(value) if is(TypeId::of::<Entity>()) => {
            // an entity field cannot be empty, the placeholder stands for "none"
            let entity = value.and_then(|id| ids.get(&id).copied());
            Box::new(entity.unwrap_or(Entity::PLACEHOLDER))
        }
        PropertyValue::Entity(value) if is(TypeId::of::<Option<Entity>>()) => {
            Box::new(value.and_then(|id| ids.get(&id).copied()))
        }
        _ => return None,
    })
}

/// The kind of a plain type.
fn plain_kind(target: TypeId) -> Option<FieldKind> {
    let is = |ids: &[TypeId]| ids.contains(&target);
    Some(if is(&[TypeId::of::<bool>()]) {
        FieldKind::Bool
    } else if is(&[
        TypeId::of::<i8>(),
        TypeId::of::<i16>(),
        TypeId::of::<i32>(),
        TypeId::of::<i64>(),
        TypeId::of::<isize>(),
        TypeId::of::<u8>(),
        TypeId::of::<u16>(),
        TypeId::of::<u32>(),
        TypeId::of::<u64>(),
        TypeId::of::<usize>(),
    ]) {
        FieldKind::Int
    } else if is(&[TypeId::of::<f32>(), TypeId::of::<f64>()]) {
        FieldKind::Float
    } else if is(&[TypeId::of::<String>()]) {
        FieldKind::String
    } else if is(&[TypeId::of::<Vec2>()]) {
        FieldKind::Vec2
    } else if is(&[TypeId::of::<Vec3>()]) {
        FieldKind::Vec3
    } else if is(&[TypeId::of::<Color>()]) {
        FieldKind::Color
    } else if is(&[TypeId::of::<FileRef>()]) {
        FieldKind::Asset
    } else if is(&[TypeId::of::<Big>()]) {
        FieldKind::Big
    } else if is(&[TypeId::of::<Growth>()]) {
        FieldKind::Growth
    } else if is(&[TypeId::of::<Modifier>()]) {
        FieldKind::Modifier
    } else if is(&[TypeId::of::<Entity>(), TypeId::of::<Option<Entity>>()]) {
        FieldKind::Entity
    } else {
        return None;
    })
}

/// What the editor shows for a type, `None` for types it cannot edit.
pub fn kind_of(info: &TypeInfo, registry: &TypeRegistry) -> Option<FieldKind> {
    if let Some(kind) = plain_kind(info.type_id()) {
        return Some(kind);
    }
    match info {
        TypeInfo::Enum(info) => {
            let unit = info
                .iter()
                .all(|variant| variant.variant_type() == VariantType::Unit);
            let names = info.variant_names().iter().map(|name| (*name).to_owned());
            (unit && info.variant_len() > 0).then(|| FieldKind::Enum(names.collect()))
        }
        TypeInfo::List(info) => {
            let item = kind_of(info.item_info()?, registry)?;
            Some(FieldKind::List(Box::new(item)))
        }
        TypeInfo::Struct(info) => {
            let default = registry
                .get_type_data::<ReflectDefault>(info.type_id())
                .map(|default| default.default());
            let default = default
                .as_ref()
                .and_then(|value| match value.reflect_ref() {
                    ReflectRef::Struct(value) => Some(value),
                    _ => None,
                });
            // a struct inside a component is shown whole or not at all, half
            // of an engine type like `Timer` helps nobody
            let fields = info
                .iter()
                .map(|field| field_schema(field, default, registry))
                .collect::<Option<Vec<_>>>()?;
            (!fields.is_empty()).then_some(FieldKind::Struct(fields))
        }
        _ => None,
    }
}

/// `default` is a value of the struct the field belongs to.
fn field_schema(
    field: &NamedField,
    default: Option<&dyn Struct>,
    registry: &TypeRegistry,
) -> Option<FieldSchema> {
    let kind = field.type_info().and_then(|info| kind_of(info, registry))?;
    let default = default
        .and_then(|value| value.field(field.name()))
        .and_then(from_reflect)
        .filter(|value| kind.fits(value))
        .unwrap_or_else(|| kind.default_value());
    let range = field.get_attribute::<RangeInclusive<f64>>();
    Some(FieldSchema {
        name: field.name().to_owned(),
        doc: tidy(field.docs()),
        kind,
        default,
        min: range.map(|range| *range.start()),
        max: range.map(|range| *range.end()),
    })
}

/// Doc comments keep the space after `///`.
fn tidy(docs: Option<&str>) -> String {
    let lines = docs.unwrap_or_default().lines().map(str::trim);
    lines.collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// The value as the editor stores it. Entities become "none", they only exist
/// while the game runs.
pub fn from_reflect(value: &dyn PartialReflect) -> Option<PropertyValue> {
    macro_rules! int {
        ($($ty:ty),*) => {
            $(if let Some(value) = value.try_downcast_ref::<$ty>() {
                let value = (*value as i128).clamp(i64::MIN as i128, i64::MAX as i128);
                return Some(PropertyValue::Int(value as i64));
            })*
        };
    }
    int!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);
    if let Some(value) = value.try_downcast_ref::<bool>() {
        return Some(PropertyValue::Bool(*value));
    }
    if let Some(value) = value.try_downcast_ref::<f64>() {
        return Some(PropertyValue::Float(*value));
    }
    if let Some(value) = value.try_downcast_ref::<f32>() {
        return Some(PropertyValue::Float(*value as f64));
    }
    if let Some(value) = value.try_downcast_ref::<String>() {
        return Some(PropertyValue::String(value.clone()));
    }
    if let Some(value) = value.try_downcast_ref::<Vec2>() {
        return Some(PropertyValue::Vec2(*value));
    }
    if let Some(value) = value.try_downcast_ref::<Vec3>() {
        return Some(PropertyValue::Vec3(*value));
    }
    if let Some(value) = value.try_downcast_ref::<Color>() {
        let linear = value.to_linear();
        let color = [linear.red, linear.green, linear.blue, linear.alpha];
        return Some(PropertyValue::Color(Rgba(color)));
    }
    if let Some(value) = value.try_downcast_ref::<FileRef>() {
        return Some(PropertyValue::Asset(AssetRef(value.0.clone())));
    }
    if let Some(value) = value.try_downcast_ref::<Big>() {
        return Some(PropertyValue::Big(*value));
    }
    if let Some(value) = value.try_downcast_ref::<Growth>() {
        return Some(PropertyValue::Growth(*value));
    }
    if let Some(value) = value.try_downcast_ref::<Modifier>() {
        return Some(PropertyValue::Modifier(value.clone()));
    }
    if value.try_downcast_ref::<Entity>().is_some()
        || value.try_downcast_ref::<Option<Entity>>().is_some()
    {
        return Some(PropertyValue::Entity(None));
    }
    match value.reflect_ref() {
        ReflectRef::Enum(value) if value.variant_type() == VariantType::Unit => {
            Some(PropertyValue::Enum(value.variant_name().to_owned()))
        }
        ReflectRef::List(value) => Some(PropertyValue::List(
            value.iter().filter_map(from_reflect).collect(),
        )),
        ReflectRef::Struct(value) => {
            let fields = (0..value.field_len()).filter_map(|index| {
                let field = from_reflect(value.field_at(index)?)?;
                Some((value.name_at(index)?.to_owned(), field))
            });
            Some(PropertyValue::Struct(fields.collect()))
        }
        _ => None,
    }
}

/// The input actions of the game, also when it has no components.
fn actions(world: &World) -> Vec<mge_format::ActionSchema> {
    use crate::input::{Actions, Device};
    let Some(actions) = world.get_resource::<Actions>() else {
        return Vec::new();
    };
    let describe = |def: &crate::input::ActionDef| {
        let (keyboard, keyboard_glyph) = actions.shown_as(def.name, Device::KeyboardMouse);
        let (gamepad, gamepad_glyph) = actions.shown_as(def.name, Device::Gamepad);
        mge_format::ActionSchema {
            name: def.name.to_owned(),
            label: def.label.to_owned(),
            keyboard,
            gamepad,
            keyboard_glyph,
            gamepad_glyph,
        }
    };
    actions.defs().map(describe).collect()
}

/// Everything the game registered, as the editor reads it.
pub fn schema(world: &World) -> SchemaDef {
    let registry = world.resource::<AppTypeRegistry>().read();
    let mut schema = SchemaDef {
        actions: actions(world),
        behavior_actions: world
            .get_resource::<crate::behavior::BehaviorActions>()
            .map(|actions| {
                let schema = |(name, doc): &(String, String)| mge_format::BehaviorActionSchema {
                    name: name.clone(),
                    doc: doc.clone(),
                };
                actions.0.iter().map(schema).collect()
            })
            .unwrap_or_default(),
        ..default()
    };
    let Some(components) = world.get_resource::<GameComponents>() else {
        return schema;
    };
    for &type_id in &components.order {
        let Some(registration) = registry.get(type_id) else {
            continue;
        };
        let TypeInfo::Struct(info) = registration.type_info() else {
            continue;
        };
        let default = registration
            .data::<ReflectDefault>()
            .map(|default| default.default());
        let default = default.as_ref().map(|value| value.as_partial_reflect());
        let mut described = describe(info, default, &registry, false);
        if let Some(name) = components.name_of(type_id) {
            described.name = name.to_owned();
        }
        schema.components.push(described);
    }
    for (type_id, make) in &components.rows {
        let Some(TypeInfo::Struct(info)) = registry.get(*type_id).map(|found| found.type_info())
        else {
            continue;
        };
        let default = make();
        let default = Some(default.as_partial_reflect());
        schema.rows.push(describe(info, default, &registry, true));
    }
    schema
}

/// The fields of a struct. A row carries its id outside of the columns.
fn describe(
    info: &StructInfo,
    default: Option<&dyn PartialReflect>,
    registry: &TypeRegistry,
    row: bool,
) -> ComponentSchema {
    let default = default.and_then(|value| match value.reflect_ref() {
        ReflectRef::Struct(value) => Some(value),
        _ => None,
    });
    let (mut fields, mut hidden) = (Vec::new(), Vec::new());
    for field in info.iter() {
        if row && field.name() == "id" && field.type_id() == TypeId::of::<String>() {
            continue;
        }
        match field_schema(field, default, registry) {
            Some(field) => fields.push(field),
            None => {
                warn!(
                    "the editor cannot show the field {} of {}",
                    field.name(),
                    info.type_path()
                );
                let kind = field.type_path_table().short_path();
                hidden.push(format!("{}: {kind}", field.name()));
            }
        }
    }
    ComponentSchema {
        name: info.type_path_table().short_path().to_owned(),
        path: info.type_path().to_owned(),
        doc: tidy(info.docs()),
        fields,
        hidden,
    }
}

/// Writes the schema of `world` to `file`.
pub fn write_schema(world: &World, file: &Path) -> std::io::Result<()> {
    let text = schema(world).to_ron();
    if let Some(folder) = file
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(file, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Reflect, Debug, Clone, Copy, Default, PartialEq)]
    #[reflect(Default)]
    enum Tier {
        #[default]
        Wood,
        Stone,
        Gold,
    }

    #[derive(Reflect, Debug, Clone, Default, PartialEq)]
    #[reflect(Default)]
    struct Cost {
        amount: f64,
        tier: Tier,
    }

    /// Makes money.
    #[derive(Component, Reflect, Debug, Clone, PartialEq)]
    #[reflect(Component, Default)]
    struct Generator {
        /// Units per second.
        #[reflect(@0.0..=10.0_f64)]
        rate: f32,
        count: u8,
        on: bool,
        label: String,
        offset: Vec3,
        size: Vec2,
        tint: Color,
        icon: FileRef,
        target: Option<Entity>,
        owner: Entity,
        tier: Tier,
        steps: Vec<u32>,
        cost: Cost,
        costs: Vec<Cost>,
        // not editable
        timer: Timer,
    }

    impl Default for Generator {
        fn default() -> Self {
            Self {
                rate: 2.5,
                count: 3,
                on: true,
                label: "mine".to_owned(),
                offset: Vec3::Y,
                size: Vec2::ONE,
                tint: Color::LinearRgba(LinearRgba::RED),
                icon: FileRef("icons/mine.png".to_owned()),
                target: None,
                owner: Entity::PLACEHOLDER,
                tier: Tier::Stone,
                steps: vec![1, 2, 3],
                cost: Cost {
                    amount: 10.0,
                    tier: Tier::Wood,
                },
                costs: Vec::new(),
                timer: Timer::from_seconds(1.0, TimerMode::Once),
            }
        }
    }

    fn app() -> App {
        let mut app = App::new();
        app.register_type::<Cost>()
            .register_game_component::<Generator>();
        app
    }

    fn make(app: &App, fields: &[(&str, PropertyValue)], ids: &[(u64, Entity)]) -> Generator {
        let registry = app.world().resource::<AppTypeRegistry>().read();
        let fields = fields
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        let ids = ids.iter().map(|&(id, entity)| (EntityId(id), entity));
        let type_id = app
            .world()
            .resource::<GameComponents>()
            .get("Generator")
            .unwrap();
        let value = instance(type_id, &fields, &registry, &ids.collect()).unwrap();
        value.take::<Generator>().unwrap()
    }

    fn cost(amount: f64, tier: &str) -> PropertyValue {
        PropertyValue::Struct(BTreeMap::from([
            ("amount".to_owned(), PropertyValue::Float(amount)),
            ("tier".to_owned(), PropertyValue::Enum(tier.to_owned())),
        ]))
    }

    #[test]
    fn kinds_match_the_field_types() {
        let schema = schema(app().world());
        let generator = schema.component("Generator").unwrap();
        assert_eq!(generator.doc, "Makes money.");
        assert!(generator.path.ends_with("::Generator"));
        let kinds = generator
            .fields
            .iter()
            .map(|field| (field.name.as_str(), &field.kind))
            .collect::<Vec<_>>();
        let tiers = || FieldKind::Enum(vec!["Wood".into(), "Stone".into(), "Gold".into()]);
        let FieldKind::Struct(cost_fields) = kinds[12].1 else {
            panic!("the cost is a struct");
        };
        assert_eq!(cost_fields[0].kind, FieldKind::Float);
        assert_eq!(cost_fields[1].kind, tiers());
        let expected = [
            ("rate", FieldKind::Float),
            ("count", FieldKind::Int),
            ("on", FieldKind::Bool),
            ("label", FieldKind::String),
            ("offset", FieldKind::Vec3),
            ("size", FieldKind::Vec2),
            ("tint", FieldKind::Color),
            ("icon", FieldKind::Asset),
            ("target", FieldKind::Entity),
            ("owner", FieldKind::Entity),
            ("tier", tiers()),
            ("steps", FieldKind::List(Box::new(FieldKind::Int))),
            ("cost", FieldKind::Struct(cost_fields.clone())),
            (
                "costs",
                FieldKind::List(Box::new(FieldKind::Struct(cost_fields.clone()))),
            ),
        ];
        // the timer is left out
        assert_eq!(kinds.len(), expected.len());
        for ((name, kind), (expected_name, expected_kind)) in kinds.iter().zip(&expected) {
            assert_eq!(name, expected_name);
            assert_eq!(*kind, expected_kind, "{name}");
        }
    }

    #[test]
    fn the_schema_lists_defaults() {
        let schema = schema(app().world());
        let generator = schema.component("Generator").unwrap();
        let field = |name: &str| {
            let found = generator.fields.iter().find(|field| field.name == name);
            found.unwrap()
        };
        assert_eq!(field("rate").default, PropertyValue::Float(2.5));
        assert_eq!(field("rate").doc, "Units per second.");
        assert_eq!(
            (field("rate").min, field("rate").max),
            (Some(0.0), Some(10.0))
        );
        assert_eq!(field("count").default, PropertyValue::Int(3));
        assert_eq!(field("count").min, None);
        assert_eq!(field("label").default, PropertyValue::String("mine".into()));
        assert_eq!(
            field("tint").default,
            PropertyValue::Color(Rgba([1.0, 0.0, 0.0, 1.0]))
        );
        assert_eq!(
            field("icon").default,
            PropertyValue::Asset(AssetRef("icons/mine.png".into()))
        );
        assert_eq!(field("target").default, PropertyValue::Entity(None));
        assert_eq!(field("tier").default, PropertyValue::Enum("Stone".into()));
        let steps = [1, 2, 3].map(PropertyValue::Int).to_vec();
        assert_eq!(field("steps").default, PropertyValue::List(steps));
        assert_eq!(field("cost").default, cost(10.0, "Wood"));
        // the fields of a struct know the defaults of the struct itself
        let FieldKind::Struct(fields) = &field("cost").kind else {
            panic!("the cost is a struct");
        };
        assert_eq!(fields[0].default, PropertyValue::Float(0.0));
        // what cannot be shown is named, so the editor can say it
        assert_eq!(generator.hidden, ["timer: Timer"]);
        // every default is of its kind
        for field in &generator.fields {
            assert!(field.kind.fits(&field.default), "{}", field.name);
        }
    }

    #[test]
    fn a_struct_becomes_the_component() {
        let app = app();
        let target = Entity::from_raw_u32(7).unwrap();
        let made = make(
            &app,
            &[
                ("rate", PropertyValue::Float(4.0)),
                ("count", PropertyValue::Int(1000)),
                ("on", PropertyValue::Bool(false)),
                ("label", PropertyValue::String("farm".into())),
                ("offset", PropertyValue::Vec3(Vec3::X)),
                ("size", PropertyValue::Vec2(Vec2::new(2.0, 3.0))),
                ("tint", PropertyValue::Color(Rgba([0.0, 1.0, 0.0, 1.0]))),
                (
                    "icon",
                    PropertyValue::Asset(AssetRef("icons/farm.png".into())),
                ),
                ("target", PropertyValue::Entity(Some(EntityId(5)))),
                ("owner", PropertyValue::Entity(Some(EntityId(5)))),
                ("tier", PropertyValue::Enum("Gold".into())),
                ("steps", PropertyValue::List(vec![PropertyValue::Int(9)])),
                ("cost", cost(50.0, "Stone")),
                (
                    "costs",
                    PropertyValue::List(vec![cost(1.0, "Gold"), cost(2.0, "Wood")]),
                ),
            ],
            &[(5, target)],
        );
        assert_eq!(made.rate, 4.0);
        // numbers are clamped to what the field holds
        assert_eq!(made.count, 255);
        assert!(!made.on);
        assert_eq!(made.label, "farm");
        assert_eq!(made.offset, Vec3::X);
        assert_eq!(made.size, Vec2::new(2.0, 3.0));
        assert_eq!(made.tint, Color::LinearRgba(LinearRgba::GREEN));
        assert_eq!(made.icon, FileRef("icons/farm.png".into()));
        assert_eq!(made.target, Some(target));
        assert_eq!(made.owner, target);
        assert_eq!(made.tier, Tier::Gold);
        // a list replaces the default one
        assert_eq!(made.steps, [9]);
        let stone = Cost {
            amount: 50.0,
            tier: Tier::Stone,
        };
        assert_eq!(made.cost, stone);
        assert_eq!(made.costs.len(), 2);
        assert_eq!(made.costs[0].tier, Tier::Gold);
        assert_eq!(made.costs[1].amount, 2.0);
    }

    #[test]
    fn missing_fields_keep_their_default() {
        let app = app();
        let part = PropertyValue::Struct(BTreeMap::from([(
            "tier".to_owned(),
            PropertyValue::Enum("Gold".into()),
        )]));
        let made = make(
            &app,
            &[("on", PropertyValue::Bool(false)), ("cost", part)],
            &[],
        );
        let mut expected = Generator {
            on: false,
            ..Default::default()
        };
        expected.cost.tier = Tier::Gold;
        assert_eq!(made, expected);
        // an entity that is not there is no entity
        let lost = PropertyValue::Entity(Some(EntityId(1)));
        let made = make(&app, &[("target", lost.clone()), ("owner", lost)], &[]);
        assert_eq!(made.target, None);
        assert_eq!(made.owner, Entity::PLACEHOLDER);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let app = app();
        let made = make(
            &app,
            &[
                ("gone", PropertyValue::Int(1)),
                // of another type than the field
                ("rate", PropertyValue::String("fast".into())),
                ("timer", PropertyValue::Float(1.0)),
            ],
            &[],
        );
        assert_eq!(made, Generator::default());
    }

    #[test]
    fn an_unknown_variant_keeps_the_default() {
        let app = app();
        let made = make(
            &app,
            &[("tier", PropertyValue::Enum("Diamond".into()))],
            &[],
        );
        assert_eq!(made.tier, Tier::Stone);
    }

    mod other {
        use bevy::prelude::*;

        #[derive(Component, Reflect, Default)]
        #[reflect(Component, Default)]
        pub struct Generator {
            pub other: bool,
        }

        #[derive(Component, Reflect, Default)]
        #[reflect(Component, Default)]
        pub struct Health {
            pub mine: f32,
        }
    }

    #[test]
    fn a_second_component_of_the_same_name_is_known_by_its_path() {
        let mut app = app();
        app.register_game_component::<other::Generator>();
        let components = app.world().resource::<GameComponents>();
        let path = <other::Generator as TypePath>::type_path();
        assert_eq!(components.get("Generator"), Some(TypeId::of::<Generator>()));
        assert_eq!(components.get(path), Some(TypeId::of::<other::Generator>()));
        let schema = schema(app.world());
        assert_eq!(schema.component(path).unwrap().fields[0].name, "other");
        assert!(schema.component("Generator").is_some());
    }

    #[cfg(feature = "avian3d")]
    #[test]
    fn the_engine_keeps_its_names_whoever_comes_first() {
        let path = <other::Health as TypePath>::type_path();
        for game_first in [false, true] {
            let mut app = App::new();
            if game_first {
                app.register_game_component::<other::Health>();
            }
            register_engine_component::<crate::combat::Health>(&mut app);
            app.register_game_component::<other::Health>();
            let components = app.world().resource::<GameComponents>();
            let engine = TypeId::of::<crate::combat::Health>();
            assert_eq!(components.get("Health"), Some(engine), "{game_first}");
            assert_eq!(components.get(path), Some(TypeId::of::<other::Health>()));
            assert_eq!(components.len(), 2);
            let schema = schema(app.world());
            assert_eq!(schema.component("Health").unwrap().fields[0].name, "max");
            assert_eq!(schema.component(path).unwrap().fields[0].name, "mine");
        }
    }
}
