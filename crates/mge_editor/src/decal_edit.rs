//! Decals in the viewport: dropping images, settling them and their outline.

use bevy::{
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings},
    prelude::*,
    window::PrimaryWindow,
};
use mge_format::{AssetRef, ComponentDef, DecalDef, EntityDef, EntityId, TransformDef};
use mge_runtime::{
    MgeEntity,
    decal::{Decal, DecalQuad},
};

use crate::{camera::ViewportCamera, preview::LiveIndex, state::Editor};

/// Metres the longer side of a dropped image gets.
const DROP_SIZE: f32 = 2.0;
/// Metres above a decal its way down starts, so one sunk a little is found.
const SETTLE_FROM: f32 = 0.5;

/// Where a decal lies that is dropped at `point` of a surface facing `normal`.
pub fn drop_transform(point: Vec3, normal: Vec3) -> TransformDef {
    let normal = normal.try_normalize().unwrap_or(Vec3::Y);
    TransformDef {
        translation: point,
        rotation: Quat::from_rotation_arc(Vec3::Y, normal),
        ..TransformDef::IDENTITY
    }
}

/// The size a dropped image gets, by its pixels.
pub fn drop_size(pixels: UVec2) -> Vec2 {
    let pixels = pixels.max(UVec2::ONE).as_vec2();
    pixels / pixels.max_element() * DROP_SIZE
}

impl Editor {
    /// Adds a decal of an image to the map, as one step.
    pub fn add_decal(&mut self, image: &str, transform: TransformDef, size: Vec2) -> EntityId {
        let stem = std::path::Path::new(image)
            .file_stem()
            .and_then(|stem| stem.to_str());
        let id = self.map().def.next_entity_id();
        let mut entity = EntityDef::new(id, self.unique_name(stem.unwrap_or("decal")));
        entity.transform = transform;
        let decal = DecalDef {
            image: Some(AssetRef::new(image)),
            size,
            ..Default::default()
        };
        entity.components = vec![ComponentDef::Decal(decal)];
        self.apply(crate::history::Edit::Add(vec![entity]), false);
        self.selection = Some(id);
        id
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (place, settle, draw));
}

/// What a ray onto the map may hit: no decal and no overlay.
pub(crate) type Unreal = Or<(
    With<DecalQuad>,
    With<crate::nav::NavOverlay>,
    With<mge_runtime::terrain::CoverMesh>,
)>;

/// Makes a decal of the image that was dropped onto the viewport.
fn place(
    mut editor: ResMut<Editor>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    unreal: Query<(), Unreal>,
    mut ray_cast: MeshRayCast,
) {
    if editor.decal_drop.is_none() {
        return;
    }
    let Some(image) = editor.decal_drop.take() else {
        return;
    };
    // a drop from a menu lands in the middle of the view
    let middle = editor.viewport.map(|rect| rect.center());
    let cursor = window
        .cursor_position()
        .filter(|_| editor.viewport_hovered)
        .or(middle);
    let (camera, camera_transform) = *camera;
    let Some(ray) = cursor.and_then(|at| camera.viewport_to_world(camera_transform, at).ok())
    else {
        return;
    };
    let solid = |entity: Entity| !unreal.contains(entity);
    let hits = ray_cast.cast_ray(ray, &MeshRayCastSettings::default().with_filter(&solid));
    let hit = hits.first().map(|(_, hit)| (hit.point, hit.normal));
    // without anything under the cursor, the ground
    let (point, normal) = hit.unwrap_or_else(|| {
        let distance = ray.intersect_plane(Vec3::ZERO, InfinitePlane3d::new(Vec3::Y));
        (ray.get_point(distance.unwrap_or(10.0).min(200.0)), Vec3::Y)
    });
    let file = editor.project.root.join(&image);
    let pixels = image::image_dimensions(file).map_or(UVec2::ONE, UVec2::from);
    editor.add_decal(&image, drop_transform(point, normal), drop_size(pixels));
}

