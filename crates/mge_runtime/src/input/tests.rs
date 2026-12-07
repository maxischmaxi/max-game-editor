use bevy::input::{
    gamepad::{GamepadAxis, GamepadButton},
    keyboard::KeyCode,
    mouse::MouseButton,
};
use bevy::prelude::*;

use super::*;

const DT: f32 = 0.1;

fn held(sources: &[Source]) -> Snapshot {
    Snapshot {
        down: sources.iter().copied().collect(),
        ..default()
    }
}

fn keys(keys: &[KeyCode]) -> Snapshot {
    held(&keys.iter().map(|key| Source::Key(*key)).collect::<Vec<_>>())
}

/// Jump, a walk axis and a move stick in the game, pause everywhere.
fn actions() -> Actions {
    let mut actions = Actions::default();
    actions.add(ActionDef::button(
        "jump",
        "Jump",
        GAME,
        vec![
            Binding::key(KeyCode::Space),
            Binding::pad(GamepadButton::South),
        ],
    ));
    actions.add(ActionDef::axis(
        "walk",
        "Walk",
        GAME,
        vec![Binding::keys(KeyCode::KeyA, KeyCode::KeyD)],
    ));
    actions.add(ActionDef::stick(
        "move",
        "Move",
        GAME,
        vec![Binding::wasd(), Binding::Stick(PadStick::Left)],
    ));
    actions.add(ActionDef::button(
        "pause",
        "Pause",
        ALWAYS,
        vec![Binding::key(KeyCode::KeyP)],
    ));
    actions.push_context(GAME);
    actions
}

fn step(actions: &mut Actions, snapshot: &Snapshot) {
    actions.step(snapshot, &Bindings::default(), DT, false);
}

#[test]
fn a_key_presses_its_action() {
    let mut actions = actions();
    step(&mut actions, &keys(&[KeyCode::Space]));
    assert!(actions.pressed("jump"));
    assert!(!actions.pressed("pause"));
    step(&mut actions, &held(&[Source::Pad(GamepadButton::South)]));
    assert!(actions.pressed("jump"), "the gamepad presses it as well");
    assert!(!actions.pressed("fly"), "unknown actions are up");
}

#[test]
fn just_pressed_lasts_one_frame() {
    let mut actions = actions();
    let space = keys(&[KeyCode::Space]);
    step(&mut actions, &space);
    assert!(actions.just_pressed("jump"));
    step(&mut actions, &space);
    assert!(actions.pressed("jump") && !actions.just_pressed("jump"));
    assert!((actions.held_for("jump") - 2.0 * DT).abs() < 1e-6);
    step(&mut actions, &keys(&[]));
    assert!(actions.just_released("jump"));
    assert_eq!(actions.held_for("jump"), 0.0);
    step(&mut actions, &keys(&[]));
    assert!(!actions.just_released("jump"));
}

#[test]
fn a_pair_makes_an_axis() {
    let mut actions = actions();
    step(&mut actions, &keys(&[KeyCode::KeyD]));
    assert_eq!(actions.axis("walk"), 1.0);
    step(&mut actions, &keys(&[KeyCode::KeyA]));
    assert_eq!(actions.axis("walk"), -1.0);
    step(&mut actions, &keys(&[KeyCode::KeyA, KeyCode::KeyD]));
    assert_eq!(actions.axis("walk"), 0.0);
}

#[test]
fn a_cross_is_not_faster_diagonally() {
    let mut actions = actions();
    step(&mut actions, &keys(&[KeyCode::KeyW, KeyCode::KeyD]));
    let moved = actions.stick("move");
    assert!((moved.length() - 1.0).abs() < 1e-5);
    assert!(moved.x > 0.0 && moved.y > 0.0);

    // the stick takes over when the keys rest
    let mut tilted = Snapshot::default();
    tilted.sticks[0] = Vec2::new(0.0, -0.8);
    step(&mut actions, &tilted);
    assert_eq!(actions.stick("move"), Vec2::new(0.0, -0.8));
}

#[test]
fn deadzones_rescale() {
    assert_eq!(deadzone(Vec2::new(0.1, 0.0), 0.15), Vec2::ZERO);
    assert_eq!(deadzone(Vec2::new(1.0, 0.0), 0.15), Vec2::X);
    let half = deadzone(Vec2::new(0.0, 0.575), 0.15);
    assert!((half.y - 0.5).abs() < 1e-5);
    assert_eq!(deadzone(Vec2::new(3.0, 0.0), 0.15), Vec2::X);
}

