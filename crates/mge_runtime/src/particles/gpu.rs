//! Emitters simulated on the graphics card, see particles/gpu.wesl. The cpu
//! only counts how many are born; where they go is never read back. They
//! draw no trails and wake no sub emitters. Without compute shaders they run
//! on the cpu with its smaller limit.

use std::{collections::VecDeque, num::NonZero};

use bevy::{
    core_pipeline::schedule::camera_driver,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems,
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{storage_buffer_sized, uniform_buffer_sized},
            *,
        },
        renderer::{RenderAdapter, RenderContext, RenderDevice, RenderGraph},
        storage::{GpuShaderBuffer, ShaderBuffer},
    },
};
use mge_format::{EffectCurve, EffectSpace, EmitShape, EmitterDef, FrameMode, MAX_KEYS};

use super::sim::Origin;

const SHADER: &str = "embedded://mge_runtime/particles/gpu.wesl";
/// Rows of four floats the shader gets per emitter.
pub const ROWS: usize = 36;
const WORKGROUP: u32 = 64;
/// Bytes of one particle in the buffer only the graphics card reads.
pub const PARTICLE_SIZE: u64 = 48;

/// Whether this graphics card runs compute shaders, set when the renderer
/// started.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuParticles(pub bool);

/// What an emitter on the graphics card keeps on the cpu.
pub(crate) struct GpuRun {
    /// Slot of the next birth in the ring.
    head: u32,
    /// Forget every particle in the next frame.
    clear: bool,
    /// How far the origin of the scene moved since the last frame.
    pub shift: Vec3,
    /// Births by when the last of them dies, to know how many there are.
    births: VecDeque<(f32, u32)>,
    alive: u32,
}

impl GpuRun {
    pub fn new() -> Self {
        Self {
            head: 0,
            clear: true,
            shift: Vec3::ZERO,
            births: VecDeque::new(),
            alive: 0,
        }
    }

    pub fn restart(&mut self) {
        self.head = 0;
        self.clear = true;
        self.births.clear();
        self.alive = 0;
    }

    /// Particles there may still be.
    pub fn alive(&self) -> usize {
        self.alive as usize
    }

    /// Takes the births of this step and forgets the ones that died. `time`
    /// is the clock of the emitter.
    fn count(&mut self, born: u32, time: f32, longest: f32, limit: u32) {
        while self.births.front().is_some_and(|(end, _)| *end <= time) {
            let (_, count) = self.births.pop_front().unwrap_or_default();
            self.alive = self.alive.saturating_sub(count);
        }
        if born > 0 {
            self.births.push_back((time + longest, born));
            self.alive += born;
        }
        // the ring overwrote the oldest, they no longer die with their births
        let mut over = self.alive.saturating_sub(limit);
        while over > 0
            && let Some((_, count)) = self.births.front_mut()
        {
            let gone = over.min(*count);
            *count -= gone;
            over -= gone;
            self.alive -= gone;
            if *count == 0 {
                self.births.pop_front();
            }
        }
    }
}

/// The buffers of a fresh emitter, its particles live only on the card.
pub(crate) fn particle_buffer(
    limit: usize,
    buffers: &mut Assets<ShaderBuffer>,
) -> Handle<ShaderBuffer> {
    let mut buffer = ShaderBuffer::with_size(limit.max(1) as u64 * PARTICLE_SIZE, default());
    buffer.label = "gpu particles".into();
    buffers.add(buffer)
}

/// On the entity that draws an emitter on the graphics card: what the next
/// step of the shader is given.
#[derive(Component, Clone)]
pub(crate) struct GpuEmitter {
    pub params: [Vec4; ROWS],
    pub particles: Handle<ShaderBuffer>,
    pub drawn: Handle<ShaderBuffer>,
}

/// One step of the emitter.
pub(crate) struct Step<'a> {
    pub def: &'a EmitterDef,
    pub origin: &'a Origin,
    /// Where the emitter was in the last step.
    pub from: Vec3,
    pub dt: f32,
    pub born: u32,
    pub seed: u32,
    pub tint: [f32; 4],
    /// Taken from every drawn position.
    pub offset: Vec3,
    /// The clock of the emitter, after this step.
    pub time: f32,
}

