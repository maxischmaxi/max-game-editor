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
        shortcut: String::new(),
    }
}

fn tabs(value: &str, action: &str) -> UiWidgetDef {
    UiWidgetDef::Tabs {
        value: value.into(),
        action: action.into(),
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
    let mut score = node(10, Some(1), text("{score:int}"));
    score.motion.glide = 1.0;
    let mut tinted = node(11, Some(1), UiWidgetDef::Panel);
    tinted.color = "tint".into();
    let mut popping = node(12, Some(1), UiWidgetDef::Panel);
    popping.motion.on = "money".into();
    popping.motion.change = Some(UiTween {
        pose: UiPose {
            scale: 2.0,
            ..Default::default()
        },
        seconds: 0.5,
        ..Default::default()
    });
    let icon = UiWidgetDef::Image {
        image: AssetRef::new(""),
        tint: Rgba::WHITE,
        keep_aspect: true,
        action: String::new(),
        sheet: None,
        frame: String::new(),
        value: "icon".into(),
    };
    let mut field = node(
        38,
        Some(1),
        UiWidgetDef::Input {
            value: "name".into(),
            placeholder: "your name".into(),
            max: 12,
            action: "typed".into(),
            submit: "named".into(),
        },
    );
    field.enabled_if = "can".into();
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
            score,
            tinted,
            popping,
            node(13, Some(1), icon),
            node(30, Some(1), tabs("", "tab")),
            node(31, Some(30), UiWidgetDef::Panel),
            node(32, Some(30), UiWidgetDef::Panel),
            node(33, Some(32), text("inside")),
            node(34, Some(1), tabs("page", "")),
            node(35, Some(34), UiWidgetDef::Panel),
            node(36, Some(34), UiWidgetDef::Panel),
            node(37, Some(34), UiWidgetDef::Panel),
            field,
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
        documents: vec![
            document("hud"),
            document("menu"),
            NamedRef {
                name: "words".into(),
                path: "text/words.text.ron".into(),
            },
        ],
        languages: vec!["en".into(), "de".into()],
        ..Default::default()
    };
    let entry = |key: &str, english: &str, german: &str| TextEntry {
        key: key.into(),
        note: String::new(),
        texts: [("en", english), ("de", german)]
            .into_iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(code, text)| (code.to_owned(), text.to_owned()))
            .collect(),
    };
    let words = TextDef {
        entries: vec![
            entry("menu.title", "Shop", "Laden"),
            entry(
                "menu.coins",
                "{money|one:# coin|other:# coins}",
                "{money|one:# Münze|other:# Münzen}",
            ),
            entry("menu.only", "English only", ""),
            entry("mine", "Mine", "Bergwerk"),
        ],
    };
    write(&root, "text/words.text.ron", words.to_ron().unwrap());
    write(&root, "demo.world.ron", world.to_ron().unwrap());
    write(&root, "ui/hud.ui.ron", hud().to_ron().unwrap());
    write(&root, "ui/theme.ui.ron", theme().to_ron().unwrap());
    let play = UiWidgetDef::Button {
        action: "play".into(),
        argument: String::new(),
        repeat: 0.0,
        shortcut: "start".into(),
    };
    let menu = UiDef {
        nodes: vec![
            node(1, None, UiWidgetDef::Panel),
            node(21, Some(1), play),
            node(22, Some(1), button("quit", "")),
            node(23, Some(1), text("#menu.title")),
            node(24, Some(1), text("#menu.coins")),
            node(25, Some(1), text("#menu.only")),
            node(26, Some(1), text("#menu.nothing")),
            node(27, Some(1), text("##menu.title")),
            node(28, Some(1), text("{what}")),
        ],
        focus: Some(22),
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
        bevy::input::InputPlugin,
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
    assert_eq!(ids, [2, 3, 4, 6, 10, 11, 12, 13, 30, 34, 38, 9]);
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
    app.world_mut()
        .entity_mut(root)
        .insert(UiValuesOverride(own));
    app.update();
    assert_eq!(shown(&mut app, 2), "2");
    // the shared values no longer reach this interface
    set(&mut app, "money", Big::from(7000.0));
    assert_eq!(shown(&mut app, 2), "2");
    app.world_mut()
        .entity_mut(root)
        .remove::<UiValuesOverride>();
    set(&mut app, "money", Big::from(8000.0));
    assert_eq!(shown(&mut app, 2), "8 K");
}

