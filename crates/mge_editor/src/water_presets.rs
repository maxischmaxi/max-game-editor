//! Looks of water to start from.

use mge_format::{Rgba, WaterLook};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Lake,
    Tropical,
    Swamp,
    Stylised,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::Lake,
        Preset::Tropical,
        Preset::Swamp,
        Preset::Stylised,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Lake => "Lake",
            Preset::Tropical => "Tropical",
            Preset::Swamp => "Swamp",
            Preset::Stylised => "Stylised",
        }
    }

    pub fn look(self) -> WaterLook {
        let base = WaterLook::default();
        match self {
            Preset::Lake => WaterLook {
                shallow: Rgba([0.2, 0.42, 0.45, 0.6]),
                deep: Rgba([0.02, 0.1, 0.16, 0.97]),
                depth_range: 3.0,
                wave_scale: 4.0,
                wave_strength: 0.2,
                wave_speed: 0.25,
                bob_height: 0.01,
                foam_width: 0.15,
                ..base
            },
            Preset::Tropical => WaterLook {
                shallow: Rgba([0.3, 0.9, 0.85, 0.4]),
                deep: Rgba([0.0, 0.25, 0.5, 0.92]),
                depth_range: 7.0,
                wave_scale: 7.0,
                wave_strength: 0.3,
                foam_width: 0.5,
                ..base
            },
            Preset::Swamp => WaterLook {
                shallow: Rgba([0.3, 0.33, 0.12, 0.8]),
                deep: Rgba([0.07, 0.1, 0.03, 0.99]),
                depth_range: 1.0,
                roughness: 0.3,
                wave_scale: 3.0,
                wave_strength: 0.08,
                wave_speed: 0.1,
                bob_height: 0.0,
                foam_width: 0.0,
                edge_fade: 0.05,
                ..base
            },
            Preset::Stylised => WaterLook {
                shallow: Rgba([0.35, 0.8, 1.0, 0.75]),
                deep: Rgba([0.1, 0.35, 0.9, 0.95]),
                depth_range: 2.0,
                roughness: 0.4,
                wave_scale: 10.0,
                wave_strength: 0.15,
                wave_speed: 0.6,
                bob_height: 0.06,
                foam_width: 0.8,
                ..base
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_differ_from_each_other() {
        for (index, preset) in Preset::ALL.iter().enumerate() {
            for other in &Preset::ALL[index + 1..] {
                assert_ne!(preset.look(), other.look(), "{preset:?} {other:?}");
                assert_ne!(preset.label(), other.label());
            }
        }
    }
}
