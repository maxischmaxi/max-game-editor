//! Paths in the viewport: drawing them and moving their points.

use bevy::{
    gizmos::transform_gizmo::{TransformGizmoFocus, TransformGizmoState, TransformGizmoSystems},
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings},
    prelude::*,
    window::PrimaryWindow,
};
use mge_format::{ComponentDef, EntityId, PathDef};
use mge_runtime::{
    MgeEntity,
    spline::{Path, PathsRunning},
};

use crate::{
    camera::ViewportCamera,
    hit::{ray_polyline, ray_sphere},
    preview::{GizmoProxy, LiveIndex},
    state::Editor,
};

/// What the bottom of the viewport says while points are edited.
pub const HINT: &str = "click point: select · drag: move · Shift+drag: on the ground · click line: insert · Ctrl+click: append · Del: remove · Esc: done";

/// Pixels a click may be off a line.
const LINE_REACH: f32 = 6.0;
/// Pixels a click may be off a point.
const POINT_REACH: f32 = 9.0;
/// Radius of a drawn point, in pixels.
const POINT_SIZE: f32 = 5.0;
/// Metres between the arrows on a path.
const ARROW_EVERY: f32 = 2.0;
const CLICK_SLOP: f32 = 4.0;

/// The path whose points the viewport edits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathEdit {
    pub entity: EntityId,
    pub selected: Option<usize>,
}

/// The path of an entity.
pub fn path_of(entity: &mge_format::EntityDef) -> Option<&PathDef> {
    entity
        .components
        .iter()
        .find_map(|component| match component {
            ComponentDef::Path(path) => Some(path),
            _ => None,
        })
}

/// Where a new point at `distance` belongs among the points of a path.
pub fn slot(path: &Path, distance: f32) -> usize {
    let count = path.points().len();
    let before =
        (0..count).filter(|point| path.point_distance(*point).is_some_and(|at| at <= distance));
    let last = if path.closed() {
        count
    } else {
        count.saturating_sub(1)
    };
    before.count().clamp(1.min(last), last)
}

/// The point a path gets when one is added to its end.
pub fn next_point(def: &PathDef) -> Vec3 {
    match def.points.as_slice() {
        [.., before, last] if before != last => *last + (*last - *before),
        [.., last] => *last + Vec3::X * 2.0,
        [] => Vec3::ZERO,
    }
}

impl Editor {
    /// Whether clicks in the viewport move the points of a path.
    pub fn editing_path(&self) -> bool {
        self.path_edit.is_some()
    }

    /// Starts editing the points of the selected path, or stops.
    pub fn toggle_path_edit(&mut self) {
        let selected = self
            .selection
            .filter(|id| self.entity(*id).and_then(path_of).is_some());
        self.path_edit = match (self.path_edit, selected) {
            (None, Some(entity)) => Some(PathEdit {
                entity,
                selected: None,
            }),
            _ => None,
        };
    }

    /// Gives an entity another path, as one step.
    pub fn set_path(&mut self, id: EntityId, def: PathDef) {
        let Some(mut after) = self.entity(id).cloned() else {
            return;
        };
        for component in &mut after.components {
            if let ComponentDef::Path(path) = component {
                *path = def;
                break;
            }
        }
        self.set_entity(after, false);
    }

    /// The path that is edited.
    fn edited_path(&self) -> Option<(PathEdit, PathDef)> {
        let edit = self.path_edit?;
        Some((edit, self.entity(edit.entity).and_then(path_of)?.clone()))
    }

    /// Removes the selected point, two always stay.
    pub fn remove_path_point(&mut self) {
        let Some((edit, mut def)) = self.edited_path() else {
            return;
        };
        if let Some(point) = edit.selected
            && def.remove(point)
        {
            self.set_path(edit.entity, def);
            self.path_edit = Some(PathEdit {
                selected: Some(point.saturating_sub(1)),
                ..edit
            });
        }
    }

    /// Puts a point into the edited path and selects it.
    pub fn insert_path_point(&mut self, index: usize, point: Vec3) {
        let Some((edit, mut def)) = self.edited_path() else {
            return;
        };
        let index = def.insert(index, point);
        self.set_path(edit.entity, def);
        self.path_edit = Some(PathEdit {
            selected: Some(index),
            ..edit
        });
    }
}

/// Stands in for the selected point so the gizmo can move it.
#[derive(Component)]
struct PointGrip;

/// Lines of the selected path.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct ThickGizmos;