/// Moves a decal onto what lies below it, as the inspector asked.
fn settle(
    mut editor: ResMut<Editor>,
    index: Res<LiveIndex>,
    globals: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
    unreal: Query<(), Unreal>,
    mut ray_cast: MeshRayCast,
) {
    if editor.decal_settle.is_none() {
        return;
    }
    let Some(id) = editor.decal_settle.take() else {
        return;
    };
    let (Some(live), Some(mut after)) = (index.0.get(&id).copied(), editor.entity(id).cloned())
    else {
        return;
    };
    let Ok(place) = globals.get(live) else {
        return;
    };
    let (_, turned, at) = place.to_scale_rotation_translation();
    let Ok(down) = Dir3::new(-Vec3::Y) else {
        return;
    };
    let ray = Ray3d::new(at + Vec3::Y * SETTLE_FROM, down);
    let solid = |entity: Entity| !unreal.contains(entity);
    let hits = ray_cast.cast_ray(ray, &MeshRayCastSettings::default().with_filter(&solid));
    let Some((_, hit)) = hits.first() else {
        editor.status = "nothing lies below the decal".into();
        return;
    };
    // it keeps the way it is turned on the new slope
    let normal = hit.normal.try_normalize().unwrap_or(Vec3::Y);
    let rotation = Quat::from_rotation_arc(turned * Vec3::Y, normal) * turned;
    let world = Mat4::from_rotation_translation(rotation, hit.point);
    let parent = parents
        .get(live)
        .ok()
        .and_then(|child| globals.get(child.parent()).ok());
    let local = parent.map_or(world, |parent| parent.to_matrix().inverse() * world);
    let (_, rotation, translation) = local.to_scale_rotation_translation();
    after.transform.translation = translation;
    after.transform.rotation = rotation.normalize();
    editor.set_entity(after, false);
}

/// Outlines the selected decal and shows which way it projects.
fn draw(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    decals: Query<(Entity, &MgeEntity, &Decal, &GlobalTransform)>,
    mut gizmos: Gizmos,
) {
    let Some(selected) = editor.selection.filter(|_| !editor.staging()) else {
        return;
    };
    let [r, g, b, _] = crate::theme::ACCENT.to_array();
    let accent = Color::srgb_u8(r, g, b);
    for (entity, mge, decal, place) in &decals {
        if mge.id != selected || index.0.get(&selected) != Some(&entity) {
            continue;
        }
        let half = decal.def.size / 2.0;
        let corners = [
            (-1.0, -1.0),
            (1.0, -1.0),
            (1.0, 1.0),
            (-1.0, 1.0),
            (-1.0, -1.0),
        ];
        let outline =
            corners.map(|(x, z)| place.transform_point(Vec3::new(x * half.x, 0.0, z * half.y)));
        gizmos.linestrip(outline, accent);
        let centre = place.translation();
        gizmos.arrow(
            centre + place.up() * half.max_element().min(1.0),
            centre,
            accent,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_drop_makes_a_decal_facing_the_normal() {
        let point = Vec3::new(3.0, 1.0, -2.0);
        for normal in [Vec3::Y, Vec3::X, Vec3::new(0.0, 1.0, 1.0), -Vec3::Y] {
            let placed = drop_transform(point, normal);
            assert_eq!(placed.translation, point);
            assert_eq!(placed.scale, Vec3::ONE);
            let up = placed.rotation * Vec3::Y;
            assert!(up.distance(normal.normalize()) < 1e-4, "{up} for {normal}");
        }
        // two metres on the long side, whichever it is
        assert_eq!(drop_size(UVec2::new(512, 256)), Vec2::new(2.0, 1.0));
        assert_eq!(drop_size(UVec2::new(100, 400)), Vec2::new(0.5, 2.0));
        assert_eq!(drop_size(UVec2::ZERO), Vec2::splat(2.0));
    }
}
