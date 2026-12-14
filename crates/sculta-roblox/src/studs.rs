//! Studs: how model numbers map to Roblox's unit.
//!
//! Sculta scenes default to metres with no unit declared. This add-on reads those numbers as
//! studs 1:1, so `box(4, 2, 1)` becomes a 4 x 2 x 1 stud part. A script that declares a real
//! unit with `units("mm")`, `units("cm")`, `units("in")` or `units("ft")` is converted at
//! Roblox's convention of 1 stud = 0.28 m. `units("m")` cannot be told apart from the default,
//! so it also reads as studs.

use sculta_core::{Scene, Unit};

/// Roblox's documented convention: one stud is 0.28 metres.
pub const METERS_PER_STUD: f64 = 0.28;

/// How many studs one model unit is worth.
pub fn studs_per_unit(unit: Unit) -> f64 {
    match unit {
        Unit::Meter => 1.0,
        other => other.meters_per_unit() / METERS_PER_STUD,
    }
}

/// A copy of the scene with every placed vertex in studs (instances become plain parts).
pub fn to_stud_scene(scene: &Scene) -> Scene {
    let k = studs_per_unit(scene.unit);
    let mut out = scene.map_world_vertices(|p| p * k);
    out.unit = Unit::Meter;
    out.export_settings = scene.export_settings;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_unit_is_one_stud() {
        assert_eq!(studs_per_unit(Unit::Meter), 1.0);
    }

    #[test]
    fn real_units_use_0_28_m_per_stud() {
        assert!((studs_per_unit(Unit::Centimeter) * 28.0 - 1.0).abs() < 1e-12);
        assert!((studs_per_unit(Unit::Millimeter) * 280.0 - 1.0).abs() < 1e-12);
    }
}
