//! A tiny clicker: the hud and the menu come from `.ui` documents, the
//! game only sets values and reads actions. Escape or start opens the
//! menu, tab or select the screen that rebinds, a gamepad moves through
//! both.
//!
//! ```text
//! cargo run -p mge_runtime --example ui --features ui
//! ```

use bevy::prelude::*;
use mge_runtime::prelude::*;

/// What can be bought: name, first cost, coins per second.
const GENERATORS: [(&str, f64, f64); 3] = [
    ("Shovel", 10.0, 1.0),
    ("Drill", 150.0, 12.0),
    ("Excavator", 4000.0, 180.0),
];

const MENU: &str = "menu";
const CONTROLS: &str = "controls";

#[derive(Resource)]
struct Game {
    money: Big,
    owned: [u64; 3],
    auto: bool,
    speed: f32,
    progress: f32,
}

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(AssetPlugin {
                file_path: concat!(env!("CARGO_MANIFEST_DIR"), "/examples/data").into(),
                ..default()
            }),
            MgePlugin::default(),
        ))
        .insert_resource(Game {
            money: Big::ZERO,
            owned: [0; 3],
            auto: false,
            speed: 1.0,
            progress: 0.0,
        })
        .add_action(ActionDef::button(
            MENU,
            "Menu",
            mge_runtime::input::GAME,
            vec![
                Binding::key(KeyCode::Escape),
                Binding::pad(GamepadButton::Start),
            ],
        ))
        .add_action(ActionDef::button(
            CONTROLS,
            "Controls",
            mge_runtime::input::ALWAYS,
            vec![
                Binding::key(KeyCode::Tab),
                Binding::pad(GamepadButton::Select),
            ],
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, (act, earn, menu, show).chain())
        .add_systems(Update, (publish_bindings, handle_rebind_actions))
        .run();
}

fn setup(mut commands: Commands, mut ui: Ui) {
    commands.spawn(Camera3d::default());
    // a path instead of a name, there is no world that lists the interfaces
    ui.show("hud.ui.ron");
}

fn cost(index: usize, owned: u64) -> Big {
    let growth = Growth::Exponential {
        base: Big::from(GENERATORS[index].1),
        rate: 1.15,
    };
    growth.at(owned)
}

fn rate(game: &Game) -> f64 {
    let each = GENERATORS.iter().zip(game.owned);
    each.map(|((.., rate), owned)| rate * owned as f64).sum()
}

fn act(
    mut actions: MessageReader<UiAction>,
    mut game: ResMut<Game>,
    mut ui: Ui,
    mut exit: MessageWriter<AppExit>,
) {
    for action in actions.read() {
        match action.name.as_str() {
            "click" => {
                game.money += Big::from(1.0);
                ui.float_text("+1", Vec3::new(0.0, 0.0, -5.0), Color::WHITE);
            }
            "buy" => {
                let named = |(name, ..): &(&str, f64, f64)| *name == action.argument;
                let Some(index) = GENERATORS.iter().position(named) else {
                    continue;
                };
                let cost = cost(index, game.owned[index]);
                if game.money >= cost {
                    game.money -= cost;
                    game.owned[index] += 1;
                }
            }
            // sliders and toggles show what the game stores
            "auto" => game.auto = action.value > 0.5,
            "speed" => game.speed = action.value,
            "resume" => ui.pop(),
            "quit" => {
                exit.write(AppExit::Success);
            }
            _ => {}
        }
    }
}

fn earn(mut game: ResMut<Game>, time: Res<Time>, blocked: Res<UiBlocksGame>) {
    if blocked.0 {
        return;
    }
    let passed = time.delta_secs() * game.speed;
    let earned = rate(&game) * passed as f64;
    game.money += Big::from(earned);
    if game.auto {
        game.progress += passed;
        if game.progress >= 1.0 {
            game.progress -= 1.0;
            game.money += Big::from(1.0);
        }
    }
}

/// Opens the screens. Back closes them, the runtime does that.
fn menu(actions: Res<Actions>, mut ui: Ui) {
    if actions.just_pressed(MENU) {
        ui.push("menu.ui.ron");
    }
    if actions.just_pressed(CONTROLS) && ui.top() != Some("bindings.ui.ron") {
        ui.push("bindings.ui.ron");
    }
}

fn show(game: Res<Game>, time: Res<Time>, mut values: ResMut<UiValues>) {
    values.set("money", game.money);
    values.set("rate", rate(&game) * game.speed as f64);
    values.set("time", time.elapsed_secs().floor());
    values.set("click", 1.0);
    values.set("auto", game.auto);
    values.set("speed", game.speed);
    values.set("progress", game.progress);
    values.set("rich", game.money >= Big::from(1000.0));
    let items = GENERATORS
        .iter()
        .enumerate()
        .map(|(index, (name, _, rate))| {
            let cost = cost(index, game.owned[index]);
            UiItem::new(*name)
                .with("name", *name)
                .with("count", game.owned[index])
                .with("production", *rate)
                .with("affordable", game.money >= cost)
                .with("cost", cost)
        });
    values.set_list("generators", items.collect());
}
