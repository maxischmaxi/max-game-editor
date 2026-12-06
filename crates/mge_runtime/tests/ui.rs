use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::Activate;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

/// The actions that were sent.
#[derive(Resource, Default)]
struct Sent(Vec<UiAction>);

/// How often a text was written.
#[derive(Resource, Default)]
struct Written(usize);

fn write(root: &Path, file: &str, text: String) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn node(id: u32, parent: Option<u32>, widget: UiWidgetDef) -> UiNodeDef {
    UiNodeDef {
        id,
        parent,
        name: format!("node {id}"),
        widget,
        ..Default::default()
    }
}

fn text(text: &str) -> UiWidgetDef {
    UiWidgetDef::Text { text: text.into() }
}

fn button(action: &str, argument: &str) -> UiWidgetDef {
    UiWidgetDef::Button {
        action: action.into(),
        argument: argument.into(),
        repeat: 0.0,
    }
}

const RED: Rgba = Rgba([1.0, 0.0, 0.0, 1.0]);

fn hud() -> UiDef {
    let mut panel = node(3, Some(1), UiWidgetDef::Panel);
    panel.visible_if = "open".into();
    panel.look.style = "panel".into();
    let mut click = node(4, Some(1), button("click", "now"));
    click.enabled_if = "can".into();
    let list = UiWidgetDef::List {
        items: "generators".into(),
    };
    UiDef {
        theme: Some(AssetRef::new("ui/theme.ui.ron")),
        nodes: vec![
            node(1, None, UiWidgetDef::Panel),
            node(2, Some(1), text("{money:short}")),
            panel,
            click,
            node(5, Some(4), text("Click")),
            node(6, Some(1), list),
            node(7, Some(6), button("buy", "{id}")),
            node(8, Some(7), text("{name} {index}")),
            node(9, Some(1), text("plain")),
        ],
        ..Default::default()
    }
}

fn theme() -> UiDef {
    UiDef {
        styles: vec![UiStyleDef {
            name: "panel".into(),
            look: UiLookDef {
                background: Some(UiFill::Color(RED)),
                ..Default::default()
            },
        }],
        ..Default::default()
    }
}

fn project(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("ui_{name}"));
    let _ = std::fs::remove_dir_all(&root);
    let document = |name: &str| NamedRef {
        name: name.into(),
        path: format!("ui/{name}.ui.ron").as_str().into(),
    };
    let world = WorldDef {
        name: "demo".into(),
        documents: vec![document("hud"), document("menu")],
        ..Default::default()
    };
    write(&root, "demo.world.ron", world.to_ron().unwrap());
    write(&root, "ui/hud.ui.ron", hud().to_ron().unwrap());
    write(&root, "ui/theme.ui.ron", theme().to_ron().unwrap());
    let menu = UiDef {
        nodes: vec![node(1, None, UiWidgetDef::Panel)],
        ..Default::default()
    };
    write(&root, "ui/menu.ui.ron", menu.to_ron().unwrap());
    root
}

/// An app that shows the hud, run until its nodes are there.
fn app(name: &str) -> App {
    let root = project(name);
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        bevy::ui_widgets::ButtonPlugin,
        MgePlugin::default(),
    ))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_asset::<Image>()
    .init_asset::<Font>()
    .init_resource::<Sent>()
    .init_resource::<Written>()
    .add_systems(
        Last,
        |mut actions: MessageReader<UiAction>,
         mut sent: ResMut<Sent>,
         texts: Query<(), Changed<Text>>,
         mut written: ResMut<Written>| {
            sent.0.extend(actions.read().cloned());
            written.0 += texts.iter().count();
        },
    );
    let world = app.world().resource::<AssetServer>().load("demo.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut()
        .run_system_once(|mut ui: Ui| {
            ui.show("hud");
        })
        .unwrap();
    let start = Instant::now();
    while find(&mut app, 9).is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no interface came"
        );
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    app.update();
    app
}

