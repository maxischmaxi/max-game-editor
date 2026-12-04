//! Evaluates animation clips into poses, shared by the editor and the runtime.
//!
//! Knows nothing about entities: a skeleton is a list of bone names, a pose
//! is one [`BoneTransform`] per bone.

mod blend;
mod curve;
mod curve_edit;
mod edit;
mod fit;
mod humanoid;
mod ik;
mod keys;
mod layers;
mod machine;
mod morph;
mod pose;
mod retarget;
mod root_motion;
mod sample;

pub use blend::*;
pub use curve::*;
pub use curve_edit::*;
pub use edit::*;
pub use fit::*;
pub use humanoid::*;
pub use ik::*;
pub use keys::*;
pub use layers::*;
pub use machine::*;
pub use morph::*;
pub use pose::*;
pub use retarget::*;
pub use root_motion::*;
pub use sample::*;
