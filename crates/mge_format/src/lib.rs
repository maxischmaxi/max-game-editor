//! Data types of the world format shared by the editor and the runtime.
//!
//! Every file is a [`Document`] that can be stored as RON (editable, diffable)
//! or as a compact binary (export). Binary files are not self describing, so
//! fields must never be skipped during serialization.

mod anim_clip;
mod animator;
mod audio;
mod behavior;
mod character;
mod collider_asset;
mod common;
mod decal;
mod effect;
mod entity;
pub mod inspect;
mod io;
mod joint;
mod lod_asset;
mod map;
mod material;
mod material_graph;
mod nav;
mod path;
mod perception;
mod physics;
mod probe;
mod ragdoll;
mod refs;
mod rig;
mod schema;
mod sky;
mod sprite_sheet;
mod table;
mod terrain;
mod text;
mod tiles;
mod ui;
mod vehicle;
mod water;
mod world;

pub use anim_clip::*;
pub use animator::*;
pub use audio::*;
pub use behavior::*;
pub use character::*;
pub use collider_asset::*;
pub use common::*;
pub use decal::*;
pub use effect::*;
pub use entity::*;
pub use io::*;
pub use joint::*;
pub use lod_asset::*;
pub use map::*;
pub use material::*;
pub use material_graph::*;
pub use nav::*;
pub use path::*;
pub use perception::*;
pub use physics::*;
pub use probe::*;
pub use ragdoll::*;
pub use refs::*;
pub use rig::*;
pub use schema::*;
pub use sky::*;
pub use sprite_sheet::*;
pub use table::*;
pub use terrain::*;
pub use text::*;
pub use tiles::*;
pub use ui::*;
pub use vehicle::*;
pub use water::*;
pub use world::*;

/// The numbers of tables and game components.
pub use mge_num as num;

/// Bumped on every breaking change of the format.
pub const FORMAT_VERSION: u32 = 14;

/// Oldest version whose RON files still load, their new fields take defaults.
pub const OLDEST_RON_VERSION: u32 = 1;
