//! The texture ops: `texture(path, ...)` attaches an image file to a material, and the
//! generators `wood(...)`, `grain(...)` and `noise(...)` bake a tileable image first (they need
//! the opt-in `art` feature, which pulls in `sculta-art`).
//!
//! All four share `faces=`, `scale=`, `slot=` and `uv=`:
//! - `faces` picks the faces (any face selector or tag; default `all`).
//! - `scale` is how many model units one repeat of the image covers (default 1).
//! - `slot` is `color` (default), `emissive` or, for `texture()` only, `roughness`.
//! - `uv` is `project` (default: planar UVs with U along the longest axis, so grain follows
//!   the plank) or `keep` (use the UVs already on the faces, e.g. from `unwrap()`).
//!
//! The image goes on a copy of each selected face's existing material, so colour, metallic
//! and roughness set by `mat()` carry over. A colour image replaces the colour factor (set to
//! white, alpha kept), because glTF multiplies the two.

use super::{check_allowed_kwargs, Val};
use sculta_core::selector::FaceSelector;
use sculta_core::{Material, PolyMesh, Scene, Texture};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Largest image file `texture()` will take.
const MAX_IMAGE_BYTES: usize = 16 << 20;
/// glTF sampler for images read from files: linear, mipmapped, repeating.
const FILE_SAMPLER: [u16; 4] = [9729, 9987, 10497, 10497];
const COMMON_KW: [&str; 4] = ["faces", "scale", "slot", "uv"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Color,
    Emissive,
    Roughness,
}

/// What an op puts on the material.
struct Images {
    color: Texture,
    /// Only the generators make a roughness map alongside the colour.
    roughness: Option<Texture>,
}

pub(super) fn apply(
    scene: &mut Scene,
    mut mesh: PolyMesh,
    op: &str,
    pos: &[Val],
    kw: &HashMap<String, Val>,
    ctx: &str,
) -> Result<PolyMesh, String> {
    let slot = match kw.get("slot").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("color") {
        "color" | "colour" | "base" => Slot::Color,
        "emissive" => Slot::Emissive,
        "roughness" | "rough" if op == "texture" => Slot::Roughness,
        other => {
            let valid = if op == "texture" { "color, emissive or roughness" } else { "color or emissive" };
            return Err(format!("{ctx}: slot must be {valid}, got '{other}'"));
        }
    };
    let scale = kw.get("scale").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(1.0);
    if !(scale.is_finite() && scale > 0.0) {
        return Err(format!("{ctx}: scale (model units per image repeat) must be a positive number, got {scale}"));
    }
    let keep_uv = match kw.get("uv").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("project") {
        "project" => false,
        "keep" => true,
        other => return Err(format!("{ctx}: uv must be project or keep, got '{other}'")),
    };
    let faces = select_faces(&mesh, kw.get("faces").map(|v| v.as_str(ctx)).transpose()?.unwrap_or("all"), ctx)?;

    let images = if op == "texture" {
        check_allowed_kwargs(kw, &["path", "faces", "scale", "slot", "uv"], ctx)?;
        let path = kw
            .get("path")
            .or_else(|| pos.first())
            .ok_or_else(|| format!("{ctx}: missing image path, e.g. texture(\"wood.png\", faces=top)"))?
            .as_str(ctx)?;
        if pos.len() > 1 || (pos.len() == 1 && kw.contains_key("path")) {
            return Err(format!("{ctx}: takes one image path"));
        }
        Images { color: read_image(scene, path, ctx)?, roughness: None }
    } else {
        if !pos.is_empty() {
            return Err(format!("{ctx}: takes keyword arguments only, e.g. {op}(faces=top, scale=4.5)"));
        }
        let rest: HashMap<&String, &Val> = kw.iter().filter(|(k, _)| !COMMON_KW.contains(&k.as_str())).collect();
        generate(op, &rest, ctx)?
    };

    if keep_uv && faces.iter().any(|&fi| mesh.faces[fi].uvs.len() != mesh.faces[fi].verts.len()) {
        return Err(format!("{ctx}: uv=keep needs UVs on every selected face; run unwrap() first or use uv=project"));
    }
    if !keep_uv {
        sculta_core::uv::project_long_axis(&mut mesh, &faces, scale).map_err(|e| format!("{ctx}: {e}"))?;
    }
    attach(&mut mesh, &faces, &images, slot);
    Ok(mesh)
}

