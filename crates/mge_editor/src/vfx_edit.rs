//! What the vfx workspace shows, and the edits of its panels.

use std::collections::HashSet;

use bevy::math::Vec3;
use mge_format::{
    BurstDef, EffectBlend, EffectCurve, EffectDef, EffectGradient, EmitShape, EmitterDef,
    FloatRange, Rgba,
};

use crate::project::EffectDoc;

/// What is behind the effect on the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backdrop {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone)]
pub struct VfxEdit {
    /// Name of the effect that is shown.
    pub doc: Option<String>,
    pub emitter: usize,
    /// Emitters not shown on the stage. Not stored.
    pub hidden: HashSet<usize>,
    /// Starts the effect again when it is over.
    pub repeat: bool,
    pub slow: bool,
    /// Moves the emitter in circles, shows what world and local space do.
    pub moving: bool,
    pub backdrop: Backdrop,
    /// Set by a panel, the stage starts the effect again.
    pub restart: bool,
    /// Particles alive on the stage.
    pub particles: usize,
    pub renaming: Option<(usize, String, bool)>,
}

impl Default for VfxEdit {
    fn default() -> Self {
        Self {
            doc: None,
            emitter: 0,
            hidden: HashSet::new(),
            repeat: true,
            slow: false,
            moving: false,
            backdrop: Backdrop::Dark,
            restart: false,
            particles: 0,
            renaming: None,
        }
    }
}

impl VfxEdit {
    /// What the camera looks at: room for an effect of a few metres.
    pub fn frame(&self) -> Option<(Vec3, f32)> {
        Some((Vec3::Y * 1.5, 6.0))
    }

    /// Forgets the effect, the options of the stage stay.
    pub fn close(&mut self) {
        self.doc = None;
        self.emitter = 0;
        self.hidden.clear();
        self.renaming = None;
        self.particles = 0;
    }
}

/// A name no other emitter of the effect has.
pub fn free_name(doc: &EffectDoc, base: &str) -> String {
    let taken = |name: &str| doc.def.emitters.iter().any(|emitter| emitter.name == name);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|number| format!("{base} {number}"))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

/// Adds an emitter behind the others and gives its place.
pub fn add_emitter(doc: &mut EffectDoc) -> usize {
    doc.checkpoint(false);
    let name = free_name(doc, "emitter");
    doc.def.emitters.push(EmitterDef {
        name,
        ..Default::default()
    });
    doc.touch();
    doc.def.emitters.len() - 1
}

pub fn duplicate_emitter(doc: &mut EffectDoc, index: usize) -> Option<usize> {
    let mut copy = doc.def.emitters.get(index)?.clone();
    doc.checkpoint(false);
    copy.name = free_name(doc, &copy.name);
    doc.def.emitters.insert(index + 1, copy);
    doc.touch();
    Some(index + 1)
}

/// An effect keeps at least one emitter.
pub fn delete_emitter(doc: &mut EffectDoc, index: usize) -> bool {
    if doc.def.emitters.len() < 2 || index >= doc.def.emitters.len() {
        return false;
    }
    doc.checkpoint(false);
    let gone = doc.def.emitters.remove(index).name;
    // what emitted into it emits nothing now
    for emitter in &mut doc.def.emitters {
        emitter.sub_emitters.retain(|sub| sub.emitter != gone);
    }
    doc.touch();
    true
}

/// Gives an emitter another name, the sub emitters that name it follow.
pub fn rename_emitter(doc: &mut EffectDoc, index: usize, name: &str) -> bool {
    let name = name.trim();
    let Some(old) = doc
        .def
        .emitters
        .get(index)
        .map(|emitter| emitter.name.clone())
    else {
        return false;
    };
    // sub emitters name theirs, two of one name could not be told apart
    let taken = doc.def.emitters.iter().any(|emitter| emitter.name == name);
    if name.is_empty() || old == name || taken {
        return false;
    }
    doc.checkpoint(false);
    doc.def.emitters[index].name = name.to_owned();
    for emitter in &mut doc.def.emitters {
        for sub in &mut emitter.sub_emitters {
            if sub.emitter == old {
                sub.emitter = name.to_owned();
            }
        }
    }
    doc.touch();
    true
}

