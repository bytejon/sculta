//! Named-argument front end for the generators, shared by the Sculta-Pipe ops `wood`, `grain`
//! and `noise`. A script host turns its keyword arguments into [`Arg`]s; [`generate`] checks
//! them, bakes the images and returns ready-to-attach [`Texture`]s.

use super::fabric::FabricParams;
use super::noise::{Kind, NoiseParams};
use super::wood::WoodParams;
use super::{Baked, DEFAULT_RES, MAX_RES};
use sculta_core::Texture;
use std::collections::BTreeMap;

/// The op names [`generate`] understands.
pub const OPS: &[&str] = &["wood", "grain", "noise"];

/// glTF sampler for generated textures: linear magnification, mipmapped minification, repeat.
const SAMPLER: [u16; 4] = [9729, 9987, 10497, 10497];

/// One keyword argument's value.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Num(f64),
    Text(String),
    /// sRGB `[r, g, b, a]`, each `0..=1`. Alpha is ignored.
    Color([f32; 4]),
}

/// A generator's output, ready to attach to a material.
#[derive(Debug, Clone)]
pub struct Generated {
    /// Colour image, for the base-colour (or emissive) slot.
    pub color: Texture,
    /// Roughness image in `metallicRoughnessTexture` layout.
    pub roughness: Texture,
    /// Image size in pixels.
    pub res: u32,
}

/// Parameters every generator takes.
const COMMON: &[&str] = &["base", "ring", "contrast", "roughness", "res", "seed"];

/// Every keyword `op` accepts, or `None` for an unknown op.
pub fn accepted(op: &str) -> Option<Vec<&'static str>> {
    let extra: &[&str] = match op {
        "wood" => &["spacing", "dir", "warp"],
        "grain" => &["threads"],
        "noise" => &["freq", "octaves", "kind"],
        _ => return None,
    };
    Some(COMMON.iter().chain(extra).copied().collect())
}

struct Reader<'a> {
    op: &'a str,
    left: BTreeMap<&'a str, &'a Arg>,
}

impl Reader<'_> {
    fn bad(&self, name: &str, want: &str) -> String {
        format!("{}: '{name}' must be {want}", self.op)
    }

    fn num(&mut self, name: &str, default: f64) -> Result<f64, String> {
        match self.left.remove(name) {
            None => Ok(default),
            Some(Arg::Num(n)) if n.is_finite() => Ok(*n),
            Some(_) => Err(self.bad(name, "a finite number")),
        }
    }

    fn whole(&mut self, name: &str, default: u64, max: u64) -> Result<u64, String> {
        let n = self.num(name, default as f64)?;
        if n < 0.0 || n.fract() != 0.0 || n > max as f64 {
            return Err(self.bad(name, &format!("a whole number from 0 to {max}")));
        }
        Ok(n as u64)
    }

    fn color(&mut self, name: &str, default: [f32; 3]) -> Result<[f32; 3], String> {
        match self.left.remove(name) {
            None => Ok(default),
            Some(Arg::Color(c)) if c[..3].iter().all(|v| v.is_finite()) => {
                Ok([c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)])
            }
            Some(_) => Err(self.bad(name, "an (r, g, b) colour with values 0..1")),
        }
    }

    fn text(&mut self, name: &str, default: &'static str) -> Result<String, String> {
        match self.left.remove(name) {
            None => Ok(default.to_owned()),
            Some(Arg::Text(s)) => Ok(s.to_ascii_lowercase()),
            Some(_) => Err(self.bad(name, "a word")),
        }
    }

    fn res(&mut self) -> Result<u32, String> {
        let res = self.whole("res", u64::from(DEFAULT_RES), u64::from(u32::MAX))?;
        if res > u64::from(MAX_RES) {
            return Err(format!(
                "{}: res {res} is over the {MAX_RES} limit (Roblox's usual texture ceiling); use {MAX_RES} or less",
                self.op
            ));
        }
        Ok(res as u32)
    }

    /// Everything was read: whatever is left over was not an accepted name for this op.
    fn finish(self) -> Result<(), String> {
        if self.left.is_empty() {
            return Ok(());
        }
        let unknown: Vec<&str> = self.left.keys().copied().collect();
        Err(unknown_error(self.op, &unknown))
    }
}

fn unknown_error(op: &str, unknown: &[&str]) -> String {
    format!(
        "{op}: unknown parameter{} {}; accepted: {}",
        if unknown.len() == 1 { "" } else { "s" },
        unknown.join(", "),
        accepted(op).unwrap_or_default().join(", ")
    )
}

