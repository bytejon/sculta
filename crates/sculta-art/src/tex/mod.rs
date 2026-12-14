//! Seeded procedural textures baked to tileable PNGs.
//!
//! - [`noise`]: tileable value / gradient noise and fractal sums.
//! - [`wood`]: growth rings plus stretched grain noise.
//! - [`fabric`]: soft woven cross-hatch for cabinets and upholstery.
//! - [`png`]: the PNG encoder (and a reader for what it writes).
//! - [`op`]: the named-argument front end the Sculta-Pipe ops `wood`, `grain` and `noise` use.
//!
//! Every generator returns a colour image and a roughness image of the same size. The
//! roughness image is laid out the way glTF's `metallicRoughnessTexture` wants it (G =
//! roughness, B = 255 so the material's metallic factor still applies). All of it is
//! deterministic in `seed` and tiles with no seam at any size.

pub mod fabric;
pub mod noise;
pub mod op;
pub mod png;
pub mod wood;

/// Roblox's usual texture size ceiling, and so the ceiling here.
pub const MAX_RES: u32 = 1024;
/// Size used when a script does not pick one.
pub const DEFAULT_RES: u32 = 512;
/// Smallest size a generator accepts; below this the patterns collapse.
pub const MIN_RES: u32 = 16;

/// A square 8-bit RGB image, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub size: u32,
    pub rgb: Vec<u8>,
}

impl Image {
    /// Build an image by calling `pixel(u, v)` at every pixel centre, `u` and `v` in `(0, 1)`.
    pub fn from_fn(size: u32, mut pixel: impl FnMut(f64, f64) -> [u8; 3]) -> Self {
        let mut rgb = Vec::with_capacity(size as usize * size as usize * 3);
        for y in 0..size {
            for x in 0..size {
                let u = (f64::from(x) + 0.5) / f64::from(size);
                let v = (f64::from(y) + 0.5) / f64::from(size);
                rgb.extend_from_slice(&pixel(u, v));
            }
        }
        Self { size, rgb }
    }

    /// The pixel at column `x`, row `y`.
    pub fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * self.size as usize + x as usize) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    /// Encode as a PNG.
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        png::encode_png(self.size, self.size, 3, &self.rgb)
    }
}

/// What every generator produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Baked {
    /// sRGB colour.
    pub color: Image,
    /// `metallicRoughnessTexture` layout: R = 255, G = roughness, B = 255.
    pub roughness: Image,
}

#[inline]
pub(crate) fn clamp01(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

#[inline]
pub(crate) fn smoothstep(lo: f64, hi: f64, x: f64) -> f64 {
    let t = clamp01((x - lo) / (hi - lo));
    t * t * (3.0 - 2.0 * t)
}

/// Blend two sRGB colours by `t` in `[0, 1]`.
#[inline]
pub(crate) fn mix_color(a: [f32; 3], b: [f32; 3], t: f64) -> [f64; 3] {
    let t = clamp01(t);
    [0, 1, 2].map(|k| f64::from(a[k]) + (f64::from(b[k]) - f64::from(a[k])) * t)
}

#[inline]
pub(crate) fn to_byte(x: f64) -> u8 {
    (clamp01(x) * 255.0).round() as u8
}

#[inline]
pub(crate) fn rgb_bytes(c: [f64; 3]) -> [u8; 3] {
    c.map(to_byte)
}

/// A roughness-map pixel: R and B at 255, G the roughness.
#[inline]
pub(crate) fn rough_pixel(roughness: f64) -> [u8; 3] {
    [255, to_byte(roughness), 255]
}

#[cfg(test)]
pub(crate) mod testing {
    use super::Image;

    /// Mean absolute difference over all channels between pixel pairs.
    fn mean_diff(img: &Image, pairs: impl Iterator<Item = ((u32, u32), (u32, u32))>) -> f64 {
        let (mut sum, mut n) = (0.0, 0.0);
        for ((ax, ay), (bx, by)) in pairs {
            let (a, b) = (img.at(ax, ay), img.at(bx, by));
            for k in 0..3 {
                sum += (f64::from(a[k]) - f64::from(b[k])).abs();
                n += 1.0;
            }
        }
        sum / n
    }

    /// Mean step between each column and the next, wrapping: entry `n - 1` is the seam
    /// (last column to first). Likewise for rows in the second vector.
    fn steps(img: &Image) -> (Vec<f64>, Vec<f64>) {
        let n = img.size;
        let cols = (0..n)
            .map(|x| mean_diff(img, (0..n).map(move |y| ((x, y), ((x + 1) % n, y)))))
            .collect();
        let rows = (0..n)
            .map(|y| mean_diff(img, (0..n).map(move |x| ((x, y), (x, (y + 1) % n)))))
            .collect();
        (cols, rows)
    }

    /// Mean step across ordinary neighbouring columns and rows, ignoring the seam:
    /// `(along_x, along_y)`.
    pub fn interior_steps(img: &Image) -> (f64, f64) {
        let (cols, rows) = steps(img);
        let mean = |v: &[f64]| v[..v.len() - 1].iter().sum::<f64>() / (v.len() - 1) as f64;
        (mean(&cols), mean(&rows))
    }

    /// Assert the image tiles: the wrap-around step is no bigger than the biggest ordinary
    /// step between neighbouring columns (rows), with a little slack. A texture that does not
    /// repeat shows a seam well above that.
    pub fn assert_tiles(img: &Image, what: &str) {
        let (cols, rows) = steps(img);
        for (name, v) in [("left/right", cols), ("top/bottom", rows)] {
            let seam = v[v.len() - 1];
            let worst = v[..v.len() - 1].iter().copied().fold(0.0, f64::max);
            assert!(seam <= worst * 1.25 + 0.5, "{what}: {name} seam step {seam:.3} vs worst ordinary step {worst:.3}");
        }
    }

    /// Mean absolute difference between two columns.
    pub fn column_gap(img: &Image, a: u32, b: u32) -> f64 {
        let n = img.size;
        mean_diff(img, (0..n).map(|y| ((a, y), (b, y))))
    }

    #[test]
    fn the_checker_catches_a_seam() {
        use crate::tex::noise::{Fbm, Kind};
        let field = Fbm { kind: Kind::Perlin, seed: 1, fx: 4, fy: 4, octaves: 3, gain: 0.5 };
        let grey = |n: f64| {
            let g = (n * 255.0) as u8;
            [g, g, g]
        };
        let tiling = Image::from_fn(96, |u, v| grey(field.at(u, v)));
        assert_tiles(&tiling, "control");
        // Sampling 1.37 repeats across the image leaves a step at the wrap.
        let broken = Image::from_fn(96, |u, v| grey(field.at(u * 1.37, v)));
        let result = std::panic::catch_unwind(|| assert_tiles(&broken, "broken"));
        assert!(result.is_err(), "a non-wrapping image must fail the seam check");
    }
}