//! Data types of the world format shared by the editor and the runtime.
//!
//! Every file is a [`Document`] that can be stored as RON (editable, diffable)
//! or as a compact binary (export). Binary files are not self describing, so
//! fields must never be skipped during serialization.

mod anim_clip;
mod animator;
mod collider_asset;
mod common;
mod entity;
mod io;
mod lod_asset;
mod map;
mod material;
mod physics;
mod refs;
mod rig;
mod schema;
mod sky;
mod table;
mod terrain;
mod ui;
mod world;

pub use anim_clip::*;
pub use animator::*;
pub use collider_asset::*;
pub use common::*;
pub use entity::*;
pub use io::*;
pub use lod_asset::*;
pub use map::*;
pub use material::*;
pub use physics::*;
pub use refs::*;
pub use rig::*;
pub use schema::*;
pub use sky::*;
pub use table::*;
pub use terrain::*;
pub use ui::*;
pub use world::*;

/// The numbers of tables and game components.
pub use mge_num as num;

/// Bumped on every breaking change of the format.
pub const FORMAT_VERSION: u32 = 7;

/// Oldest version whose RON files still load, their new fields take defaults.
pub const OLDEST_RON_VERSION: u32 = 1;
