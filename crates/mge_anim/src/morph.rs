use mge_format::{AnimClipDef, AnimatorDef};

#[cfg(test)]
use crate::Step;
use crate::{ClipInfo, Machine, Sample, eval};

/// Which morph targets of a model the tracks of a clip weigh.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MorphBinding {
    /// Track of the clip and the target it weighs, a track without a mesh weighs every
    /// target of its name.
    pub pairs: Vec<(usize, usize)>,
}

impl MorphBinding {
    /// `targets` are the morph targets of a model, each the name of its mesh and its own.
    pub fn new<M: AsRef<str>, T: AsRef<str>>(clip: &AnimClipDef, targets: &[(M, T)]) -> Self {
        let mut pairs = Vec::new();
        for (track, def) in clip.morphs.iter().enumerate() {
            for (slot, (mesh, target)) in targets.iter().enumerate() {
                let fits = def.mesh.is_empty() || def.mesh == mesh.as_ref();
                if fits && def.target == target.as_ref() {
                    pairs.push((track, slot));
                }
            }
        }
        Self { pairs }
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }
}

/// Writes the weights a clip gives at a time, targets it does not name are left alone.
pub fn sample_morphs(clip: &AnimClipDef, binding: &MorphBinding, time: f32, out: &mut [f32]) {
    for (track, slot) in &binding.pairs {
        let value = clip
            .morphs
            .get(*track)
            .and_then(|def| eval(&def.weight, time));
        if let (Some(value), Some(out)) = (value, out.get_mut(*slot)) {
            *out = value;
        }
    }
}

/// Buffers [`morph_layers`] works in, kept to save their allocation.
#[derive(Default)]
pub struct MorphScratch {
    samples: Vec<Sample>,
    layer: Vec<f32>,
    cover: Vec<f32>,
}

