//! Seeded, tileable 2D noise: value noise, gradient (Perlin) noise and fractal sums of both.
//!
//! Everything is a pure function of `(seed, position)` built from integer hashing and
//! `+ - * /` on `f64`, so the same inputs give the same numbers on every platform. Each
//! lattice wraps with a whole-number period, so a texture sampled over `u, v` in `[0, 1)`
//! with integer cell counts repeats seamlessly.

/// Which basis noise a fractal sum is built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Interpolated random lattice values: blobby.
    Value,
    /// Interpolated random lattice gradients: finer, more even.
    Perlin,
}

#[inline]
fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Hash of an integer lattice point under `seed`.
#[inline]
pub fn hash2(seed: u64, ix: i64, iy: i64) -> u64 {
    mix(mix(seed ^ 0x9E37_79B9_7F4A_7C15).wrapping_add(ix as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93) ^ mix(iy as u64))
}

/// A lattice point's random value in `[0, 1)`.
#[inline]
pub fn unit(seed: u64, ix: i64, iy: i64) -> f64 {
    (hash2(seed, ix, iy) >> 11) as f64 / 9_007_199_254_740_992.0
}

#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Split a lattice coordinate into its wrapped cell index and the fraction inside the cell.
#[inline]
fn cell(x: f64, period: u32) -> (i64, f64) {
    let f = x.floor();
    ((f as i64).rem_euclid(i64::from(period.max(1))), x - f)
}

/// Value noise at lattice position `(x, y)` that repeats every `px` cells in x and `py` in y.
/// Returns `[0, 1]`.
pub fn value(seed: u64, x: f64, y: f64, px: u32, py: u32) -> f64 {
    let (ix, fx) = cell(x, px);
    let (iy, fy) = cell(y, py);
    let (jx, jy) = ((ix + 1) % i64::from(px.max(1)), (iy + 1) % i64::from(py.max(1)));
    let (sx, sy) = (fade(fx), fade(fy));
    let top = lerp(unit(seed, ix, iy), unit(seed, jx, iy), sx);
    let bottom = lerp(unit(seed, ix, jy), unit(seed, jx, jy), sx);
    lerp(top, bottom, sy)
}

const DIAG: f64 = std::f64::consts::FRAC_1_SQRT_2;
const GRADIENTS: [(f64, f64); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (DIAG, DIAG),
    (-DIAG, DIAG),
    (DIAG, -DIAG),
    (-DIAG, -DIAG),
];

#[inline]
fn grad(seed: u64, ix: i64, iy: i64, dx: f64, dy: f64) -> f64 {
    let (gx, gy) = GRADIENTS[(hash2(seed, ix, iy) >> 61) as usize];
    gx * dx + gy * dy
}

/// Gradient noise at lattice position `(x, y)` that repeats every `px` cells in x and `py` in y.
/// Returns `[0, 1]` (the raw `[-sqrt(2)/2, sqrt(2)/2]` range, rescaled and clamped).
pub fn perlin(seed: u64, x: f64, y: f64, px: u32, py: u32) -> f64 {
    let (ix, fx) = cell(x, px);
    let (iy, fy) = cell(y, py);
    let (jx, jy) = ((ix + 1) % i64::from(px.max(1)), (iy + 1) % i64::from(py.max(1)));
    let (sx, sy) = (fade(fx), fade(fy));
    let top = lerp(grad(seed, ix, iy, fx, fy), grad(seed, jx, iy, fx - 1.0, fy), sx);
    let bottom = lerp(grad(seed, ix, jy, fx, fy - 1.0), grad(seed, jx, jy, fx - 1.0, fy - 1.0), sx);
    let raw = lerp(top, bottom, sy);
    (raw * std::f64::consts::SQRT_2 * 0.5 + 0.5).clamp(0.0, 1.0)
}

/// Fractal Brownian motion over a texture: `u, v` in `[0, 1)` (they may leave that range and
/// the result repeats), `fx` x `fy` lattice cells across the first octave, each further octave
/// doubling both and scaling its weight by `gain`.
#[derive(Debug, Clone, Copy)]
pub struct Fbm {
    pub kind: Kind,
    pub seed: u64,
    pub fx: u32,
    pub fy: u32,
    pub octaves: u32,
    pub gain: f64,
}

impl Fbm {
    /// The sum at texture position `(u, v)`, in `[0, 1]`.
    pub fn at(&self, u: f64, v: f64) -> f64 {
        let mut sum = 0.0;
        let mut weight = 1.0;
        let mut total = 0.0;
        for o in 0..self.octaves.clamp(1, 12) {
            let (px, py) = (self.fx.max(1) << o, self.fy.max(1) << o);
            let seed = self.seed.wrapping_add(u64::from(o).wrapping_mul(0x9E37_79B9));
            let (x, y) = (u * f64::from(px), v * f64::from(py));
            let n = match self.kind {
                Kind::Value => value(seed, x, y, px, py),
                Kind::Perlin => perlin(seed, x, y, px, py),
            };
            sum += weight * n;
            total += weight;
            weight *= self.gain;
        }
        sum / total
    }
}

/// Settings for the plain noise texture: a two-colour fractal noise.
#[derive(Debug, Clone, PartialEq)]
pub struct NoiseParams {
    /// Colour where the noise is low. Display sRGB `0..=1`.
    pub base: [f32; 3],
    /// Colour where the noise is high.
    pub ring: [f32; 3],
    pub kind: Kind,
    /// Lattice cells across one repeat in the first octave (whole number, so it tiles).
    pub freq: u32,
    pub octaves: u32,
    /// `0` is flat `base`, `0.5` spans `base` to `ring`, `1` saturates both ends.
    pub contrast: f64,
    /// Average roughness of the roughness map, `0..=1`.
    pub roughness: f64,
    /// Image size in pixels, square.
    pub res: u32,
    pub seed: u64,
}