/// Moves an emitter in front of the one at `to`, or behind all of them.
pub fn move_emitter(doc: &mut EffectDoc, from: usize, to: usize) -> Option<usize> {
    let count = doc.def.emitters.len();
    if from >= count || to > count || to == from || to == from + 1 {
        return None;
    }
    doc.checkpoint(false);
    let emitter = doc.def.emitters.remove(from);
    let at = if to > from { to - 1 } else { to };
    doc.def.emitters.insert(at, emitter);
    doc.touch();
    Some(at)
}

/// Effects a project can start from.
pub const STARTERS: [&str; 3] = ["click_burst", "coin_pop", "smoke"];

fn once(name: &str, count: FloatRange) -> EmitterDef {
    EmitterDef {
        name: name.into(),
        rate: 0.0,
        bursts: vec![BurstDef { time: 0.0, count }],
        duration: 0.0,
        looping: false,
        ..Default::default()
    }
}

/// One of the [`STARTERS`].
pub fn starter(name: &str) -> Option<EffectDef> {
    let emitters = match name {
        "click_burst" => vec![EmitterDef {
            blend: EffectBlend::Additive,
            max_particles: 32,
            shape: EmitShape::Sphere {
                radius: 0.05,
                surface: true,
            },
            lifetime: FloatRange::new(0.3, 0.5),
            speed: FloatRange::new(2.0, 4.0),
            size: FloatRange::new(0.08, 0.14),
            gravity: Vec3::new(0.0, -4.0, 0.0),
            drag: 1.5,
            size_over_life: EffectCurve::line(1.0, 0.2),
            color_over_life: EffectGradient {
                stops: vec![
                    (0.0, Rgba::rgb(1.0, 0.95, 0.6)),
                    (1.0, Rgba::rgb(1.0, 0.35, 0.05)),
                ],
            },
            stretch: 0.05,
            ..once("sparks", FloatRange::new(14.0, 18.0))
        }],
        "coin_pop" => vec![
            EmitterDef {
                max_particles: 16,
                shape: EmitShape::Cone {
                    angle: 20.0,
                    radius: 0.05,
                },
                lifetime: FloatRange::new(0.7, 0.9),
                speed: FloatRange::new(3.0, 4.5),
                size: FloatRange::new(0.16, 0.2),
                color: Rgba::rgb(1.0, 0.72, 0.1),
                gravity: Vec3::new(0.0, -9.0, 0.0),
                alpha_over_life: EffectCurve {
                    keys: vec![(0.0, 1.0), (0.7, 1.0), (1.0, 0.0)],
                },
                ..once("coins", FloatRange::new(5.0, 7.0))
            },
            EmitterDef {
                blend: EffectBlend::Additive,
                max_particles: 2,
                shape: EmitShape::Point,
                lifetime: FloatRange::fixed(0.2),
                speed: FloatRange::fixed(0.0),
                size: FloatRange::fixed(0.7),
                color: Rgba::rgb(1.0, 0.85, 0.4),
                size_over_life: EffectCurve {
                    keys: vec![(0.0, 0.3), (0.3, 1.0), (1.0, 0.6)],
                },
                ..once("glint", FloatRange::fixed(1.0))
            },
        ],
        "smoke" => vec![EmitterDef {
            name: "smoke".into(),
            max_particles: 64,
            rate: 8.0,
            shape: EmitShape::Cone {
                angle: 12.0,
                radius: 0.15,
            },
            lifetime: FloatRange::new(2.0, 3.0),
            speed: FloatRange::new(0.5, 0.9),
            size: FloatRange::new(0.4, 0.6),
            rotation: FloatRange::new(0.0, 360.0),
            spin: FloatRange::new(-20.0, 20.0),
            color: Rgba::rgb(0.35, 0.35, 0.38),
            gravity: Vec3::new(0.0, 0.2, 0.0),
            drag: 0.3,
            size_over_life: EffectCurve::line(1.0, 2.5),
            alpha_over_life: EffectCurve {
                keys: vec![(0.0, 0.0), (0.15, 0.5), (1.0, 0.0)],
            },
            ..Default::default()
        }],
        _ => return None,
    };
    Some(EffectDef { emitters })
}

