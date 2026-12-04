//! Lights and ambient light following the sky.

use bevy::prelude::*;
use mge_format::{BodyLight, EntityId, MAX_SKY_BODIES, SkyBodyKind, SkyDef, SkyState};

use super::{MapSky, SkyConfig, SkyMoon, SkyStatus, SkySun, TimeOfDay};
use crate::assets::color_of;
use crate::components::{MgeEntity, MgeSpawned, PrefabInstance};

/// Marks what the sky spawned below a map root, kept when the map respawns.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SkyChild;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Slot {
    #[default]
    None,
    Own(Entity),
    Linked {
        id: EntityId,
        entity: Option<Entity>,
    },
}

/// The light of every body, same order as the bodies of the sky.
#[derive(Component, Debug, Default)]
pub(crate) struct SkyLights(Vec<Slot>);

/// What a linked light looks like without the sky, and what the sky made of it.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SkyLightBase {
    illuminance: f32,
    color: Color,
    rotation: Quat,
    shadows: bool,
    applied_illuminance: f32,
    applied_color: Color,
    applied_rotation: Quat,
    applied_shadows: bool,
}

type LightQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut DirectionalLight,
        &'static mut Transform,
        &'static mut Visibility,
        Option<&'static mut SkyLightBase>,
    ),
>;

/// Rotation of a light that shines from `direction` onto the scene.
fn facing(direction: Vec3) -> Quat {
    let up = if direction.y.abs() > 0.99 {
        Vec3::X
    } else {
        Vec3::Y
    };
    Transform::default().looking_to(-direction, up).rotation
}

fn mark(commands: &mut Commands, entity: Entity, kind: SkyBodyKind, index: usize) {
    let Ok(mut entity) = commands.get_entity(entity) else {
        return;
    };
    match kind {
        SkyBodyKind::Sun => entity.try_remove::<SkyMoon>().try_insert(SkySun(index)),
        SkyBodyKind::Moon => entity.try_remove::<SkySun>().try_insert(SkyMoon(index)),
    };
}

fn release(commands: &mut Commands, lights: &mut LightQuery, slot: &mut Slot) {
    match std::mem::take(slot) {
        Slot::None | Slot::Linked { entity: None, .. } => {}
        Slot::Own(entity) => {
            if let Ok(mut entity) = commands.get_entity(entity) {
                entity.try_despawn();
            }
        }
        Slot::Linked {
            entity: Some(entity),
            ..
        } => {
            if let Ok((mut light, mut transform, _, Some(base))) = lights.get_mut(entity) {
                light.illuminance = base.illuminance;
                light.color = base.color;
                light.shadow_maps_enabled = base.shadows;
                transform.rotation = base.rotation;
            }
            if let Ok(mut entity) = commands.get_entity(entity) {
                entity.try_remove::<(SkyLightBase, SkySun, SkyMoon)>();
            }
        }
    }
}

struct Drive<'a> {
    root: Entity,
    sky: &'a SkyDef,
    state: &'a SkyState,
    /// Look for linked lights and refresh names and markers.
    rescan: bool,
}

