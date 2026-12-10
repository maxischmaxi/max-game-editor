//! Sprite sheets: frames cut out of one image and the animations that flip through them.

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    image::{ImageLoaderSettings, ImageSampler},
    prelude::*,
    sprite::{Anchor, BorderRect, SpriteImageMode, TextureSlicer},
};
use mge_format::{
    SpriteAnimDef, SpriteAnimMode, SpriteAnimatorDef, SpriteDef, SpriteDraw, SpriteSheetDef,
};

use crate::{
    MgeEntity,
    assets::{MgeLoadError, read_document},
    paths::{resolve, world_root},
};

/// A loaded sprite sheet.
#[derive(Asset, TypePath, Debug)]
pub struct MgeSpriteSheet {
    pub def: SpriteSheetDef,
    pub image: Handle<Image>,
    /// One rectangle per frame, in the order of the frames.
    pub layout: Handle<TextureAtlasLayout>,
}

impl MgeSpriteSheet {
    /// The number of a frame by its name.
    pub fn frame(&self, name: &str) -> Option<usize> {
        self.def.frame(name)
    }

    pub fn animation(&self, name: &str) -> Option<&SpriteAnimDef> {
        self.def.animation(name)
    }
}

/// Pixel art keeps its edges.
fn pixelated(settings: &mut ImageLoaderSettings) {
    settings.sampler = ImageSampler::nearest();
}

fn smooth(settings: &mut ImageLoaderSettings) {
    settings.sampler = ImageSampler::linear();
}

/// The rectangles of a sheet as bevy cuts them.
pub fn layout_of(def: &SpriteSheetDef) -> TextureAtlasLayout {
    let mut layout = TextureAtlasLayout::new_empty(def.image_size);
    for frame in &def.frames {
        let [x, y, width, height] = frame.rect;
        layout.add_texture(URect::new(x, y, x + width, y + height));
    }
    layout
}

#[derive(TypePath, Default)]
pub struct MgeSpriteSheetLoader;

impl AssetLoader for MgeSpriteSheetLoader {
    type Asset = MgeSpriteSheet;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeSpriteSheet, MgeLoadError> {
        let def: SpriteSheetDef = read_document(reader).await?;
        let root = world_root(ctx.path());
        let path = resolve(&root, &def.image);
        let sampler: fn(&mut ImageLoaderSettings) = if def.pixelated { pixelated } else { smooth };
        let image = ctx.load_builder().with_settings(sampler).load(path);
        let layout = ctx.add_labeled_asset("layout", layout_of(&def));
        Ok(MgeSpriteSheet { def, image, layout })
    }

    fn extensions(&self) -> &[&str] {
        &["sheet.ron", "sheet.bin"]
    }
}

/// The sheet a sprite takes its frames from.
#[derive(Component, Clone, Debug)]
pub struct SpriteSheet(pub Handle<MgeSpriteSheet>);

/// How a sprite shows the frames of its sheet.
#[derive(Component, Clone, Debug, PartialEq, Default)]
pub struct SheetSprite {
    /// The frame shown while nothing animates.
    pub frame: String,
    /// Size in world units, the size of the frame without it.
    pub size: Option<Vec2>,
    /// Where the origin lies, 0..1 from the bottom left. The pivot of the frame without it.
    pub anchor: Option<Vec2>,
    pub draw: SpriteDraw,
}

impl SheetSprite {
    pub fn new(def: &SpriteDef) -> Self {
        Self {
            frame: def.frame.clone(),
            size: def.size,
            anchor: def.anchor,
            draw: def.draw,
        }
    }
}

/// A pivot from the bottom left as bevy anchors sprites.
pub fn anchor_of(pivot: Vec2) -> Anchor {
    Anchor(pivot - 0.5)
}