#[test]
fn overrides_replace_defaults() {
    let mut actions = actions();
    let mut bindings = Bindings::default();
    (bindings.overrides).insert("jump".to_owned(), vec![Binding::key(KeyCode::KeyJ)]);
    actions.adopt(&bindings.overrides);
    step(&mut actions, &keys(&[KeyCode::Space]));
    assert!(!actions.pressed("jump"));
    step(&mut actions, &keys(&[KeyCode::KeyJ]));
    assert!(actions.pressed("jump"));
    assert_eq!(actions.text("jump").as_deref(), Some("J"));

    bindings.reset(Some("jump"));
    actions.adopt(&bindings.overrides);
    step(&mut actions, &keys(&[KeyCode::Space]));
    assert!(actions.pressed("jump"));
}

#[test]
fn actions_outside_the_context_are_up() {
    let mut actions = actions();
    actions.push_context(MENU);
    assert_eq!(actions.context(), MENU);
    step(&mut actions, &keys(&[KeyCode::Space, KeyCode::KeyP]));
    assert!(!actions.pressed("jump"));
    assert!(actions.pressed("pause"), "always is live in every context");
    actions.pop_context();
    assert_eq!(actions.context(), GAME);
}

#[test]
fn leaving_a_context_does_not_release() {
    let mut actions = actions();
    let space = keys(&[KeyCode::Space]);
    step(&mut actions, &space);
    actions.push_context(MENU);
    step(&mut actions, &space);
    assert!(!actions.pressed("jump"));
    assert!(!actions.just_released("jump"));

    // still held when the game comes back: no new press either
    actions.pop_context();
    step(&mut actions, &space);
    assert!(!actions.pressed("jump") && !actions.just_pressed("jump"));
    step(&mut actions, &keys(&[]));
    step(&mut actions, &space);
    assert!(actions.just_pressed("jump"));
}

#[test]
fn consume_hides_the_press() {
    let mut actions = actions();
    let space = keys(&[KeyCode::Space]);
    step(&mut actions, &space);
    actions.consume("jump");
    assert!(!actions.pressed("jump") && !actions.just_pressed("jump"));
    step(&mut actions, &space);
    assert!(!actions.pressed("jump"), "stays hidden while held");
    step(&mut actions, &keys(&[]));
    assert!(!actions.just_released("jump"));
}

/// Runs a rebind until it ends: nothing held, then `snapshot`.
fn rebind(
    actions: &mut Actions,
    bindings: &mut Bindings,
    action: &str,
    slot: usize,
    snapshot: &Snapshot,
) -> RebindDone {
    let mut rebind = Rebind::default();
    rebind.start(action, slot);
    assert_eq!(rebind.active(), Some((action, slot)));
    let first = rebind.step(actions, bindings, &keys(&[]));
    first.unwrap_or_else(|| {
        (rebind.step(actions, bindings, snapshot)).expect("the rebind took nothing")
    })
}

#[test]
fn rebinding_takes_the_next_source() {
    let (mut actions, mut bindings) = (actions(), Bindings::default());

    // what is still held from the click that started it does not count
    let mut listening = Rebind::default();
    listening.start("jump", 0);
    let click = held(&[Source::Mouse(MouseButton::Left)]);
    assert_eq!(listening.step(&mut actions, &mut bindings, &click), None);
    assert_eq!(
        listening.step(&mut actions, &mut bindings, &keys(&[])),
        None
    );
    // a stick that only rests off centre is not meant
    let mut nudged = held(&[Source::PadAxis(GamepadAxis::LeftStickX, Sign::Positive)]);
    (nudged.amounts).insert(
        Source::PadAxis(GamepadAxis::LeftStickX, Sign::Positive),
        0.6,
    );
    assert_eq!(listening.step(&mut actions, &mut bindings, &nudged), None);
    let done = listening.step(&mut actions, &mut bindings, &keys(&[KeyCode::KeyJ]));
    assert_eq!(
        done,
        Some(RebindDone::Bound {
            action: "jump".to_owned(),
            replaced: None
        })
    );
    assert_eq!(listening.active(), None);
    assert_eq!(
        actions.bindings("jump"),
        [
            Binding::key(KeyCode::KeyJ),
            Binding::pad(GamepadButton::South)
        ]
    );

    // the key that was bound does not jump right away
    step(&mut actions, &keys(&[KeyCode::KeyJ]));
    assert!(!actions.pressed("jump"));
    step(&mut actions, &keys(&[]));
    step(&mut actions, &keys(&[KeyCode::KeyJ]));
    assert!(actions.just_pressed("jump"));

    // parts of an axis and of a cross
    let d = keys(&[KeyCode::ArrowRight]);
    rebind(&mut actions, &mut bindings, "walk", 1, &d);
    assert_eq!(
        actions.bindings("walk"),
        [Binding::Pair {
            negative: Source::Key(KeyCode::KeyA),
            positive: Source::Key(KeyCode::ArrowRight)
        }]
    );
    rebind(
        &mut actions,
        &mut bindings,
        "move",
        2,
        &keys(&[KeyCode::KeyQ]),
    );
    let Binding::Cross { left, .. } = actions.bindings("move")[0] else {
        panic!("the cross is gone");
    };
    assert_eq!(left, Source::Key(KeyCode::KeyQ));
}