fn select_faces(mesh: &PolyMesh, selector: &str, ctx: &str) -> Result<Vec<usize>, String> {
    let faces: Vec<usize> = match FaceSelector::parse_simple(selector) {
        Ok(sel) => sel.select(mesh),
        Err(_) => (0..mesh.faces.len()).filter(|&fi| mesh.faces[fi].has_tag(selector)).collect(),
    };
    if faces.is_empty() {
        return Err(format!("{ctx}: faces='{selector}' matches no faces"));
    }
    Ok(faces)
}

fn read_image(scene: &Scene, path: &str, ctx: &str) -> Result<Texture, String> {
    let bytes = scene.read_asset_bytes(path).map_err(|e| format!("{ctx}: {e}"))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!("{ctx}: '{path}' is {} MB; the limit is {} MB", bytes.len() >> 20, MAX_IMAGE_BYTES >> 20));
    }
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else {
        return Err(format!("{ctx}: '{path}' is not a PNG or JPEG image"));
    };
    let name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path).to_owned();
    Ok(Texture { name, mime, data: bytes.into(), sampler: FILE_SAMPLER })
}

/// Give each selected face a copy of its current material carrying `images`.
fn attach(mesh: &mut PolyMesh, faces: &[usize], images: &Images, slot: Slot) {
    let all_faces = faces.len() == mesh.faces.len();
    if !all_faces && mesh.materials.is_empty() {
        mesh.materials.push(Material::default());
    }
    let mut by_material: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for &fi in faces {
        by_material.entry(mesh.faces[fi].mat_id).or_default().push(fi);
    }
    for (id, group) in by_material {
        let mut mat = mesh.materials.get(usize::from(id)).cloned().unwrap_or_default();
        if mat.name == Material::default().name {
            mat.name = images.color.name.clone();
        }
        match slot {
            Slot::Color => {
                mat.base_color_tex = Some(images.color.clone());
                mat.rough_tex = images.roughness.clone().or(mat.rough_tex);
                mat.color = [1.0, 1.0, 1.0, mat.color[3]];
            }
            Slot::Emissive => {
                mat.emissive_tex = Some(images.color.clone());
                if mat.emissive == [0.0; 3] {
                    mat.emissive = [1.0; 3];
                }
            }
            Slot::Roughness => mat.rough_tex = Some(images.color.clone()),
        }
        // A material every one of whose faces is selected is textured in place, so the plain
        // version does not linger unused in the part.
        let in_place = usize::from(id) < mesh.materials.len()
            && mesh.faces.iter().filter(|f| f.mat_id == id).count() == group.len();
        if in_place {
            mesh.materials[usize::from(id)] = mat;
        } else {
            let new_id = mesh.add_material(mat);
            for fi in group {
                mesh.faces[fi].mat_id = new_id;
            }
        }
    }
}

#[cfg(feature = "art")]
fn generate(op: &str, args: &HashMap<&String, &Val>, ctx: &str) -> Result<Images, String> {
    use sculta_art::tex::op::Arg;
    let mut list: Vec<(String, Arg)> = Vec::with_capacity(args.len());
    for (&name, &value) in args {
        let arg = match value {
            Val::Num(n) => Arg::Num(*n),
            Val::Bool(b) => Arg::Num(f64::from(u8::from(*b))),
            Val::Str(s) | Val::BareAxis(s) => Arg::Text(s.clone()),
            Val::List(_) => Arg::Color(value.as_rgba(ctx)?),
            Val::Mesh(_) => return Err(format!("{ctx}: '{name}' cannot be a mesh")),
        };
        list.push((name.clone(), arg));
    }
    list.sort_by(|a, b| a.0.cmp(&b.0));
    let baked = sculta_art::tex::op::generate(op, &list).map_err(|e| format!("{ctx}: {e}"))?;
    Ok(Images { color: baked.color, roughness: Some(baked.roughness) })
}

#[cfg(not(feature = "art"))]
fn generate(op: &str, _args: &HashMap<&String, &Val>, ctx: &str) -> Result<Images, String> {
    Err(format!(
        "{ctx}: {op}() is a procedural texture op from the opt-in sculta-art add-on; this build leaves it out. \
         Use the sculta-roblox binary or build sculta-lang with `--features art`. texture(\"file.png\") works everywhere"
    ))
}