/// How bevy stretches a sprite, `border` is left, right, top, bottom in pixels.
pub fn image_mode(draw: SpriteDraw, border: [u32; 4]) -> SpriteImageMode {
    match draw {
        SpriteDraw::Normal => SpriteImageMode::Auto,
        SpriteDraw::Sliced => {
            let [left, right, top, bottom] = border.map(|side| side as f32);
            SpriteImageMode::Sliced(TextureSlicer {
                border: BorderRect {
                    min_inset: Vec2::new(left, top),
                    max_inset: Vec2::new(right, bottom),
                },
                ..default()
            })
        }
        SpriteDraw::Tiled { x, y } => SpriteImageMode::Tiled {
            tile_x: x,
            tile_y: y,
            stretch_value: 1.0,
        },
    }
}

/// Where an animation is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayState {
    /// Seconds into the run through its frames.
    pub time: f32,
    /// The step of that run that is shown.
    pub step: usize,
    pub started: bool,
    /// A once animation reached its end.
    pub done: bool,
}

/// What a step of time did to an animation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stepped {
    /// Places in `frames` that started, in order.
    pub entered: Vec<u32>,
    /// It ended with this step.
    pub finished: bool,
}

/// The places in `frames` one run goes through.
fn order(anim: &SpriteAnimDef) -> Vec<usize> {
    let count = anim.frames.len();
    match anim.mode {
        // back again without showing either end twice
        SpriteAnimMode::PingPong if count > 2 => (0..count).chain((1..count - 1).rev()).collect(),
        _ => (0..count).collect(),
    }
}

/// The frame of the sheet an animation shows.
pub fn frame_of(anim: &SpriteAnimDef, state: &PlayState) -> Option<u32> {
    let order = order(anim);
    let place = *order.get(state.step.min(order.len().checked_sub(1)?))?;
    anim.frames.get(place).copied()
}

/// Seconds one run through an animation takes.
pub fn run_seconds(anim: &SpriteAnimDef) -> f32 {
    order(anim)
        .iter()
        .map(|place| anim.frame_seconds(*place))
        .sum()
}

/// Moves an animation on by `dt` seconds.
pub fn advance(anim: &SpriteAnimDef, state: &mut PlayState, dt: f32) -> Stepped {
    let mut stepped = Stepped::default();
    let order = order(anim);
    if order.is_empty() {
        return stepped;
    }
    let last = order.len() - 1;
    let seconds: Vec<f32> = order
        .iter()
        .map(|place| anim.frame_seconds(*place))
        .collect();
    let total: f32 = seconds.iter().sum();
    let step_at = |time: f32| {
        let mut end = 0.0;
        seconds
            .iter()
            .position(|length| {
                end += length;
                time < end
            })
            .unwrap_or(last)
    };
    state.step = state.step.min(last);
    if !state.started {
        state.started = true;
        // a random start begins somewhere in the run, the frames before it
        // were never shown
        if state.time > 0.0 && state.time < total {
            state.step = step_at(state.time);
        }
        stepped.entered.push(order[state.step] as u32);
    }
    if state.done {
        return stepped;
    }
    let before = state.step;
    state.time += dt.max(0.0);
    let wrapped = state.time >= total;
    if wrapped && anim.mode == SpriteAnimMode::Once {
        state.time = total;
        state.step = last;
        state.done = true;
        stepped.finished = true;
        stepped
            .entered
            .extend((before + 1..=last).map(|step| order[step] as u32));
        return stepped;
    }
    if wrapped {
        state.time %= total;
    }
    state.step = step_at(state.time);
    if wrapped {
        // however long the step was, one run of frames at most
        let again = state.step.min(before);
        stepped
            .entered
            .extend((before + 1..=last).map(|step| order[step] as u32));
        stepped
            .entered
            .extend((0..=again).map(|step| order[step] as u32));
    } else {
        stepped
            .entered
            .extend((before + 1..=state.step).map(|step| order[step] as u32));
    }
    stepped
}

