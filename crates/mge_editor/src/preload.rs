//! Loads the project before the window of the editor opens.
//!
//! The editor starts without a window, waits for the assets of the open map
//! and draws the viewport into an image until every pipeline is compiled. The
//! launcher shows the progress, the window opens once nothing is left to do.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use bevy::{
    asset::{LoadState, RecursiveDependencyLoadState},
    camera::{ImageRenderTarget, RenderTarget},
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        gpu_readback::{ReadbackComplete, ReadbackOnce},
        render_resource::{PipelineCache, TextureFormat},
    },
    window::PrimaryWindow,
    winit::{UpdateMode, WinitSettings},
};
use mge_runtime::{
    MapReady, MgeMap,
    mipmaps::MipQueue,
    terrain::{TerrainLook, TerrainTiles},
};

use crate::{
    Editor,
    camera::{self, OrbitCamera, ViewportCamera},
    handoff::{self, Report},
    preview::Preview,
};

/// Size of the image the viewport is drawn into while there is no window.
const WARM_SIZE: UVec2 = UVec2::new(1280, 720);

/// Size of the picture of a template.
pub const SHOT_SIZE: UVec2 = UVec2::new(640, 400);
/// How far the camera of a picture looks down, in radians.
const SHOT_PITCH: f32 = -0.4;

/// Frames the scene has to stay settled before it counts as built.
const SETTLED_FRAMES: u32 = 6;

/// Drawn frames without a new pipeline after which the shaders count as compiled.
const STABLE_FRAMES: usize = 12;

/// Frames the window is drawn before the launcher closes.
const SHOWN_FRAMES: u32 = 3;

/// Time without progress after which the editor opens anyway.
const STALL: Duration = Duration::from_secs(60);

/// How far the camera moves back for the second look at the map.
const OVERVIEW: f32 = 4.0;

/// What happens once everything is loaded.
pub enum Finish {
    /// The window of the editor opens.
    OpenWindow(Box<Window>),
    /// The viewport is written to a file and the editor ends.
    Shoot(PathBuf),
}

enum Stage {
    Loading,
    Building {
        settled: u32,
    },
    /// Compiles what the usual view needs, then what an overview needs.
    Warming {
        overview: bool,
    },
    Opening {
        frames: u32,
    },
    Shooting,
}

/// Exists while the project is loaded in the background.
#[derive(Resource)]
pub struct Boot {
    stage: Stage,
    finish: Option<Finish>,
    target: Handle<Image>,
    map_ready: bool,
    progress: f32,
    label: String,
    /// When the progress last moved.
    moved: Instant,
    counts: PipelineCounts,
    /// Pipelines counted last and the drawn frame they were first seen in.
    seen: (usize, usize),
    /// View of the camera before it moved back.
    home: Option<OrbitCamera>,
}

#[derive(Default)]
struct Counts {
    total: AtomicUsize,
    waiting: AtomicUsize,
    frames: AtomicUsize,
}

/// Pipelines of the renderer, counted in the render world.
#[derive(Resource, Clone, Default)]
struct PipelineCounts(Arc<Counts>);

/// Update rate while there is no window that would drive the loop.
pub fn winit_settings() -> WinitSettings {
    let mode = UpdateMode::reactive(Duration::from_millis(4));
    WinitSettings {
        focused_mode: mode,
        unfocused_mode: mode,
    }
}

pub fn plugin(app: &mut App, finish: Finish) {
    let (size, format) = match &finish {
        // the format most surfaces have, so the same pipelines serve the window
        Finish::OpenWindow(_) => (WARM_SIZE, TextureFormat::Bgra8UnormSrgb),
        Finish::Shoot(_) => (SHOT_SIZE, TextureFormat::Rgba8UnormSrgb),
    };
    if matches!(finish, Finish::Shoot(_)) {
        // markers and outlines of the editor stay out of the picture
        app.add_systems(Startup, |mut store: ResMut<GizmoConfigStore>| {
            store.config_mut::<DefaultGizmoConfigGroup>().0.enabled = false;
        });
    }
    let mut image = Image::new_target_texture(size.x, size.y, format, None);
    // the picture is read back from the target
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let counts = PipelineCounts::default();
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render
            .insert_resource(counts.clone())
            .add_systems(Render, count_pipelines.in_set(RenderSystems::Cleanup));
    }
    app.insert_resource(Boot {
        stage: Stage::Loading,
        finish: Some(finish),
        target,
        map_ready: false,
        progress: 0.0,
        label: String::new(),
        moved: Instant::now(),
        counts,
        seen: (0, 0),
        home: None,
    })
    .add_systems(Update, drive.run_if(resource_exists::<Boot>))
    .add_observer(map_ready);
}

