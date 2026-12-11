//! Measures frame times of a running app and writes them to a file.
//!
//! Started from the command line, see [`BenchConfig::from_args`]. One run
//! measures one set of toggles and appends one json line, compare runs with
//! different toggles to see what each part costs.

use bevy::platform::time::Instant;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::diagnostic::{DiagnosticsStore, EntityCountDiagnosticsPlugin};
use bevy::prelude::*;
use bevy::render::diagnostic::RenderDiagnosticsPlugin;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::window::{PresentMode, PrimaryWindow};

use crate::components::MapReady;
use crate::lod::LodSettings;
use crate::sky::material::SkyDome;
use crate::sky::{SkyConfig, SkySystems, TimeOfDay};
use crate::terrain::sync::{TerrainScatter, TerrainSurface};
use crate::water::Sea;
use crate::{AmbientOcclusion, AntiAliasing, DrawCalls, GraphicsPreset, GraphicsSettings};

/// Seconds to wait for a map before measuring without one.
const MAP_TIMEOUT: f32 = 30.0;
/// Frames between the screenshot and the exit.
const SHOT_FRAMES: u32 = 30;
/// Seconds above which a frame before the measurement counts as a hitch.
const HITCH: f32 = 1.0 / 60.0;
/// Hitches that are listed in the result.
const HITCHES: usize = 12;

/// Where the camera looks from, as an orbit around a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BenchView {
    pub focus: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl BenchView {
    pub fn transform(&self) -> Transform {
        let rotation = Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0);
        Transform::from_translation(self.focus + rotation * Vec3::Z * self.distance)
            .with_rotation(rotation)
    }

    /// The view on its way `distance` metres forth and back along where it
    /// looks, `share` of the way done. Runs see the same places in the same
    /// frames, however fast they are.
    pub fn flown(self, distance: f32, share: f32) -> Self {
        let out = distance * 0.5 * (1.0 - (2.0 * share.clamp(0.0, 1.0) - 1.0).abs());
        let forward = Quat::from_rotation_y(self.yaw) * Vec3::NEG_Z;
        Self {
            focus: self.focus + forward * out,
            ..self
        }
    }
}

/// Where the camera of a run is in this frame, the app puts its camera there.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct BenchCamera(pub Option<BenchView>);

#[derive(Resource, Debug, Clone)]
pub struct BenchConfig {
    /// File the result is appended to, one json object per line.
    pub out: PathBuf,
    /// Name of the run in the result.
    pub label: String,
    /// What the app is, `editor` or `example`.
    pub host: String,
    /// Parts that are switched off or changed for this run.
    pub toggles: Vec<String>,
    /// Frames that are measured.
    pub frames: usize,
    /// Seconds the scene gets to load and compile shaders before that.
    pub settle: f32,
    /// Hour the clock is set to once the map is there.
    pub hour: Option<f32>,
    pub view: Option<BenchView>,
    /// Metres the view travels forth and back while frames are measured.
    pub fly: f32,
    pub vsync: bool,
    /// Size of the window in pixels, a tiling compositor decides it otherwise.
    pub size: Option<UVec2>,
    /// Picture of the last frame, to see that a run showed what it should.
    pub screenshot: Option<PathBuf>,
}

fn vec3(text: &str) -> Option<Vec3> {
    let mut parts = text.split(',').map(|part| part.trim().parse::<f32>());
    let v = Vec3::new(
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    );
    parts.next().is_none().then_some(v)
}