/// Plays the animations of the sheet of its sprite.
#[derive(Component, Clone, Debug)]
pub struct SpriteAnimator {
    pub speed: f32,
    pub playing: bool,
    animation: String,
    state: PlayState,
    shown: Option<u32>,
    random_start: bool,
}

impl SpriteAnimator {
    pub fn new(def: &SpriteAnimatorDef) -> Self {
        Self {
            speed: def.speed,
            playing: def.autoplay,
            animation: def.animation.clone(),
            state: PlayState::default(),
            shown: None,
            random_start: def.random_start,
        }
    }

    /// Plays an animation. One that already runs goes on.
    pub fn play(&mut self, animation: &str) {
        if self.animation != animation || !self.playing || self.state.done {
            self.replay(animation);
        }
    }

    /// Plays an animation from its start.
    pub fn replay(&mut self, animation: &str) {
        self.animation = animation.to_owned();
        self.state = PlayState::default();
        self.random_start = false;
        self.playing = true;
    }

    /// Stays on the frame that is shown.
    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// The name of the animation.
    pub fn current(&self) -> &str {
        &self.animation
    }

    /// The frame of the sheet that is shown, once one is.
    pub fn frame(&self) -> Option<u32> {
        self.shown
    }

    /// A once animation reached its end.
    pub fn finished(&self) -> bool {
        self.state.done
    }
}

/// An animation that plays once reached its end.
#[derive(EntityEvent, Debug, Clone, PartialEq)]
pub struct SpriteAnimFinished {
    pub entity: Entity,
    pub animation: String,
}

/// A frame with an event started.
#[derive(EntityEvent, Debug, Clone, PartialEq)]
pub struct SpriteAnimEvent {
    pub entity: Entity,
    pub name: String,
}

/// A sprite that goes away when its animation ends.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct Flipbook;

/// Sprites for what a game shows by itself, like a puff of smoke.
pub trait SpriteCommands {
    /// Spawns a sprite that plays an animation of a sheet, `sheet` is the
    /// asset path of the sheet. It is no part of a map and goes away when an
    /// animation that plays once ends.
    fn spawn_flipbook(
        &mut self,
        sheet: &str,
        animation: &str,
        position: Vec3,
    ) -> EntityCommands<'_>;
}

/// The sheet a flipbook waits for.
#[derive(Component)]
struct Wanted(String);

impl SpriteCommands for Commands<'_, '_> {
    fn spawn_flipbook(
        &mut self,
        sheet: &str,
        animation: &str,
        position: Vec3,
    ) -> EntityCommands<'_> {
        let def = SpriteAnimatorDef {
            animation: animation.to_owned(),
            ..default()
        };
        self.spawn((
            Wanted(sheet.to_owned()),
            Flipbook,
            Sprite::default(),
            SheetSprite::default(),
            SpriteAnimator::new(&def),
            Transform::from_translation(position),
        ))
    }
}

pub fn plugin(app: &mut App) {
    app.init_asset::<MgeSpriteSheet>()
        .init_asset::<TextureAtlasLayout>()
        .init_asset_loader::<MgeSpriteSheetLoader>()
        .add_systems(Update, (fetch, animate, show).chain());
}

fn fetch(mut commands: Commands, server: Res<AssetServer>, wanted: Query<(Entity, &Wanted)>) {
    for (entity, wanted) in &wanted {
        let sheet = SpriteSheet(server.load(wanted.0.clone()));
        commands.entity(entity).insert(sheet).remove::<Wanted>();
    }
}

/// A share of 0..1 that stays the same for an entity of a map.
fn share(id: u64) -> f32 {
    let mixed = id.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
    mixed as f32 / (1u64 << 24) as f32
}

