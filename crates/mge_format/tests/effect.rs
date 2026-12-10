use mge_format::*;

fn sparks() -> EffectDef {
    EffectDef {
        emitters: vec![
            EmitterDef {
                name: "sparks".into(),
                texture: Some(AssetRef::new("assets/spark.png")),
                blend: EffectBlend::Additive,
                space: EffectSpace::Local,
                frame_mode: FrameMode::Fixed(2),
                bursts: vec![BurstDef {
                    time: 0.1,
                    count: FloatRange::new(8.0, 12.0),
                }],
                shape: EmitShape::Sphere {
                    radius: 0.5,
                    surface: true,
                },
                color_over_life: EffectGradient {
                    stops: vec![(0.0, Rgba::WHITE), (1.0, Rgba::rgb(1.0, 0.2, 0.0))],
                },
                ..Default::default()
            },
            EmitterDef::default(),
        ],
    }
}

#[test]
fn effects_round_trip() {
    let effect = sparks();
    assert_eq!(
        EffectDef::from_ron(&effect.to_ron().unwrap()).unwrap(),
        effect
    );
    assert_eq!(
        EffectDef::decode(&effect.to_bytes().unwrap()).unwrap(),
        effect
    );
    // a hand-written emitter only says what differs
    let short: EmitterDef = ron::from_str("(rate: 5.0)").unwrap();
    assert_eq!(short.rate, 5.0);
    assert_eq!(short.max_particles, 256);
    assert_eq!(short.alpha_over_life, EffectCurve::line(1.0, 0.0));
    assert_eq!(
        AssetRef::new("vfx/sparks.vfx.ron").document_kind(),
        Some("vfx")
    );

    let mut entity = EntityDef::new(EntityId(1), "fire");
    entity
        .components
        .push(ComponentDef::ParticleEmitter(ParticleEmitterDef {
            effect: Some(AssetRef::new("vfx/sparks.vfx.ron")),
            ..Default::default()
        }));
    let mut seen = Vec::new();
    entity.visit_refs(&mut |file| seen.push(file.as_str().to_owned()));
    assert_eq!(seen, ["vfx/sparks.vfx.ron"]);
    let map = MapDef {
        entities: vec![entity],
        ..Default::default()
    };
    assert_eq!(MapDef::from_bytes(&map.to_bytes().unwrap()).unwrap(), map);

    let mut seen = Vec::new();
    sparks().visit_refs(&mut |file| seen.push(file.as_str().to_owned()));
    assert_eq!(seen, ["assets/spark.png"]);
}

#[test]
fn curves_interpolate_between_keys() {
    let curve = EffectCurve {
        keys: vec![(0.0, 0.0), (0.5, 2.0), (1.0, 1.0)],
    };
    assert_eq!(curve.sample(0.25), 1.0);
    assert_eq!(curve.sample(0.5), 2.0);
    assert_eq!(curve.sample(0.75), 1.5);
    assert!(EffectCurve::constant(3.0).is_constant());
    assert!(!curve.is_constant());
}

#[test]
fn curves_clamp_outside_their_keys() {
    let curve = EffectCurve {
        keys: vec![(0.2, 4.0), (0.8, 6.0)],
    };
    assert_eq!(curve.sample(-1.0), 4.0);
    assert_eq!(curve.sample(0.0), 4.0);
    assert_eq!(curve.sample(1.0), 6.0);
    assert_eq!(curve.sample(9.0), 6.0);
    assert_eq!(EffectCurve { keys: Vec::new() }.sample(0.5), 1.0);
}

#[test]
fn adding_a_key_keeps_them_sorted() {
    let mut curve = EffectCurve::line(1.0, 0.0);
    assert_eq!(curve.insert(0.5, 3.0), Some(1));
    assert_eq!(curve.insert(0.25, 2.0), Some(1));
    let times: Vec<f32> = curve.keys.iter().map(|key| key.0).collect();
    assert_eq!(times, [0.0, 0.25, 0.5, 1.0]);
    while curve.insert(0.9, 0.0).is_some() {}
    assert_eq!(curve.keys.len(), MAX_KEYS);
}

#[test]
fn end_keys_stay_at_the_ends() {
    let mut curve = EffectCurve {
        keys: vec![(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)],
    };
    curve.set(0, 0.4, 2.0);
    curve.set(2, 0.1, 3.0);
    assert_eq!((curve.keys[0], curve.keys[2]), ((0.0, 2.0), (1.0, 3.0)));
    // a key in between does not pass its neighbours
    curve.set(1, 7.0, 1.0);
    assert_eq!(curve.keys[1].0, 1.0);
    assert!(curve.remove(0));
    assert_eq!(curve.keys, [(0.0, 1.0), (1.0, 3.0)]);
    assert!(!curve.remove(0));
}

#[test]
fn gradients_blend_stops() {
    let mut gradient = EffectGradient {
        stops: vec![(0.0, Rgba::BLACK), (1.0, Rgba::WHITE)],
    };
    assert_eq!(gradient.sample(0.5), Rgba([0.5, 0.5, 0.5, 1.0]));
    assert_eq!(gradient.sample(-1.0), Rgba::BLACK);
    assert_eq!(gradient.sample(2.0), Rgba::WHITE);
    assert_eq!(gradient.insert(0.5), Some(1));
    assert_eq!(gradient.stops[1].1, Rgba([0.5, 0.5, 0.5, 1.0]));
    // a stop dragged past another keeps its colour
    assert_eq!(gradient.slide(0, 0.75), 1);
    assert_eq!(gradient.stops[1], (0.75, Rgba::BLACK));
    assert_eq!(
        EffectGradient { stops: Vec::new() }.sample(0.3),
        Rgba::WHITE
    );
}
