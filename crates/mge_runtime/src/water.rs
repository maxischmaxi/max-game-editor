//! Water: flat surfaces with a shader, and the sea of a map.
//!
//! A surface is no physics body. What stands in it asks [`Waters`] how deep
//! it is. The colour by depth, the foam and the soft edge need the depth of
//! what lies behind the water: a camera marked [`WantsDepthPrepass`] gets a
//! depth prepass as long as there is water and the graphics settings allow
//! it. Without it the water has one colour.

use bevy::{
    asset::RenderAssetUsages,
    core_pipeline::prepass::DepthPrepass,
    ecs::system::SystemParam,
    light::NotShadowCaster,
    mesh::{Indices, PrimitiveTopology},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    platform::collections::{HashMap, HashSet},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::{ShaderDefVal, ShaderRef},
};
use mge_format::{SeaDef, WaterDef, WaterLook, WaterShape};

use crate::{assets::linear_of, graphics::GraphicsSettings};

/// The material every water surface is drawn with.
pub type WaterMaterial = ExtendedMaterial<StandardMaterial, WaterExt>;

const SHADER: &str = "embedded://mge_runtime/water.wesl";

/// Largest edge of a cell of a surface, the waves move its corners.
const CELL: f32 = 2.0;
/// Most cells along one edge of a surface.
const MOST_CELLS: u32 = 64;
/// Corners around a round surface.
const AROUND: u32 = 48;
/// Half the edge of the finely divided middle of the sea.
const SEA_NEAR: f32 = 64.0;
/// How far the sea reaches from the camera.
const SEA_FAR: f32 = 4000.0;
/// Materials kept before the unused ones are let go.
const KEPT: usize = 16;

/// A water surface around the origin of its entity.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct Water {
    pub def: WaterDef,
    normal_map: Option<Handle<Image>>,
}

impl Water {
    pub fn new(def: WaterDef, normal_map: Option<Handle<Image>>) -> Self {
        Self { def, normal_map }
    }
}

/// The sea of a map: water at one height, everywhere.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct Sea {
    pub level: f32,
    pub look: WaterLook,
    normal_map: Option<Handle<Image>>,
}

impl Sea {
    pub fn new(def: &SeaDef, normal_map: Option<Handle<Image>>) -> Self {
        Self {
            level: def.level,
            look: def.look.clone(),
            normal_map,
        }
    }
}

/// Marks a camera that looks at the world. It gets the depth prepass the
/// shore of water needs, and the sea stays under it.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct WantsDepthPrepass;

/// The depth prepass of a camera was added for the water.
#[derive(Component)]
struct WaterPrepass;

/// The entity that draws a [`Water`].
#[derive(Component)]
struct Surface(Entity);

/// Asks where there is water.
#[derive(SystemParam)]
pub struct Waters<'w, 's> {
    waters: Query<'w, 's, (&'static Water, &'static GlobalTransform)>,
    seas: Query<'w, 's, &'static Sea>,
}

impl Waters<'_, '_> {
    /// Height of the highest water over a place, without its waves.
    pub fn surface_at(&self, x: f32, z: f32) -> Option<f32> {
        let waters = self
            .waters
            .iter()
            .filter_map(|(water, place)| surface(&water.def.shape, place, x, z));
        let seas = self.seas.iter().map(|sea| sea.level);
        waters.chain(seas).max_by(f32::total_cmp)
    }

    /// How far a point is under water, zero when it is dry.
    pub fn depth_at(&self, point: Vec3) -> f32 {
        self.surface_at(point.x, point.z)
            .map_or(0.0, |surface| (surface - point.y).max(0.0))
    }
}

/// Height of a surface over a place, if it reaches there.
pub fn surface(shape: &WaterShape, place: &GlobalTransform, x: f32, z: f32) -> Option<f32> {
    let (origin, up) = (place.translation(), place.up());
    if up.y.abs() < 1e-4 {
        return None;
    }
    // where the line straight up meets its plane
    let y = origin.y - (up.x * (x - origin.x) + up.z * (z - origin.z)) / up.y;
    let local = place
        .affine()
        .inverse()
        .transform_point3(Vec3::new(x, y, z));
    shape.holds(local.x, local.z).then_some(y)
}

