use std::collections::BTreeMap;

use bevy::ecs::reflect::AppTypeRegistry;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::reflect::ReflectMut;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

/// A row of the upgrades table as the game reads it.
#[derive(Reflect, Default, Debug, Clone, PartialEq)]
#[reflect(Default)]
struct UpgradeRow {
    id: String,
    effect: Modifier,
    effects: Vec<Modifier>,
}

/// A component with the same fields.
#[derive(Component, Reflect, Default, Debug, Clone, PartialEq)]
#[reflect(Component, Default)]
struct Buff {
    effect: Modifier,
    effects: Vec<Modifier>,
}

fn big(value: f64) -> Big {
    Big::from(value)
}

fn add(stat: &str, value: f64) -> Modifier {
    Modifier::new(stat, ModOp::Add, value)
}

fn increase(stat: &str, value: f64) -> Modifier {
    Modifier::new(stat, ModOp::Increase, value)
}

fn more(stat: &str, value: f64) -> Modifier {
    Modifier::new(stat, ModOp::More, value)
}

#[test]
fn nothing_set_leaves_the_base() {
    let stats = Stats::default();
    assert_eq!(stats.value("production", big(3.0)), big(3.0));
    assert_eq!(stats.total("production"), Total::default());
    assert!(stats.sources("production").is_empty());
    assert_eq!(stats.revision(), 0);
}

#[test]
fn sources_add_up() {
    let mut stats = Stats::default();
    stats.set("plough", &[add("production", 5.0)], 1);
    stats.set(
        "barn",
        &[add("production", 5.0), increase("production", 0.5)],
        1,
    );
    stats.set(
        "market",
        &[increase("production", 0.5), more("production", 2.0)],
        1,
    );
    stats.set("fair", &[more("production", 3.0)], 1);
    let total = stats.total("production");
    assert_eq!(total.add, big(10.0));
    assert_eq!(total.increase, big(1.0));
    assert_eq!(total.more, big(6.0));
    // (10 + 10) * (1 + 1) * 6
    assert_eq!(stats.value("production", big(10.0)), big(240.0));
    // another stat is left alone
    assert_eq!(stats.value("click", big(10.0)), big(10.0));
}

#[test]
fn levels_repeat_a_source() {
    let mut stats = Stats::default();
    let effects = [
        add("click", 2.0),
        increase("click", 0.25),
        more("click", 2.0),
    ];
    stats.set("gloves", &effects, 4);
    assert_eq!(stats.level("gloves"), 4);
    let total = stats.total("click");
    assert_eq!(total.add, big(8.0));
    assert_eq!(total.increase, big(1.0));
    assert_eq!(total.more, big(16.0));
    // (1 + 8) * 2 * 16
    assert!(stats.value("click", big(1.0)).approx_eq(big(288.0), 1e-12));
    // far beyond an f64
    stats.set("gloves", &effects, 5000);
    assert!(stats.value("click", big(1.0)).exponent() > 1500);
}

#[test]
fn a_stat_takes_what_is_above_it() {
    let mut stats = Stats::default();
    stats.set("all", &[more("production", 2.0)], 1);
    stats.set("cursor", &[more("production/cursor", 3.0)], 1);
    stats.set("short", &[more("prod", 100.0)], 1);
    stats.set("nameless", &[more("", 100.0)], 1);
    assert_eq!(stats.value("production/cursor", big(1.0)), big(6.0));
    assert_eq!(stats.value("production/farm", big(1.0)), big(2.0));
    assert_eq!(stats.value("production", big(1.0)), big(2.0));
    assert_eq!(stats.value("prod", big(1.0)), big(100.0));
    assert_eq!(stats.value("", big(1.0)), big(1.0));
    let names = |stat: &str| -> Vec<String> {
        let sources = stats.sources(stat);
        sources.iter().map(|(name, _)| (*name).to_owned()).collect()
    };
    assert_eq!(names("production/cursor"), ["all", "cursor"]);
    assert_eq!(names("production"), ["all"]);
    assert!(names("click").is_empty());
}

#[test]
fn setting_again_replaces() {
    let mut stats = Stats::default();
    stats.set("plough", &[add("production", 5.0)], 1);
    stats.set("barn", &[add("production", 1.0)], 1);
    stats.set("plough", &[add("production", 7.0)], 2);
    assert_eq!(stats.total("production").add, big(15.0));
    // the place in the order stays
    let sources = stats.sources("production");
    assert_eq!(sources[0].0, "plough");
    assert_eq!(sources[0].1.add, big(14.0));
    assert_eq!(sources[1].0, "barn");
    assert_eq!(sources[1].1.add, big(1.0));
    assert!(sources.iter().all(|(_, total)| total.more == Big::ONE));
}