impl Drive<'_> {
    /// The one light that casts shadows, the strongest that wants to.
    ///
    /// Every directional light with shadows renders the scene once more per
    /// cascade, so a moon in the sky at noon must not cast next to the sun.
    fn caster(&self, lights: &LightQuery, slots: &[Slot]) -> Option<usize> {
        let strength = |index: usize| {
            let factor = self.state.bodies[index].light_factor;
            match self.sky.bodies[index].light {
                BodyLight::Own(light) if light.shadows => light.illuminance * factor,
                BodyLight::Linked { dim, .. } => {
                    let Some(Slot::Linked {
                        entity: Some(entity),
                        ..
                    }) = slots.get(index)
                    else {
                        return 0.0;
                    };
                    let Ok((light, _, _, base)) = lights.get(*entity) else {
                        return 0.0;
                    };
                    // what the light is set to, not what the sky made of it
                    let (illuminance, shadows) = match base {
                        Some(base) => (
                            if light.illuminance != base.applied_illuminance {
                                light.illuminance
                            } else {
                                base.illuminance
                            },
                            if light.shadow_maps_enabled != base.applied_shadows {
                                light.shadow_maps_enabled
                            } else {
                                base.shadows
                            },
                        ),
                        None => (light.illuminance, light.shadow_maps_enabled),
                    };
                    match (shadows, dim) {
                        (false, _) => 0.0,
                        (true, true) => illuminance * factor,
                        (true, false) => illuminance,
                    }
                }
                _ => 0.0,
            }
        };
        (0..self.state.bodies.len().min(MAX_SKY_BODIES))
            .filter(|index| strength(*index) > 0.0)
            .max_by(|a, b| strength(*a).total_cmp(&strength(*b)))
    }

    fn run(
        &self,
        commands: &mut Commands,
        lights: &mut LightQuery,
        slots: &mut Vec<Slot>,
        find: impl Fn(EntityId) -> Option<Entity>,
    ) {
        let count = self.sky.bodies.len().min(MAX_SKY_BODIES);
        if slots.len() < count {
            slots.resize(count, Slot::None);
        }
        // linked lights are found first, the caster is picked among them
        for (index, slot) in slots.iter_mut().enumerate().take(count) {
            let BodyLight::Linked { entity: id, .. } = self.sky.bodies[index].light else {
                continue;
            };
            let known = match *slot {
                Slot::Linked { id: own, entity } if own == id => entity,
                _ => {
                    release(commands, lights, slot);
                    None
                }
            };
            let entity = known
                .filter(|entity| lights.contains(*entity))
                .or_else(|| self.rescan.then(|| find(id)).flatten());
            *slot = Slot::Linked { id, entity };
        }
        let caster = self.caster(lights, slots);
        let sunset = color_of(self.sky.day.sunset_tint);
        for (index, slot) in slots.iter_mut().enumerate() {
            let Some(body) = self.sky.bodies.get(index).filter(|_| index < count) else {
                release(commands, lights, slot);
                continue;
            };
            let at = self.state.bodies[index];
            let rotation = facing(at.direction);
            match body.light {
                BodyLight::None => release(commands, lights, slot),
                BodyLight::Own(def) => {
                    let illuminance = def.illuminance * at.light_factor;
                    let color = color_of(def.color).mix(&sunset, at.tint * 0.6);
                    let shadows = caster == Some(index);
                    let visibility = if at.light_factor > 0.0 {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    };
                    if let Slot::Own(entity) = *slot
                        && let Ok((mut light, mut transform, mut shown, _)) = lights.get_mut(entity)
                    {
                        if light.illuminance != illuminance
                            || light.color != color
                            || light.shadow_maps_enabled != shadows
                        {
                            light.illuminance = illuminance;
                            light.color = color;
                            light.shadow_maps_enabled = shadows;
                        }
                        if transform.rotation != rotation {
                            transform.rotation = rotation;
                        }
                        if *shown != visibility {
                            *shown = visibility;
                        }
                        if self.rescan {
                            commands
                                .entity(entity)
                                .try_insert(Name::new(body.name.clone()));
                            mark(commands, entity, body.kind(), index);
                        }
                        continue;
                    }
                    release(commands, lights, slot);
                    let entity = commands
                        .spawn((
                            Name::new(body.name.clone()),
                            SkyChild,
                            DirectionalLight {
                                color,
                                illuminance,
                                shadow_maps_enabled: shadows,
                                ..default()
                            },
                            Transform::from_rotation(rotation),
                            visibility,
                            ChildOf(self.root),
                        ))
                        .id();
                    mark(commands, entity, body.kind(), index);
                    *slot = Slot::Own(entity);
                }
                BodyLight::Linked {
                    entity: id,
                    dim,
                    tint,
                } => {
                    let known = match *slot {
                        Slot::Linked { id: own, entity } if own == id => entity,
                        _ => {
                            release(commands, lights, slot);
                            None
                        }
                    };
                    let entity = known
                        .filter(|entity| lights.contains(*entity))
                        .or_else(|| self.rescan.then(|| find(id)).flatten());
                    *slot = Slot::Linked { id, entity };
                    let Some(entity) = entity else {
                        continue;
                    };
                    let Ok((mut light, mut transform, _, base)) = lights.get_mut(entity) else {
                        continue;
                    };
                    let fresh = base.is_none();
                    let mut base = base.map(|base| *base).unwrap_or(SkyLightBase {
                        illuminance: light.illuminance,
                        color: light.color,
                        rotation: transform.rotation,
                        shadows: light.shadow_maps_enabled,
                        applied_illuminance: light.illuminance,
                        applied_color: light.color,
                        applied_rotation: transform.rotation,
                        applied_shadows: light.shadow_maps_enabled,
                    });
                    // values set from outside are the new ones to start from
                    if light.illuminance != base.applied_illuminance {
                        base.illuminance = light.illuminance;
                    }
                    if light.color != base.applied_color {
                        base.color = light.color;
                    }
                    if transform.rotation != base.applied_rotation {
                        base.rotation = transform.rotation;
                    }
                    if light.shadow_maps_enabled != base.applied_shadows {
                        base.shadows = light.shadow_maps_enabled;
                    }
                    base.applied_illuminance = if dim {
                        base.illuminance * at.light_factor
                    } else {
                        base.illuminance
                    };
                    base.applied_color = if tint {
                        base.color.mix(&sunset, at.tint * 0.6)
                    } else {
                        base.color
                    };
                    base.applied_rotation = rotation;
                    // a light that is dark has no shadows worth their views
                    base.applied_shadows = base.shadows
                        && base.applied_illuminance > 0.0
                        && caster.is_none_or(|caster| caster == index);
                    if light.illuminance != base.applied_illuminance
                        || light.color != base.applied_color
                        || light.shadow_maps_enabled != base.applied_shadows
                    {
                        light.illuminance = base.applied_illuminance;
                        light.color = base.applied_color;
                        light.shadow_maps_enabled = base.applied_shadows;
                    }
                    if transform.rotation != rotation {
                        transform.rotation = rotation;
                    }
                    commands.entity(entity).try_insert(base);
                    if fresh || self.rescan {
                        mark(commands, entity, body.kind(), index);
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn apply(
    mut commands: Commands,
    config: Res<SkyConfig>,
    clock: Res<TimeOfDay>,
    mut status: ResMut<SkyStatus>,
    mut removed: RemovedComponents<MapSky>,
    mut roots: Query<(
        Entity,
        Option<Ref<MapSky>>,
        &mut SkyLights,
        Option<Ref<MgeSpawned>>,
    )>,
    mut lights: ParamSet<(
        LightQuery,
        Query<
            (),
            (
                With<SkyLightBase>,
                Or<(Changed<DirectionalLight>, Changed<Transform>)>,
            ),
        >,
    )>,
    candidates: Query<(Entity, &MgeEntity), With<DirectionalLight>>,
    parents: Query<&ChildOf>,
    instances: Query<(), With<PrefabInstance>>,
    ambient: Option<Res<GlobalAmbientLight>>,
    clear: Option<Res<ClearColor>>,
) {
    let removed = removed.read().count() > 0;
    let dirty = removed
        || clock.is_changed()
        || config.is_changed()
        || status.is_changed()
        || !lights.p1().is_empty()
        || roots.iter().any(|(_, sky, _, spawned)| {
            sky.is_some_and(|sky| sky.is_changed())
                || spawned.is_some_and(|spawned| spawned.is_added())
        });
    if !dirty {
        return;
    }
    let mut lights = lights.p0();

    for (root, sky, mut slots, spawned) in &mut roots {
        let shown = config.enabled && status.map == Some(root);
        let Some(sky) = sky.filter(|_| shown) else {
            if slots.0.iter().any(|slot| *slot != Slot::None) {
                for slot in &mut slots.0 {
                    release(&mut commands, &mut lights, slot);
                }
            }
            continue;
        };
        let state = sky.0.sample(clock.hour, clock.day as f32);

        if config.drive_lights {
            // entities of the map itself, not of the prefabs placed in it
            let find = |id: EntityId| {
                candidates
                    .iter()
                    .filter(|(_, own)| own.id == id)
                    .map(|(entity, _)| entity)
                    .find(|entity| {
                        let mut at = *entity;
                        while let Ok(parent) = parents.get(at) {
                            at = parent.0;
                            if at == root {
                                return true;
                            }
                            if instances.contains(at) {
                                return false;
                            }
                        }
                        false
                    })
            };
            Drive {
                root,
                sky: &sky.0,
                state: &state,
                rescan: sky.is_changed()
                    || config.is_changed()
                    || spawned.is_some_and(|spawned| spawned.is_added()),
            }
            .run(&mut commands, &mut lights, &mut slots.0, find);
        } else {
            for slot in &mut slots.0 {
                release(&mut commands, &mut lights, slot);
            }
        }

        if config.drive_ambient {
            let lighting = &sky.0.lighting;
            let color = color_of(state.ambient_color);
            if lighting.drive_ambient
                && ambient.as_deref().is_none_or(|ambient| {
                    ambient.color != color || ambient.brightness != state.ambient_brightness
                })
            {
                commands.insert_resource(GlobalAmbientLight {
                    color,
                    brightness: state.ambient_brightness,
                    ..default()
                });
            }
            let horizon = color_of(state.horizon_color);
            if lighting.drive_clear_color && clear.as_deref().is_none_or(|clear| clear.0 != horizon)
            {
                commands.insert_resource(ClearColor(horizon));
            }
        }

        if status.state != state {
            status.state = state;
        }
    }
}