#[derive(ShaderType, Clone, Debug, Default, PartialEq)]
pub struct WaterParams {
    pub shallow: Vec4,
    pub deep: Vec4,
    pub foam: Vec4,
    /// Depth range, foam width, edge fade, whether the depth is read.
    pub shore: Vec4,
    /// Scale, strength, speed, bob height.
    pub waves: Vec4,
    /// x, y: direction of the waves on the ground, z: there is a normal map.
    pub flow: Vec4,
    /// x, y: where the origin of the scene lies on the ground of the world.
    pub origin: Vec4,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
pub struct WaterExt {
    #[uniform(100)]
    pub params: WaterParams,
    #[texture(101)]
    #[sampler(102)]
    pub normal_map: Option<Handle<Image>>,
}

impl MaterialExtension for WaterExt {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // the transmission only routes the water into its pass, the blur of
        // what lies behind would cost without showing
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.retain(|def| {
                !matches!(def, ShaderDefVal::Bool(name, _)
                    if name.starts_with("STANDARD_MATERIAL_SPECULAR_TRANSMISSION")
                        || name == "STANDARD_MATERIAL_DIFFUSE_OR_SPECULAR_TRANSMISSION")
            });
        }
        Ok(())
    }
}

/// The material of a look.
pub fn material(look: &WaterLook, normal_map: Option<Handle<Image>>, depth: bool) -> WaterMaterial {
    let (sin, cos) = look.wave_direction.to_radians().sin_cos();
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    WaterMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: look.roughness.clamp(0.02, 1.0),
            reflectance: 0.5,
            alpha_mode: AlphaMode::Blend,
            // brings the water into the transmissive pass of cameras with
            // screen reflections, there it sees the lit scene it mirrors;
            // so little lets nothing visible through
            specular_transmission: 0.0001,
            ..default()
        },
        extension: WaterExt {
            params: WaterParams {
                shallow: linear_of(look.shallow).to_vec4(),
                deep: linear_of(look.deep).to_vec4(),
                foam: linear_of(look.foam_color).to_vec4(),
                shore: Vec4::new(
                    look.depth_range,
                    look.foam_width,
                    look.edge_fade,
                    flag(depth),
                ),
                waves: Vec4::new(
                    look.wave_scale,
                    look.wave_strength,
                    look.wave_speed,
                    look.bob_height,
                ),
                flow: Vec4::new(sin, cos, flag(normal_map.is_some()), 0.0),
                // set by `follow_origin` once the scene moved
                origin: Vec4::ZERO,
            },
            normal_map,
        },
    }
}

/// Meshes and materials of the water, shared by all that look alike.
#[derive(Resource, Default)]
pub struct WaterCache {
    meshes: HashMap<[u32; 3], Handle<Mesh>>,
    sea: Option<Handle<Mesh>>,
    materials: Vec<(WaterLook, bool, Handle<WaterMaterial>)>,
}

impl WaterCache {
    /// The material of a look, the same one for the same look.
    pub fn material(
        &mut self,
        look: &WaterLook,
        normal_map: Option<Handle<Image>>,
        depth: bool,
        materials: &mut Assets<WaterMaterial>,
    ) -> Handle<WaterMaterial> {
        let known = self
            .materials
            .iter()
            .find(|(known, shore, _)| known == look && *shore == depth);
        if let Some((.., handle)) = known {
            return handle.clone();
        }
        let handle = materials.add(material(look, normal_map, depth));
        self.materials.push((look.clone(), depth, handle.clone()));
        handle
    }

    fn mesh(&mut self, shape: &WaterShape, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
        let key = match *shape {
            WaterShape::Rect { size } => [0, size.x.to_bits(), size.y.to_bits()],
            WaterShape::Circle { radius } => [1, radius.to_bits(), 0],
        };
        let mesh = self
            .meshes
            .entry(key)
            .or_insert_with(|| meshes.add(shape_mesh(shape)));
        mesh.clone()
    }

    /// Lets go of what no surface uses.
    fn prune(&mut self, used: &HashSet<AssetId<WaterMaterial>>, shapes: &HashSet<AssetId<Mesh>>) {
        self.materials
            .retain(|(.., handle)| used.contains(&handle.id()));
        self.meshes
            .retain(|_, handle| shapes.contains(&handle.id()));
    }
}

/// Collects a flat mesh that looks up.
#[derive(Default)]
struct Flat {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

impl Flat {
    fn point(&mut self, x: f32, z: f32) -> u32 {
        self.positions.push([x, 0.0, z]);
        self.positions.len() as u32 - 1
    }