/// Presses a key for one frame.
fn tap(app: &mut App, key: KeyCode) {
    (app.world_mut().resource_mut::<ButtonInput<KeyCode>>()).press(key);
    app.update();
    (app.world_mut().resource_mut::<ButtonInput<KeyCode>>()).release(key);
    app.update();
}

#[test]
fn pressing_accept_activates_the_focused_button() {
    let mut app = app("accept");
    app.add_action(ActionDef::button(
        "start",
        "Start",
        mge_runtime::input::MENU,
        vec![Binding::key(KeyCode::KeyS)],
    ));
    app.world_mut()
        .run_system_once(|mut ui: Ui| ui.push("menu"))
        .unwrap();
    let start = Instant::now();
    while find(&mut app, 22).is_none() {
        assert!(start.elapsed() < Duration::from_secs(10), "no menu came");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    // nothing lays the nodes out here
    let (play, quit) = (find(&mut app, 21).unwrap(), find(&mut app, 22).unwrap());
    for (entity, y) in [(play, 0.0), (quit, 50.0)] {
        let mut node = app.world_mut().get_mut::<ComputedNode>(entity).unwrap();
        node.size = Vec2::new(100.0, 30.0);
        let place = bevy::ui::UiGlobalTransform::from_translation(Vec2::new(0.0, y));
        app.world_mut().entity_mut(entity).insert(place);
    }
    app.update();
    assert_eq!(app.world().resource::<UiFocus>().entity(), Some(quit));
    assert!(
        !app.world().entity(quit).contains::<UiFocused>(),
        "the mouse needs no focus"
    );
    // enter alone presses nothing while no focus is shown
    tap(&mut app, KeyCode::Enter);
    assert!(app.world().resource::<Sent>().0.is_empty());

    tap(&mut app, KeyCode::ArrowUp);
    assert_eq!(app.world().resource::<UiFocus>().entity(), Some(play));
    assert!(app.world().entity(play).contains::<UiFocused>());
    tap(&mut app, KeyCode::ArrowDown);
    tap(&mut app, KeyCode::Enter);
    let sent = |app: &App| -> Vec<String> {
        let sent = &app.world().resource::<Sent>().0;
        sent.iter().map(|action| action.name.clone()).collect()
    };
    assert_eq!(sent(&app), ["quit"]);

    // the shortcut of the other button
    tap(&mut app, KeyCode::KeyS);
    assert_eq!(sent(&app), ["quit", "play"]);

    // back closes the screen, and the game hears its actions again
    assert_eq!(app.world().resource::<Actions>().context(), "menu");
    tap(&mut app, KeyCode::Escape);
    assert!(!app.world().resource::<UiBlocksGame>().0);
    assert_ne!(app.world().resource::<Actions>().context(), "menu");
}

#[test]
fn a_text_shows_what_an_action_is_bound_to() {
    let mut app = app("hint");
    app.add_action(ActionDef::button(
        "jump",
        "Jump",
        mge_runtime::input::GAME,
        vec![Binding::key(KeyCode::Space)],
    ));
    app.update();
    let values = app.world().resource::<UiValues>();
    assert_eq!(values.get("@jump"), Some(&UiValue::Text("Space".into())));
    assert_eq!(
        values.get("@jump.glyph"),
        Some(&UiValue::Text("key_space".into()))
    );
}

#[test]
fn the_example_interfaces_are_read() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/data");
    let read = |name: &str| {
        let text = std::fs::read_to_string(folder.join(format!("{name}.ui.ron"))).unwrap();
        UiDef::from_ron(&text).unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    for name in ["hud", "menu", "bindings"] {
        let def = read(name);
        // the styles of a theme count as known
        let theme = def
            .theme
            .as_ref()
            .map(|theme| read(theme.as_str().trim_end_matches(".ui.ron")));
        let problems = def.problems(&format!("{name}.ui.ron"), theme.as_ref());
        assert!(problems.is_empty(), "{name}: {problems:?}");
    }
}

#[test]
fn switching_the_language_updates_shown_text() {
    let mut app = app("language");
    app.world_mut()
        .run_system_once(|mut ui: Ui, mut texts: ResMut<Texts>| {
            ui.show("menu");
            texts.set_language("en");
        })
        .unwrap();
    let start = Instant::now();
    while find(&mut app, 23).is_none() || shown(&mut app, 23).is_empty() {
        assert!(start.elapsed() < Duration::from_secs(10), "no menu came");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    set(&mut app, "money", 1.0);
    // a value that names a key is looked up as well
    set(&mut app, "what", "#mine");
    assert_eq!(app.world().resource::<Texts>().language(), "en");
    assert_eq!(shown(&mut app, 23), "Shop");
    assert_eq!(shown(&mut app, 24), "1 coin");
    assert_eq!(shown(&mut app, 25), "English only");
    assert_eq!(shown(&mut app, 26), "[menu.nothing]");
    assert_eq!(shown(&mut app, 27), "#menu.title");
    assert_eq!(shown(&mut app, 28), "Mine");

    app.world_mut().resource_mut::<Texts>().set_language("de");
    app.update();
    app.update();
    assert_eq!(app.world().resource::<Texts>().language(), "de");
    assert_eq!(shown(&mut app, 23), "Laden");
    assert_eq!(shown(&mut app, 24), "1 Münze");
    // what is not translated stays in the first language
    assert_eq!(shown(&mut app, 25), "English only");
    assert_eq!(shown(&mut app, 28), "Bergwerk");
    set(&mut app, "money", 3.0);
    assert_eq!(shown(&mut app, 24), "3 Münzen");

    app.world_mut().resource_mut::<Texts>().pseudo = true;
    app.update();
    assert!(shown(&mut app, 23).starts_with("Ládén"));
}

/// Lets every update take a tenth of a second.
fn steady(app: &mut App) {
    let step = Duration::from_millis(100);
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(step));
    app.update();
}

#[test]
fn a_gliding_number_follows_its_value() {
    let mut app = app("glide");
    steady(&mut app);
    // the first value is there at once
    set(&mut app, "score", 100.0);
    assert_eq!(shown(&mut app, 10), "100");
    set(&mut app, "score", 200.0);
    app.update();
    let between: f64 = shown(&mut app, 10).parse().unwrap();
    assert!(between > 100.0 && between < 200.0, "{between}");
    for _ in 0..12 {
        app.update();
    }
    assert_eq!(shown(&mut app, 10), "200");
}

#[test]
fn a_node_takes_its_colour_from_a_value() {
    let mut app = app("colour");
    let node = find(&mut app, 11).unwrap();
    let blue = Color::srgb(0.0, 0.0, 1.0);
    set(&mut app, "tint", blue);
    assert_eq!(app.world().get::<BackgroundColor>(node).unwrap().0, blue);
    // a text may name the colour
    set(&mut app, "tint", "#ff0000");
    let shown = app.world().get::<BackgroundColor>(node).unwrap().0;
    assert_eq!(shown.to_srgba().to_hex(), "#FF0000");
}

#[test]
fn an_image_shows_the_image_of_a_value() {
    let mut app = app("image");
    let node = find(&mut app, 13).unwrap();
    let icon = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::default());
    set(&mut app, "icon", icon.clone());
    assert_eq!(app.world().get::<ImageNode>(node).unwrap().image, icon);
}

