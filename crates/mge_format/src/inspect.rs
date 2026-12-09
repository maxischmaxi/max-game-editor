//! How the editor shows the fields of engine components, read through
//! reflection: the doc comment of a field is its hint, these attributes say
//! what widget it gets.

use bevy_reflect::Reflect;

/// The lowest a number, or every lane of a vector, may be.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Min(pub f32);

/// A slider from the first to the second.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Slider(pub f32, pub f32);

/// How much a number changes per pixel it is dragged, in the unit it is shown in.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Speed(pub f32);

/// Shown multiplied by `scale` and followed by `suffix`, like metres as millimetres.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Unit {
    pub scale: f32,
    pub suffix: &'static str,
}

/// The only values a whole number may be picked from.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(opaque)]
pub struct Choices(pub &'static [u32]);

/// The label, when the name of the field says it badly.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Label(pub &'static str);
