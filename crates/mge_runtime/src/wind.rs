//! Wind: what is scattered over a terrain sways in the wind of its map.
//!
//! The vertices are moved on the gpu, the higher above the foot of their
//! object the further. A [`WindMaterial`] is a [`StandardMaterial`] with that
//! vertex stage, [`Winds`] hands them out. Only what is near sways, see
//! [`WIND_REACH`].

use bevy::{
    ecs::system::SystemParam,
    pbr::{ExtendedMaterial, MaterialExtension},
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use mge_format::{MapKind, WindDef};

use crate::components::MapInfo;

/// How far from a camera things still sway. The swaying fades out before, so
/// that nothing jumps where the objects of a tile become one mesh.
pub const WIND_REACH: f32 = 90.0;

/// Where the swaying starts to fade, as a part of [`WIND_REACH`].
const FADE_FROM: f32 = 0.6;

/// How far the top of an object moves in a fresh breeze with a sway of one,
/// as a part of its height.
const WAY: f32 = 0.07;

const SHADER: &str = "embedded://mge_runtime/wind.wesl";
const PREPASS_SHADER: &str = "embedded://mge_runtime/wind_prepass.wesl";

/// A material that sways in the wind.
pub type WindMaterial = ExtendedMaterial<StandardMaterial, WindExt>;

#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct WindParams {
    /// Height above the foot of the object as a part of its whole height:
    /// `dot(plane.xyz, position) + plane.w`, in the space of the mesh.
    pub plane: Vec4,
    /// xy: where the wind blows to in x and z, z: the way of the top in a fresh
    /// breeze as a part of the height, w: gusts.
    pub blow: Vec4,
    /// x: strength of the wind, y: where the swaying starts to fade, z: where it ends.
    pub reach: Vec4,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
pub struct WindExt {
    #[uniform(100)]
    pub params: WindParams,
}

impl MaterialExtension for WindExt {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        PREPASS_SHADER.into()
    }

    // sways in the gbuffer like in the picture
    fn deferred_vertex_shader() -> ShaderRef {
        PREPASS_SHADER.into()
    }
}

/// The wind that blows, taken from the map that is shown. Of several maps
/// the first one counts.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    /// Where it blows to in x and z, of length one.
    pub heading: Vec2,
    /// 0 is calm, 1 a fresh breeze.
    pub strength: f32,
    /// How much it comes and goes.
    pub gusts: f32,
}

impl Default for Wind {
    fn default() -> Self {
        Self::from(WindDef::default())
    }
}

impl From<WindDef> for Wind {
    fn from(def: WindDef) -> Self {
        let finite = |value: f32, or: f32| if value.is_finite() { value } else { or };
        let angle = finite(def.heading, 0.0).to_radians();
        Self {
            heading: Vec2::new(-angle.sin(), -angle.cos()),
            strength: finite(def.strength, 1.0).clamp(0.0, 4.0),
            gusts: finite(def.gusts, 0.5).clamp(0.0, 2.0),
        }
    }
}

impl Wind {
    fn write(&self, params: &mut WindParams) {
        params.blow.x = self.heading.x;
        params.blow.y = self.heading.y;
        params.blow.w = self.gusts;
        let grass = params.reach.w;
        params.reach = Vec4::new(self.strength, WIND_REACH * FADE_FROM, WIND_REACH, grass);
    }
}

/// What a wind material is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    base: AssetId<StandardMaterial>,
    plane: [u32; 4],
    sway: u32,
}

/// The wind materials there are. They are kept by who draws with them, a
/// material nobody draws with anymore is made anew when it is asked for.
#[derive(Resource, Default)]
pub struct WindMaterials(HashMap<Key, AssetId<WindMaterial>>);

/// Hands out the materials that sway.
#[derive(SystemParam)]
pub struct Winds<'w> {
    wind: Res<'w, Wind>,
    known: ResMut<'w, WindMaterials>,
    /// Missing in apps that draw nothing.
    bases: Option<Res<'w, Assets<StandardMaterial>>>,
    materials: Option<ResMut<'w, Assets<WindMaterial>>>,
}