    fn triangle(&mut self, a: u32, b: u32, c: u32) {
        let at = |index: u32| Vec3::from(self.positions[index as usize]);
        let up = (at(b) - at(a)).cross(at(c) - at(a)).y >= 0.0;
        self.indices.extend(if up { [a, b, c] } else { [a, c, b] });
    }

    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.triangle(a, b, c);
        self.triangle(a, c, d);
    }

    /// A grid around the origin, returns the number of its first corner.
    fn grid(&mut self, size: Vec2, cells: UVec2) -> u32 {
        let first = self.positions.len() as u32;
        for z in 0..=cells.y {
            for x in 0..=cells.x {
                let share = Vec2::new(x as f32, z as f32) / cells.as_vec2() - 0.5;
                self.point(share.x * size.x, share.y * size.y);
            }
        }
        let corner = |x: u32, z: u32| first + z * (cells.x + 1) + x;
        for z in 0..cells.y {
            for x in 0..cells.x {
                self.quad(
                    corner(x, z),
                    corner(x + 1, z),
                    corner(x + 1, z + 1),
                    corner(x, z + 1),
                );
            }
        }
        first
    }

    fn mesh(self, usage: RenderAssetUsages) -> Mesh {
        let normals = vec![[0.0, 1.0, 0.0]; self.positions.len()];
        let uvs: Vec<[f32; 2]> = self.positions.iter().map(|[x, _, z]| [*x, *z]).collect();
        Mesh::new(PrimitiveTopology::TriangleList, usage)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
            .with_inserted_indices(Indices::U32(self.indices))
    }
}

/// How many cells an edge is divided into.
fn cells(length: f32) -> u32 {
    ((length / CELL).ceil() as u32).clamp(1, MOST_CELLS)
}

fn shape_mesh(shape: &WaterShape) -> Mesh {
    let mut flat = Flat::default();
    match *shape {
        WaterShape::Rect { size } => {
            let size = size.abs();
            flat.grid(size, UVec2::new(cells(size.x), cells(size.y)));
        }
        WaterShape::Circle { radius } => {
            let rings = cells(radius.abs()).min(MOST_CELLS / 2);
            let centre = flat.point(0.0, 0.0);
            for ring in 1..=rings {
                for corner in 0..AROUND {
                    let angle = corner as f32 / AROUND as f32 * std::f32::consts::TAU;
                    let reach = radius.abs() * ring as f32 / rings as f32;
                    flat.point(angle.cos() * reach, angle.sin() * reach);
                }
            }
            let corner =
                |ring: u32, corner: u32| centre + 1 + (ring - 1) * AROUND + corner % AROUND;
            for at in 0..AROUND {
                flat.triangle(centre, corner(1, at), corner(1, at + 1));
                for ring in 1..rings {
                    flat.quad(
                        corner(ring, at),
                        corner(ring + 1, at),
                        corner(ring + 1, at + 1),
                        corner(ring, at + 1),
                    );
                }
            }
        }
    }
    // also kept for the picking of an editor
    flat.mesh(RenderAssetUsages::default())
}

/// The sea: fine around the camera, then one ring out to the horizon.
fn sea_mesh() -> Mesh {
    let mut flat = Flat::default();
    let count = cells(SEA_NEAR * 2.0);
    let first = flat.grid(Vec2::splat(SEA_NEAR * 2.0), UVec2::splat(count));
    let corner = |x: u32, z: u32| first + z * (count + 1) + x;
    // once around the rim, so the ring meets every corner of it
    let rim: Vec<u32> = (0..count)
        .map(|at| corner(at, 0))
        .chain((0..count).map(|at| corner(count, at)))
        .chain((0..count).map(|at| corner(count - at, count)))
        .chain((0..count).map(|at| corner(0, count - at)))
        .collect();
    let far: Vec<u32> = (rim.iter())
        .map(|near| {
            let [x, _, z] = flat.positions[*near as usize];
            flat.point(x * SEA_FAR / SEA_NEAR, z * SEA_FAR / SEA_NEAR)
        })
        .collect();
    for at in 0..rim.len() {
        let next = (at + 1) % rim.len();
        flat.quad(rim[at], rim[next], far[next], far[at]);
    }
    flat.mesh(RenderAssetUsages::RENDER_WORLD)
}