pub fn plugin(app: &mut App) {
    app.init_gizmo_group::<ThickGizmos>()
        .add_systems(Startup, |mut store: ResMut<GizmoConfigStore>| {
            store.config_mut::<ThickGizmos>().0.line.width = 4.0;
        })
        .add_systems(Update, (leave, run, edit, hold_grip, draw).chain())
        .add_systems(PostUpdate, drag_grip.after(TransformGizmoSystems));
}

/// Ends the point editing when its path is no longer the selection.
fn leave(mut editor: ResMut<Editor>) {
    let Some(edit) = editor.path_edit else {
        return;
    };
    let points = (editor.entity(edit.entity).and_then(path_of)).map(|path| path.points.len());
    let here = editor.selection == Some(edit.entity) && !editor.staging() && !editor.terraforming();
    match points.filter(|_| here) {
        None => editor.path_edit = None,
        // an undo may have taken the point away
        Some(points) if edit.selected.is_some_and(|point| point >= points) => {
            editor.path_edit = Some(PathEdit {
                selected: None,
                ..edit
            });
        }
        Some(_) => {}
    }
}

/// Followers only move while the toolbar lets them.
fn run(editor: Res<Editor>, mut running: ResMut<PathsRunning>) {
    let wanted = editor.animate_paths && !editor.staging();
    if running.0 != wanted {
        running.0 = wanted;
    }
}

/// How large a pixel is in the world, by the distance along a ray.
fn pixel_size(
    camera: &Camera,
    transform: &GlobalTransform,
    ray: Ray3d,
) -> impl Fn(f32) -> f32 + use<> {
    let at = |distance: f32| {
        let point = ray.get_point(distance);
        let here = camera.world_to_viewport(transform, point).ok()?;
        let beside = camera
            .world_to_viewport(transform, point + *transform.right())
            .ok()?;
        Some(1.0 / here.distance(beside).max(1e-6))
    };
    // it grows evenly with the distance, or not at all without perspective
    let (near, far) = (at(1.0).unwrap_or(0.002), at(2.0).unwrap_or(0.004));
    move |distance: f32| (near + (far - near) * (distance - 1.0)).max(0.0)
}

/// Distance along the ray to the line of a path a click would take.
pub fn line_hit(
    ray: Ray3d,
    camera: &Camera,
    camera_transform: &GlobalTransform,
    path: &Path,
    place: &GlobalTransform,
) -> Option<(f32, usize, f32)> {
    let pixel = pixel_size(camera, camera_transform, ray);
    let line: Vec<Vec3> = path
        .samples()
        .iter()
        .map(|sample| place.transform_point(sample.position))
        .collect();
    ray_polyline(ray, &line, |distance| pixel(distance) * LINE_REACH)
}

/// A press in the viewport that has not been let go yet.
struct Held {
    at: Vec2,
    /// The point under it, with what it is moved to once it is dragged.
    point: Option<(usize, Option<PathDef>)>,
}