/// For an editor that opens its window right away: tells the launcher once
/// the window is drawn.
pub fn announce(app: &mut App) {
    app.add_systems(Update, |mut frames: Local<u32>| {
        *frames += 1;
        if *frames == SHOWN_FRAMES {
            handoff::emit(&Report::Shown);
        }
    });
}

fn count_pipelines(cache: Res<PipelineCache>, counts: Res<PipelineCounts>) {
    let counts = &counts.0;
    counts
        .total
        .store(cache.pipelines().count(), Ordering::Relaxed);
    counts
        .waiting
        .store(cache.waiting_pipelines().count(), Ordering::Relaxed);
    counts.frames.fetch_add(1, Ordering::Relaxed);
}

fn map_ready(ready: On<MapReady>, preview: Option<Res<Preview>>, boot: Option<ResMut<Boot>>) {
    if let (Some(preview), Some(mut boot)) = (preview, boot)
        && ready.entity == preview.root
    {
        boot.map_ready = true;
    }
}

impl Boot {
    fn report(&mut self, progress: f32, label: String) {
        let progress = progress.max(self.progress);
        if label == self.label && progress - self.progress < 0.004 {
            return;
        }
        self.progress = progress;
        self.label = label;
        self.moved = Instant::now();
        if matches!(self.finish, Some(Finish::OpenWindow(_))) {
            handoff::emit(&Report::Stage {
                progress,
                label: self.label.clone(),
            });
        }
    }

    /// Starts counting the pipelines of a new view.
    fn watch(&mut self) {
        let counts = &self.counts.0;
        self.seen = (
            counts.total.load(Ordering::Relaxed),
            counts.frames.load(Ordering::Relaxed),
        );
    }

    /// Share of the compiled pipelines, `None` once no new one shows up.
    fn compiling(&mut self) -> Option<(usize, usize)> {
        let counts = &self.counts.0;
        let total = counts.total.load(Ordering::Relaxed);
        let waiting = counts.waiting.load(Ordering::Relaxed);
        let frames = counts.frames.load(Ordering::Relaxed);
        if total != self.seen.0 || waiting > 0 {
            self.seen = (total, frames);
        }
        (frames.saturating_sub(self.seen.1) < STABLE_FRAMES)
            .then_some((total.saturating_sub(waiting), total))
    }
}

/// Loaded and total number of the assets the map references.
fn loaded(map: &MgeMap, server: &AssetServer) -> (usize, usize) {
    let mut done = 0;
    let mut total = 0;
    for id in map.deps.ids() {
        total += 1;
        // broken and hand made assets are not waited for, like the spawner does
        if server.is_loaded_with_dependencies(id)
            || matches!(server.get_load_state(id), None | Some(LoadState::Failed(_)))
            || matches!(
                server.recursive_dependency_load_state(id),
                RecursiveDependencyLoadState::Failed(_)
            )
        {
            done += 1;
        }
    }
    (done, total)
}