/// The morph weights of everything a machine plays, one per target.
///
/// A target no clip of the animator weighs right now stays `None`. Weights blend as plain
/// numbers by what each clip counts for, an additive layer adds, masks do not reach them.
pub fn morph_layers<'a>(
    def: &AnimatorDef,
    machine: &Machine,
    infos: &[ClipInfo],
    clip: &dyn Fn(u32) -> Option<(&'a AnimClipDef, &'a MorphBinding)>,
    targets: usize,
    scratch: &mut MorphScratch,
    out: &mut Vec<Option<f32>>,
) {
    out.clear();
    out.resize(targets, None);

    for (index, layer) in def.layers.iter().enumerate() {
        let Some(state) = machine.layers.get(index) else {
            break;
        };
        let amount = match index {
            0 => 1.0,
            _ => state.weight.clamp(0.0, 1.0),
        };
        if amount <= 0.0 {
            continue;
        }
        scratch.samples.clear();
        machine.samples(def, infos, index, &mut scratch.samples);
        scratch.layer.clear();
        scratch.layer.resize(targets, 0.0);
        scratch.cover.clear();
        scratch.cover.resize(targets, 0.0);

        for sample in &scratch.samples {
            if sample.weight <= 0.0 {
                continue;
            }
            let Some((clip, binding)) = clip(sample.clip) else {
                continue;
            };
            for (track, slot) in &binding.pairs {
                let value = clip
                    .morphs
                    .get(*track)
                    .and_then(|def| eval(&def.weight, sample.time));
                let (Some(value), true) = (value, *slot < targets) else {
                    continue;
                };
                scratch.layer[*slot] += value * sample.weight;
                scratch.cover[*slot] += sample.weight;
            }
        }

        for (slot, out) in out.iter_mut().enumerate().take(targets) {
            let (cover, sum) = (scratch.cover[slot], scratch.layer[slot]);
            if cover <= 0.0 {
                continue;
            }
            // what the other clips of the layer leave open goes back to zero
            let value = sum / cover.max(1.0);
            let by = amount * cover.min(1.0);
            let had = out.unwrap_or(0.0);
            *out = Some(match (index, layer.additive) {
                (0, _) => value,
                (_, true) => had + sum / cover * by,
                (_, false) => had + (sum / cover - had) * by,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{LayerDef, NamedRef, ScalarCurve, ScalarKey};

    use super::*;

    fn held(target: &str, weight: f32) -> AnimClipDef {
        let mut clip = AnimClipDef::new(1.0);
        clip.morph_mut("", target).weight = ScalarCurve {
            keys: vec![ScalarKey::new(0.0, weight)],
        };
        clip
    }

    fn named(name: &str) -> NamedRef {
        NamedRef {
            name: name.into(),
            path: mge_format::AssetRef(format!("{name}.anim.ron")),
        }
    }

    const TARGETS: [(&str, &str); 3] = [("face", "smile"), ("face", "blink"), ("hat", "smile")];

    #[test]
    fn tracks_find_their_targets_by_name() {
        let mut clip = held("smile", 0.5);
        clip.morph_mut("hat", "blink");
        clip.morph_mut("face", "blink").weight = ScalarCurve {
            keys: vec![ScalarKey::new(0.0, 0.0), {
                let mut key = ScalarKey::new(1.0, 1.0);
                key.interp = mge_format::Interp::Linear;
                key
            }],
        };
        let binding = MorphBinding::new(&clip, &TARGETS);
        // without a mesh a track weighs every target of its name
        assert_eq!(binding.pairs, vec![(0, 0), (0, 2), (2, 1)]);
        let mut out = [9.0; 3];
        sample_morphs(&clip, &binding, 1.0, &mut out);
        assert_eq!(out, [0.5, 1.0, 0.5]);
        assert!(MorphBinding::new(&AnimClipDef::new(1.0), &TARGETS).is_empty());
    }

    #[test]
    fn weights_blend_by_what_each_clip_counts_for() {
        let clips = [held("smile", 1.0), held("blink", 0.5)];
        let bindings = clips.clone().map(|clip| MorphBinding::new(&clip, &TARGETS));
        let infos = [ClipInfo {
            duration: 1.0,
            looping: true,
        }; 2];
        let mut def = AnimatorDef::of_clips(vec![named("smile"), named("blink")]);
        let mut machine = Machine::new(&def);
        let clip = |index: u32| Some((&clips[index as usize], &bindings[index as usize]));
        let mut scratch = MorphScratch::default();
        let mut out = Vec::new();

        morph_layers(&def, &machine, &infos, &clip, 3, &mut scratch, &mut out);
        assert_eq!(out, vec![Some(1.0), None, Some(1.0)]);

        // half way over to a clip that does not smile
        machine.go(&def, 0, &[1], 1.0, 0.0);
        machine.advance(&def, &infos, 0.5, &mut Step::default());
        morph_layers(&def, &machine, &infos, &clip, 3, &mut scratch, &mut out);
        let got: Vec<f32> = out.iter().map(|weight| weight.unwrap()).collect();
        assert!(
            (got[0] - 0.5).abs() < 1e-4 && (got[1] - 0.25).abs() < 1e-4,
            "{got:?}"
        );

        // a second layer adds its own on top, as much as it weighs
        let mut face = LayerDef::new("face");
        face.additive = true;
        face.states = def.layers[0].states.clone();
        face.default_state = 1;
        def.layers.push(face);
        let mut machine = Machine::new(&def);
        machine.layers[1].weight = 0.5;
        morph_layers(&def, &machine, &infos, &clip, 3, &mut scratch, &mut out);
        assert_eq!(out, vec![Some(1.0), Some(0.25), Some(1.0)]);
        def.layers[1].additive = false;
        def.layers[1].default_state = 0;
        def.layers[0].default_state = 1;
        let mut machine = Machine::new(&def);
        machine.layers[1].weight = 0.5;
        morph_layers(&def, &machine, &infos, &clip, 3, &mut scratch, &mut out);
        assert_eq!(out, vec![Some(0.5), Some(0.5), Some(0.5)]);
    }

    /// Not a test of what is right: prints what the shapes of a face cost a frame.
    ///
    /// `cargo test -p mge_anim --release face -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn a_face_of_many_shapes_is_cheap() {
        const SHAPES: usize = 52;
        const FACES: usize = 100;
        const FRAMES: usize = 300;
        let names: Vec<(String, String)> = (0..SHAPES)
            .map(|shape| ("Face".to_owned(), format!("shape{shape}")))
            .collect();
        let mut clip = AnimClipDef::new(1.0);
        for (index, (mesh, target)) in names.iter().enumerate() {
            let keys = (0..=30).map(|frame| {
                let time = frame as f32 / 30.0;
                ScalarKey::new(time, (time * 6.0 + index as f32).sin().abs())
            });
            clip.morph_mut(mesh, target).weight = ScalarCurve {
                keys: keys.collect(),
            };
        }
        let binding = MorphBinding::new(&clip, &names);
        let mut out = vec![0.0; SHAPES];
        let start = std::time::Instant::now();
        for frame in 0..FRAMES {
            for _ in 0..FACES {
                sample_morphs(&clip, &binding, frame as f32 / FRAMES as f32, &mut out);
            }
        }
        let took = start.elapsed().as_secs_f64() * 1000.0 / FRAMES as f64;
        println!("{FACES} faces of {SHAPES} shapes: {took:.3} ms a frame");
    }
}