/// Clicks and drags while the points of a path are edited.
fn edit(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    gizmo: Res<TransformGizmoState>,
    index: Res<LiveIndex>,
    overlay: Query<
        (),
        Or<(
            With<crate::nav::NavOverlay>,
            With<mge_runtime::decal::DecalQuad>,
            With<mge_runtime::terrain::CoverMesh>,
        )>,
    >,
    mut paths: Query<(&mut Path, &GlobalTransform)>,
    mut ray_cast: MeshRayCast,
    mut held: Local<Option<Held>>,
) {
    let Some((edit, def)) = editor.edited_path() else {
        *held = None;
        return;
    };
    let live = index.0.get(&edit.entity).copied();
    let (Some(cursor), Some(Ok((mut path, place)))) = (
        window.cursor_position(),
        live.map(|live| paths.get_mut(live)),
    ) else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
    let pixel = pixel_size(camera, camera_transform, ray);
    let world = |point: Vec3| place.transform_point(point);
    let local = |point: Vec3| place.affine().inverse().transform_point3(point);
    let solid = |entity: Entity| !overlay.contains(entity);
    let mut ground = |ray: Ray3d| {
        let hits = ray_cast.cast_ray(ray, &MeshRayCastSettings::default().with_filter(&solid));
        hits.first().map(|(_, hit)| hit.point)
    };

    if mouse.just_pressed(MouseButton::Left) {
        let free = editor.viewport_hovered && gizmo.hovered_axis.is_none() && !gizmo.active;
        let points = def.points.iter().enumerate();
        let under = points.filter_map(|(point, at)| {
            let at = world(*at);
            let reach = pixel(ray.origin.distance(at)) * POINT_REACH;
            Some((point, ray_sphere(ray, at, reach)?))
        });
        let under = under
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(point, _)| point);
        *held = free.then_some(Held {
            at: cursor,
            point: under.map(|point| (point, None)),
        });
        if free && under.is_some() && edit.selected != under {
            editor.path_edit = Some(PathEdit {
                selected: under,
                ..edit
            });
        }
    }
    let Some(press) = held.as_mut() else {
        return;
    };
    let moved = press.at.distance(cursor) > CLICK_SLOP;
    if mouse.pressed(MouseButton::Left) {
        // a held point follows the cursor, the document only at the end
        if let Some((point, dragged)) = &mut press.point
            && (moved || dragged.is_some())
        {
            let from = world(def.points[*point]);
            let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            let plane = InfinitePlane3d::new(camera_transform.back());
            let target = match shift {
                true => ground(ray),
                false => ray
                    .intersect_plane(from, plane)
                    .map(|distance| ray.get_point(distance)),
            };
            if let Some(target) = target {
                let mut next = def.clone();
                next.points[*point] = local(target);
                *path = Path::new(next.clone());
                *dragged = Some(next);
            }
        }
        return;
    }
    let Some(press) = held.take() else {
        return;
    };
    match press.point {
        Some((_, Some(dragged))) => {
            let sync = editor.sync;
            editor.set_path(edit.entity, dragged);
            // the spawned path already runs through the new place
            editor.sync = sync;
        }
        Some((_, None)) => {}
        None if moved => {}
        None if keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) => {
            let after = edit.selected.unwrap_or(def.points.len().saturating_sub(1));
            // without ground under the cursor, level with the point before
            let level = def
                .points
                .get(after)
                .map(|point| world(*point))
                .unwrap_or(place.translation());
            let target = ground(ray).or_else(|| {
                let distance = ray.intersect_plane(level, InfinitePlane3d::new(Vec3::Y))?;
                Some(ray.get_point(distance))
            });
            if let Some(target) = target {
                editor.insert_path_point(after + 1, local(target));
            }
        }
        None => match line_hit(ray, camera, camera_transform, &path, place) {
            Some((_, segment, share)) => {
                let samples = path.samples();
                let (from, to) = (samples[segment].distance, samples[segment + 1].distance);
                let distance = from + (to - from) * share;
                editor.insert_path_point(slot(&path, distance), path.position(distance));
            }
            None => {
                editor.path_edit = Some(PathEdit {
                    selected: None,
                    ..edit
                })
            }
        },
    }
}

/// Keeps a grip on the selected point for the gizmo.
fn hold_grip(
    mut commands: Commands,
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    state: Res<TransformGizmoState>,
    mut grips: Query<(Entity, &ChildOf, &mut Transform), With<PointGrip>>,
) {
    let wanted = editor.edited_path().and_then(|(edit, def)| {
        let point = *def.points.get(edit.selected?)?;
        Some((
            Transform::from_translation(point),
            *index.0.get(&edit.entity)?,
        ))
    });
    let mut kept = false;
    for (entity, parent, mut transform) in &mut grips {
        match wanted {
            Some((place, live)) if parent.parent() == live && !kept => {
                kept = true;
                if !state.active && *transform != place {
                    *transform = place;
                }
            }
            _ => commands.entity(entity).despawn(),
        }
    }
    if let (Some((place, live)), false) = (wanted, kept)
        && let Ok(mut live) = commands.get_entity(live)
    {
        live.with_child((PointGrip, GizmoProxy, TransformGizmoFocus, place));
    }
}

/// Moves the selected point with its grip and records the drag as one step.
fn drag_grip(
    mut editor: ResMut<Editor>,
    state: Res<TransformGizmoState>,
    grips: Query<(&Transform, &ChildOf), With<PointGrip>>,
    mut paths: Query<&mut Path>,
    mut dragged: Local<Option<PathDef>>,
) {
    let grip = (state.entity.filter(|_| state.active)).and_then(|entity| grips.get(entity).ok());
    if let Some((transform, parent)) = grip {
        if let Some((edit, mut def)) = editor.edited_path()
            && let Some(point) = edit.selected.and_then(|point| def.points.get_mut(point))
            && let Ok(mut path) = paths.get_mut(parent.parent())
        {
            *point = transform.translation;
            if path.def() != &def {
                *path = Path::new(def.clone());
            }
            *dragged = Some(def);
        }
        return;
    }
    let Some(def) = dragged.take() else {
        return;
    };
    if let Some(edit) = editor.path_edit {
        let sync = editor.sync;
        editor.set_path(edit.entity, def);
        editor.sync = sync;
    }
}