impl BenchConfig {
    /// Reads `--bench <file>` and the options that go with it:
    /// `--label <name>`, `--toggles a,b`, `--frames <n>`, `--settle <seconds>`,
    /// `--hour <h>`, `--focus x,y,z`, `--yaw <deg>`, `--pitch <deg>`,
    /// `--distance <d>`, `--fly <metres>`, `--vsync`, `--size <w>x<h>`,
    /// `--screenshot <file>`.
    pub fn from_args(args: &[String], host: &str) -> Option<Self> {
        let value = |name: &str| {
            args.iter()
                .position(|arg| arg == name)
                .and_then(|index| args.get(index + 1))
        };
        let number = |name: &str| value(name).and_then(|text| text.parse::<f32>().ok());
        let out = PathBuf::from(value("--bench")?);
        let toggles: Vec<String> = value("--toggles")
            .map(|text| {
                text.split(',')
                    .map(str::trim)
                    .filter(|toggle| !toggle.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let view = value("--focus")
            .and_then(|text| vec3(text))
            .map(|focus| BenchView {
                focus,
                yaw: number("--yaw").unwrap_or(0.0).to_radians(),
                pitch: number("--pitch").unwrap_or(-20.0).to_radians(),
                distance: number("--distance").unwrap_or(20.0),
            });
        Some(Self {
            out,
            label: value("--label")
                .cloned()
                .unwrap_or_else(|| match toggles.is_empty() {
                    true => "baseline".into(),
                    false => toggles.join("+"),
                }),
            host: host.into(),
            toggles,
            frames: number("--frames").map_or(2000, |frames| frames.max(1.0) as usize),
            settle: number("--settle").unwrap_or(6.0),
            hour: number("--hour"),
            view,
            fly: number("--fly").unwrap_or(0.0),
            vsync: args.iter().any(|arg| arg == "--vsync"),
            size: value("--size").and_then(|text| {
                let (width, height) = text.split_once('x')?;
                Some(UVec2::new(width.parse().ok()?, height.parse().ok()?))
            }),
            screenshot: value("--screenshot").map(PathBuf::from),
        })
    }

    /// The window of a run. One that cannot be resized is left floating by
    /// tiling compositors, so every run renders the same number of pixels.
    pub fn window(&self, mut window: Window) -> Window {
        // an app id of their own, so a compositor rule can place the runs
        window.name = Some("mge-bench".into());
        if let Some(size) = self.size {
            let (width, height) = (size.x as f32, size.y as f32);
            window.resolution =
                bevy::window::WindowResolution::new(size.x, size.y).with_scale_factor_override(1.0);
            window.resize_constraints = bevy::window::WindowResizeConstraints {
                min_width: width,
                min_height: height,
                max_width: width,
                max_height: height,
            };
            window.resizable = false;
        }
        window
    }

    pub fn has(&self, toggle: &str) -> bool {
        self.toggles.iter().any(|other| other == toggle)
    }
}

/// Toggles that set the [`GraphicsSettings`] of a run: `preset=<low|medium|
/// high|ultra>`, `aa=<off|fxaa|msaa2|msaa4|msaa8|taa>`, `ao=<off|low|medium|
/// high|ultra>`, `cascades=<n>`, `shadow_distance=<m>`, `shadow_map=<px>`,
/// `local_shadows=<n>`, `anisotropy=<n>`, `direct` and `indirect`. A preset comes first.
pub fn graphics_toggles(config: &BenchConfig, settings: &mut GraphicsSettings) {
    let toggles = || {
        config
            .toggles
            .iter()
            .map(|toggle| toggle.split_once('=').unwrap_or((toggle, "")))
    };
    for (name, value) in toggles() {
        let preset = match (name, value) {
            ("preset", "low") => GraphicsPreset::Low,
            ("preset", "medium") => GraphicsPreset::Medium,
            ("preset", "high") => GraphicsPreset::High,
            ("preset", "ultra") => GraphicsPreset::Ultra,
            _ => continue,
        };
        settings.apply_preset(preset);
    }
    for (name, value) in toggles() {
        let shadows = &mut settings.shadows;
        match name {
            "cascades" => shadows.cascades = value.parse().unwrap_or(4),
            "shadow_distance" => shadows.distance = value.parse().unwrap_or(150.0),
            "shadow_map" => shadows.map_size = value.parse().unwrap_or(2048),
            "local_shadows" => shadows.local_lights = value.parse().ok(),
            "anisotropy" => settings.textures.anisotropy = value.parse().unwrap_or(16),
            "direct" => settings.direct_drawing = DrawCalls::Direct,
            "indirect" => settings.direct_drawing = DrawCalls::Indirect,
            "occlusion" => settings.direct_drawing = DrawCalls::Culled,
            "aa" => {
                settings.anti_aliasing = match value {
                    "off" => AntiAliasing::Off,
                    "fxaa" => AntiAliasing::Fxaa,
                    "msaa2" => AntiAliasing::Msaa2,
                    "msaa8" => AntiAliasing::Msaa8,
                    "taa" => AntiAliasing::Taa,
                    _ => AntiAliasing::Msaa4,
                }
            }
            "ao" => {
                settings.effects.ambient_occlusion = match value {
                    "low" => AmbientOcclusion::Low,
                    "medium" => AmbientOcclusion::Medium,
                    "high" => AmbientOcclusion::High,
                    "ultra" => AmbientOcclusion::Ultra,
                    _ => AmbientOcclusion::Off,
                }
            }
            "no_sky_light" => settings.effects.environment_light = false,
            "no_auto_exposure" => settings.effects.auto_exposure = false,
            "no_volumetric_fog" => settings.effects.volumetric_fog = false,
            "no_probes" => settings.effects.reflection_probes = false,
            "no_volumes" => settings.effects.light_volumes = false,
            "no_live_volumes" => settings.effects.live_light = 0,
            "no_cover" => settings.effects.ground_cover = 0.0,
            "ssr" => {
                settings.effects.screen_reflections = true;
                settings.anti_aliasing = AntiAliasing::Taa;
            }
            _ => {}
        }
    }
}

#[derive(Default)]
enum Stage {
    #[default]
    Loading,
    Settling(f32),
    Measuring,
    Leaving(u32),
}

#[derive(Resource, Default)]
struct Bench {
    stage: Stage,
    waited: f32,
    map_ready: bool,
    /// Seconds each measured frame took.
    frames: Vec<f32>,
    /// Seconds the main schedule took of each of them.
    main: Vec<f32>,
    began: Option<Instant>,
    /// When the run was set up.
    started: Option<Instant>,
    /// Seconds from there to the first frame and to the map.
    first_frame: Option<f32>,
    loaded: Option<f32>,
    /// Longest frame before the measurement and the slow ones, as the second
    /// they ended at and their length.
    slowest: f32,
    slow: usize,
    hitches: Vec<(f32, f32)>,
}

/// Runs a benchmark and closes the app, add it after `MgePlugin`.
pub struct BenchPlugin(pub BenchConfig);

impl Plugin for BenchPlugin {
    fn build(&self, app: &mut App) {
        let config = self.0.clone();
        if !app.is_plugin_added::<EntityCountDiagnosticsPlugin>() {
            app.add_plugins(EntityCountDiagnosticsPlugin::default());
        }
        if !config.has("no_render_diag") && !app.is_plugin_added::<RenderDiagnosticsPlugin>() {
            app.add_plugins(RenderDiagnosticsPlugin);
        }
        {
            let mut sky = app.world_mut().resource_mut::<SkyConfig>();
            sky.enabled &= !config.has("no_sky");
            sky.cameras.bloom &= !config.has("no_bloom");
            sky.cameras.hdr &= !config.has("no_hdr");
            sky.cameras.fog &= !config.has("no_fog");
            sky.cameras.tonemapping &= !config.has("no_tonemapping");
        }
        if config.has("no_lod") {
            app.world_mut().resource_mut::<LodSettings>().enabled = false;
        }
        if config.has("particle_meshes") {
            app.insert_resource(crate::particles::ParticleDrawing { buffers: false });
        }
        // `spawn_budget=<ms>` spreads the entities of a map over frames
        let budget = (config.toggles.iter())
            .find_map(|toggle| toggle.strip_prefix("spawn_budget=")?.parse::<f64>().ok());
        if let Some(budget) = budget {
            app.world_mut()
                .resource_mut::<crate::MgeSettings>()
                .spawn_budget = Some(std::time::Duration::from_secs_f64(budget / 1000.0));
        }
        // toggles like `cascades=2`, see `graphics_toggles`
        if let Some(mut settings) = app.world_mut().get_resource_mut::<GraphicsSettings>() {
            let mut wanted = settings.clone();
            graphics_toggles(&config, &mut wanted);
            if *settings != wanted {
                *settings = wanted;
            }
        }
        app.insert_resource(config)
            .insert_resource(Bench {
                started: Some(Instant::now()),
                ..default()
            })
            .init_resource::<BenchCamera>()
            .add_observer(map_ready)
            .add_systems(First, begin)
            .add_systems(PostUpdate, (enforce.after(SkySystems::Apply), hide))
            .add_systems(Last, measure);
    }
}

fn map_ready(
    _ready: On<MapReady>,
    config: Res<BenchConfig>,
    mut bench: ResMut<Bench>,
    mut clock: ResMut<TimeOfDay>,
) {
    bench.map_ready = true;
    // a map that is spawned again reports once more, the first time counts
    if bench.loaded.is_none() {
        bench.loaded = bench.started.map(|started| started.elapsed().as_secs_f32());
    }
    if let Some(hour) = config.hour {
        clock.hour = hour.rem_euclid(24.0);
    }
}

fn begin(mut bench: ResMut<Bench>, config: Res<BenchConfig>, mut camera: ResMut<BenchCamera>) {
    bench.began = Some(Instant::now());
    if bench.first_frame.is_none() {
        bench.first_frame = bench.started.map(|started| started.elapsed().as_secs_f32());
    }
    let share = match bench.stage {
        Stage::Measuring => bench.frames.len() as f32 / config.frames as f32,
        _ => 0.0,
    };
    let view = config.view.map(|view| view.flown(config.fly, share));
    if camera.0 != view {
        camera.0 = view;
    }
}

/// `no_terrain`, `no_scatter`, `no_kind=<n>` and `no_sea` hide a part of the
/// world, to see what it costs. `depth_prepass` gives the cameras one.
#[allow(clippy::type_complexity)]
fn hide(
    mut commands: Commands,
    config: Res<BenchConfig>,
    mut parts: Query<
        (
            &mut Visibility,
            Has<TerrainSurface>,
            Option<&TerrainScatter>,
        ),
        Or<(With<TerrainSurface>, With<TerrainScatter>, With<Sea>)>,
    >,
    cameras: Query<Entity, (With<Camera3d>, Without<DepthPrepass>)>,
) {
    if config.has("depth_prepass") {
        for camera in &cameras {
            commands.entity(camera).insert(DepthPrepass);
        }
    }
    let (terrain, scatter, sea) = (
        config.has("no_terrain"),
        config.has("no_scatter"),
        config.has("no_sea"),
    );
    let kinds: Vec<u16> = (config.toggles.iter())
        .filter_map(|toggle| toggle.strip_prefix("no_kind=")?.parse().ok())
        .collect();
    if !(terrain || scatter || sea || !kinds.is_empty()) {
        return;
    }
    for (mut visibility, is_terrain, holder) in &mut parts {
        let wanted = match (is_terrain, holder) {
            (true, _) if terrain => Visibility::Hidden,
            (_, Some(holder)) if scatter || kinds.contains(&holder.kind) => Visibility::Hidden,
            // the tile above is hidden, its objects are not
            (_, Some(_)) if terrain => Visibility::Visible,
            (false, None) if sea => Visibility::Hidden,
            _ => continue,
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
    }
}

/// Holds the toggles of the run against everything that sets them back.
#[allow(clippy::type_complexity)]
fn enforce(
    mut commands: Commands,
    config: Res<BenchConfig>,
    mut clock: ResMut<TimeOfDay>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    mut suns: Query<&mut DirectionalLight>,
    mut spots: Query<&mut SpotLight>,
    mut points: Query<&mut PointLight>,
    cameras: Query<(Entity, Option<&Msaa>), With<Camera3d>>,
    mut domes: Query<&mut Visibility, With<SkyDome>>,
) {
    let mode = match config.vsync {
        true => PresentMode::AutoVsync,
        false => PresentMode::AutoNoVsync,
    };
    if window.present_mode != mode {
        window.present_mode = mode;
    }
    if config.has("clock_paused") && !clock.paused {
        clock.paused = true;
    }
    let all = config.has("no_shadows");
    if all || config.has("no_sun_shadows") {
        for mut light in suns.iter_mut().filter(|light| light.shadow_maps_enabled) {
            light.shadow_maps_enabled = false;
        }
    }
    if all || config.has("no_spot_shadows") {
        for mut light in spots.iter_mut().filter(|light| light.shadow_maps_enabled) {
            light.shadow_maps_enabled = false;
        }
        for mut light in points.iter_mut().filter(|light| light.shadow_maps_enabled) {
            light.shadow_maps_enabled = false;
        }
    }
    let msaa = if config.has("msaa_off") {
        Some(Msaa::Off)
    } else if config.has("msaa_2") {
        Some(Msaa::Sample2)
    } else {
        None
    };
    if let Some(msaa) = msaa {
        for (entity, current) in &cameras {
            if current != Some(&msaa) {
                commands.entity(entity).try_insert(msaa);
            }
        }
    }
    if config.has("no_sky_dome") {
        for mut visibility in domes.iter_mut().filter(|v| **v != Visibility::Hidden) {
            *visibility = Visibility::Hidden;
        }
    }
}

fn measure(
    mut commands: Commands,
    time: Res<Time<Real>>,
    config: Res<BenchConfig>,
    diagnostics: Res<DiagnosticsStore>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut bench: ResMut<Bench>,
    mut exit: MessageWriter<AppExit>,
) {
    let delta = time.delta_secs();
    bench.waited += delta;
    if matches!(bench.stage, Stage::Loading | Stage::Settling(_)) {
        bench.slowest = bench.slowest.max(delta);
        if delta > HITCH {
            bench.slow += 1;
            let at = bench.waited;
            bench.hitches.push((at, delta));
        }
    }
    match bench.stage {
        Stage::Loading => {
            if bench.map_ready || bench.waited > MAP_TIMEOUT {
                bench.stage = Stage::Settling(config.settle);
            }
        }
        Stage::Settling(left) => {
            bench.stage = match left - delta {
                left if left > 0.0 => Stage::Settling(left),
                _ => Stage::Measuring,
            };
        }
        Stage::Measuring => {
            let main = bench
                .began
                .map_or(0.0, |began| began.elapsed().as_secs_f32());
            bench.frames.push(delta);
            bench.main.push(main);
            if bench.frames.len() >= config.frames {
                let line = report(&config, &bench, &diagnostics, window.physical_size());
                match write(&config.out, &line) {
                    Ok(()) => println!("{line}"),
                    Err(error) => eprintln!("could not write {}: {error}", config.out.display()),
                }
                if let Some(path) = &config.screenshot {
                    commands
                        .spawn(Screenshot::primary_window())
                        .observe(save_to_disk(path.clone()));
                }
                bench.stage = Stage::Leaving(SHOT_FRAMES);
            }
        }
        Stage::Leaving(0) => {
            exit.write(AppExit::Success);
        }
        Stage::Leaving(left) => bench.stage = Stage::Leaving(left - 1),
    }
}

fn write(path: &PathBuf, line: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")
}

/// Megabytes of memory the process holds and the most it ever held.
fn memory() -> (f32, f32) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<f32>().ok())
            .map_or(0.0, |kilobytes| kilobytes / 1024.0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// Value below which the given share of the sorted values lies.
fn percentile(sorted: &[f32], share: f32) -> f32 {
    let index = ((sorted.len() - 1) as f32 * share).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn report(
    config: &BenchConfig,
    bench: &Bench,
    diagnostics: &DiagnosticsStore,
    size: UVec2,
) -> String {
    let ms = |seconds: f32| seconds * 1000.0;
    let mut sorted = bench.frames.clone();
    sorted.sort_by(f32::total_cmp);
    let count = sorted.len() as f32;
    let average = sorted.iter().sum::<f32>() / count;
    let main = bench.main.iter().sum::<f32>() / count;
    let mut main_sorted = bench.main.clone();
    main_sorted.sort_by(f32::total_cmp);
    // the slowest hundredth of the frames
    let slow = &sorted[sorted.len() - (sorted.len() / 100).max(1)..];
    let low = slow.iter().sum::<f32>() / slow.len() as f32;

    let mut line = String::from("{");
    let _ = write!(
        line,
        "\"label\":{:?},\"host\":{:?},\"toggles\":{:?},\"profile\":{:?},\"map_ready\":{},",
        config.label,
        config.host,
        config.toggles.join(","),
        match cfg!(debug_assertions) {
            true => "debug",
            false => "release",
        },
        bench.map_ready,
    );
    let _ = write!(
        line,
        "\"width\":{},\"height\":{},\"vsync\":{},\"frames\":{},",
        size.x,
        size.y,
        config.vsync,
        sorted.len(),
    );
    let _ = write!(
        line,
        "\"fps\":{:.1},\"fps_low\":{:.1},\"ms\":{:.3},\"p50\":{:.3},\"p90\":{:.3},\"p99\":{:.3},\"max\":{:.3},\"main_ms\":{:.3},",
        1.0 / average,
        1.0 / low,
        ms(average),
        ms(percentile(&sorted, 0.5)),
        ms(percentile(&sorted, 0.9)),
        ms(percentile(&sorted, 0.99)),
        ms(sorted[sorted.len() - 1]),
        ms(main),
    );
    let _ = write!(
        line,
        "\"main_p50\":{:.3},\"main_p99\":{:.3},\"main_max\":{:.3},\"fly\":{},\"threads\":{},",
        ms(percentile(&main_sorted, 0.5)),
        ms(percentile(&main_sorted, 0.99)),
        ms(main_sorted[main_sorted.len() - 1]),
        config.fly,
        std::thread::available_parallelism().map_or(0, |threads| threads.get()),
    );
    // the longest hitches before the measurement, as second and milliseconds
    let mut hitches = bench.hitches.clone();
    hitches.sort_by(|a, b| b.1.total_cmp(&a.1));
    hitches.truncate(HITCHES);
    hitches.sort_by(|a, b| a.0.total_cmp(&b.0));
    let hitches: Vec<String> = hitches
        .iter()
        .map(|(at, frame)| format!("[{at:.2},{:.1}]", ms(*frame)))
        .collect();
    let _ = write!(
        line,
        "\"first_frame_ms\":{:.0},\"load_ms\":{:.0},\"load_max_ms\":{:.1},\"load_slow\":{},\"load_hitches\":[{}],",
        ms(bench.first_frame.unwrap_or(0.0)),
        ms(bench.loaded.unwrap_or(0.0)),
        ms(bench.slowest),
        bench.slow,
        hitches.join(","),
    );
    let (rss, peak) = memory();
    let _ = write!(line, "\"rss_mb\":{rss:.0},\"rss_peak_mb\":{peak:.0},");
    // frames far above the usual one, as index and milliseconds
    let limit = percentile(&sorted, 0.5) * 3.0;
    let spikes: Vec<String> = bench
        .frames
        .iter()
        .zip(&bench.main)
        .enumerate()
        .filter(|(_, (frame, _))| **frame > limit)
        .take(60)
        .map(|(index, (frame, main))| format!("[{index},{:.1},{:.1}]", ms(*frame), ms(*main)))
        .collect();
    let _ = write!(line, "\"spikes\":[{}],", spikes.join(","));
    let mut cpu = 0.0;
    let mut gpu = 0.0;
    let mut passes = String::new();
    let mut others = String::new();
    for diagnostic in diagnostics.iter() {
        let Some(value) = diagnostic.average() else {
            continue;
        };
        let path = diagnostic.path().as_str();
        let Some(pass) = path.strip_prefix("render/") else {
            let _ = write!(others, "{path:?}:{value:.3},");
            continue;
        };
        // nested spans are part of their parents already
        let top = pass.matches('/').count() == 1;
        if top && pass.ends_with("/elapsed_cpu") {
            cpu += value;
        } else if top && pass.ends_with("/elapsed_gpu") {
            gpu += value;
        }
        if pass.ends_with("/elapsed_cpu") || pass.ends_with("/elapsed_gpu") {
            let _ = write!(passes, "{pass:?}:{value:.3},");
        }
    }
    let _ = write!(
        line,
        "\"pass_cpu_ms\":{cpu:.3},\"pass_gpu_ms\":{gpu:.3},\"passes\":{{{}}},\"diagnostics\":{{{}}}}}",
        passes.trim_end_matches(','),
        others.trim_end_matches(','),
    );
    line
}