/// The entities of the nodes with an id, in the order they are shown.
fn all(app: &mut App, id: u32) -> Vec<Entity> {
    let mut roots = app.world_mut().query_filtered::<Entity, With<UiRoot>>();
    let mut open: Vec<Entity> = roots.iter(app.world()).collect();
    let mut found = Vec::new();
    while let Some(entity) = open.pop() {
        if app
            .world()
            .get::<UiNode>(entity)
            .is_some_and(|node| node.id == id)
        {
            found.push(entity);
        }
        if let Some(children) = app.world().get::<Children>(entity) {
            open.extend(children.iter().rev());
        }
    }
    found
}

fn find(app: &mut App, id: u32) -> Option<Entity> {
    all(app, id).first().copied()
}

fn shown(app: &mut App, id: u32) -> String {
    let entity = find(app, id).unwrap();
    app.world().get::<Text>(entity).unwrap().0.clone()
}

fn set(app: &mut App, name: &str, value: impl Into<UiValue>) {
    app.world_mut().resource_mut::<UiValues>().set(name, value);
    app.update();
}

fn items(app: &mut App, ids: &[&str]) {
    let items = (ids.iter())
        .map(|id| UiItem::new(*id).with("name", id.to_uppercase()))
        .collect();
    let mut values = app.world_mut().resource_mut::<UiValues>();
    values.set_list("generators", items);
    app.update();
    app.update();
}

fn press(app: &mut App, entity: Entity) {
    app.world_mut().trigger(Activate { entity });
    app.update();
}

#[test]
fn nodes_are_spawned_in_order() {
    let mut app = app("order");
    let root = find(&mut app, 1).unwrap();
    let children = app.world().get::<Children>(root).unwrap();
    let ids: Vec<u32> = (children.iter())
        .map(|child| app.world().get::<UiNode>(child).unwrap().id)
        .collect();
    assert_eq!(ids, [2, 3, 4, 6, 9]);
    assert_eq!(app.world().get::<Name>(root).unwrap().as_str(), "node 1");
    assert_eq!(shown(&mut app, 9), "plain");
}

#[test]
fn a_text_shows_its_value() {
    let mut app = app("text");
    set(&mut app, "money", Big::from(1500.0));
    assert_eq!(shown(&mut app, 2), "1.5 K");
    set(&mut app, "money", 12.0);
    assert_eq!(shown(&mut app, 2), "12");
}

#[test]
fn setting_the_same_value_changes_nothing() {
    let mut app = app("same");
    set(&mut app, "money", 5.0);
    app.world_mut().resource_mut::<Written>().0 = 0;
    set(&mut app, "money", 5.0);
    app.update();
    assert_eq!(app.world().resource::<Written>().0, 0);
    // another value that leaves the text as it is writes nothing either
    set(&mut app, "other", 1.0);
    assert_eq!(app.world().resource::<Written>().0, 0);
    set(&mut app, "money", 6.0);
    assert_eq!(app.world().resource::<Written>().0, 1);
}

#[test]
fn a_hidden_node_takes_no_space() {
    let mut app = app("hidden");
    let panel = find(&mut app, 3).unwrap();
    assert_eq!(
        app.world().get::<Node>(panel).unwrap().display,
        Display::None
    );
    set(&mut app, "open", true);
    assert_eq!(
        app.world().get::<Node>(panel).unwrap().display,
        Display::Flex
    );
    set(&mut app, "open", false);
    assert_eq!(
        app.world().get::<Node>(panel).unwrap().display,
        Display::None
    );
}

#[test]
fn a_button_sends_its_action() {
    let mut app = app("button");
    set(&mut app, "can", true);
    app.update();
    let button = find(&mut app, 4).unwrap();
    press(&mut app, button);
    let expected = UiAction {
        name: "click".into(),
        argument: "now".into(),
        value: 0.0,
        item: String::new(),
    };
    assert_eq!(app.world().resource::<Sent>().0, [expected]);
}