impl Default for NoiseParams {
    fn default() -> Self {
        Self {
            base: [0.45, 0.45, 0.45],
            ring: [0.75, 0.75, 0.75],
            kind: Kind::Perlin,
            freq: 8,
            octaves: 4,
            contrast: 0.5,
            roughness: 0.6,
            res: super::DEFAULT_RES,
            seed: 1,
        }
    }
}

impl NoiseParams {
    fn validate(&self) -> Result<(), String> {
        if !(super::MIN_RES..=super::MAX_RES).contains(&self.res) {
            return Err(format!("noise res must be {}..={}, got {}", super::MIN_RES, super::MAX_RES, self.res));
        }
        if !(1..=64).contains(&self.freq) {
            return Err(format!("noise freq must be 1..=64, got {}", self.freq));
        }
        if !(1..=8).contains(&self.octaves) {
            return Err(format!("noise octaves must be 1..=8, got {}", self.octaves));
        }
        for (name, v) in [("contrast", self.contrast), ("roughness", self.roughness)] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("noise {name} must be 0..=1, got {v}"));
            }
        }
        Ok(())
    }

    /// Bake the colour and roughness images.
    pub fn bake(&self) -> Result<super::Baked, String> {
        self.validate()?;
        let field = Fbm { kind: self.kind, seed: self.seed, fx: self.freq, fy: self.freq, octaves: self.octaves, gain: 0.5 };
        let mut rough_rgb = Vec::with_capacity(self.res as usize * self.res as usize * 3);
        let color = super::Image::from_fn(self.res, |u, v| {
            let n = field.at(u, v);
            let m = super::clamp01(n * self.contrast * 2.0);
            let rough = (self.roughness + self.contrast * 0.3 * (0.5 - n)).clamp(0.05, 1.0);
            rough_rgb.extend_from_slice(&super::rough_pixel(rough));
            super::rgb_bytes(super::mix_color(self.base, self.ring, m))
        });
        Ok(super::Baked { color, roughness: super::Image { size: self.res, rgb: rough_rgb } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_numbers_and_seed_matters() {
        for kind in [Kind::Value, Kind::Perlin] {
            let f = |seed| Fbm { kind, seed, fx: 4, fy: 5, octaves: 4, gain: 0.5 };
            let a = f(7).at(0.31, 0.77);
            assert_eq!(a, f(7).at(0.31, 0.77));
            assert_ne!(a, f(8).at(0.31, 0.77), "{kind:?}");
        }
    }

    #[test]
    fn stays_in_unit_range_and_varies() {
        for kind in [Kind::Value, Kind::Perlin] {
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for i in 0..4000 {
                let (u, v) = ((i % 63) as f64 / 63.0, (i / 63) as f64 / 64.0);
                let n = Fbm { kind, seed: 3, fx: 6, fy: 6, octaves: 3, gain: 0.5 }.at(u, v);
                assert!((0.0..=1.0).contains(&n), "{kind:?} gave {n}");
                lo = lo.min(n);
                hi = hi.max(n);
            }
            assert!(hi - lo > 0.3, "{kind:?} range {lo}..{hi} is too flat");
        }
    }

    #[test]
    fn repeats_with_period_one() {
        for kind in [Kind::Value, Kind::Perlin] {
            for i in 0..200 {
                let (u, v) = (i as f64 * 0.0137 % 1.0, i as f64 * 0.0291 % 1.0);
                let f = Fbm { kind, seed: 11, fx: 3, fy: 7, octaves: 3, gain: 0.5 };
                let n = f.at(u, v);
                assert!((n - f.at(u + 1.0, v)).abs() < 1e-9, "{kind:?} u");
                assert!((n - f.at(u, v + 1.0)).abs() < 1e-9, "{kind:?} v");
                assert!((n - f.at(u - 2.0, v + 3.0)).abs() < 1e-9, "{kind:?} uv");
            }
        }
    }

    #[test]
    fn is_continuous() {
        for kind in [Kind::Value, Kind::Perlin] {
            for i in 0..300 {
                let (u, v) = (i as f64 * 0.0031, i as f64 * 0.0017);
                let f = Fbm { kind, seed: 5, fx: 8, fy: 8, octaves: 3, gain: 0.5 };
                let step = (f.at(u, v) - f.at(u + 1e-4, v)).abs();
                assert!(step < 0.01, "{kind:?} jumped {step}");
            }
        }
    }

    #[test]
    fn noise_texture_is_deterministic_tiles_and_validates() {
        use super::super::testing::assert_tiles;
        for kind in [Kind::Value, Kind::Perlin] {
            let p = NoiseParams { kind, res: 96, seed: 3, ..NoiseParams::default() };
            let a = p.bake().expect("bake");
            assert_eq!(a, p.bake().expect("again"));
            assert_ne!(a.color, NoiseParams { seed: 4, ..p }.bake().expect("seed").color);
            assert_tiles(&a.color, &format!("noise {kind:?}"));
            assert_tiles(&a.roughness, &format!("noise rough {kind:?}"));
        }
        let flat = NoiseParams { contrast: 0.0, res: 32, ..NoiseParams::default() }.bake().expect("flat").color;
        assert!(flat.rgb.chunks(3).all(|p| p == &flat.rgb[..3]), "contrast 0 is the base colour");
        assert!(NoiseParams { freq: 0, ..NoiseParams::default() }.bake().is_err());
        assert!(NoiseParams { octaves: 9, ..NoiseParams::default() }.bake().is_err());
        assert!(NoiseParams { res: 4096, ..NoiseParams::default() }.bake().is_err());
    }
}