fn bits(value: u32) -> f32 {
    f32::from_bits(value)
}

fn curve(rows: &mut [Vec4], curve: &EffectCurve) -> u32 {
    let keys = &curve.keys[..curve.keys.len().min(MAX_KEYS)];
    for (index, (t, value)) in keys.iter().enumerate() {
        let row = &mut rows[index / 2];
        if index % 2 == 0 {
            (row.x, row.y) = (*t, *value);
        } else {
            (row.z, row.w) = (*t, *value);
        }
    }
    keys.len() as u32
}

/// Writes the parameters of the next step, `run` takes its births.
pub(crate) fn step(run: &mut GpuRun, step: Step, limit: u32) -> [Vec4; ROWS] {
    let Step {
        def,
        origin,
        from,
        dt,
        born,
        seed,
        tint,
        offset,
        time,
    } = step;
    let born = born.min(limit);
    let mut rows = [Vec4::ZERO; ROWS];
    rows[0] = origin.translation.extend(origin.scale);
    rows[1] = Vec4::from(origin.rotation);
    rows[2] = from.extend(dt);
    rows[3] = (def.gravity * origin.scale).extend(def.drag);
    rows[4] = match def.shape {
        EmitShape::Point => Vec4::ZERO,
        EmitShape::Cone { angle, radius } => Vec4::new(
            1.0,
            angle.clamp(0.0, 180.0).to_radians().cos(),
            radius.max(0.0),
            0.0,
        ),
        EmitShape::Sphere { radius, surface } => {
            Vec4::new(2.0, radius.max(0.0), if surface { 1.0 } else { 0.0 }, 0.0)
        }
        EmitShape::Box { size } => {
            rows[5] = size.extend(0.0);
            Vec4::new(3.0, 0.0, 0.0, 0.0)
        }
        EmitShape::Circle { radius } => Vec4::new(4.0, radius.max(0.0), 0.0, 0.0),
    };
    rows[5].w = def.stretch;
    rows[6] = Vec4::new(
        def.lifetime.min,
        def.lifetime.max,
        def.speed.min,
        def.speed.max,
    );
    rows[7] = Vec4::new(
        def.size.min,
        def.size.max,
        def.rotation.min.to_radians(),
        def.rotation.max.to_radians(),
    );
    rows[8] = Vec4::new(
        def.spin.min.to_radians(),
        def.spin.max.to_radians(),
        def.frames.x.max(1) as f32,
        def.frames.y.max(1) as f32,
    );
    rows[9] = Vec4::from(def.color.0) * Vec4::from(tint);
    let (mode, fixed) = match def.frame_mode {
        FrameMode::OverLife => (0.0, 0),
        FrameMode::Random => (1.0, 0),
        FrameMode::Fixed(frame) => (2.0, frame),
    };
    rows[10] = offset.extend(mode);
    rows[11] = Vec4::new(bits(run.head), bits(born), bits(seed), bits(limit));

    let sizes = curve(&mut rows[13..17], &def.size_over_life);
    let alphas = curve(&mut rows[17..21], &def.alpha_over_life);
    let speeds = curve(&mut rows[21..25], &def.speed_over_life);
    let stops = &def.color_over_life.stops[..def.color_over_life.stops.len().min(MAX_KEYS)];
    for (index, (t, color)) in stops.iter().enumerate() {
        rows[25 + index / 4][index % 4] = *t;
        rows[27 + index] = Vec4::from(color.0);
    }
    let counts = sizes | alphas << 4 | speeds << 8 | (stops.len() as u32) << 12;
    let world = def.space == EffectSpace::World;
    rows[12] = Vec4::new(
        bits(run.clear as u32),
        bits(world as u32),
        bits(fixed),
        bits(counts),
    );
    rows[35] = std::mem::take(&mut run.shift).extend(0.0);

    run.clear = false;
    run.head = (run.head + born) % limit.max(1);
    run.count(born, time, def.lifetime.max.max(def.lifetime.min), limit);
    rows
}