#[test]
fn a_disabled_button_is_inert() {
    let mut app = app("disabled");
    let button = find(&mut app, 4).unwrap();
    assert!(app.world().get::<InteractionDisabled>(button).is_some());
    press(&mut app, button);
    assert!(app.world().resource::<Sent>().0.is_empty());
    set(&mut app, "can", true);
    app.update();
    assert!(app.world().get::<InteractionDisabled>(button).is_none());
}

#[test]
fn a_list_adds_and_removes_items_by_id() {
    let mut app = app("list");
    assert!(all(&mut app, 7).is_empty());
    items(&mut app, &["farm", "mine"]);
    assert_eq!(all(&mut app, 7).len(), 2);
    assert_eq!(shown(&mut app, 8), "FARM 0");
    items(&mut app, &["mine"]);
    assert_eq!(all(&mut app, 7).len(), 1);
    assert_eq!(shown(&mut app, 8), "MINE 0");
    items(&mut app, &[]);
    assert!(all(&mut app, 7).is_empty());
}

#[test]
fn list_items_keep_their_entities() {
    let mut app = app("keep");
    items(&mut app, &["farm", "mine"]);
    let before = all(&mut app, 7);
    items(&mut app, &["mine", "well", "farm"]);
    let list = find(&mut app, 6).unwrap();
    let children: Vec<Entity> = app.world().get::<Children>(list).unwrap().to_vec();
    assert_eq!(children.len(), 3);
    // the old ones are where the list says, the new one between them
    assert_eq!(children[0], before[1]);
    assert_eq!(children[2], before[0]);
    assert!(!before.contains(&children[1]));
}

#[test]
fn an_item_button_carries_the_item_id() {
    let mut app = app("item");
    items(&mut app, &["farm", "mine"]);
    let button = all(&mut app, 7)[1];
    press(&mut app, button);
    let sent = &app.world().resource::<Sent>().0;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "buy");
    assert_eq!(sent[0].argument, "mine");
    assert_eq!(sent[0].item, "mine");
}

#[test]
fn styles_fall_back_to_the_theme() {
    let mut app = app("theme");
    let panel = find(&mut app, 3).unwrap();
    let background = app.world().get::<BackgroundColor>(panel).unwrap();
    assert_eq!(background.0.to_linear(), LinearRgba::RED);
}

#[test]
fn pushing_a_screen_blocks_the_game() {
    let mut app = app("screen");
    assert!(!app.world().resource::<UiBlocksGame>().0);
    let top = app
        .world_mut()
        .run_system_once(|mut ui: Ui| {
            ui.push("menu");
            ui.top().map(str::to_owned)
        })
        .unwrap();
    assert_eq!(top.as_deref(), Some("menu"));
    app.update();
    assert!(app.world().resource::<UiBlocksGame>().0);
    app.world_mut()
        .run_system_once(|mut ui: Ui| ui.pop())
        .unwrap();
    app.update();
    assert!(!app.world().resource::<UiBlocksGame>().0);
}

#[test]
fn an_override_replaces_the_shared_values() {
    let mut app = app("override");
    set(&mut app, "money", Big::from(1500.0));
    let mut roots = app.world_mut().query_filtered::<Entity, With<UiRoot>>();
    let root = roots.iter(app.world()).next().unwrap();
    let mut own = UiValues::default();
    own.set("money", Big::from(2.0));
    app.world_mut().entity_mut(root).insert(UiValuesOverride(own));
    app.update();
    assert_eq!(shown(&mut app, 2), "2");
    // the shared values no longer reach this interface
    set(&mut app, "money", Big::from(7000.0));
    assert_eq!(shown(&mut app, 2), "2");
    app.world_mut().entity_mut(root).remove::<UiValuesOverride>();
    set(&mut app, "money", Big::from(8000.0));
    assert_eq!(shown(&mut app, 2), "8 K");
}