#[test]
fn a_change_pops_the_node() {
    let mut app = app("pop");
    steady(&mut app);
    let node = find(&mut app, 12).unwrap();
    let scale = |app: &App| app.world().get::<UiTransform>(node).unwrap().scale.x;
    // the first value is no change
    set(&mut app, "money", 1.0);
    app.update();
    assert_eq!(scale(&app), 1.0);
    set(&mut app, "money", 2.0);
    app.update();
    assert!(scale(&app) > 1.0);
    for _ in 0..8 {
        app.update();
    }
    assert_eq!(scale(&app), 1.0);
    // while motion is off nothing moves
    app.insert_resource(UiMotionEnabled(false));
    set(&mut app, "money", 3.0);
    app.update();
    assert_eq!(scale(&app), 1.0);
}

/// The buttons of tabs and the nodes that hold their children.
fn tab_parts(app: &mut App, id: u32) -> (Vec<Entity>, Vec<Entity>) {
    let tabs = find(app, id).unwrap();
    let below: Vec<Entity> = app.world().get::<Children>(tabs).unwrap().iter().collect();
    let buttons = app
        .world()
        .get::<Children>(below[0])
        .unwrap()
        .iter()
        .collect();
    (buttons, below[1..].to_vec())
}

fn displayed(app: &App, entities: &[Entity]) -> Vec<bool> {
    (entities.iter())
        .map(|entity| app.world().get::<Node>(*entity).unwrap().display != Display::None)
        .collect()
}