#[allow(clippy::too_many_arguments)]
fn drive(
    mut commands: Commands,
    mut boot: ResMut<Boot>,
    editor: Res<Editor>,
    preview: Option<Res<Preview>>,
    maps: Res<Assets<MgeMap>>,
    server: Res<AssetServer>,
    mips: Option<Res<MipQueue>>,
    looks: Query<&TerrainLook>,
    tiles: Query<&TerrainTiles>,
    mut cameras: Query<(Entity, &mut OrbitCamera, Option<&RenderTarget>), With<ViewportCamera>>,
    mut winit: ResMut<WinitSettings>,
    mut exit: MessageWriter<AppExit>,
) {
    let boot = &mut *boot;
    let offscreen = !matches!(boot.stage, Stage::Opening { .. });
    if offscreen {
        // the camera is spawned anew when the kind of the map changes
        for (camera, _, target) in &cameras {
            if target.is_none_or(|target| target.as_image().is_none()) {
                commands
                    .entity(camera)
                    .insert(RenderTarget::Image(ImageRenderTarget {
                        handle: boot.target.clone(),
                        scale_factor: 1.0,
                    }));
            }
        }
    }
    let (done, total) = preview
        .as_ref()
        .and_then(|preview| maps.get(&preview.handle))
        .map_or((0, 0), |map| loaded(map, &server));
    let stalled = boot.moved.elapsed() > STALL;
    let mut finished = false;
    match &mut boot.stage {
        Stage::Loading => {
            if boot.map_ready || stalled {
                boot.stage = Stage::Building { settled: 0 };
                boot.report(0.55, "Building scene".into());
            } else {
                let share = if total == 0 {
                    0.0
                } else {
                    done as f32 / total as f32
                };
                let label = if total == 0 {
                    "Loading assets".into()
                } else {
                    format!("Loading assets ({done} of {total})")
                };
                boot.report(0.15 + 0.4 * share, label);
            }
        }
        Stage::Building { settled } => {
            let busy = done < total
                || mips.as_ref().is_some_and(|mips| !mips.is_idle())
                || looks.iter().any(TerrainLook::is_building)
                || tiles.iter().any(TerrainTiles::is_building);
            *settled = if busy { 0 } else { *settled + 1 };
            if *settled >= SETTLED_FRAMES || stalled {
                if matches!(boot.finish, Some(Finish::Shoot(_))) {
                    let terrain = camera::terrain_view(&editor);
                    for (_, mut orbit, _) in &mut cameras {
                        if orbit.flat {
                            continue;
                        }
                        // low enough to have the sky in the picture
                        orbit.pitch = SHOT_PITCH;
                        // a picture of a terrain shows all of it
                        if let Some((focus, distance)) = terrain {
                            orbit.focus = focus;
                            orbit.distance = distance * 0.6;
                        } else {
                            // room for what stands in front of the middle
                            orbit.distance *= 1.35;
                        }
                    }
                }
                boot.stage = Stage::Warming { overview: false };
                boot.watch();
                boot.report(0.7, "Compiling shaders".into());
            }
        }
        Stage::Warming { overview } => {
            let overview = *overview;
            let (from, to) = if overview { (0.88, 0.97) } else { (0.7, 0.88) };
            match boot.compiling() {
                Some((compiled, pipelines)) if !stalled => {
                    let share = if pipelines == 0 {
                        0.0
                    } else {
                        compiled as f32 / pipelines as f32
                    };
                    boot.report(
                        from + (to - from) * share,
                        format!("Compiling shaders ({compiled} of {pipelines})"),
                    );
                }
                _ if !overview && !stalled => {
                    // what the camera does not see has not been compiled yet
                    for (_, mut orbit, _) in &mut cameras {
                        boot.home = Some(orbit.clone());
                        orbit.distance *= OVERVIEW;
                        if !orbit.flat {
                            orbit.pitch = -0.9;
                        }
                    }
                    boot.stage = Stage::Warming { overview: true };
                    boot.watch();
                }
                _ => finished = true,
            }
        }
        Stage::Opening { frames } => {
            *frames += 1;
            if *frames >= SHOWN_FRAMES {
                handoff::emit(&Report::Shown);
                commands.remove_resource::<Boot>();
            }
        }
        Stage::Shooting => {}
    }
    if !finished {
        return;
    }
    if let Some(home) = boot.home.take() {
        for (_, mut orbit, _) in &mut cameras {
            *orbit = home.clone();
        }
    }
    match boot.finish.take() {
        Some(Finish::OpenWindow(window)) => {
            boot.report(1.0, "Opening editor".into());
            handoff::emit(&Report::Ready);
            commands.spawn((*window, PrimaryWindow));
            camera::spawn_ui_camera(&mut commands);
            for (camera, ..) in &cameras {
                commands.entity(camera).insert(RenderTarget::default());
            }
            *winit = crate::winit_settings();
            boot.stage = Stage::Opening { frames: 0 };
        }
        Some(Finish::Shoot(file)) => {
            boot.stage = Stage::Shooting;
            commands
                .spawn(ReadbackOnce::texture(boot.target.clone()))
                .observe(
                    move |read: On<ReadbackComplete>, mut exit: MessageWriter<AppExit>| {
                        let saved = image::save_buffer(
                            &file,
                            &read.data,
                            SHOT_SIZE.x,
                            SHOT_SIZE.y,
                            image::ColorType::Rgba8,
                        );
                        exit.write(match saved {
                            Ok(()) => AppExit::Success,
                            Err(error) => {
                                eprintln!("could not write {}: {error}", file.display());
                                AppExit::error()
                            }
                        });
                    },
                );
        }
        None => {
            exit.write(AppExit::error());
        }
    }
}