/// Draws every path of the map, the selected one with its points.
fn draw(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    paths: Query<(Entity, &MgeEntity, &Path, &GlobalTransform)>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut gizmos: Gizmos,
    mut thick: Gizmos<ThickGizmos>,
) {
    if editor.staging() {
        return;
    }
    let [r, g, b, _] = crate::theme::ACCENT.to_array();
    let accent = Color::srgb_u8(r, g, b);
    let (camera, camera_transform) = *camera;
    let eye = camera_transform.translation();
    let pixel = pixel_size(
        camera,
        camera_transform,
        Ray3d::new(eye, camera_transform.forward()),
    );
    for (entity, mge, path, place) in &paths {
        let [r, g, b, _] = path.def().color.0;
        let color = Color::srgb(r, g, b);
        let selected = editor.selection == Some(mge.id) && index.0.get(&mge.id) == Some(&entity);
        let line = path
            .samples()
            .iter()
            .map(|sample| place.transform_point(sample.position));
        match selected {
            true => thick.linestrip(line, color),
            false => gizmos.linestrip(line, color),
        }
        // which way it runs
        let arrows = (path.length() / ARROW_EVERY).floor() as usize;
        for arrow in 0..arrows {
            let distance = (arrow as f32 + 0.5) * ARROW_EVERY;
            let tip = place.transform_point(path.position(distance));
            let ahead = place
                .affine()
                .transform_vector3(path.tangent(distance))
                .normalize_or_zero();
            let side = ahead.cross(*camera_transform.forward()).normalize_or_zero();
            let size = (pixel(eye.distance(tip)) * 9.0).min(0.4);
            for side in [side, -side] {
                gizmos.line(tip, tip - (ahead - side * 0.6) * size, color);
            }
        }
        if !selected {
            continue;
        }
        let picked = editor
            .path_edit
            .filter(|edit| edit.entity == mge.id)
            .and_then(|edit| edit.selected);
        for (point, at) in path.points().iter().enumerate() {
            let at = place.transform_point(*at);
            let size = pixel(eye.distance(at)) * POINT_SIZE;
            let (size, color) = match picked == Some(point) {
                true => (size * 1.4, Color::WHITE),
                false => (size, accent),
            };
            gizmos.sphere(Isometry3d::from_translation(at), size, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::PathCurve;

    use super::*;
    use crate::project::Project;

    fn corner(closed: bool) -> PathDef {
        let points = vec![
            Vec3::ZERO,
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 3.0),
        ];
        PathDef {
            points,
            closed,
            curve: PathCurve::Straight,
            ..Default::default()
        }
    }

    /// An editor with one path, selected.
    fn editor(name: &str) -> (Editor, EntityId, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("mge_editor_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let id = editor.add_entity("track", None, vec![ComponentDef::Path(corner(false))]);
        editor.select(Some(id));
        (editor, id, root)
    }

    fn points(editor: &Editor, id: EntityId) -> Vec<Vec3> {
        path_of(editor.entity(id).unwrap()).unwrap().points.clone()
    }

    #[test]
    fn inserting_keeps_the_order() {
        let open = Path::new(corner(false));
        assert_eq!(slot(&open, 0.0), 1);
        assert_eq!(slot(&open, 2.0), 1);
        assert_eq!(slot(&open, 5.0), 2);
        assert_eq!(slot(&open, 7.0), 2);
        let closed = Path::new(corner(true));
        // the way back from the last point to the first
        assert_eq!(slot(&closed, 9.0), 3);

        let (mut editor, id, root) = editor("path_insert");
        editor.toggle_path_edit();
        assert!(editor.editing_path());
        let at = open.position(5.0);
        editor.insert_path_point(slot(&open, 5.0), at);
        assert_eq!(
            points(&editor, id),
            [
                Vec3::ZERO,
                Vec3::new(4.0, 0.0, 0.0),
                at,
                Vec3::new(4.0, 0.0, 3.0)
            ]
        );
        assert_eq!(editor.path_edit.unwrap().selected, Some(2));
        // one step back and the point is gone
        editor.undo();
        assert_eq!(points(&editor, id).len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_last_two_points_cannot_be_removed() {
        let (mut editor, id, root) = editor("path_remove");
        editor.toggle_path_edit();
        editor.path_edit.as_mut().unwrap().selected = Some(2);
        editor.remove_path_point();
        assert_eq!(points(&editor, id).len(), 2);
        assert_eq!(editor.path_edit.unwrap().selected, Some(1));
        editor.remove_path_point();
        assert_eq!(points(&editor, id).len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_path_can_be_edited() {
        let (mut editor, _, root) = editor("path_toggle");
        editor.select(None);
        editor.toggle_path_edit();
        assert!(!editor.editing_path());
        assert_eq!(next_point(&corner(false)), Vec3::new(4.0, 0.0, 6.0));
        let _ = std::fs::remove_dir_all(&root);
    }
}