/// How far from the emitter its particles can get, in metres.
pub(crate) fn reach(def: &EmitterDef, scale: f32) -> f32 {
    let life = def.lifetime.max.max(def.lifetime.min).max(0.0);
    let speed = def.speed.max.abs().max(def.speed.min.abs());
    let pace = (def.speed_over_life.keys.iter())
        .map(|key| key.1.abs())
        .fold(0.0, f32::max)
        .max(1.0);
    let shape = match def.shape {
        EmitShape::Point => 0.0,
        EmitShape::Cone { radius, .. } => radius,
        EmitShape::Sphere { radius, .. } => radius,
        EmitShape::Box { size } => size.length() / 2.0,
        EmitShape::Circle { radius } => radius,
    };
    let peak = (def.size_over_life.keys.iter())
        .map(|key| key.1.abs())
        .fold(0.0, f32::max)
        .max(1.0);
    let size = def.size.max.abs() * peak * (1.0 + speed * def.stretch.abs());
    let flight = speed * pace * life + 0.5 * def.gravity.length() * life * life;
    (shape.max(0.0) + flight + size) * scale
}

/// The emitters of this frame, in the render world.
#[derive(Resource, Default)]
struct Extracted(Vec<GpuEmitter>);

fn extract(
    emitters: Extract<Query<&GpuEmitter, Changed<GpuEmitter>>>,
    mut extracted: ResMut<Extracted>,
) {
    extracted.0.clear();
    // only the ones that took a step, a hidden effect stands still
    extracted.0.extend(emitters.iter().cloned());
}

#[derive(Resource)]
struct Pipeline {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

fn init(mut commands: Commands, server: Res<AssetServer>, cache: Res<PipelineCache>) {
    let layout = BindGroupLayoutDescriptor::new(
        "gpu particles",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(false, NonZero::new((ROWS * 16) as u64)),
                storage_buffer_sized(false, NonZero::new(PARTICLE_SIZE)),
                storage_buffer_sized(false, NonZero::new(64)),
            ),
        ),
    );
    let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("gpu particles".into()),
        layout: vec![layout.clone()],
        shader: server.load(SHADER),
        entry_point: Some("simulate".into()),
        ..default()
    });
    commands.insert_resource(Pipeline { layout, id });
}

/// The bind groups of this frame and how many workgroups each runs.
#[derive(Resource, Default)]
struct Dispatches(Vec<(BindGroup, u32)>);

fn prepare(
    extracted: Res<Extracted>,
    pipeline: Option<Res<Pipeline>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    mut dispatches: ResMut<Dispatches>,
) {
    dispatches.0.clear();
    let Some(pipeline) = pipeline else {
        return;
    };
    let layout = cache.get_bind_group_layout(&pipeline.layout);
    for emitter in &extracted.0 {
        let (Some(particles), Some(drawn)) =
            (buffers.get(&emitter.particles), buffers.get(&emitter.drawn))
        else {
            continue;
        };
        let params = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("gpu particle params"),
            contents: &(emitter.params.iter())
                .flat_map(|row| row.to_array())
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<u8>>(),
            usage: BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group(
            "gpu particles",
            &layout,
            &BindGroupEntries::sequential((
                params.as_entire_buffer_binding(),
                particles.buffer.as_entire_buffer_binding(),
                drawn.buffer.as_entire_buffer_binding(),
            )),
        );
        // every slot of the drawn buffer, the ones past the limit are emptied
        let slots = (drawn.buffer.size() / 64) as u32;
        dispatches.0.push((group, slots.div_ceil(WORKGROUP)));
    }
}

fn dispatch(
    mut ctx: RenderContext,
    cache: Res<PipelineCache>,
    pipeline: Option<Res<Pipeline>>,
    dispatches: Res<Dispatches>,
) {
    let Some(compute) = pipeline.and_then(|pipeline| cache.get_compute_pipeline(pipeline.id))
    else {
        return;
    };
    if dispatches.0.is_empty() {
        return;
    }
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("gpu particles"),
            ..default()
        });
    pass.set_pipeline(compute);
    for (group, workgroups) in &dispatches.0 {
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(*workgroups, 1, 1);
    }
}