#[test]
fn removing_takes_it_back() {
    let mut stats = Stats::default();
    stats.set("plough", &[add("production", 5.0)], 1);
    stats.set("barn", &[more("production", 2.0)], 1);
    stats.set("fair", &[more("production", 3.0)], 1);
    stats.remove("barn");
    assert_eq!(stats.value("production", big(1.0)), big(18.0));
    // level 0 is the same as removing
    stats.set("fair", &[more("production", 3.0)], 0);
    assert_eq!(stats.value("production", big(1.0)), big(6.0));
    assert_eq!(stats.level("fair"), 0);
    stats.clear();
    assert_eq!(stats.value("production", big(1.0)), big(1.0));
    assert!(stats.sources("production").is_empty());
}

#[test]
fn the_revision_counts_changes_only() {
    let mut stats = Stats::default();
    let effects = [add("production", 5.0)];
    stats.set("plough", &effects, 1);
    assert_eq!(stats.revision(), 1);
    // the same again is no change
    stats.set("plough", &effects, 1);
    assert_eq!(stats.revision(), 1);
    stats.set("plough", &effects, 2);
    assert_eq!(stats.revision(), 2);
    stats.remove("barn");
    stats.set("barn", &effects, 0);
    stats.set("barn", &[], 3);
    assert_eq!(stats.revision(), 2);
    stats.remove("plough");
    assert_eq!(stats.revision(), 3);
    stats.clear();
    assert_eq!(stats.revision(), 3);
    stats.set("plough", &effects, 1);
    stats.clear();
    assert_eq!(stats.revision(), 5);
}

#[test]
fn the_plugin_brings_the_stats() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), MgePlugin::default()))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>();
    let mut stats = app.world_mut().resource_mut::<Stats>();
    stats.set("plough", &[more("production", 2.0)], 3);
    assert_eq!(stats.value("production/farm", big(1.0)), big(8.0));
}

#[test]
fn rows_and_components_hold_modifiers() {
    let mut app = App::new();
    app.init_resource::<AppTypeRegistry>()
        .register_table_row::<UpgradeRow>()
        .register_game_component::<Buff>();
    let schema = mge_runtime::game::schema(app.world());
    let row = schema.row("UpgradeRow").unwrap();
    let list = FieldKind::List(Box::new(FieldKind::Modifier));
    assert_eq!(row.fields[0].kind, FieldKind::Modifier);
    assert_eq!(row.fields[1].kind, list);
    let component = schema.component("Buff").unwrap();
    assert_eq!(component.fields[0].kind, FieldKind::Modifier);
    assert_eq!(
        component.fields[0].default,
        PropertyValue::Modifier(Modifier::default())
    );
    assert_eq!(component.fields[1].kind, list);

    let double = more("production/farm", 2.0);
    let faster = increase("production", 0.1);
    let fields = BTreeMap::from([
        ("effect".to_owned(), PropertyValue::Modifier(double.clone())),
        (
            "effects".to_owned(),
            PropertyValue::List(vec![
                PropertyValue::Modifier(double.clone()),
                PropertyValue::Modifier(faster.clone()),
            ]),
        ),
    ]);
    let registry = app.world().resource::<AppTypeRegistry>().read();
    let ids = HashMap::default();
    let wanted = Buff {
        effect: double.clone(),
        effects: vec![double, faster],
    };
    let buff =
        mge_runtime::game::instance(std::any::TypeId::of::<Buff>(), &fields, &registry, &ids);
    assert_eq!(buff.unwrap().downcast_ref::<Buff>(), Some(&wanted));
    // and back the way the editor stores it
    let stored = mge_runtime::game::from_reflect(&wanted).unwrap();
    assert_eq!(stored, PropertyValue::Struct(fields.clone()));

    let mut row = UpgradeRow::default();
    for (name, value) in &fields {
        let ReflectMut::Struct(target) = row.reflect_mut() else {
            panic!("not a struct");
        };
        assert!(mge_runtime::game::apply(
            target.field_mut(name).unwrap(),
            value,
            &registry,
            &ids
        ));
    }
    assert_eq!(row.effect, wanted.effect);
    assert_eq!(row.effects, wanted.effects);
}