fn animate(
    time: Res<Time>,
    sheets: Res<Assets<MgeSpriteSheet>>,
    mut animators: Query<(
        Entity,
        &SpriteSheet,
        &mut SpriteAnimator,
        Option<&MgeEntity>,
        Has<Flipbook>,
    )>,
    mut commands: Commands,
) {
    for (entity, sheet, mut animator, mge, flipbook) in &mut animators {
        if !animator.playing {
            continue;
        }
        let Some(anim) = sheets
            .get(&sheet.0)
            .and_then(|sheet| sheet.animation(&animator.animation))
        else {
            continue;
        };
        let animator = &mut *animator;
        if animator.random_start && !animator.state.started {
            let id = mge.map_or(entity.to_bits(), |mge| mge.id.0);
            animator.state.time = share(id) * run_seconds(anim);
        }
        let stepped = advance(
            anim,
            &mut animator.state,
            time.delta_secs() * animator.speed,
        );
        animator.shown = frame_of(anim, &animator.state);
        for place in &stepped.entered {
            for (_, name) in anim.events.iter().filter(|event| event.0 == *place) {
                commands.trigger(SpriteAnimEvent {
                    entity,
                    name: name.clone(),
                });
            }
        }
        if stepped.finished {
            commands.trigger(SpriteAnimFinished {
                entity,
                animation: animator.animation.clone(),
            });
            if flipbook {
                commands.entity(entity).despawn();
            }
        }
    }
}

