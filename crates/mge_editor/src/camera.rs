//! Viewport camera: flies freely through 3d maps, pans and zooms flat over 2d maps.

use bevy::post_process::dof::DepthOfField;
use bevy::{
    camera::{CameraOutputMode, Hdr, ScalingMode, Viewport, visibility::RenderLayers},
    dev_tools::infinite_grid::InfiniteGrid,
    gizmos::transform_gizmo::{TransformGizmoCamera, TransformGizmoFocus},
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit},
    prelude::*,
    render::render_resource::BlendState,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use bevy_egui::PrimaryEguiContext;
use mge_format::MapKind;
use mge_runtime::{DofSettings, GraphicsCamera, ProbeCamera, SkyCamera};

use crate::keys::Command as Key;
use crate::{preview::LiveIndex, state::Editor, workspace::Workspace};

/// Layer of what only the editor draws, the gizmos and the grid: the
/// pictures the probes of a map take stay without them.
const EDITOR_LAYER: usize = 28;
/// Camera order bevy gives the overlay of the transform gizmo.
const GIZMO_ORDER: isize = 1;
/// Radians per pixel at a look sensitivity of one.
const ORBIT_SPEED: f32 = 0.005;
const ZOOM_SPEED: f32 = 0.12;
const MIN_DISTANCE: f32 = 0.05;
const MIN_FLY_SPEED: f32 = 0.5;
const MAX_FLY_SPEED: f32 = 2000.0;

/// The camera rendering the map into the viewport tab.
#[derive(Component)]
pub struct ViewportCamera;

#[derive(Component, Clone)]
pub struct OrbitCamera {
    pub focus: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Distance to the focus, in 2d also the visible height.
    pub distance: f32,
    pub flat: bool,
    /// Flying speed in world units per second.
    pub speed: f32,
}

impl OrbitCamera {
    fn flat() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            flat: true,
            ..default()
        }
    }
}

impl OrbitCamera {
    fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }

    /// Where the camera is.
    fn eye(&self) -> Vec3 {
        self.focus + self.rotation() * Vec3::Z * self.distance
    }
}

/// Wheel movement in notches.
pub fn wheel_steps(scroll: &AccumulatedMouseScroll) -> f32 {
    // some compositors turn shift and the wheel into sideways scrolling
    let delta = if scroll.delta.y != 0.0 {
        scroll.delta.y
    } else {
        scroll.delta.x
    };
    match scroll.unit {
        MouseScrollUnit::Line => delta,
        MouseScrollUnit::Pixel => delta / 40.0,
    }
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            focus: Vec3::ZERO,
            yaw: 0.7,
            pitch: -0.5,
            distance: 14.0,
            flat: false,
            speed: 20.0,
        }
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<crate::keys::LetterPlaces>()
        .add_systems(PreUpdate, crate::keys::learn_letter_places)
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (match_map_kind, fit_viewport, orbit, hold_pointer).chain(),
        )
        .add_systems(
            Update,
            (show_grid, measure, preview_dof, sky_effects, antialiasing),
        )
        .add_systems(Update, keep_map_under_gizmo)
        .add_systems(PostStartup, gizmos_for_the_editor)
        .add_systems(PostUpdate, cameras_of_the_editor)
        .add_systems(PostUpdate, rest_gizmo_camera);
}

fn setup(mut commands: Commands, boot: Option<Res<crate::preload::Boot>>) {
    // without a window yet the camera of the ui waits for it
    if boot.is_none() {
        spawn_ui_camera(&mut commands);
    }
    commands.spawn((InfiniteGrid, RenderLayers::layer(EDITOR_LAYER)));
}

