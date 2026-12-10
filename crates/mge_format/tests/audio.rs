use mge_format::*;

fn click() -> CueDef {
    CueDef {
        files: vec![
            AssetRef::new("audio/click_1.ogg"),
            AssetRef::new("audio/click_2.ogg"),
        ],
        bus: AudioBus::Ui,
        volume: 0.8,
        volume_jitter: 0.1,
        pitch: 1.1,
        pitch_jitter: 0.02,
        max_instances: 2,
        steal_oldest: false,
        cooldown: 0.05,
    }
}

#[test]
fn cues_round_trip() {
    let cue = click();
    assert_eq!(CueDef::from_ron(&cue.to_ron().unwrap()).unwrap(), cue);
    assert_eq!(CueDef::decode(&cue.to_bytes().unwrap()).unwrap(), cue);
    // a hand-written cue only names its files
    let short: CueDef = ron::from_str("(files: [\"audio/coin.ogg\"])").unwrap();
    assert_eq!(short.bus, AudioBus::Effects);
    assert_eq!((short.volume, short.pitch), (1.0, 1.0));
    assert_eq!(short.max_instances, 4);
    assert!(short.steal_oldest);
    assert_eq!(
        AssetRef::new("audio/click.cue.ron").document_kind(),
        Some("cue")
    );
}

#[test]
fn audio_sources_round_trip() {
    let mut entity = EntityDef::new(EntityId(1), "waterfall");
    entity
        .components
        .push(ComponentDef::AudioSource(AudioSourceDef {
            sound: Some(AssetRef::new("audio/water.ogg")),
            volume: 0.5,
            max_distance: 30.0,
            ..Default::default()
        }));
    entity.components.push(ComponentDef::AudioListener);
    let map = MapDef {
        entities: vec![entity],
        ..Default::default()
    };
    assert_eq!(MapDef::from_ron(&map.to_ron().unwrap()).unwrap(), map);
    assert_eq!(MapDef::from_bytes(&map.to_bytes().unwrap()).unwrap(), map);
    let short: AudioSourceDef = ron::from_str("()").unwrap();
    assert!(short.autoplay && short.looping && short.spatial);
    assert_eq!(short.sound, None);
}

#[test]
fn cues_report_their_files() {
    let mut cue = click();
    let mut seen = Vec::new();
    cue.visit_refs(&mut |file| seen.push(file.as_str().to_owned()));
    assert_eq!(seen, ["audio/click_1.ogg", "audio/click_2.ogg"]);

    let mut entity = EntityDef::new(EntityId(1), "radio");
    entity
        .components
        .push(ComponentDef::AudioSource(AudioSourceDef {
            sound: Some(AssetRef::new("audio/song.cue.ron")),
            ..Default::default()
        }));
    let mut seen = Vec::new();
    entity.visit_refs(&mut |file| seen.push(file.as_str().to_owned()));
    assert_eq!(seen, ["audio/song.cue.ron"]);
}

#[test]
fn buses_of_a_world_round_trip() {
    let bus = |name: &str, parent: AudioBus| AudioBusDef {
        name: name.to_owned(),
        parent,
        volume: 0.8,
    };
    let named = |name: &str| AudioBus::Named(name.to_owned());
    let world = WorldDef {
        audio: AudioDef {
            buses: vec![
                bus("voices", AudioBus::Master),
                bus("radio", named("voices")),
                bus("weather", AudioBus::Effects),
            ],
        },
        ..Default::default()
    };
    assert_eq!(WorldDef::from_ron(&world.to_ron().unwrap()).unwrap(), world);
    assert_eq!(
        WorldDef::from_bytes(&world.to_bytes().unwrap()).unwrap(),
        world
    );
    assert_eq!(world.audio.problem(), None);
    assert_eq!(world.audio.parent(&AudioBus::Master), None);
    assert_eq!(world.audio.parent(&AudioBus::Music), Some(AudioBus::Master));
    assert_eq!(world.audio.parent(&named("radio")), Some(named("voices")));
    assert_eq!(world.audio.parent(&named("voices")), Some(AudioBus::Master));
    assert_eq!(world.audio.known(&named("radio")), named("radio"));
    assert_eq!(world.audio.known(&named("nothing")), AudioBus::Effects);

    // a cue names the bus of a world, an old one one of the four
    let cue: CueDef = ron::from_str("(bus: Named(\"radio\"))").unwrap();
    assert_eq!(cue.bus, named("radio"));
    assert_eq!(CueDef::decode(&cue.to_bytes().unwrap()).unwrap(), cue);
    let old: CueDef = ron::from_str("(bus: Music)").unwrap();
    assert_eq!(old.bus, AudioBus::Music);
    // a world from before has no buses of its own
    let old: WorldDef = ron::from_str("(name: \"old\")").unwrap();
    assert!(old.audio.buses.is_empty());
}

#[test]
fn buses_that_cannot_be_are_named_and_still_play() {
    let bus = |name: &str, parent: &str| AudioBusDef {
        name: name.to_owned(),
        parent: AudioBus::Named(parent.to_owned()),
        volume: 1.0,
    };
    let named = |name: &str| AudioBus::Named(name.to_owned());
    let ring = AudioDef {
        buses: vec![bus("a", "b"), bus("b", "c"), bus("c", "a")],
    };
    assert!(ring.problem().unwrap().contains("plays into itself"));
    for name in ["a", "b", "c"] {
        assert_eq!(ring.parent(&named(name)), Some(AudioBus::Master), "{name}");
    }
    let lost = AudioDef {
        buses: vec![bus("a", "gone")],
    };
    assert!(lost.problem().is_some());
    assert_eq!(lost.parent(&named("a")), Some(AudioBus::Master));
    let own = AudioDef {
        buses: vec![AudioBusDef {
            name: "music".to_owned(),
            ..Default::default()
        }],
    };
    assert!(own.problem().unwrap().contains("already"));
    let twice = AudioDef {
        buses: vec![
            AudioBusDef {
                name: "x".to_owned(),
                ..Default::default()
            };
            2
        ],
    };
    assert!(twice.problem().unwrap().contains("two buses"));
}