#[cfg(test)]
mod tests {
    use mge_format::AssetRef;

    use super::*;

    fn doc() -> EffectDoc {
        let mut doc = EffectDoc::new(
            "fx".into(),
            AssetRef::new("vfx/fx.vfx.ron"),
            EffectDef::default(),
        );
        for name in ["a", "b", "c"] {
            let at = add_emitter(&mut doc);
            doc.def.emitters[at].name = name.into();
        }
        doc.def.emitters.remove(0);
        doc
    }

    fn names(doc: &EffectDoc) -> Vec<&str> {
        doc.def
            .emitters
            .iter()
            .map(|emitter| emitter.name.as_str())
            .collect()
    }

    #[test]
    fn an_emitter_takes_no_name_another_has() {
        let mut doc = doc();
        let other = names(&doc)[1].to_owned();
        assert!(!rename_emitter(&mut doc, 0, &other));
        assert!(rename_emitter(&mut doc, 0, "d"));
        assert_eq!(names(&doc)[..2], ["d", other.as_str()]);
    }

    #[test]
    fn emitters_are_moved_and_copied() {
        let mut doc = doc();
        assert_eq!(move_emitter(&mut doc, 0, 3), Some(2));
        assert_eq!(names(&doc), ["b", "c", "a"]);
        assert_eq!(move_emitter(&mut doc, 2, 0), Some(0));
        assert_eq!(names(&doc), ["a", "b", "c"]);
        // next to itself is no move
        assert_eq!(move_emitter(&mut doc, 1, 2), None);
        assert_eq!(duplicate_emitter(&mut doc, 0), Some(1));
        assert_eq!(names(&doc), ["a", "a 2", "b", "c"]);
        doc.undo();
        assert_eq!(names(&doc), ["a", "b", "c"]);
    }

    #[test]
    fn sub_emitters_follow_renames_and_go_with_deletes() {
        let mut doc = doc();
        let sub = |name: &str| mge_format::SubEmitterDef {
            emitter: name.into(),
            ..Default::default()
        };
        doc.def.emitters[0].sub_emitters = vec![sub("b"), sub("c")];
        assert!(rename_emitter(&mut doc, 1, " sparks "));
        assert_eq!(doc.def.emitters[0].sub_emitters[0].emitter, "sparks");
        assert!(!rename_emitter(&mut doc, 1, "sparks"));
        assert!(delete_emitter(&mut doc, 2));
        assert_eq!(doc.def.emitters[0].sub_emitters, vec![sub("sparks")]);
    }

    #[test]
    fn the_last_emitter_stays() {
        let mut doc = doc();
        assert!(delete_emitter(&mut doc, 0));
        assert!(delete_emitter(&mut doc, 0));
        assert!(!delete_emitter(&mut doc, 0));
        assert_eq!(names(&doc), ["c"]);
    }

    #[test]
    fn every_starter_is_an_effect() {
        for name in STARTERS {
            let def = starter(name).unwrap();
            assert!(!def.emitters.is_empty(), "{name}");
            // only the smoke goes on for ever
            let endless = def.emitters.iter().any(|emitter| emitter.looping);
            assert_eq!(endless, name == "smoke", "{name}");
        }
        assert!(starter("nothing").is_none());
    }
}
