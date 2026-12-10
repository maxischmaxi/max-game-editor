//! Fits a light volume to the room it stands in: rays are cast from its
//! middle along its axes, where they hit walls the box ends.

use bevy::{
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings, RayCastVisibility},
    prelude::*,
};
use mge_format::{ComponentDef, EntityId};
use mge_runtime::decal::DecalQuad;

use crate::{preview::LiveIndex, state::Editor};

/// How far a ray looks for a wall.
const REACH: f32 = 100.0;
/// How far a wall that no ray found is put from the middle.
const OPEN: f32 = 4.0;
/// Rays per side, beside the one through the middle.
const SPREAD: [Vec2; 5] = [
    Vec2::ZERO,
    Vec2::new(0.4, 0.4),
    Vec2::new(-0.4, 0.4),
    Vec2::new(0.4, -0.4),
    Vec2::new(-0.4, -0.4),
];

pub fn plugin(app: &mut App) {
    app.add_systems(Update, fit);
}

/// What a ray onto the map may hit: no decal and no overlay.
type Unreal = Or<(
    With<DecalQuad>,
    With<crate::nav::NavOverlay>,
    With<mge_runtime::terrain::CoverMesh>,
)>;

/// How far the wall is on each side: +x, -x, +y, -y, +z, -z in the axes of
/// the volume. `ray` returns the distance a ray from a point along a
/// direction hits something at.
pub fn walls(
    middle: Vec3,
    rotation: Quat,
    mut ray: impl FnMut(Vec3, Vec3) -> Option<f32>,
) -> [Option<f32>; 6] {
    let axes = [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ];
    axes.map(|axis| {
        let along = rotation * axis;
        // two axes across this one, the rays start a little beside the middle
        let (a, b) = axis.any_orthonormal_pair();
        let mut hits: Vec<f32> = SPREAD
            .iter()
            .filter_map(|offset| {
                let start = middle + rotation * (a * offset.x + b * offset.y);
                ray(start, along)
            })
            .collect();
        hits.sort_by(f32::total_cmp);
        // the nearest wall most rays agree on, not a thin post in front of one
        hits.get(hits.len() / 2).copied()
    })
}

/// The middle and size of the box between the walls, in the axes of the
/// volume around `middle`. Sides without a wall are left open by `OPEN`.
pub fn fitted(middle: Vec3, rotation: Quat, walls: [Option<f32>; 6]) -> (Vec3, Vec3) {
    let side = |at: usize| walls[at].unwrap_or(OPEN).max(0.25);
    let high = Vec3::new(side(0), side(2), side(4));
    let low = Vec3::new(side(1), side(3), side(5));
    let size = high + low;
    let shift = (high - low) / 2.0;
    (middle + rotation * shift, size)
}

fn fit(
    mut editor: ResMut<Editor>,
    index: Res<LiveIndex>,
    places: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
    unreal: Query<(), Unreal>,
    helpers: Query<
        (),
        Or<(
            With<mge_runtime::LightVolume>,
            With<mge_runtime::ReflectionProbe>,
        )>,
    >,
    mut ray_cast: MeshRayCast,
) {
    let Some(id) = editor.fit_volume.take() else {
        return;
    };
    let Some(place) = index
        .0
        .get(&id)
        .and_then(|live| Some((*live, places.get(*live).ok()?)))
    else {
        let error = "the light volume is not in the view yet".to_owned();
        editor.status = error.clone();
        editor.fit_outcome = Some(Err(error));
        return;
    };
    let (live, place) = place;
    let (_, rotation, middle) = place.to_scale_rotation_translation();
    let keep = |entity: Entity| !unreal.contains(entity) && !helpers.contains(entity);
    let settings = MeshRayCastSettings::default()
        .with_filter(&keep)
        .with_visibility(RayCastVisibility::Any);
    let found = walls(middle, rotation, |start, along| {
        let ray = Ray3d::new(start, Dir3::new(along).ok()?);
        (ray_cast.cast_ray(ray, &settings).first())
            .map(|(_, hit)| hit.distance)
            .filter(|distance| *distance <= REACH)
    });
    let open = found.iter().filter(|wall| wall.is_none()).count();
    let (world_middle, size) = fitted(middle, rotation, found);
    let parent = parents
        .get(live)
        .ok()
        .and_then(|parent| places.get(parent.parent()).ok());
    apply(&mut editor, id, parent, world_middle, size);
    let said = match open {
        0 => format!(
            "the light volume fills {:.1} × {:.1} × {:.1} m",
            size.x, size.y, size.z
        ),
        _ => format!(
            "the light volume fills {:.1} × {:.1} × {:.1} m, {open} sides found no wall and were left open",
            size.x, size.y, size.z
        ),
    };
    editor.status = said.clone();
    editor.fit_outcome = Some(Ok(said));
}