/// Brings every sprite of a sheet in line with the frame it shows.
fn show(
    sheets: Res<Assets<MgeSpriteSheet>>,
    mut sprites: Query<(
        &SpriteSheet,
        &SheetSprite,
        &mut Sprite,
        &mut Anchor,
        Option<&SpriteAnimator>,
    )>,
) {
    for (sheet, wanted, mut sprite, mut anchor, animator) in &mut sprites {
        let Some(sheet) = sheets.get(&sheet.0) else {
            continue;
        };
        let animated = animator
            .and_then(|animator| animator.frame())
            .map(|frame| frame as usize);
        let index = animated.or_else(|| sheet.frame(&wanted.frame)).unwrap_or(0);
        let frame = sheet.def.frames.get(index);
        let atlas = frame.map(|_| TextureAtlas {
            layout: sheet.layout.clone(),
            index,
        });
        let pixels = match frame {
            Some(frame) => frame.size(),
            None => sheet.def.image_size,
        };
        let size = wanted.size.or_else(|| {
            let size = pixels.as_vec2() / sheet.def.pixels_per_unit.max(0.001);
            (pixels != UVec2::ZERO).then_some(size)
        });
        let border = frame.map_or([0; 4], |frame| frame.border);
        let mode = image_mode(wanted.draw, border);
        let pivot = (wanted.anchor)
            .or(frame.map(|frame| frame.pivot))
            .unwrap_or(Vec2::splat(0.5));
        let place = anchor_of(pivot);
        // only what differs is written, so nothing looks changed every frame
        if sprite.image != sheet.image
            || sprite.texture_atlas != atlas
            || sprite.custom_size != size
            || sprite.image_mode != mode
        {
            sprite.image = sheet.image.clone();
            sprite.texture_atlas = atlas;
            sprite.custom_size = size;
            sprite.image_mode = mode;
        }
        if *anchor != place {
            *anchor = place;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(mode: SpriteAnimMode) -> SpriteAnimDef {
        SpriteAnimDef {
            name: "walk".into(),
            frames: vec![4, 5, 6, 7],
            fps: 10.0,
            mode,
            ..default()
        }
    }

    #[test]
    fn a_random_start_enters_only_the_frame_it_starts_on() {
        let anim = SpriteAnimDef {
            frames: vec![0, 1, 2, 3],
            fps: 10.0,
            ..default()
        };
        let mut state = PlayState {
            time: 0.25,
            ..default()
        };
        let stepped = advance(&anim, &mut state, 0.0);
        assert_eq!(stepped.entered, [2]);
        assert_eq!(state.step, 2);
    }

    #[test]
    fn frames_advance_with_time() {
        let anim = walk(SpriteAnimMode::Loop);
        let mut state = PlayState::default();
        assert_eq!(advance(&anim, &mut state, 0.0).entered, [0]);
        assert_eq!(frame_of(&anim, &state), Some(4));
        assert_eq!(advance(&anim, &mut state, 0.15).entered, [1]);
        assert_eq!(frame_of(&anim, &state), Some(5));
        // around the end and on
        let stepped = advance(&anim, &mut state, 0.3);
        assert_eq!(stepped.entered, [2, 3, 0]);
        assert!(!stepped.finished);
        assert_eq!(frame_of(&anim, &state), Some(4));
    }

    #[test]
    fn holds_stretch_a_frame() {
        let mut anim = walk(SpriteAnimMode::Loop);
        anim.holds = vec![3.0];
        let mut state = PlayState::default();
        advance(&anim, &mut state, 0.25);
        assert_eq!(state.step, 0);
        advance(&anim, &mut state, 0.1);
        assert_eq!(state.step, 1);
        assert!((run_seconds(&anim) - 0.6).abs() < 1e-5);
    }

    #[test]
    fn once_stops_on_the_last_frame() {
        let anim = walk(SpriteAnimMode::Once);
        let mut state = PlayState::default();
        let stepped = advance(&anim, &mut state, 5.0);
        assert!(stepped.finished && state.done);
        assert_eq!(stepped.entered, [0, 1, 2, 3]);
        assert_eq!(frame_of(&anim, &state), Some(7));
        let again = advance(&anim, &mut state, 1.0);
        assert!(!again.finished && again.entered.is_empty());
        assert_eq!(frame_of(&anim, &state), Some(7));
    }

    #[test]
    fn ping_pong_does_not_repeat_the_ends() {
        let anim = walk(SpriteAnimMode::PingPong);
        let mut state = PlayState::default();
        let mut seen = Vec::new();
        for _ in 0..8 {
            seen.push(frame_of(&anim, &state).unwrap());
            advance(&anim, &mut state, 0.1);
        }
        assert_eq!(seen, [4, 5, 6, 7, 6, 5, 4, 5]);
    }

    #[test]
    fn a_long_step_does_not_spin() {
        let anim = walk(SpriteAnimMode::Loop);
        let mut state = PlayState::default();
        advance(&anim, &mut state, 0.0);
        let stepped = advance(&anim, &mut state, 1000.05);
        assert!(stepped.entered.len() <= anim.frames.len());
        assert!(state.time < run_seconds(&anim));
    }

    #[test]
    fn events_fire_for_skipped_frames() {
        let anim = walk(SpriteAnimMode::Loop);
        let mut state = PlayState::default();
        advance(&anim, &mut state, 0.0);
        // from the first frame straight into the last
        assert_eq!(advance(&anim, &mut state, 0.35).entered, [1, 2, 3]);
    }

    #[test]
    fn pivots_convert_to_anchors() {
        assert_eq!(anchor_of(Vec2::splat(0.5)), Anchor::CENTER);
        assert_eq!(anchor_of(Vec2::ZERO), Anchor::BOTTOM_LEFT);
        assert_eq!(anchor_of(Vec2::new(0.5, 0.0)), Anchor::BOTTOM_CENTER);
        assert_eq!(anchor_of(Vec2::new(1.0, 1.0)), Anchor::TOP_RIGHT);
    }

    #[test]
    fn play_does_not_restart_the_same_animation() {
        let def = SpriteAnimatorDef {
            animation: "walk".into(),
            ..default()
        };
        let mut animator = SpriteAnimator::new(&def);
        animator.state.time = 0.2;
        animator.play("walk");
        assert_eq!(animator.state.time, 0.2);
        animator.play("run");
        assert_eq!((animator.current(), animator.state.time), ("run", 0.0));
        animator.state.time = 0.2;
        animator.replay("run");
        assert_eq!(animator.state.time, 0.0);
    }
}
