//! Lets the editor rest while nothing on screen moves.

use std::time::Duration;

use bevy::{
    input::{
        keyboard::KeyboardInput,
        mouse::{MouseButtonInput, MouseMotion, MouseWheel},
    },
    prelude::*,
    window::{CursorMoved, PrimaryWindow},
    winit::{UpdateMode, WinitSettings},
};
use mge_runtime::{
    mipmaps::MipQueue,
    terrain::{TerrainLook, TerrainTiles},
};

use crate::{jobs, state::Editor, workspace::Workspace};

/// How long the editor keeps its full rate after the last thing that moved.
const GRACE: Duration = Duration::from_secs(2);
/// Time between two looks for work while it rests.
const REST: Duration = Duration::from_millis(100);

/// Whether the editor rests, and since when nothing moved.
#[derive(Resource, Default)]
pub struct Pace {
    /// Real time of the last thing that moved.
    last: Duration,
    pub resting: bool,
    /// Rests without the focus as well, a bench measures in the background.
    pub unfocused: bool,
    entities: u32,
    images: usize,
    meshes: usize,
}

#[derive(bevy::ecs::system::SystemParam)]
struct Inputs<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
    typed: MessageReader<'w, 's, KeyboardInput>,
    clicked: MessageReader<'w, 's, MouseButtonInput>,
    moved: MessageReader<'w, 's, CursorMoved>,
    motion: MessageReader<'w, 's, MouseMotion>,
    wheel: MessageReader<'w, 's, MouseWheel>,
}

impl Inputs<'_, '_> {
    fn any(&mut self) -> bool {
        // every reader has to be emptied, so no `||` that stops early
        let messages = [
            self.typed.read().count(),
            self.clicked.read().count(),
            self.moved.read().count(),
            self.motion.read().count(),
            self.wheel.read().count(),
        ];
        messages.iter().any(|count| *count > 0)
            || self.keys.get_pressed().next().is_some()
            || self.buttons.get_pressed().next().is_some()
    }
}

/// Work that goes on without any input.
#[derive(bevy::ecs::system::SystemParam)]
struct Work<'w, 's> {
    editor: Res<'w, Editor>,
    mips: Option<Res<'w, MipQueue>>,
    images: Res<'w, Assets<Image>>,
    meshes: Res<'w, Assets<Mesh>>,
    looks: Query<'w, 's, &'static TerrainLook>,
    tiles: Query<'w, 's, &'static TerrainTiles>,
    entities: &'w bevy::ecs::entity::Entities,
}

#[allow(clippy::needless_pass_by_value)]
fn pace(
    time: Res<Time<Real>>,
    mut clock: ResMut<Time<Virtual>>,
    mut winit: ResMut<WinitSettings>,
    mut pace: ResMut<Pace>,
    mut inputs: Inputs,
    work: Work,
    windows: Query<(), With<PrimaryWindow>>,
) {
    // without a window the project is still being loaded
    if windows.is_empty() {
        pace.last = time.elapsed();
        return;
    }
    let editor = &work.editor;
    let counts = (work.entities.len(), work.images.len(), work.meshes.len());
    let grew = counts != (pace.entities, pace.images, pace.meshes);
    (pace.entities, pace.images, pace.meshes) = counts;
    // the ui writes to the editor every frame, so its change says nothing;
    // what an edit changes without input still shows at the resting rate
    let moving = inputs.any()
        || grew
        || editor.sky_playing
        || editor.anim.playing
        || editor.workspace == Workspace::Vfx
        || jobs::working()
        || work.mips.as_ref().is_some_and(|mips| !mips.is_idle())
        || work.looks.iter().any(TerrainLook::is_building)
        || work.tiles.iter().any(TerrainTiles::is_building);
    if moving {
        pace.last = time.elapsed();
    }
    let resting = time.elapsed().saturating_sub(pace.last) > GRACE;
    if resting == pace.resting {
        return;
    }
    pace.resting = resting;
    let mode = if resting {
        // water, wind and effects stand still instead of stuttering along
        clock.pause();
        UpdateMode::reactive(REST)
    } else {
        clock.unpause();
        UpdateMode::Continuous
    };
    winit.focused_mode = mode;
    if pace.unfocused {
        winit.unfocused_mode = mode;
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Pace>().add_systems(Last, pace);
}