/// Simulates emitters on the graphics card where it runs compute shaders.
pub(crate) struct GpuParticlesPlugin;

impl Plugin for GpuParticlesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GpuParticles>();
    }

    fn finish(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        let compute = render
            .world()
            .get_resource::<RenderAdapter>()
            .is_some_and(|adapter| {
                (adapter.get_downlevel_capabilities().flags)
                    .contains(DownlevelFlags::COMPUTE_SHADERS)
            });
        if !compute {
            info!(
                "particles meant for the graphics card run on the cpu, it has no compute shaders"
            );
            return;
        }
        render
            .init_resource::<Extracted>()
            .init_resource::<Dispatches>()
            .add_systems(RenderStartup, init)
            .add_systems(ExtractSchedule, extract)
            .add_systems(Render, prepare.in_set(RenderSystems::PrepareBindGroups))
            .add_systems(RenderGraph, dispatch.before(camera_driver));
        app.insert_resource(GpuParticles(true));
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{EffectGradient, FloatRange, Rgba};

    use super::*;

    fn def() -> EmitterDef {
        EmitterDef {
            lifetime: FloatRange::fixed(1.0),
            size_over_life: EffectCurve::line(1.0, 0.0),
            color_over_life: EffectGradient {
                stops: vec![(0.0, Rgba::WHITE), (0.5, Rgba::BLACK), (1.0, Rgba::WHITE)],
            },
            ..Default::default()
        }
    }

    fn run_step(run: &mut GpuRun, def: &EmitterDef, born: u32, time: f32) -> [Vec4; ROWS] {
        step(
            run,
            Step {
                def,
                origin: &Origin::default(),
                from: Vec3::ZERO,
                dt: 0.1,
                born,
                seed: 7,
                tint: [1.0; 4],
                offset: Vec3::ZERO,
                time,
            },
            100,
        )
    }

    #[test]
    fn births_go_round_the_ring_and_die_with_their_life() {
        let def = def();
        let mut run = GpuRun::new();
        let rows = run_step(&mut run, &def, 60, 0.1);
        assert_eq!(rows[11].x.to_bits(), 0);
        assert_eq!(rows[12].x.to_bits(), 1, "the first step clears");
        let rows = run_step(&mut run, &def, 60, 0.2);
        assert_eq!(rows[11].x.to_bits(), 60);
        assert_eq!(rows[12].x.to_bits(), 0);
        assert_eq!(run.alive(), 100, "never more than the limit");
        assert_eq!(run.head, 20);
        run_step(&mut run, &def, 0, 1.15);
        assert_eq!(
            run.alive(),
            60,
            "the overwritten died with the first births"
        );
        run_step(&mut run, &def, 0, 1.25);
        assert_eq!(run.alive(), 0);
    }

    #[test]
    fn curves_and_gradients_are_packed_as_the_shader_reads_them() {
        let def = def();
        let mut run = GpuRun::new();
        let rows = run_step(&mut run, &def, 0, 0.1);
        assert_eq!(rows[13], Vec4::new(0.0, 1.0, 1.0, 0.0));
        let counts = rows[12].w.to_bits();
        assert_eq!(counts & 15, 2);
        assert_eq!(counts >> 12 & 15, 3);
        assert_eq!(rows[25], Vec4::new(0.0, 0.5, 1.0, 0.0));
        assert_eq!(rows[28], Vec4::new(0.0, 0.0, 0.0, 1.0));
    }

    #[test]
    fn the_reach_covers_the_flight() {
        let def = EmitterDef {
            lifetime: FloatRange::fixed(2.0),
            speed: FloatRange::fixed(3.0),
            gravity: Vec3::ZERO,
            ..Default::default()
        };
        assert!(reach(&def, 1.0) >= 6.0);
        assert!(reach(&def, 2.0) >= 12.0);
    }
}
