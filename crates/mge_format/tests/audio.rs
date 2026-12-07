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