#[test]
fn tabs_show_the_child_of_the_pressed_button() {
    let mut app = app("tabs");
    let (buttons, pages) = tab_parts(&mut app, 30);
    assert_eq!((buttons.len(), pages.len()), (2, 2));
    assert_eq!(displayed(&app, &pages), [true, false]);
    // the buttons are named after the children
    let label = app.world().get::<Children>(buttons[1]).unwrap()[0];
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "node 32");
    // and the children are in the nodes that are shown and hidden
    let inside = find(&mut app, 33).unwrap();
    let child = find(&mut app, 32).unwrap();
    assert_eq!(
        app.world().get::<ChildOf>(child).unwrap().parent(),
        pages[1]
    );
    assert_eq!(app.world().get::<ChildOf>(inside).unwrap().parent(), child);

    app.world_mut().resource_mut::<Sent>().0.clear();
    press(&mut app, buttons[1]);
    app.update();
    assert_eq!(displayed(&app, &pages), [false, true]);
    let sent = app.world().resource::<Sent>().0.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "tab");
    assert_eq!(sent[0].argument, "node 32");
    assert_eq!(sent[0].value, 1.0);
    // the active button is painted, the other is not
    let back = |app: &App, entity: Entity| app.world().get::<BackgroundColor>(entity).unwrap().0;
    assert_ne!(back(&app, buttons[1]), Color::NONE);
    assert_eq!(back(&app, buttons[0]), Color::NONE);
}

#[test]
fn tabs_follow_their_value() {
    let mut app = app("tabs_value");
    let (buttons, pages) = tab_parts(&mut app, 34);
    assert_eq!(displayed(&app, &pages), [true, false, false]);
    set(&mut app, "page", 2.0);
    app.update();
    assert_eq!(displayed(&app, &pages), [false, false, true]);
    // a press alone changes nothing, the game decides
    press(&mut app, buttons[0]);
    app.update();
    assert_eq!(displayed(&app, &pages), [false, false, true]);
    // what is past the last child is the last child
    set(&mut app, "page", 9.0);
    app.update();
    assert_eq!(displayed(&app, &pages), [false, false, true]);
    set(&mut app, "page", 1.0);
    app.update();
    assert_eq!(displayed(&app, &pages), [false, true, false]);
}

#[test]
fn a_field_takes_the_text_of_its_value() {
    use bevy::text::{EditableText, TextEdit, TextReadWriteMode};
    let mut app = app("field");
    let holder = find(&mut app, 38).unwrap();
    let mut fields = app
        .world_mut()
        .query_filtered::<Entity, With<EditableText>>();
    let field = fields.single(app.world()).unwrap();
    assert_eq!(app.world().get::<ChildOf>(field).unwrap().parent(), holder);
    assert_eq!(
        app.world()
            .get::<EditableText>(field)
            .unwrap()
            .max_characters,
        Some(12)
    );
    // what stands in it while it is empty
    let hints: Vec<Entity> = (app.world().get::<Children>(holder).unwrap().iter())
        .filter(|child| *child != field)
        .collect();
    assert_eq!(app.world().get::<Text>(hints[0]).unwrap().0, "your name");
    assert_eq!(displayed(&app, &hints), [true]);

    set(&mut app, "name", "Ada");
    app.update();
    let text = app.world().get::<EditableText>(field).unwrap();
    assert!(
        matches!(text.pending_edits.last(), Some(TextEdit::Insert(text)) if text.as_str() == "Ada")
    );
    assert_eq!(displayed(&app, &hints), [false]);

    // a field in a node that is disabled can only be read
    set(&mut app, "can", false);
    app.update();
    let mode = |app: &App| *app.world().get::<TextReadWriteMode>(field).unwrap();
    assert_eq!(mode(&app), TextReadWriteMode::ReadOnly);
    set(&mut app, "can", true);
    app.update();
    assert_eq!(mode(&app), TextReadWriteMode::Editable);
}