/// Queries and the upkeep of cameras, also without a renderer.
pub fn plugin(app: &mut App) {
    app.add_systems(Update, prepass)
        .add_systems(PostUpdate, float.before(TransformSystems::Propagate));
}

/// Drawing of the water.
pub fn draw_plugin(app: &mut App) {
    app.add_plugins(MaterialPlugin::<WaterMaterial>::default())
        .init_resource::<WaterCache>()
        .add_systems(Update, (strip, dress, follow_origin).chain().after(prepass));
}

/// The waves are made where the world is, not where the scene is: a shift
/// of the origin leaves them in place.
fn follow_origin(
    origin: Option<Res<crate::origin::WorldOrigin>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    let offset = origin.map_or(bevy::math::DVec3::ZERO, |origin| origin.offset());
    // the waves repeat nowhere, far out the place is taken around a long way
    const WRAP: f64 = 65536.0;
    let at = Vec4::new(
        offset.x.rem_euclid(WRAP) as f32,
        offset.z.rem_euclid(WRAP) as f32,
        0.0,
        0.0,
    );
    let stale: Vec<AssetId<WaterMaterial>> = (materials.iter())
        .filter(|(_, material)| material.extension.params.origin != at)
        .map(|(id, _)| id)
        .collect();
    for id in stale {
        if let Some(mut material) = materials.get_mut(id) {
            material.extension.params.origin = at;
        }
    }
}

/// Whether the shore of water may be drawn by the depth behind it.
pub(crate) fn depth_allowed(settings: Option<&GraphicsSettings>) -> bool {
    // no depth texture can be read there
    !cfg!(target_arch = "wasm32") && settings.is_none_or(|settings| settings.effects.water_depth)
}

/// Gives the cameras their depth prepass while water or a decal reads it.
fn prepass(
    mut commands: Commands,
    settings: Option<Res<GraphicsSettings>>,
    waters: Query<(), Or<(With<Water>, With<Sea>, With<crate::decal::Decal>)>>,
    cameras: Query<(Entity, Has<DepthPrepass>, Has<WaterPrepass>), With<WantsDepthPrepass>>,
    strays: Query<Entity, (With<WaterPrepass>, Without<WantsDepthPrepass>)>,
) {
    let wanted = depth_allowed(settings.as_deref()) && !waters.is_empty();
    for (camera, depth, own) in &cameras {
        if wanted && !depth {
            commands.entity(camera).insert((DepthPrepass, WaterPrepass));
        } else if !wanted && own {
            commands
                .entity(camera)
                .remove::<(DepthPrepass, WaterPrepass)>();
        }
    }
    for camera in &strays {
        commands
            .entity(camera)
            .remove::<(DepthPrepass, WaterPrepass)>();
    }
}

/// Keeps the sea under the camera, so its fine middle is where one looks.
fn float(
    marked: Query<&GlobalTransform, (With<Camera3d>, With<WantsDepthPrepass>)>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut seas: Query<(&Sea, &mut Transform)>,
) {
    if seas.is_empty() {
        return;
    }
    let any = || {
        cameras
            .iter()
            .find(|(camera, _)| camera.is_active)
            .map(|(_, place)| place)
    };
    let eye = marked
        .iter()
        .next()
        .or_else(any)
        .map_or(Vec3::ZERO, |place| place.translation());
    for (sea, mut transform) in &mut seas {
        // in whole cells, else its corners would swim along
        let snap = |value: f32| (value / CELL).round() * CELL;
        let place = Vec3::new(snap(eye.x), sea.level, snap(eye.z));
        if transform.translation != place {
            transform.translation = place;
        }
    }
}

/// Takes the drawing away from what is no water any more.
fn strip(mut commands: Commands, mut gone: RemovedComponents<Water>, surfaces: Query<&Surface>) {
    for entity in gone.read() {
        if let Ok(surface) = surfaces.get(entity) {
            commands.entity(surface.0).try_despawn();
            commands.entity(entity).remove::<Surface>();
        }
    }
}