#[test]
fn rebinding_steals_from_the_same_context_only() {
    let (mut actions, mut bindings) = (actions(), Bindings::default());
    actions.add(ActionDef::button(
        "use",
        "Use",
        GAME,
        vec![Binding::key(KeyCode::KeyE)],
    ));
    actions.add(ActionDef::button(
        "close",
        "Close",
        MENU,
        vec![Binding::key(KeyCode::KeyE)],
    ));
    let done = rebind(
        &mut actions,
        &mut bindings,
        "jump",
        0,
        &keys(&[KeyCode::KeyE]),
    );
    assert_eq!(
        done,
        RebindDone::Bound {
            action: "jump".to_owned(),
            replaced: Some("use".to_owned())
        }
    );
    assert!(actions.bindings("use").is_empty());
    assert_eq!(actions.bindings("close"), [Binding::key(KeyCode::KeyE)]);

    // an action that is live everywhere loses its key too
    let done = rebind(
        &mut actions,
        &mut bindings,
        "jump",
        0,
        &keys(&[KeyCode::KeyP]),
    );
    assert_eq!(
        done,
        RebindDone::Bound {
            action: "jump".to_owned(),
            replaced: Some("pause".to_owned())
        }
    );
    // but never one that is fixed
    rebind(
        &mut actions,
        &mut bindings,
        "jump",
        0,
        &keys(&[KeyCode::Enter]),
    );
    assert!(
        actions
            .bindings(UI_ACCEPT)
            .contains(&Binding::key(KeyCode::Enter))
    );
}

#[test]
fn escape_cancels_rebinding() {
    let (mut actions, mut bindings) = (actions(), Bindings::default());
    let escape = keys(&[KeyCode::Escape]);
    let done = rebind(&mut actions, &mut bindings, "jump", 0, &escape);
    assert_eq!(done, RebindDone::Cancelled);
    assert!(bindings.overrides.is_empty());
    // the escape that cancelled does not close the menu
    step(&mut actions, &escape);
    assert!(!actions.pressed(UI_BACK));

    let mut listening = Rebind::default();
    listening.start("jump", 0);
    listening.cancel();
    let done = listening.step(&mut actions, &mut bindings, &keys(&[]));
    assert_eq!(done, Some(RebindDone::Cancelled));
}

#[test]
fn fixed_actions_cannot_be_rebound() {
    let (mut actions, mut bindings) = (actions(), Bindings::default());
    let done = rebind(
        &mut actions,
        &mut bindings,
        UI_ACCEPT,
        0,
        &keys(&[KeyCode::KeyJ]),
    );
    assert_eq!(done, RebindDone::Cancelled);
    let done = rebind(
        &mut actions,
        &mut bindings,
        "fly",
        0,
        &keys(&[KeyCode::KeyJ]),
    );
    assert_eq!(done, RebindDone::Cancelled);
    assert!(bindings.overrides.is_empty());
}

