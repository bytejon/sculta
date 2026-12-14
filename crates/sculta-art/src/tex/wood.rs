//! Wood: growth rings with a wavy warp, plus fine grain from noise stretched along the plank.
//!
//! The rings are a sawtooth in the cross-grain coordinate times a whole number of rings, bent
//! by tileable noise, so the image repeats with no seam in both directions. Grain runs along
//! image U (`along_u`) or V; project the texture so that axis follows the plank.

use super::noise::{Fbm, Kind};
use super::{clamp01, mix_color, rgb_bytes, rough_pixel, smoothstep, Baked, Image, MAX_RES, MIN_RES};

/// Wood texture settings. Colours are display sRGB `0..=1`.
#[derive(Debug, Clone, PartialEq)]
pub struct WoodParams {
    /// Early-wood colour, the light stuff between rings.
    pub base: [f32; 3],
    /// Late-wood colour, the dark edge of each ring.
    pub ring: [f32; 3],
    /// Distance between rings as a fraction of one repeat. The ring count is `round(1 / spacing)`
    /// so the pattern can tile.
    pub spacing: f64,
    /// Grain runs along image U (true) or V (false).
    pub along_u: bool,
    /// `0` is flat `base`, `1` is strong rings and grain.
    pub contrast: f64,
    /// How far noise bends the rings, `0..=1`.
    pub warp: f64,
    /// Average roughness of the roughness map, `0..=1`.
    pub roughness: f64,
    /// Image size in pixels, square.
    pub res: u32,
    pub seed: u64,
}

impl Default for WoodParams {
    fn default() -> Self {
        Self {
            base: [0.72, 0.52, 0.32],
            ring: [0.38, 0.22, 0.10],
            spacing: 0.08,
            along_u: true,
            contrast: 0.6,
            warp: 0.5,
            roughness: 0.55,
            res: super::DEFAULT_RES,
            seed: 1,
        }
    }
}

impl WoodParams {
    /// Number of growth rings across one repeat.
    pub fn rings(&self) -> u32 {
        (1.0 / self.spacing).round().max(1.0) as u32
    }

