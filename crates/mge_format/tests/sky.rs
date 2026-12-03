use mge_format::*;

fn sun_of(sky: &SkyDef, hour: f32) -> BodyState {
    sky.sample(hour, 0.0).bodies[0]
}

#[test]
fn the_sun_follows_the_clock() {
    let sky = SkyDef::default();
    assert!(sun_of(&sky, 12.0).elevation > 0.8);
    assert!(sun_of(&sky, 0.0).elevation < -0.8);
    assert!(sun_of(&sky, 6.0).elevation.abs() < 1e-4);
    assert!(sun_of(&sky, 18.0).elevation.abs() < 1e-4);
    // Rises at +X and sets at -X.
    assert!(sun_of(&sky, 6.0).direction.x > 0.99);
    assert!(sun_of(&sky, 18.0).direction.x < -0.99);

    for step in 0..96 {
        let state = sky.sample(step as f32 * 0.25, 0.0);
        for body in &state.bodies {
            assert!((body.direction.length() - 1.0).abs() < 1e-4);
            assert!((0.0..=1.0).contains(&body.light_factor));
        }
    }
}

#[test]
fn sunrise_and_sunset_move_the_horizon_crossing() {
    let mut sky = SkyDef::default();
    sky.cycle.sunrise = 4.0;
    sky.cycle.sunset = 21.0;
    assert!(sun_of(&sky, 4.0).elevation.abs() < 1e-4);
    assert!(sun_of(&sky, 21.0).elevation.abs() < 1e-4);
    assert!(sun_of(&sky, 5.0).elevation > 0.0);
    assert!(sun_of(&sky, 3.0).elevation < 0.0);
    assert!(sun_of(&sky, 22.0).elevation < 0.0);
}

#[test]
fn a_day_is_one_continuous_turn() {
    let cycle = CycleDef::default();
    let mut last = cycle.turns(0.0);
    for step in 1..=240 {
        let hour = step as f32 * 0.1;
        // Hour 24 wraps to 0, a day later.
        let turns = if step == 240 {
            1.0 + cycle.turns(0.0)
        } else {
            cycle.turns(hour)
        };
        assert!(turns > last && turns - last < 0.01, "jump at hour {hour}");
        last = turns;
    }

    // A slow moon does not jump at midnight or at sunrise.
    let mut sky = SkyDef::default();
    sky.bodies[1].orbit.period_days = 1.3;
    for (before, after) in [((23.999, 0.0), (0.0, 1.0)), ((5.999, 0.0), (6.001, 0.0))] {
        let a = sky.sample(before.0, before.1).bodies[1].direction;
        let b = sky.sample(after.0, after.1).bodies[1].direction;
        assert!(a.distance(b) < 0.01);
    }
}

#[test]
fn day_and_night_blend_through_the_dusk() {
    let sky = SkyDef::default();
    assert_eq!(sky.sample(12.0, 0.0).day_factor, 1.0);
    assert_eq!(sky.sample(0.0, 0.0).day_factor, 0.0);
    assert!(sky.sample(0.0, 0.0).is_night());
    assert!(!sky.sample(12.0, 0.0).is_night());

    let mut last = 1.0;
    for step in 0..=48 {
        let state = sky.sample(12.0 + step as f32 * 0.25, 0.0);
        assert!(state.day_factor <= last + 1e-6);
        last = state.day_factor;
    }
    assert!(sky.sample(18.0, 0.0).twilight > 0.99);
    assert_eq!(sky.sample(12.0, 0.0).twilight, 0.0);

    let noon = sky.sample(12.0, 0.0);
    let midnight = sky.sample(0.0, 0.0);
    assert!(noon.ambient_brightness > midnight.ambient_brightness);
    assert_eq!(noon.brightest(&sky), Some(0));
    assert_eq!(midnight.brightest(&sky), Some(1));
}

#[test]
fn moons_have_phases_and_orbits_of_their_own() {
    let mut sky = SkyDef::default();
    sky.bodies[1].phase = PhaseDef {
        period_days: 4.0,
        start: 0.0,
    };
    let phase = |day: f32| sky.sample(0.0, day).bodies[1].phase;
    assert!(phase(0.0).abs() < 1e-5);
    assert!((phase(2.0) - 0.5).abs() < 1e-5);
    assert!(phase(4.0).abs() < 1e-5);
    // A new moon gives no light, a full one does.
    assert_eq!(sky.sample(0.0, 0.0).bodies[1].light_factor, 0.0);
    assert!(sky.sample(0.0, 2.0).bodies[1].light_factor > 0.9);

    let mut twin = SkyBodyDef::sun();
    twin.orbit.heading = 1.0;
    sky.bodies.push(twin);
    let state = sky.sample(9.0, 0.0);
    assert!(
        state.bodies[0]
            .direction
            .distance(state.bodies[2].direction)
            > 0.1
    );
}

#[test]
fn fog_follows_the_horizon() {
    let mut sky = SkyDef::default();
    assert_eq!(sky.sample(12.0, 0.0).fog, None);

    sky.fog = Some(SkyFogDef::default());
    let noon = sky.sample(12.0, 0.0);
    let fog = noon.fog.unwrap();
    assert_eq!(fog.color, noon.horizon_color);
    assert_eq!(fog.visibility, SkyFogDef::default().day_visibility);

    sky.fog.as_mut().unwrap().match_horizon = false;
    let fog = sky.sample(0.0, 0.0).fog.unwrap();
    assert_eq!(fog.color, SkyFogDef::default().night_color);
    assert_eq!(fog.visibility, SkyFogDef::default().night_visibility);
}

#[test]
fn reports_broken_light_links() {
    let mut light = EntityDef::new(EntityId(1), "sun");
    light.components = vec![ComponentDef::Light(LightDef {
        kind: LightKind::Directional {
            illuminance: 5000.0,
        },
        color: Rgba::WHITE,
        shadows: true,
    })];
    let mut lamp = EntityDef::new(EntityId(2), "lamp");
    lamp.components = vec![ComponentDef::Light(LightDef {
        kind: LightKind::Point {
            intensity: 100.0,
            range: 5.0,
        },
        color: Rgba::WHITE,
        shadows: false,
    })];
    let map = MapDef {
        entities: vec![light, lamp],
        ..Default::default()
    };
    let link = |id| BodyLight::Linked {
        entity: EntityId(id),
        dim: true,
        tint: true,
    };

    let mut sky = SkyDef::default();
    sky.bodies[0].light = link(1);
    assert_eq!(sky.problems(&map), []);

    sky.bodies[1].light = link(1);
    assert_eq!(sky.problems(&map), [SkyProblem::SharedLight(1)]);
    sky.bodies[1].light = link(2);
    assert_eq!(sky.problems(&map), [SkyProblem::NotDirectional(1)]);
    sky.bodies[1].light = link(9);
    assert_eq!(sky.problems(&map), [SkyProblem::MissingLight(1)]);

    sky.bodies = vec![SkyBodyDef::moon(); MAX_SKY_BODIES + 1];
    assert_eq!(sky.problems(&map), [SkyProblem::TooManyBodies]);
}

#[test]
fn presets_stay_inside_the_limits() {
    for preset in SkyPreset::ALL {
        let sky = SkyDef::preset(preset);
        assert!(!sky.bodies.is_empty(), "{}", preset.name());
        assert!(sky.bodies.len() <= MAX_SKY_BODIES);
        assert_eq!(sky.problems(&MapDef::default()), []);
        assert!(sky.camera.bloom.is_none() || sky.camera.hdr);
    }
    assert_eq!(SkyDef::preset(SkyPreset::ClearDay), SkyDef::default());
}
