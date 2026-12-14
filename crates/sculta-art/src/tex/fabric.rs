//! Soft fabric grain: a plain weave of thread-shaped bumps with per-thread tone and a slow
//! mottling, for cabinet faces and upholstery. Kept low contrast by default so it reads as
//! texture, not pattern.

use super::noise::{unit, Fbm, Kind};
use super::{clamp01, mix_color, rgb_bytes, rough_pixel, Baked, Image, MAX_RES, MIN_RES};

/// Fabric texture settings. Colours are display sRGB `0..=1`.
#[derive(Debug, Clone, PartialEq)]
pub struct FabricParams {
    /// Colour of the raised parts of the weave.
    pub base: [f32; 3],
    /// Colour of the crevices between threads; usually a darker `base`.
    pub ring: [f32; 3],
    /// Threads across one repeat, per direction. Rounded up to an even number so the weave
    /// pattern lines up across the seam.
    pub threads: u32,
    /// `0` is flat `base`, `1` is a strong weave.
    pub contrast: f64,
    /// Average roughness of the roughness map, `0..=1`.
    pub roughness: f64,
    /// Image size in pixels, square.
    pub res: u32,
    pub seed: u64,
}

impl Default for FabricParams {
    fn default() -> Self {
        Self {
            base: [0.80, 0.76, 0.68],
            ring: [0.55, 0.50, 0.43],
            threads: 48,
            contrast: 0.35,
            roughness: 0.85,
            res: super::DEFAULT_RES,
            seed: 1,
        }
    }
}

impl FabricParams {
    /// Thread count actually used (even, at least 4).
    pub fn thread_count(&self) -> u32 {
        (self.threads.max(4) + 1) & !1
    }

    fn validate(&self) -> Result<(), String> {
        if !(MIN_RES..=MAX_RES).contains(&self.res) {
            return Err(format!("grain res must be {MIN_RES}..={MAX_RES}, got {}", self.res));
        }
        if !(4..=512).contains(&self.threads) {
            return Err(format!("grain threads must be 4..=512, got {}", self.threads));
        }
        for (name, v) in [("contrast", self.contrast), ("roughness", self.roughness)] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("grain {name} must be 0..=1, got {v}"));
            }
        }
        Ok(())
    }

    /// Bake the colour and roughness images.
    pub fn bake(&self) -> Result<Baked, String> {
        self.validate()?;
        let n = self.thread_count();
        let cells = f64::from(n);
        let mottle = Fbm { kind: Kind::Perlin, seed: self.seed.wrapping_add(7), fx: 5, fy: 5, octaves: 3, gain: 0.5 };
        // A thread's cross-section: 1 on its crest, 0 at the gap beside it.
        let round = |f: f64| 1.0 - (2.0 * f - 1.0) * (2.0 * f - 1.0);
        let sample = |u: f64, v: f64| -> ([f64; 3], f64) {
            let (x, y) = (u * cells, v * cells);
            let (cx, cy) = (x.floor(), y.floor());
            let (fx, fy) = (x - cx, y - cy);
            let (ix, iy) = (cx as i64, cy as i64);
            // Vertical (warp) threads show where the cell is "over", horizontal (weft) where "under".
            let warp_over = (ix + iy) & 1 == 0;
            let (cross, along) = if warp_over { (fx, fy) } else { (fy, fx) };
            let ends = 1.0 - (2.0 * along - 1.0).powi(4) * 0.25;
            let shade = (0.45 + 0.55 * round(cross)) * ends;
            let tone = if warp_over {
                unit(self.seed, ix.rem_euclid(i64::from(n)), 0)
            } else {
                unit(self.seed ^ 0x5DEE_CE66, iy.rem_euclid(i64::from(n)), 1)
            };
            let slow = mottle.at(u, v);
            let crevice = 1.0 - shade;
            let m = clamp01(self.contrast * (1.4 * crevice + 0.4 * (tone - 0.5) + 0.5 * (0.5 - slow)));
            let rough = self.roughness + self.contrast * (0.1 * crevice + 0.1 * (tone - 0.5));
            (mix_color(self.base, self.ring, m), rough.clamp(0.05, 1.0))
        };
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
    use super::super::testing::assert_tiles;
    use super::*;

    fn small(seed: u64) -> FabricParams {
        FabricParams { res: 96, seed, ..FabricParams::default() }
    }

    #[test]
    fn deterministic_and_seeded() {
        let a = small(1).bake().expect("bake");
        assert_eq!(a, small(1).bake().expect("again"));
        assert_ne!(a.color, small(2).bake().expect("seed 2").color);
    }

    #[test]
    fn tiles_for_odd_and_even_thread_counts() {
        for threads in [8, 9, 24, 31] {
            let img = FabricParams { threads, ..small(3) }.bake().expect("bake");
            assert_tiles(&img.color, &format!("fabric colour threads={threads}"));
            assert_tiles(&img.roughness, &format!("fabric roughness threads={threads}"));
        }
        assert_eq!(FabricParams { threads: 9, ..small(1) }.thread_count(), 10);
        assert_eq!(FabricParams { threads: 8, ..small(1) }.thread_count(), 8);
    }

    #[test]
    fn weave_shows_and_is_soft_by_default() {
        let soft = small(1).bake().expect("bake").color;
        let strong = FabricParams { contrast: 0.9, ..small(1) }.bake().expect("bake").color;
        let spread = |img: &Image| {
            let lum: Vec<u32> = img.rgb.chunks(3).map(|p| p.iter().map(|&c| u32::from(c)).sum()).collect();
            lum.iter().max().copied().unwrap_or(0) - lum.iter().min().copied().unwrap_or(0)
        };
        assert!(spread(&soft) > 20, "the weave is visible");
        assert!(spread(&soft) < spread(&strong), "contrast scales the weave");
    }

    #[test]
    fn rejects_bad_input() {
        assert!(FabricParams { res: 5000, ..small(1) }.bake().is_err());
        assert!(FabricParams { threads: 2, ..small(1) }.bake().is_err());
        assert!(FabricParams { roughness: -0.1, ..small(1) }.bake().is_err());
    }
}
