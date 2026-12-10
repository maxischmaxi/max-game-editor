//! Bones that reach for targets after the clips have posed them.

use std::sync::Arc;

use bevy::asset::LoadContext;
use bevy::math::Affine3A;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_anim::{BoneTransform, IkAim, IkScratch, bone_world, ik_chain, look_at, solve_ik_with};
use mge_format::{AssetRef, ComponentDef, Document, EntityDef, IkChainDef, RigDef};

use crate::anim::{MgeAnimSystems, MgeAnimator, MgeSkeleton};
use crate::paths::resolve;

/// Seconds a target takes to take hold of its chain and to let go of it.
pub const DEFAULT_IK_FADE: f32 = 0.1;
/// How far a bone turns away from where its clip has it to look at something, in radians.
pub const DEFAULT_LOOK_LIMIT: f32 = 1.2;

/// What the skeleton of the model means, as it was set up in the editor: its ik chains.
///
/// A model with an animator gets it from the rig saved next to the model.
#[derive(Component, Debug, Clone)]
pub struct MgeRig(pub Arc<RigDef>);

/// The pose the clips gave the bones this frame, before anything reached for a target.
#[derive(Component, Debug, Default, Clone)]
pub struct MgePose {
    /// One transform per bone of the [`MgeSkeleton`], relative to the bone above.
    pub local: Vec<BoneTransform>,
}

/// Where the tip of an ik chain is to go, in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IkTarget {
    pub position: Vec3,
    /// Way the tip faces, for chains that turn their tip.
    pub rotation: Option<Quat>,
    /// Point the middle of a chain of two bends towards.
    pub pole: Option<Vec3>,
    pub weight: f32,
}

impl IkTarget {
    pub fn at(position: Vec3) -> Self {
        Self {
            position,
            rotation: None,
            pole: None,
            weight: 1.0,
        }
    }
}

/// Makes a chain of an animator follow this entity: where it is, the tip of the chain goes.
#[derive(Component, Debug, Clone)]
pub struct IkGoal {
    pub animator: Entity,
    /// Name of the chain in the rig of the model.
    pub chain: String,
    pub weight: f32,
}

impl IkGoal {
    pub fn new(animator: Entity, chain: impl Into<String>) -> Self {
        Self {
            animator,
            chain: chain.into(),
            weight: 1.0,
        }
    }
}

#[derive(Debug, Clone)]
struct Reach {
    chain: String,
    target: IkTarget,
    /// Let go of, it fades out and is forgotten.
    on: bool,
    fade: f32,
    /// Bones of the chain from the top to the tip, with the bone of the pole.
    links: Option<(Vec<usize>, Option<usize>, IkChainDef)>,
}

#[derive(Debug, Clone)]
struct Look {
    bone: String,
    target: Vec3,
    limit: f32,
    weight: f32,
    on: bool,
    fade: f32,
}

/// What an animator reaches for.
#[derive(Debug, Clone, Default)]
pub(crate) struct IkState {
    chains: Vec<IkChainDef>,
    reaches: Vec<Reach>,
    looks: Vec<Look>,
    /// Chain that was asked for last without being there, to complain once.
    unknown: Option<String>,
    /// The model was found scaled unevenly, said once.
    uneven: bool,
    /// A bone moved by a way in the world before the chains are solved, the hips over feet.
    shift: Option<(String, Vec3)>,
}

impl IkState {
    pub(crate) fn busy(&self) -> bool {
        !self.reaches.is_empty() || !self.looks.is_empty() || self.shift.is_some()
    }
}

#[cfg_attr(not(feature = "avian3d"), allow(dead_code))]
impl MgeAnimator {
    /// Moves a bone by a way in the world, under the chains. Zero gives it back to the clip.
    pub(crate) fn shift_bone(&mut self, bone: &str, by: Vec3) {
        let same = match &self.ik.shift {
            Some((name, way)) => name == bone && *way == by,
            None => by == Vec3::ZERO,
        };
        if !same {
            self.ik.shift = Some((bone.to_owned(), by));
        }
    }

    /// Name of the bone at the end of a chain, of the animator or of its rig.
    pub(crate) fn chain_tip<'a>(&'a self, chain: &str, rig: Option<&'a MgeRig>) -> Option<&'a str> {
        self.ik
            .chains
            .iter()
            .chain(rig.iter().flat_map(|rig| &rig.0.ik_chains))
            .find(|each| each.name == chain)
            .map(|chain| chain.tip.as_str())
    }
}