/// Camera egui draws the editor with.
pub fn spawn_ui_camera(commands: &mut Commands) {
    // egui draws over the whole window on top of the map camera,
    // order 1 is taken by the overlay camera of the transform gizmo
    commands.spawn((
        PrimaryEguiContext,
        Camera2d,
        RenderLayers::none(),
        Camera {
            order: 2,
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
    ));
}

/// Swaps the viewport camera when the edited document changes between 2d and 3d.
fn match_map_kind(
    mut commands: Commands,
    editor: Res<Editor>,
    cameras: Query<Entity, With<ViewportCamera>>,
    mut current: Local<Option<MapKind>>,
) {
    let kind = editor.view_kind();
    if *current == Some(kind) {
        return;
    }
    *current = Some(kind);
    for camera in &cameras {
        commands.entity(camera).despawn();
    }
    match kind {
        MapKind::D3 => {
            commands.spawn((
                Camera3d::default(),
                ViewportCamera,
                // water reads how deep it is
                mge_runtime::water::WantsDepthPrepass,
                // other cameras bake and draw overlays, they do not hear
                mge_runtime::audio::AudioListener,
                GraphicsCamera,
                TransformGizmoCamera,
                OrbitCamera {
                    speed: editor.settings.fly_speed,
                    ..default()
                },
            ));
        }
        MapKind::D2 => {
            commands.spawn((
                Camera2d,
                Projection::Orthographic(OrthographicProjection::default_2d()),
                ViewportCamera,
                TransformGizmoCamera,
                OrbitCamera::flat(),
            ));
        }
    }
}

/// Hides the pointer and keeps it where it is while the camera is turned.
fn hold_pointer(
    editor: Res<Editor>,
    mut window: Single<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut held: Local<Option<Option<Vec2>>>,
) {
    let (window, options) = &mut *window;
    match (editor.looking, *held) {
        (true, None) => {
            *held = Some(window.cursor_position());
            options.visible = false;
            options.grab_mode = CursorGrabMode::Locked;
        }
        (false, Some(start)) => {
            *held = None;
            options.visible = true;
            options.grab_mode = CursorGrabMode::None;
            // wayland puts a locked pointer back by itself and refuses to be told
            if std::env::var_os("WAYLAND_DISPLAY").is_none() {
                window.set_cursor_position(start);
            }
        }
        _ => {}
    }
}

/// Averages the frame time over half a second for the viewport overlay.
fn measure(time: Res<Time<Real>>, mut editor: ResMut<Editor>, mut seen: Local<(f32, u32)>) {
    seen.0 += time.delta_secs();
    seen.1 += 1;
    if seen.0 >= 0.5 {
        let frame = seen.0 / seen.1 as f32;
        editor.frame_rate = (1.0 / frame, frame * 1000.0);
        *seen = (0.0, 0);
    }
}

/// The grid plane is seen edge on in 2d, so it only shows in 3d.
/// Blurs the viewport like the selected camera would.
fn preview_dof(
    mut commands: Commands,
    editor: Res<Editor>,
    settings: Res<DofSettings>,
    camera: Query<(Entity, Option<&DepthOfField>), (With<ViewportCamera>, With<Camera3d>)>,
) {
    let Ok((entity, current)) = camera.single() else {
        return;
    };
    let wanted = editor
        .selected_lens()
        .filter(|_| editor.preview_dof && !editor.staging())
        .and_then(|(_, dof)| mge_runtime::depth_of_field(&dof, &settings));
    match (wanted, current) {
        (Some(wanted), Some(current)) if same_lens(&wanted, current) => {}
        (Some(wanted), _) => {
            commands.entity(entity).insert(wanted);
        }
        (None, Some(_)) => {
            commands.entity(entity).remove::<DepthOfField>();
        }
        (None, None) => {}
    }
}

/// Lets the viewport take fog, hdr and bloom from the sky of the map.
#[allow(clippy::type_complexity)]
fn sky_effects(
    mut commands: Commands,
    editor: Res<Editor>,
    viewport: Query<(Entity, Has<SkyCamera>, Has<Hdr>), (With<ViewportCamera>, With<Camera3d>)>,
    overlays: Query<(Entity, &Camera, Has<Hdr>), (With<Camera3d>, Without<ViewportCamera>)>,
) {
    let Ok((entity, follows, hdr)) = viewport.single() else {
        return;
    };
    let wanted = editor.sky_effects && !editor.staging();
    if wanted && !follows {
        commands.entity(entity).insert(SkyCamera::default());
    } else if !wanted && follows {
        commands.entity(entity).remove::<SkyCamera>();
    }
    // the overlay of the transform gizmo shares the picture of the viewport
    // only while both draw in the same format
    for (overlay, camera, overlay_hdr) in &overlays {
        if camera.order != GIZMO_ORDER || overlay_hdr == hdr {
            continue;
        }
        match hdr {
            true => commands.entity(overlay).insert(Hdr),
            false => commands.entity(overlay).remove::<Hdr>(),
        };
    }
}

/// The viewport and the overlay of the transform gizmo draw into one
/// picture, so the overlay takes the samples per pixel of the viewport.
fn antialiasing(
    mut commands: Commands,
    viewport: Query<&Msaa, (With<ViewportCamera>, With<Camera3d>)>,
    overlays: Query<(Entity, &Camera, Option<&Msaa>), (With<Camera3d>, Without<ViewportCamera>)>,
) {
    let Ok(wanted) = viewport.single() else {
        return;
    };
    for (entity, camera, msaa) in &overlays {
        if camera.order == GIZMO_ORDER && msaa != Some(wanted) {
            commands.entity(entity).try_insert(*wanted);
        }
    }
}

fn same_lens(a: &DepthOfField, b: &DepthOfField) -> bool {
    a.mode == b.mode
        && a.focal_distance == b.focal_distance
        && a.sensor_height == b.sensor_height
        && a.aperture_f_stops == b.aperture_f_stops
        && a.max_circle_of_confusion_diameter == b.max_circle_of_confusion_diameter
        && a.max_depth == b.max_depth
}

fn show_grid(editor: Res<Editor>, mut grid: Single<&mut Visibility, With<InfiniteGrid>>) {
    let staged = editor.staging();
    let wanted = if editor.settings.show_grid && editor.view_kind() == MapKind::D3 && !staged {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    if **grid != wanted {
        **grid = wanted;
    }
}

/// Restricts the map camera to the viewport tab.
fn fit_viewport(
    editor: Res<Editor>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<ViewportCamera>>,
) {
    // a workspace without a viewport tab draws no map
    camera.is_active = editor.viewport.is_some();
    let Some(rect) = editor.viewport else {
        return;
    };
    let scale = editor.viewport_scale;
    let limit = window.physical_size().as_vec2();
    let min = (rect.min * scale).clamp(Vec2::ZERO, limit);
    let max = (rect.max * scale).clamp(Vec2::ZERO, limit);
    let size = (max - min).as_uvec2();
    if size.x == 0 || size.y == 0 {
        return;
    }
    let viewport = Viewport {
        physical_position: min.as_uvec2(),
        physical_size: size,
        ..default()
    };
    let unchanged = camera.viewport.as_ref().is_some_and(|current| {
        current.physical_position == viewport.physical_position
            && current.physical_size == viewport.physical_size
    });
    if !unchanged {
        camera.viewport = Some(viewport);
    }
}

fn orbit(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    places: Res<crate::keys::LetterPlaces>,
    time: Res<Time>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    index: Res<LiveIndex>,
    targets: Query<&GlobalTransform, Without<ViewportCamera>>,
    mut camera: Single<(&mut OrbitCamera, &mut Transform, &mut Projection), With<ViewportCamera>>,
    mut dragging: Local<bool>,
    mut parked: Local<Option<OrbitCamera>>,
) {
    let (orbit, transform, projection) = &mut *camera;
    // a stage turns around its model, the view of the map waits
    let staged = editor.staging();
    if staged && parked.is_none() {
        *parked = Some(orbit.clone());
        editor.focus_requested = true;
    } else if !staged
        && let Some(before) = parked.take()
        && !orbit.flat
        && !before.flat
    {
        **orbit = before;
    }
    let buttons = [MouseButton::Right, MouseButton::Middle];
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);

    // a drag that started in the viewport keeps going outside of it
    if mouse.any_just_pressed(buttons) {
        *dragging = editor.viewport_hovered;
    }
    if !mouse.any_pressed(buttons) {
        *dragging = false;
    }
    let looking = *dragging && mouse.pressed(MouseButton::Right);
    let turning = looking && !orbit.flat;
    if editor.looking != turning {
        editor.looking = turning;
    }
    let settings = editor.settings.clone();

    if *dragging && motion.delta != Vec2::ZERO {
        if orbit.flat {
            // one pixel of mouse travel moves the map by one pixel
            let height = editor.viewport.map_or(1.0, |rect| rect.height().max(1.0));
            let speed = orbit.distance / height;
            orbit.focus += Vec3::new(-motion.delta.x, motion.delta.y, 0.0) * speed;
        } else if mouse.pressed(MouseButton::Middle) {
            let speed = orbit.distance * 0.0015 * settings.pan_sensitivity;
            let offset = transform.right() * -motion.delta.x + transform.up() * motion.delta.y;
            orbit.focus += offset * speed;
        } else {
            // alt turns around the focus, otherwise the camera turns on the spot
            let eye = orbit.eye();
            let speed = ORBIT_SPEED * settings.look_sensitivity;
            let up = if settings.invert_y { -1.0 } else { 1.0 };
            orbit.yaw -= motion.delta.x * speed;
            orbit.pitch = (orbit.pitch - motion.delta.y * speed * up).clamp(-1.55, 1.55);
            if !alt && !staged {
                orbit.focus = eye - orbit.rotation() * Vec3::Z * orbit.distance;
            }
        }
    }

    // keys fly while the pointer is over the map, ctrl is left to shortcuts
    if editor.keyboard_free && !ctrl && !staged && (editor.viewport_hovered || looking) {
        let held = |command| editor.settings.keys.held(command, &keys, &places);
        let axis = |positive, negative| f32::from(held(positive)) - f32::from(held(negative));
        let side = axis(Key::FlyRight, Key::FlyLeft);
        let ahead = axis(Key::FlyForward, Key::FlyBack);
        let up = axis(Key::FlyUp, Key::FlyDown);
        let direction = if orbit.flat {
            Vec3::new(side, ahead + up, 0.0)
        } else {
            let rotation = orbit.rotation();
            rotation * Vec3::new(side, 0.0, -ahead) + Vec3::Y * up
        };
        if direction != Vec3::ZERO {
            let speed = if orbit.flat {
                orbit.distance
            } else {
                orbit.speed
            };
            let fast = if shift { settings.fast_factor } else { 1.0 };
            orbit.focus += direction.normalize() * speed * fast * time.delta_secs();
        }
    }

    // modifiers with the wheel belong to the brush
    let brush_wheel = editor.terraforming() && !looking && (ctrl || shift || alt);
    let steps = wheel_steps(&scroll) * settings.wheel_sensitivity;
    if steps != 0.0 && looking && !orbit.flat && !staged {
        orbit.speed = (orbit.speed * 1.2f32.powf(steps)).clamp(MIN_FLY_SPEED, MAX_FLY_SPEED);
        let fraction = (orbit.speed / MIN_FLY_SPEED).ln() / (MAX_FLY_SPEED / MIN_FLY_SPEED).ln();
        editor.show_hud("Fly speed", format!("{:.1}", orbit.speed), fraction);
    } else if steps != 0.0 && editor.viewport_hovered && !brush_wheel {
        if orbit.flat || staged {
            orbit.distance = (orbit.distance * (1.0 - steps * ZOOM_SPEED)).max(MIN_DISTANCE);
        } else {
            // moves along the view, faster with shift
            let fast = if shift { settings.fast_factor } else { 1.0 };
            let step = orbit.speed * 0.15 * fast * steps;
            let forward = orbit.rotation() * Vec3::NEG_Z;
            orbit.focus += forward * step;
        }
    }

    if std::mem::take(&mut editor.focus_requested) {
        if staged {
            let frame = match editor.workspace {
                Workspace::Lod => editor.lod.frame(),
                Workspace::Animation => editor.anim.frame(),
                Workspace::Vfx => editor.vfx.frame(),
                _ => editor.collider.frame(),
            };
            if let Some((center, size)) = frame {
                orbit.focus = center;
                orbit.distance = size * 1.3;
            }
        } else if editor.terraforming() {
            if let Some((focus, distance)) = terrain_view(&editor) {
                orbit.focus = focus;
                orbit.distance = distance;
                orbit.pitch = orbit.pitch.min(-0.35);
            }
        } else if let Some(target) = editor
            .selection
            .and_then(|id| index.0.get(&id))
            .and_then(|entity| targets.get(*entity).ok())
        {
            orbit.focus = target.translation();
            orbit.distance = orbit.distance.min(8.0);
        }
    }

    let target = Transform {
        translation: orbit.eye(),
        rotation: orbit.rotation(),
        scale: Vec3::ONE,
    };
    if **transform != target {
        **transform = target;
    }
    if editor.camera_position != target.translation {
        editor.camera_position = target.translation;
    }
    // only a projection that changed is worked out again
    let mut changed = false;
    if let Projection::Perspective(perspective) = projection.bypass_change_detection() {
        // the preview looks through the lens of the selected camera
        let lens = editor.selected_lens().filter(|_| editor.preview_dof);
        let fov = lens.map_or(settings.field_of_view.to_radians(), |(fov, _)| fov);
        if perspective.fov != fov {
            perspective.fov = fov;
            changed = true;
        }
    }
    if orbit.flat
        && let Projection::Orthographic(orthographic) = projection.bypass_change_detection()
    {
        let scaling_mode = ScalingMode::FixedVertical {
            viewport_height: orbit.distance,
        };
        if !matches!(orthographic.scaling_mode, ScalingMode::FixedVertical { viewport_height } if viewport_height == orbit.distance)
        {
            orthographic.scaling_mode = scaling_mode;
            changed = true;
        }
    }
    if changed {
        projection.set_changed();
    }
}

/// The overlay camera of the transform gizmo would clear the map away.
fn keep_map_under_gizmo(
    mut overlays: Query<
        &mut Camera,
        (
            Added<Camera3d>,
            Without<ViewportCamera>,
            Without<ProbeCamera>,
        ),
    >,
) {
    for mut camera in &mut overlays {
        camera.clear_color = ClearColorConfig::None;
    }
}

/// Gizmos are drawn by the cameras of the editor only.
fn gizmos_for_the_editor(mut store: ResMut<GizmoConfigStore>) {
    for (_, config, _) in store.iter_mut() {
        config.render_layers = RenderLayers::layer(EDITOR_LAYER);
    }
}

/// Every camera that sees the map sees what the editor draws over it,
/// but for those a probe takes its picture with.
fn cameras_of_the_editor(
    mut commands: Commands,
    cameras: Query<(Entity, Option<&RenderLayers>), (With<Camera>, Without<ProbeCamera>)>,
    kept: Query<Entity, (Added<Gizmo>, Without<RenderLayers>)>,
) {
    // lines that stay from frame to frame are gizmos as well
    for entity in &kept {
        commands
            .entity(entity)
            .try_insert(RenderLayers::layer(EDITOR_LAYER));
    }
    let (map, editor) = (RenderLayers::layer(0), RenderLayers::layer(EDITOR_LAYER));
    for (entity, layers) in &cameras {
        let layers = layers.cloned().unwrap_or_default();
        if layers.intersects(&map) && !layers.intersects(&editor) {
            commands
                .entity(entity)
                .try_insert(layers.with(EDITOR_LAYER));
        }
    }
}

/// The overlay camera of the transform gizmo is a whole view of its own,
/// only worth drawing while there is a gizmo in it.
fn rest_gizmo_camera(
    focused: Query<(), With<TransformGizmoFocus>>,
    mut overlays: Query<&mut Camera, (With<Camera3d>, Without<ViewportCamera>)>,
) {
    let shown = !focused.is_empty();
    for mut camera in &mut overlays {
        if camera.order == GIZMO_ORDER && camera.is_active != shown {
            camera.is_active = shown;
        }
    }
}

/// Point and distance that show the brush, or else the whole terrain.
pub(crate) fn terrain_view(editor: &Editor) -> Option<(Vec3, f32)> {
    let field = editor.field();
    if let Some(cursor) = editor.terraform.cursor {
        return Some((cursor, (editor.terraform.brush.radius * 5.0).max(12.0)));
    }
    let coords = field.coords();
    let min = coords.iter().copied().reduce(IVec2::min)?;
    let max = coords.iter().copied().reduce(IVec2::max)? + 1;
    let center = (min + max).as_vec2() * 0.5 * field.tile_size;
    let size = (max - min).max_element() as f32 * field.tile_size;
    let height = field.height_at(center).unwrap_or(0.0);
    Some((Vec3::new(center.x, height, center.y), size * 1.2))
}