#[test]
fn mouse_motion_does_not_switch_the_device() {
    let mut actions = actions();
    assert_eq!(actions.device(), Device::KeyboardMouse);
    step(&mut actions, &held(&[Source::Pad(GamepadButton::South)]));
    assert_eq!(actions.device(), Device::Gamepad);
    assert_eq!(actions.text("jump").as_deref(), Some("A"));
    assert_eq!(actions.glyph("jump").as_deref(), Some("pad_south"));

    let moved = Snapshot {
        mouse: Vec2::new(30.0, 4.0),
        ..default()
    };
    step(&mut actions, &moved);
    assert_eq!(actions.device(), Device::Gamepad);

    let mut tilted = Snapshot::default();
    tilted.sticks[1] = Vec2::new(0.3, 0.0);
    step(&mut actions, &held(&[Source::Mouse(MouseButton::Left)]));
    assert_eq!(actions.device(), Device::KeyboardMouse);
    step(&mut actions, &tilted);
    assert_eq!(actions.device(), Device::KeyboardMouse, "a resting stick");
    assert_eq!(actions.text("jump").as_deref(), Some("Space"));
    assert_eq!(actions.glyph("jump").as_deref(), Some("key_space"));
}

#[test]
fn glyph_names_are_stable() {
    let names = [
        (Source::Key(KeyCode::KeyW), "key_w"),
        (Source::Key(KeyCode::Digit1), "key_1"),
        (Source::Key(KeyCode::Space), "key_space"),
        (Source::Key(KeyCode::ShiftLeft), "key_shift_left"),
        (Source::Key(KeyCode::ArrowUp), "key_arrow_up"),
        (Source::Mouse(MouseButton::Left), "mouse_left"),
        (Source::Mouse(MouseButton::Middle), "mouse_middle"),
        (Source::Pad(GamepadButton::South), "pad_south"),
        (Source::Pad(GamepadButton::LeftTrigger), "pad_l1"),
        (Source::Pad(GamepadButton::RightTrigger2), "pad_r2"),
        (Source::Pad(GamepadButton::Start), "pad_start"),
        (Source::Pad(GamepadButton::Select), "pad_select"),
        (Source::Pad(GamepadButton::DPadUp), "pad_dpad_up"),
        (
            Source::PadAxis(GamepadAxis::LeftStickX, Sign::Positive),
            "pad_stick_left",
        ),
        (
            Source::PadAxis(GamepadAxis::RightStickY, Sign::Negative),
            "pad_stick_right",
        ),
    ];
    for (source, name) in names {
        assert_eq!(glyph_of(source), name);
    }
    assert_eq!(text_of(Source::Key(KeyCode::KeyW)), "W");
    assert_eq!(text_of(Source::Key(KeyCode::ShiftLeft)), "Shift Left");
    assert_eq!(text_of(Source::Mouse(MouseButton::Left)), "Left Mouse");
    assert_eq!(text_of(Source::Pad(GamepadButton::South)), "A");
}

#[test]
fn bindings_round_trip() {
    let folder = std::env::temp_dir().join(format!("mge_bindings_{}", std::process::id()));
    let file = folder.join("deep/bindings.ron");
    assert_eq!(Bindings::load_or_default(&file), Bindings::default());

    let mut bindings = Bindings {
        pad_deadzone: 0.2,
        invert_y: true,
        ..default()
    };
    bindings.overrides.insert(
        "jump".to_owned(),
        vec![
            Binding::key(KeyCode::KeyJ),
            Binding::pad(GamepadButton::East),
            Binding::Press(Source::WheelUp),
        ],
    );
    bindings.overrides.insert(
        "move".to_owned(),
        vec![
            Binding::arrows(),
            Binding::Stick(PadStick::Right),
            Binding::MouseMotion { scale: 0.5 },
            Binding::Pair {
                negative: Source::PadAxis(GamepadAxis::LeftStickX, Sign::Negative),
                positive: Source::PadAxis(GamepadAxis::LeftStickX, Sign::Positive),
            },
        ],
    );
    bindings.save(&file).unwrap();
    assert_eq!(Bindings::load_or_default(&file), bindings);

    // a broken file gives the defaults instead of a crash
    std::fs::write(&file, "(overrides: 12").unwrap();
    assert_eq!(Bindings::load_or_default(&file), Bindings::default());
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn the_plugin_reads_the_keyboard() {
    let mut app = App::new();
    app.add_plugins((bevy::time::TimePlugin, bevy::input::InputPlugin));
    plugin(&mut app);
    app.add_action(ActionDef::button(
        "jump",
        "Jump",
        GAME,
        vec![Binding::key(KeyCode::Space)],
    ));
    app.world_mut().resource_mut::<Actions>().push_context(GAME);
    app.update();
    (app.world_mut().resource_mut::<ButtonInput<KeyCode>>()).press(KeyCode::Space);
    app.update();
    assert!(app.world().resource::<Actions>().just_pressed("jump"));
}