impl MgeAnimator {
    /// Adds an ik chain in code, for models without a rig from the editor.
    pub fn with_ik_chain(mut self, chain: IkChainDef) -> Self {
        self.ik.chains.push(chain);
        self
    }

    /// Makes the tip of a chain reach for a point in world space, from now on until
    /// [`Self::clear_ik`]. Call it every frame with a target that moves.
    pub fn set_ik(&mut self, chain: &str, target: Vec3) -> &mut Self {
        let weight = self.reach(chain).map_or(1.0, |reach| reach.target.weight);
        self.set_ik_with(
            chain,
            IkTarget {
                weight,
                ..IkTarget::at(target)
            },
        )
    }

    /// Like [`Self::set_ik`] with the way the tip faces, a pole and a weight.
    pub fn set_ik_with(&mut self, chain: &str, target: IkTarget) -> &mut Self {
        match self
            .ik
            .reaches
            .iter_mut()
            .find(|reach| reach.chain == chain)
        {
            Some(reach) => {
                reach.target = target;
                reach.on = true;
            }
            None => self.ik.reaches.push(Reach {
                chain: chain.to_owned(),
                target,
                on: true,
                fade: 0.0,
                links: None,
            }),
        }
        self
    }

    /// How much of its target a chain takes on, 0 leaves the clip as it is.
    pub fn set_ik_weight(&mut self, chain: &str, weight: f32) -> &mut Self {
        if let Some(reach) = self
            .ik
            .reaches
            .iter_mut()
            .find(|reach| reach.chain == chain)
        {
            reach.target.weight = weight;
        }
        self
    }

    /// Lets a chain go back to what the clips do.
    pub fn clear_ik(&mut self, chain: &str) -> &mut Self {
        if let Some(reach) = self
            .ik
            .reaches
            .iter_mut()
            .find(|reach| reach.chain == chain)
        {
            reach.on = false;
        }
        self
    }

    /// Turns a bone, the head mostly, towards a point in world space.
    pub fn look_at(&mut self, bone: &str, target: Vec3) -> &mut Self {
        self.look_at_within(bone, target, DEFAULT_LOOK_LIMIT)
    }

    /// Like [`Self::look_at`], turning at most `limit` radians away from the clip.
    pub fn look_at_within(&mut self, bone: &str, target: Vec3, limit: f32) -> &mut Self {
        match self.ik.looks.iter_mut().find(|look| look.bone == bone) {
            Some(look) => {
                look.target = target;
                look.limit = limit;
                look.on = true;
            }
            None => self.ik.looks.push(Look {
                bone: bone.to_owned(),
                target,
                limit,
                weight: 1.0,
                on: true,
                fade: 0.0,
            }),
        }
        self
    }

    pub fn clear_look_at(&mut self, bone: &str) -> &mut Self {
        if let Some(look) = self.ik.looks.iter_mut().find(|look| look.bone == bone) {
            look.on = false;
        }
        self
    }

    /// The target a chain reaches for, none once it was let go of.
    pub fn ik(&self, chain: &str) -> Option<IkTarget> {
        self.reach(chain)
            .filter(|reach| reach.on)
            .map(|reach| reach.target)
    }

    fn reach(&self, chain: &str) -> Option<&Reach> {
        self.ik.reaches.iter().find(|reach| reach.chain == chain)
    }
}

/// The rigs of the models that have an animator next to them, by model.
///
/// A model without a rig file has none, which is no error.
/// The rig file next to a model, none when there is no such file.
pub(crate) async fn read_rig(
    model: &AssetRef,
    binary: bool,
    root: &bevy::asset::AssetPath<'static>,
    ctx: &mut LoadContext<'_>,
) -> Option<Arc<RigDef>> {
    let mut path = RigDef::path_for(model);
    if binary {
        path = path.to_binary();
    }
    let bytes = ctx.read_asset_bytes(resolve(root, &path)).await.ok()?;
    match RigDef::decode(&bytes) {
        Ok(rig) => Some(Arc::new(rig)),
        Err(error) => {
            warn!("rig {} is damaged: {error}", path.as_str());
            None
        }
    }
}