/// Bake `op` (`wood`, `grain` or `noise`) from keyword `args`. Unknown or badly typed
/// arguments, and a `res` over [`MAX_RES`], are errors. Missing ones take the defaults.
pub fn generate(op: &str, args: &[(String, Arg)]) -> Result<Generated, String> {
    let known = accepted(op).ok_or_else(|| format!("unknown texture generator '{op}'; expected one of: {}", OPS.join(", ")))?;
    let mut left = BTreeMap::new();
    for (name, value) in args {
        if left.insert(name.as_str(), value).is_some() {
            return Err(format!("{op}: '{name}' given twice"));
        }
    }
    let unknown: Vec<&str> = left.keys().copied().filter(|k| !known.contains(k)).collect();
    if !unknown.is_empty() {
        return Err(unknown_error(op, &unknown));
    }
    let mut r = Reader { op, left };
    let seed = r.whole("seed", 1, 1 << 53)?;
    let (res, baked): (u32, Baked) = match op {
        "wood" => {
            let d = WoodParams::default();
            let along_u = match r.text("dir", "x")?.as_str() {
                "x" | "u" | "h" | "horizontal" | "along" => true,
                "y" | "v" | "vertical" => false,
                other => return Err(format!("wood: dir must be x or y (grain along U or V), got '{other}'")),
            };
            let p = WoodParams {
                base: r.color("base", d.base)?,
                ring: r.color("ring", d.ring)?,
                spacing: r.num("spacing", d.spacing)?,
                along_u,
                contrast: r.num("contrast", d.contrast)?,
                warp: r.num("warp", d.warp)?,
                roughness: r.num("roughness", d.roughness)?,
                res: r.res()?,
                seed,
            };
            r.finish()?;
            (p.res, p.bake()?)
        }
        "grain" => {
            let d = FabricParams::default();
            let p = FabricParams {
                base: r.color("base", d.base)?,
                ring: r.color("ring", d.ring)?,
                threads: r.whole("threads", u64::from(d.threads), 512)? as u32,
                contrast: r.num("contrast", d.contrast)?,
                roughness: r.num("roughness", d.roughness)?,
                res: r.res()?,
                seed,
            };
            r.finish()?;
            (p.res, p.bake()?)
        }
        _ => {
            let d = NoiseParams::default();
            let kind = match r.text("kind", "perlin")?.as_str() {
                "perlin" | "gradient" => Kind::Perlin,
                "value" => Kind::Value,
                other => return Err(format!("noise: kind must be value or perlin, got '{other}'")),
            };
            let p = NoiseParams {
                base: r.color("base", d.base)?,
                ring: r.color("ring", d.ring)?,
                kind,
                freq: r.whole("freq", u64::from(d.freq), 64)? as u32,
                octaves: r.whole("octaves", u64::from(d.octaves), 8)? as u32,
                contrast: r.num("contrast", d.contrast)?,
                roughness: r.num("roughness", d.roughness)?,
                res: r.res()?,
                seed,
            };
            r.finish()?;
            (p.res, p.bake()?)
        }
    };
    let name = format!("{op}_{res}_s{seed}");
    let texture = |name: String, png: Vec<u8>| Texture { name, mime: "image/png", data: png.into(), sampler: SAMPLER };
    Ok(Generated {
        color: texture(name.clone(), baked.color.to_png()?),
        roughness: texture(format!("{name}_rough"), baked.roughness.to_png()?),
        res,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tex::png::decode_png;

    fn args(list: &[(&str, Arg)]) -> Vec<(String, Arg)> {
        list.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
    }

    #[test]
    fn all_three_ops_bake_valid_pngs_of_the_requested_size() {
        for op in OPS {
            let g = generate(op, &args(&[("res", Arg::Num(64.0)), ("seed", Arg::Num(5.0))])).expect(op);
            for tex in [&g.color, &g.roughness] {
                assert_eq!(tex.mime, "image/png");
                let img = decode_png(&tex.data).expect("valid png");
                assert_eq!((img.width, img.height, img.channels), (64, 64, 3), "{op}");
            }
            assert_eq!(g.res, 64);
            assert_eq!(g.color.name, format!("{op}_64_s5"));
            assert_eq!(g.roughness.name, format!("{op}_64_s5_rough"));
        }
    }

    #[test]
    fn same_args_same_bytes_and_args_change_output() {
        let a = args(&[("res", Arg::Num(48.0)), ("contrast", Arg::Num(0.8))]);
        let one = generate("wood", &a).expect("wood");
        let two = generate("wood", &a).expect("wood");
        assert_eq!(one.color.data, two.color.data);
        assert_eq!(one.roughness.data, two.roughness.data);
        let other = generate("wood", &args(&[("res", Arg::Num(48.0)), ("contrast", Arg::Num(0.2))])).expect("wood");
        assert_ne!(one.color.data, other.color.data);
    }

    #[test]
    fn resolution_over_the_ceiling_is_rejected_not_clamped() {
        let err = generate("wood", &args(&[("res", Arg::Num(2048.0))])).expect_err("too big");
        assert!(err.contains("1024"), "{err}");
        assert!(generate("grain", &args(&[("res", Arg::Num(1.5))])).is_err());
        assert!(generate("noise", &args(&[("res", Arg::Num(-4.0))])).is_err());
        assert!(generate("wood", &args(&[("res", Arg::Num(MAX_RES as f64)), ("seed", Arg::Num(1.0))])).is_ok());
    }

    #[test]
    fn bad_arguments_name_the_problem() {
        let err = generate("wood", &args(&[("colour", Arg::Num(1.0))])).expect_err("unknown");
        assert!(err.contains("colour") && err.contains("accepted") && err.contains("spacing"), "{err}");
        assert!(generate("wood", &args(&[("base", Arg::Num(1.0))])).is_err(), "base must be a colour");
        assert!(generate("wood", &args(&[("dir", Arg::Text("up".into()))])).is_err());
        assert!(generate("noise", &args(&[("kind", Arg::Text("cloud".into()))])).is_err());
        assert!(generate("grain", &args(&[("spacing", Arg::Num(0.1))])).is_err(), "spacing is wood-only");
        assert!(generate("wood", &args(&[("seed", Arg::Num(1.0)), ("seed", Arg::Num(2.0))])).is_err());
        assert!(generate("sculpt", &[]).is_err());
        assert!(generate("wood", &args(&[("seed", Arg::Num(f64::NAN))])).is_err());
    }

    #[test]
    fn colours_and_direction_take_effect() {
        let red = Arg::Color([1.0, 0.0, 0.0, 1.0]);
        let g = generate("wood", &args(&[("res", Arg::Num(32.0)), ("base", red.clone()), ("ring", red), ("dir", Arg::Text("Y".into()))]))
            .expect("wood");
        let img = decode_png(&g.color.data).expect("png");
        assert!(img.pixels.chunks(3).all(|p| p[0] > 200 && p[1] < 60 && p[2] < 60), "all-red wood");
    }
}