/// Gives water its mesh and material, again when its look changes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn dress(
    mut commands: Commands,
    mut cache: ResMut<WaterCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
    settings: Option<Res<GraphicsSettings>>,
    waters: Query<(Entity, Ref<Water>, Option<&Surface>)>,
    seas: Query<(Entity, Ref<Sea>)>,
    drawn: Query<(&Mesh3d, &MeshMaterial3d<WaterMaterial>)>,
    mut shore: Local<Option<bool>>,
) {
    let depth = depth_allowed(settings.as_deref());
    let all = shore.replace(depth) != Some(depth);
    if cache.materials.len() > KEPT || cache.meshes.len() > KEPT {
        let used = drawn.iter().map(|(_, material)| material.id()).collect();
        let shapes = drawn.iter().map(|(mesh, _)| mesh.id()).collect();
        cache.prune(&used, &shapes);
    }
    for (entity, water, surface) in &waters {
        let lost = surface.is_none_or(|surface| !drawn.contains(surface.0));
        if !(all || lost || water.is_changed()) {
            continue;
        }
        let mesh = Mesh3d(cache.mesh(&water.def.shape, &mut meshes));
        let look = cache.material(
            &water.def.look,
            water.normal_map.clone(),
            depth,
            &mut materials,
        );
        let look = MeshMaterial3d(look);
        match surface.filter(|_| !lost) {
            Some(surface) => {
                commands.entity(surface.0).insert((mesh, look));
            }
            None => {
                let surface = commands
                    .spawn((mesh, look, NotShadowCaster, ChildOf(entity)))
                    .id();
                commands.entity(entity).insert(Surface(surface));
            }
        }
    }
    for (entity, sea) in &seas {
        if !(all || sea.is_changed()) {
            continue;
        }
        let mesh = cache
            .sea
            .get_or_insert_with(|| meshes.add(sea_mesh()))
            .clone();
        let look = cache.material(&sea.look, sea.normal_map.clone(), depth, &mut materials);
        commands
            .entity(entity)
            .insert((Mesh3d(mesh), MeshMaterial3d(look), NotShadowCaster));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, z: f32) -> WaterShape {
        WaterShape::Rect {
            size: Vec2::new(x, z),
        }
    }

    #[test]
    fn a_point_over_a_rect_finds_the_surface() {
        let place = GlobalTransform::from_xyz(10.0, 3.0, 0.0);
        assert_eq!(surface(&rect(4.0, 2.0), &place, 11.5, 0.5), Some(3.0));
        assert_eq!(surface(&rect(4.0, 2.0), &place, 12.5, 0.5), None);
        assert_eq!(surface(&rect(4.0, 2.0), &place, 11.5, 1.5), None);
    }

    #[test]
    fn rotated_water_is_tested_in_local_space() {
        let turned = Transform::from_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        let place = GlobalTransform::from(turned);
        // the long side now runs along z
        assert_eq!(surface(&rect(10.0, 2.0), &place, 0.0, 4.0), Some(0.0));
        assert_eq!(surface(&rect(10.0, 2.0), &place, 4.0, 0.0), None);
        // twice as large, it reaches twice as far
        let grown = GlobalTransform::from(turned.with_scale(Vec3::splat(2.0)));
        assert_eq!(surface(&rect(10.0, 2.0), &grown, 0.0, 9.0), Some(0.0));
    }

    #[test]
    fn outside_a_circle_is_dry() {
        let place = GlobalTransform::from_xyz(0.0, -1.0, 0.0);
        let pond = WaterShape::Circle { radius: 3.0 };
        assert_eq!(surface(&pond, &place, 2.0, 2.0), Some(-1.0));
        assert_eq!(surface(&pond, &place, 2.5, 2.5), None);
    }

    #[test]
    fn equal_looks_share_a_material() {
        let mut materials = Assets::<WaterMaterial>::default();
        let mut cache = WaterCache::default();
        let look = WaterLook::default();
        let first = cache.material(&look, None, true, &mut materials);
        let again = cache.material(&look.clone(), None, true, &mut materials);
        assert_eq!(first, again);
        let murky = WaterLook {
            depth_range: 1.0,
            ..look.clone()
        };
        assert_ne!(first, cache.material(&murky, None, true, &mut materials));
        // without the depth it is another shader input
        assert_ne!(first, cache.material(&look, None, false, &mut materials));
        assert_eq!(materials.len(), 3);
    }

    #[test]
    fn the_sea_has_no_gaps_at_its_ring() {
        let mesh = sea_mesh();
        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!("no indices");
        };
        let count = cells(SEA_NEAR * 2.0) as usize;
        assert_eq!(indices.len(), (count * count + count * 4) * 6);
        assert_eq!(mesh.count_vertices(), (count + 1) * (count + 1) + count * 4);
    }
}