pub(crate) async fn read_rigs(
    entities: &[EntityDef],
    root: &bevy::asset::AssetPath<'static>,
    ctx: &mut LoadContext<'_>,
) -> HashMap<AssetRef, Arc<RigDef>> {
    let binary = ctx
        .path()
        .path()
        .extension()
        .is_some_and(|extension| extension == "bin");
    let mut rigs = HashMap::default();
    for entity in entities {
        let animated = entity
            .components
            .iter()
            .any(|component| matches!(component, ComponentDef::Animator(_)));
        let model = entity
            .components
            .iter()
            .find_map(|component| match component {
                ComponentDef::Model(model) => Some(&model.source),
                _ => None,
            });
        let (true, Some(model)) = (animated, model) else {
            continue;
        };
        if rigs.contains_key(model) {
            continue;
        }
        if let Some(rig) = read_rig(model, binary, root, ctx).await {
            rigs.insert(model.clone(), rig);
        }
    }
    rigs
}

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(let_go).add_systems(
        PostUpdate,
        (follow_goals, solve).chain().in_set(MgeAnimSystems::Ik),
    );
}

/// Where an entity is in the world by the transforms of this frame.
pub(crate) fn world_of(
    entity: Entity,
    parents: &Query<&ChildOf>,
    transforms: &Query<&Transform>,
) -> Affine3A {
    let mut matrix = Affine3A::IDENTITY;
    for at in std::iter::once(entity).chain(parents.iter_ancestors(entity)) {
        if let Ok(transform) = transforms.get(at) {
            matrix = transform.compute_affine() * matrix;
        }
    }
    matrix
}

pub(crate) fn follow_goals(
    goals: Query<(Entity, &IkGoal)>,
    parents: Query<&ChildOf>,
    transforms: Query<&Transform>,
    mut animators: Query<&mut MgeAnimator>,
) {
    for (entity, goal) in &goals {
        let Ok(mut animator) = animators.get_mut(goal.animator) else {
            continue;
        };
        // global transforms are those of the frame before
        let place = world_of(entity, &parents, &transforms);
        let (_, rotation, position) = place.to_scale_rotation_translation();
        let target = IkTarget {
            position,
            rotation: Some(rotation),
            pole: None,
            weight: goal.weight,
        };
        if animator.ik(&goal.chain) != Some(target) {
            animator.set_ik_with(&goal.chain, target);
        }
    }
}

fn let_go(gone: On<Remove<IkGoal>>, goals: Query<&IkGoal>, mut animators: Query<&mut MgeAnimator>) {
    if let Ok(goal) = goals.get(gone.entity)
        && let Ok(mut animator) = animators.get_mut(goal.animator)
    {
        animator.clear_ik(&goal.chain);
    }
}

#[derive(Default)]
struct Scratch {
    ik: IkScratch,
    pose: Vec<BoneTransform>,
    held: Vec<Quat>,
    touched: Vec<usize>,
}

/// Moves a fade towards its end, true once it has faded out for good.
fn fade(value: &mut f32, on: bool, delta: f32, seconds: f32) -> bool {
    let step = if seconds > 0.0 { delta / seconds } else { 1.0 };
    *value = match on {
        true => (*value + step).min(1.0),
        false => (*value - step).max(0.0),
    };
    !on && *value <= 0.0
}