/// Puts the middle of the volume at `middle` in the world and gives it
/// `size` there, `parent` is where the entity hangs.
pub fn apply(
    editor: &mut Editor,
    id: EntityId,
    parent: Option<&GlobalTransform>,
    middle: Vec3,
    size: Vec3,
) {
    let Some(mut after) = editor.entity(id).cloned() else {
        return;
    };
    let (parent_scale, local) = match parent {
        Some(parent) => (
            parent.to_scale_rotation_translation().0.abs(),
            parent.affine().inverse().transform_point3(middle),
        ),
        None => (Vec3::ONE, middle),
    };
    after.transform.translation = local.round_to(0.01);
    let scale = (after.transform.scale.abs() * parent_scale).max(Vec3::splat(1e-3));
    for component in &mut after.components {
        if let ComponentDef::LightVolume(volume) = component {
            volume.size = (size / scale).round_to(0.05);
        }
    }
    editor.set_entity(after, false);
}

trait Round {
    fn round_to(self, step: f32) -> Self;
}

impl Round for Vec3 {
    fn round_to(self, step: f32) -> Self {
        (self / step).round() * step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ray in a box room from -4 to 4 along x, 0 to 3 along y and -2 to 5
    /// along z: how far to its walls.
    fn room(start: Vec3, along: Vec3) -> Option<f32> {
        let low = Vec3::new(-4.0, 0.0, -2.0);
        let high = Vec3::new(4.0, 3.0, 5.0);
        let mut nearest = f32::INFINITY;
        for axis in 0..3 {
            if along[axis].abs() < 1e-6 {
                continue;
            }
            for wall in [low[axis], high[axis]] {
                let t = (wall - start[axis]) / along[axis];
                if t > 0.0 {
                    nearest = nearest.min(t);
                }
            }
        }
        nearest.is_finite().then_some(nearest)
    }

    #[test]
    fn a_volume_fills_the_room_it_stands_in() {
        let middle = Vec3::new(1.0, 1.0, 0.0);
        let found = walls(middle, Quat::IDENTITY, room);
        let (at, size) = fitted(middle, Quat::IDENTITY, found);
        assert!(at.distance(Vec3::new(0.0, 1.5, 1.5)) < 1e-4, "{at}");
        assert!(size.distance(Vec3::new(8.0, 3.0, 7.0)) < 1e-4, "{size}");
    }

    #[test]
    fn a_post_in_front_of_a_wall_is_outvoted() {
        // the ray through the middle along +x hits a post at 1 m
        let post = |start: Vec3, along: Vec3| match along.x > 0.5
            && start.y.abs() < 0.01
            && start.z.abs() < 0.01
        {
            true => Some(1.0),
            false => room(start, along),
        };
        let found = walls(Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY, post);
        assert!((found[0].unwrap() - 4.0).abs() < 1e-4);
    }

    #[test]
    fn a_side_without_a_wall_stays_open() {
        let found = walls(Vec3::ZERO, Quat::IDENTITY, |_, along: Vec3| {
            (along.y < -0.5).then_some(1.0)
        });
        let (at, size) = fitted(Vec3::ZERO, Quat::IDENTITY, found);
        assert_eq!(size, Vec3::new(2.0 * OPEN, OPEN + 1.0, 2.0 * OPEN));
        assert_eq!(at, Vec3::new(0.0, (OPEN - 1.0) / 2.0, 0.0));
    }

    #[test]
    fn a_turned_volume_fits_along_its_own_axes() {
        let rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let middle = Vec3::new(1.0, 1.0, 0.0);
        let found = walls(middle, rotation, room);
        let (at, size) = fitted(middle, rotation, found);
        assert!(at.distance(Vec3::new(0.0, 1.5, 1.5)) < 1e-4, "{at}");
        // its x runs along the z of the world
        assert!(size.distance(Vec3::new(7.0, 3.0, 8.0)) < 1e-4, "{size}");
    }

    #[test]
    fn the_fit_moves_and_sizes_the_entity() {
        let (mut editor, _root) = crate::ops::tests::editor("fit");
        let volume = ComponentDef::LightVolume(mge_format::LightVolumeDef::default());
        let id = editor.add_entity("room light", None, vec![volume]);
        apply(
            &mut editor,
            id,
            None,
            Vec3::new(0.5, 0.0, -1.0),
            Vec3::new(8.0, 3.0, 7.02),
        );
        let entity = editor.entity(id).unwrap();
        assert_eq!(entity.transform.translation, Vec3::new(0.5, 0.0, -1.0));
        let ComponentDef::LightVolume(volume) = &entity.components[0] else {
            panic!("the volume is gone");
        };
        assert!(
            volume.size.distance(Vec3::new(8.0, 3.0, 7.0)) < 1e-4,
            "{}",
            volume.size
        );
    }
}
