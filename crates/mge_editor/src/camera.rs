//! Viewport camera: orbit, pan and zoom around a focus point, flat for 2d maps.

use bevy::{
    camera::{CameraOutputMode, ScalingMode, Viewport, visibility::RenderLayers},
    dev_tools::infinite_grid::InfiniteGrid,
    gizmos::transform_gizmo::TransformGizmoCamera,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit},
    prelude::*,
    render::render_resource::BlendState,
    window::PrimaryWindow,
};
use bevy_egui::PrimaryEguiContext;
use mge_format::MapKind;

use crate::{preview::LiveIndex, state::Editor};

const ORBIT_SPEED: f32 = 0.005;
const ZOOM_SPEED: f32 = 0.12;
const MIN_DISTANCE: f32 = 0.05;

/// The camera rendering the map into the viewport tab.
#[derive(Component)]
pub struct ViewportCamera;

#[derive(Component)]
pub struct OrbitCamera {
    pub focus: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Distance to the focus, in 2d also the visible height.
    pub distance: f32,
    pub flat: bool,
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

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            focus: Vec3::ZERO,
            yaw: 0.7,
            pitch: -0.5,
            distance: 14.0,
            flat: false,
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, setup)
        .add_systems(Update, (match_map_kind, fit_viewport, orbit).chain())
        .add_systems(Update, keep_map_under_gizmo);
}

fn setup(mut commands: Commands) {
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
    commands.spawn(InfiniteGrid);
}

/// Swaps the viewport camera when the edited document changes between 2d and 3d.
fn match_map_kind(
    mut commands: Commands,
    editor: Res<Editor>,
    cameras: Query<Entity, With<ViewportCamera>>,
    mut grid: Single<&mut Visibility, With<InfiniteGrid>>,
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
                TransformGizmoCamera,
                OrbitCamera::default(),
            ));
            **grid = Visibility::Inherited;
        }
        MapKind::D2 => {
            commands.spawn((
                Camera2d,
                Projection::Orthographic(OrthographicProjection::default_2d()),
                ViewportCamera,
                TransformGizmoCamera,
                OrbitCamera::flat(),
            ));
            // the grid plane is seen edge on in 2d
            **grid = Visibility::Hidden;
        }
    }
}

/// Restricts the map camera to the viewport tab.
fn fit_viewport(
    editor: Res<Editor>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<ViewportCamera>>,
) {
    let Some(rect) = editor.viewport else {
        return;
    };
    let scale = window.scale_factor();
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
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    index: Res<LiveIndex>,
    targets: Query<&GlobalTransform, Without<ViewportCamera>>,
    mut camera: Single<(&mut OrbitCamera, &mut Transform, &mut Projection), With<ViewportCamera>>,
    mut dragging: Local<bool>,
) {
    let (orbit, transform, projection) = &mut *camera;
    let buttons = [MouseButton::Right, MouseButton::Middle];

    // a drag that started in the viewport keeps going outside of it
    if mouse.any_just_pressed(buttons) {
        *dragging = editor.viewport_hovered;
    }
    if !mouse.any_pressed(buttons) {
        *dragging = false;
    }

    if *dragging && motion.delta != Vec2::ZERO {
        let pan = mouse.pressed(MouseButton::Middle) || keys.pressed(KeyCode::ShiftLeft);
        if orbit.flat {
            // one pixel of mouse travel moves the map by one pixel
            let height = editor.viewport.map_or(1.0, |rect| rect.height().max(1.0));
            let speed = orbit.distance / height;
            orbit.focus += Vec3::new(-motion.delta.x, motion.delta.y, 0.0) * speed;
        } else if pan {
            let speed = orbit.distance * 0.0015;
            let offset = transform.right() * -motion.delta.x + transform.up() * motion.delta.y;
            orbit.focus += offset * speed;
        } else {
            orbit.yaw -= motion.delta.x * ORBIT_SPEED;
            orbit.pitch = (orbit.pitch - motion.delta.y * ORBIT_SPEED).clamp(-1.55, 1.55);
        }
    }

    if editor.viewport_hovered && scroll.delta.y != 0.0 {
        let steps = match scroll.unit {
            MouseScrollUnit::Line => scroll.delta.y,
            MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
        };
        orbit.distance = (orbit.distance * (1.0 - steps * ZOOM_SPEED)).max(MIN_DISTANCE);
    }

    if std::mem::take(&mut editor.focus_requested)
        && let Some(target) = editor
            .selection
            .and_then(|id| index.0.get(&id))
            .and_then(|entity| targets.get(*entity).ok())
    {
        orbit.focus = target.translation();
        orbit.distance = orbit.distance.min(8.0);
    }

    let rotation = Quat::from_euler(EulerRot::YXZ, orbit.yaw, orbit.pitch, 0.0);
    let target = Transform {
        translation: orbit.focus + rotation * Vec3::Z * orbit.distance,
        rotation,
        scale: Vec3::ONE,
    };
    if **transform != target {
        **transform = target;
    }
    if orbit.flat
        && let Projection::Orthographic(orthographic) = &mut **projection
    {
        let scaling_mode = ScalingMode::FixedVertical {
            viewport_height: orbit.distance,
        };
        if !matches!(orthographic.scaling_mode, ScalingMode::FixedVertical { viewport_height } if viewport_height == orbit.distance)
        {
            orthographic.scaling_mode = scaling_mode;
        }
    }
}

/// The overlay camera of the transform gizmo would clear the map away.
fn keep_map_under_gizmo(
    mut overlays: Query<&mut Camera, (Added<Camera3d>, Without<ViewportCamera>)>,
) {
    for mut camera in &mut overlays {
        camera.clear_color = ClearColorConfig::None;
    }
}