fn solve(
    time: Res<Time>,
    mut animators: Query<
        (
            Entity,
            &mut MgeAnimator,
            Ref<MgeSkeleton>,
            &MgePose,
            Option<&MgeRig>,
        ),
        Without<crate::ragdoll::Limp>,
    >,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
    mut scratch: Local<Scratch>,
) {
    let delta = time.delta_secs();
    let scratch = &mut *scratch;
    for (entity, mut animator, skeleton, base, rig) in &mut animators {
        if !animator.ik.busy() {
            continue;
        }
        // fading is no change anyone has to hear of
        let animator = animator.bypass_change_detection();
        let seconds = animator.ik_fade;
        let ik = &mut animator.ik;
        let bones = &skeleton.parents;
        let base = match base.local.len() == bones.len() {
            true => &base.local,
            false => &skeleton.rest,
        };
        scratch.pose.clear();
        scratch.pose.extend_from_slice(base);
        scratch.touched.clear();
        let bone = |name: &str| skeleton.names.iter().position(|bone| bone == name);

        // where the bones without one above them stand in the world
        let mut space: Option<Affine3A> = None;
        let said = &mut ik.uneven;
        let mut space_of = |root: usize, transforms: &Query<&mut Transform>| {
            *space.get_or_insert_with(|| {
                let mut matrix = Affine3A::IDENTITY;
                let below = skeleton.entities[root];
                for above in parents.iter_ancestors(below) {
                    if let Ok(transform) = transforms.get(above) {
                        matrix = transform.compute_affine() * matrix;
                    }
                }
                let (scale, _, _) = matrix.to_scale_rotation_translation();
                let scale = scale.abs();
                if scale.max_element() - scale.min_element() > scale.max_element() * 1e-3 && !*said
                {
                    warn!(
                        "animator {entity} is scaled unevenly ({scale}), ik turns its bones wrong"
                    );
                    *said = true;
                }
                matrix.inverse()
            })
        };
        let root_of = |mut bone: usize| {
            while let Some(above) = bones[bone] {
                bone = above;
            }
            bone
        };

        if let Some((name, by)) = ik.shift.take() {
            if let Some(index) = bone(&name) {
                let to_bones = space_of(root_of(index), &transforms);
                let above = match bones[index] {
                    Some(parent) => bone_world(&scratch.pose, bones, parent),
                    None => Affine3A::IDENTITY,
                };
                let way = above
                    .inverse()
                    .transform_vector3(to_bones.transform_vector3(by));
                scratch.pose[index].translation += way;
                scratch.touched.push(index);
            }
            // a shift of nothing was the last one, the bone is back where the clip has it
            if by != Vec3::ZERO {
                ik.shift = Some((name, by));
            }
        }

        for reach in &mut ik.reaches {
            if skeleton.is_changed() {
                reach.links = None;
            }
            if reach.links.is_none() {
                let chain = ik
                    .chains
                    .iter()
                    .chain(rig.iter().flat_map(|rig| &rig.0.ik_chains))
                    .find(|chain| chain.name == reach.chain);
                let found = chain.and_then(|chain| {
                    let links = ik_chain(bones, bone(&chain.tip)?, chain.length as usize);
                    let pole = chain.pole.as_deref().and_then(bone);
                    (links.len() > 1).then(|| (links, pole, chain.clone()))
                });
                if found.is_none() && ik.unknown.as_deref() != Some(&reach.chain) {
                    warn!("animator {entity} has no ik chain named {:?}", reach.chain);
                    ik.unknown = Some(reach.chain.clone());
                }
                reach.links = found;
            }
            fade(&mut reach.fade, reach.on, delta, seconds);
            let Some((links, pole, chain)) = &reach.links else {
                continue;
            };
            scratch.touched.extend_from_slice(links);
            let weight = (reach.target.weight * chain.weight * reach.fade).clamp(0.0, 1.0);
            if weight <= 0.0 {
                continue;
            }
            let to_bones = space_of(root_of(links[0]), &transforms);
            let (_, turned, _) = to_bones.to_scale_rotation_translation();
            let aim = IkAim {
                target: to_bones.transform_point3(reach.target.position),
                pole: match reach.target.pole {
                    Some(pole) => Some(to_bones.transform_point3(pole)),
                    None => pole
                        .map(|pole| Vec3::from(bone_world(&scratch.pose, bones, pole).translation)),
                },
                facing: reach
                    .target
                    .rotation
                    .filter(|_| chain.rotate_tip)
                    .map(|rotation| turned * rotation),
            };
            scratch.held.clear();
            scratch
                .held
                .extend(links.iter().map(|link| scratch.pose[*link].rotation));
            solve_ik_with(&mut scratch.ik, &mut scratch.pose, bones, links, aim);
            if weight < 1.0 {
                for (link, held) in links.iter().zip(&scratch.held) {
                    let solved = scratch.pose[*link].rotation;
                    scratch.pose[*link].rotation = held.slerp(solved, weight);
                }
            }
        }

        for look in &mut ik.looks {
            fade(&mut look.fade, look.on, delta, seconds);
            let Some(index) = bone(&look.bone) else {
                if ik.unknown.as_deref() != Some(&look.bone) {
                    warn!("animator {entity} has no bone named {:?}", look.bone);
                    ik.unknown = Some(look.bone.clone());
                }
                continue;
            };
            scratch.touched.push(index);
            let to_bones = space_of(root_of(index), &transforms);
            // models face along z while they rest
            let (_, rest, _) =
                bone_world(&skeleton.rest, bones, index).to_scale_rotation_translation();
            look_at(
                &mut scratch.pose,
                bones,
                index,
                rest.inverse() * Vec3::Z,
                to_bones.transform_point3(look.target),
                look.limit,
                look.weight * look.fade,
            );
        }

        for index in &scratch.touched {
            if let Ok(mut transform) = transforms.get_mut(skeleton.entities[*index]) {
                let bone = scratch.pose[*index];
                transform.set_if_neq(Transform {
                    translation: bone.translation,
                    rotation: bone.rotation,
                    scale: bone.scale,
                });
            }
        }
        // what has faded out left its bones where the clips have them
        ik.reaches.retain(|reach| reach.on || reach.fade > 0.0);
        ik.looks.retain(|look| look.on || look.fade > 0.0);
    }
}