    fn validate(&self) -> Result<(), String> {
        if !(MIN_RES..=MAX_RES).contains(&self.res) {
            return Err(format!("wood res must be {MIN_RES}..={MAX_RES}, got {}", self.res));
        }
        if !(self.spacing.is_finite() && (0.004..=1.0).contains(&self.spacing)) {
            return Err(format!("wood spacing must be 0.004..=1 (fraction of a repeat), got {}", self.spacing));
        }
        for (name, v) in [("contrast", self.contrast), ("warp", self.warp), ("roughness", self.roughness)] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("wood {name} must be 0..=1, got {v}"));
            }
        }
        Ok(())
    }

    /// Bake the colour and roughness images.
    pub fn bake(&self) -> Result<Baked, String> {
        self.validate()?;
        let rings = f64::from(self.rings());
        let bend = Fbm { kind: Kind::Perlin, seed: self.seed, fx: 2, fy: 3, octaves: 3, gain: 0.5 };
        let across = (self.res / 4).clamp(16, 256);
        let pores = Fbm { kind: Kind::Value, seed: self.seed.wrapping_add(1), fx: 6, fy: across, octaves: 3, gain: 0.6 };
        let tone = Fbm { kind: Kind::Perlin, seed: self.seed.wrapping_add(2), fx: 2, fy: 2, octaves: 3, gain: 0.5 };

        let sample = |u: f64, v: f64| -> ([f64; 3], f64) {
            let (along, cross) = if self.along_u { (u, v) } else { (v, u) };
            let phase = cross * rings + (bend.at(along, cross) - 0.5) * self.warp * 4.0;
            let ring_t = phase - phase.floor();
            let late = smoothstep(0.3, 1.0, ring_t);
            let fine = pores.at(along, cross);
            let dark = clamp01(self.contrast * (0.6 * late + 0.5 * (0.8 - fine)) * 1.25);
            let shade = 1.0 + (tone.at(along, cross) - 0.5) * 0.2 * self.contrast;
            let color = mix_color(self.base, self.ring, dark).map(|c| c * shade);
            let rough = self.roughness + self.contrast * (0.25 * (0.5 - fine) + 0.1 * (late - 0.5));
            (color, rough.clamp(0.05, 1.0))
        };
        // The rough image reuses each colour sample, so bake both in one pass.
        let mut rough_rgb = Vec::with_capacity(self.res as usize * self.res as usize * 3);
        let color = Image::from_fn(self.res, |u, v| {
            let (c, r) = sample(u, v);
            rough_rgb.extend_from_slice(&rough_pixel(r));
            rgb_bytes(c)
        });
        Ok(Baked { color, roughness: Image { size: self.res, rgb: rough_rgb } })
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{assert_tiles, column_gap};
    use super::*;

    fn small(seed: u64) -> WoodParams {
        WoodParams { res: 96, seed, ..WoodParams::default() }
    }

    #[test]
    fn same_params_same_image_and_seed_changes_it() {
        let a = small(1).bake().expect("bake");
        assert_eq!(a, small(1).bake().expect("bake again"));
        assert_ne!(a.color, small(2).bake().expect("other seed").color);
        let png_a = a.color.to_png().expect("png");
        assert_eq!(png_a, small(1).bake().expect("bake").color.to_png().expect("png"));
    }

    #[test]
    fn tiles_in_both_directions_for_both_grain_directions() {
        for along_u in [true, false] {
            for spacing in [0.05, 0.08, 0.2] {
                let img = WoodParams { along_u, spacing, ..small(4) }.bake().expect("bake");
                assert_tiles(&img.color, &format!("wood colour u={along_u} s={spacing}"));
                assert_tiles(&img.roughness, &format!("wood roughness u={along_u} s={spacing}"));
            }
        }
    }

    #[test]
    fn a_hard_cut_would_be_much_rougher_than_the_seam() {
        let img = small(9).bake().expect("bake").color;
        let cut = column_gap(&img, 10, 60);
        let seam = column_gap(&img, 95, 0);
        assert!(seam < cut, "wrap seam {seam:.2} should beat an unrelated pair of columns {cut:.2}");
    }

    #[test]
    fn grain_runs_along_the_chosen_axis() {
        let along_u = WoodParams { warp: 0.0, ..small(3) }.bake().expect("bake").color;
        let along_v = WoodParams { warp: 0.0, along_u: false, ..small(3) }.bake().expect("bake").color;
        let (xi, yi) = super::super::testing::interior_steps(&along_u);
        // Grain along U means moving along a row changes little compared with moving down a column.
        assert!(xi < yi, "u-grain: row step {xi:.2} should be smaller than column step {yi:.2}");
        let (xi2, yi2) = super::super::testing::interior_steps(&along_v);
        assert!(yi2 < xi2, "v-grain: column step {yi2:.2} should be smaller than row step {xi2:.2}");
    }

    #[test]
    fn has_visible_rings_and_roughness_layout() {
        let img = small(5).bake().expect("bake");
        let lum: Vec<u32> = (0..96).map(|y| img.color.at(10, y).iter().map(|&c| u32::from(c)).sum()).collect();
        let (lo, hi) = (lum.iter().min().copied().unwrap_or(0), lum.iter().max().copied().unwrap_or(0));
        assert!(hi - lo > 90, "rings should show: luminance range {lo}..{hi}");
        for y in 0..96 {
            let p = img.roughness.at(7, y);
            assert_eq!((p[0], p[2]), (255, 255), "R and B stay 255");
        }
        let greens: Vec<u8> = (0..96).map(|y| img.roughness.at(7, y)[1]).collect();
        assert!(greens.iter().max() > greens.iter().min(), "roughness varies");
    }

    #[test]
    fn contrast_zero_is_flat_base_and_rejects_bad_input() {
        let flat = WoodParams { contrast: 0.0, ..small(1) }.bake().expect("bake").color;
        let first = flat.at(0, 0);
        assert!((0..96).all(|y| flat.at(5, y) == first), "contrast 0 is one colour");
        assert!(WoodParams { res: 2048, ..small(1) }.bake().is_err());
        assert!(WoodParams { res: 4, ..small(1) }.bake().is_err());
        assert!(WoodParams { spacing: 0.0, ..small(1) }.bake().is_err());
        assert!(WoodParams { contrast: 1.5, ..small(1) }.bake().is_err());
        assert!(WoodParams { spacing: f64::NAN, ..small(1) }.bake().is_err());
    }

    #[test]
    fn ring_count_follows_spacing() {
        assert_eq!(WoodParams { spacing: 0.1, ..small(1) }.rings(), 10);
        assert_eq!(WoodParams { spacing: 1.0, ..small(1) }.rings(), 1);
        assert_eq!(WoodParams { spacing: 0.3, ..small(1) }.rings(), 3);
    }
}