impl Winds<'_> {
    /// The material `base` as it sways. `plane` gives the height of a vertex
    /// above the foot of its object, see [`WindParams::plane`]. None while the
    /// base is not loaded, and in apps that draw nothing.
    pub fn material(
        &mut self,
        base: &Handle<StandardMaterial>,
        plane: Vec4,
        sway: f32,
    ) -> Option<Handle<WindMaterial>> {
        let materials = self.materials.as_mut()?;
        let key = Key {
            base: base.id(),
            plane: plane.to_array().map(f32::to_bits),
            sway: sway.to_bits(),
        };
        if let Some(handle) =
            (self.known.0.get(&key)).and_then(|id| materials.get_strong_handle(*id))
        {
            return Some(handle);
        }
        let mut params = WindParams {
            plane,
            blow: Vec4::new(0.0, 0.0, sway.clamp(0.0, 10.0) * WAY, 0.0),
            ..default()
        };
        self.wind.write(&mut params);
        let handle = materials.add(WindMaterial {
            base: self.bases.as_ref()?.get(base)?.clone(),
            extension: WindExt { params },
        });
        self.known.0.insert(key, handle.id());
        Some(handle)
    }

    /// A material for grass whose vertices carry the height of their blade
    /// and how high up it they are in their second uv. Each call makes a new
    /// one. None in apps that draw nothing.
    pub fn grass(&mut self, base: StandardMaterial, sway: f32) -> Option<Handle<WindMaterial>> {
        let materials = self.materials.as_mut()?;
        let mut params = WindParams {
            // the plane is not used by grass but keeps its length sane
            plane: Vec4::new(0.0, 1.0, 0.0, 0.0),
            blow: Vec4::new(0.0, 0.0, sway.clamp(0.0, 10.0) * WAY, 0.0),
            reach: Vec4::W,
        };
        self.wind.write(&mut params);
        Some(materials.add(WindMaterial {
            base,
            extension: WindExt { params },
        }))
    }
}

/// The plane of [`WindParams::plane`] for a mesh that stands at `local` in an
/// object whose meshes reach from `foot` to `top` along its up axis.
pub fn plane(local: &Transform, foot: f32, top: f32) -> Vec4 {
    let height = (top - foot).max(1.0e-4);
    let matrix = local.to_matrix();
    let up = matrix.row(1);
    Vec4::new(up.x, up.y, up.z, up.w - foot) / height
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<Wind>()
        .init_resource::<WindMaterials>()
        .add_systems(PostUpdate, (blow, follow));
    if app.is_plugin_added::<bevy::pbr::PbrPlugin>() {
        bevy::asset::embedded_asset!(app, "wind.wesl");
        bevy::asset::embedded_asset!(app, "wind_prepass.wesl");
        app.add_plugins(MaterialPlugin::<WindMaterial>::default());
    }
}

/// Takes the wind of the map and carries it to the materials.
fn blow(
    maps: Query<&MapInfo>,
    mut wind: ResMut<Wind>,
    mut known: ResMut<WindMaterials>,
    materials: Option<ResMut<Assets<WindMaterial>>>,
) {
    let now = (maps.iter())
        .find(|map| map.kind == MapKind::D3)
        .map(|map| Wind::from(map.settings.wind))
        .unwrap_or_default();
    if *wind == now {
        return;
    }
    *wind = now;
    let Some(mut materials) = materials else {
        return;
    };
    known.0.retain(|_, id| materials.contains(*id));
    for (_, material) in materials.iter_mut() {
        now.write(&mut material.extension.params);
    }
}

/// A material that changed changes as it sways as well.
fn follow(
    mut changes: MessageReader<AssetEvent<StandardMaterial>>,
    known: Res<WindMaterials>,
    bases: Option<Res<Assets<StandardMaterial>>>,
    materials: Option<ResMut<Assets<WindMaterial>>>,
) {
    let (Some(bases), Some(mut materials)) = (bases, materials) else {
        return;
    };
    for change in changes.read() {
        let AssetEvent::Modified { id } = change else {
            continue;
        };
        let Some(base) = bases.get(*id) else {
            continue;
        };
        for (_, wind) in known.0.iter().filter(|(key, _)| key.base == *id) {
            if let Some(mut material) = materials.get_mut(*wind) {
                material.base = base.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heading_turns_around_up() {
        let wind = |heading| {
            Wind::from(WindDef {
                heading,
                ..default()
            })
            .heading
        };
        assert!(wind(0.0).distance(Vec2::new(0.0, -1.0)) < 1.0e-5);
        assert!(wind(90.0).distance(Vec2::new(-1.0, 0.0)) < 1.0e-5);
    }

    #[test]
    fn the_plane_measures_from_foot_to_top() {
        // a mesh that lies on its side, half as large and lifted
        let local = Transform::from_xyz(3.0, 1.0, -2.0)
            .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::splat(0.5));
        let plane = plane(&local, 1.0, 3.0);
        let height = |point: Vec3| plane.truncate().dot(point) + plane.w;
        for point in [
            Vec3::ZERO,
            Vec3::new(4.0, 0.0, 1.0),
            Vec3::new(2.0, 5.0, 0.0),
        ] {
            let object = local.transform_point(point);
            assert!((height(point) - (object.y - 1.0) / 2.0).abs() < 1.0e-5);
        }
    }

    #[test]
    fn a_broken_wind_is_held_in_bounds() {
        let wind = Wind::from(WindDef {
            heading: f32::NAN,
            strength: f32::INFINITY,
            gusts: -3.0,
        });
        assert!(wind.heading.is_finite());
        assert_eq!((wind.strength, wind.gusts), (1.0, 0.0));
    }
}
