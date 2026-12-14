//! The `texture()` op end to end: script -> material -> GLB with an embedded image. The
//! generator ops (`wood`, `grain`, `noise`) need the `art` feature and are covered below
//! when it is on.

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

/// A 2x2 RGB PNG. Only the bytes matter: they are embedded as given, never decoded.
const TINY_PNG: [u8; 73] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00, 0x00, 0xFD, 0xD4, 0x9A, 0x73, 0x00, 0x00, 0x00, 0x10, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0x00, 0x04, 0xFF, 0x19, 0x20, 0x14, 0x00, 0x1B, 0xF2, 0x03, 0xFD,
    0xD6, 0x96, 0xF2, 0x2B, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];
const TINY_JPEG: [u8; 13] = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0xFF, 0xD9];

fn scene() -> Scene {
    let mut s = Scene::new();
    s.insert_asset("wood.png", TINY_PNG.to_vec());
    s.insert_asset("glow.jpg", TINY_JPEG.to_vec());
    s.insert_asset("notes.txt", b"hello".to_vec());
    s
}

fn run(src: &str) -> Result<Scene, String> {
    let mut s = scene();
    eval_script(&mut s, Dialect::Pipe, src)?;
    Ok(s)
}

fn parse_glb(bytes: &[u8]) -> (serde_json::Value, &[u8]) {
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().expect("json len")) as usize;
    let json = serde_json::from_slice(&bytes[20..20 + json_len]).expect("glb json");
    (json, &bytes[20 + json_len + 8..])
}

fn image_bytes(json: &serde_json::Value, bin: &[u8], image: usize) -> Vec<u8> {
    let view = &json["bufferViews"][json["images"][image]["bufferView"].as_u64().expect("bufferView") as usize];
    let at = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    bin[at..at + view["byteLength"].as_u64().expect("byteLength") as usize].to_vec()
}

#[test]
fn script_to_glb_embeds_the_image_on_the_chosen_faces_only() {
    let s = run("counter = box(8, 2, 0.4) | texture(\"wood.png\", faces=top, scale=4)").expect("script");
    let glb = s.export_scene_glb_bytes(true).expect("glb");
    let (json, bin) = parse_glb(&glb);

    assert_eq!(json["images"].as_array().map(Vec::len), Some(1));
    assert_eq!(json["images"][0]["mimeType"], "image/png");
    assert_eq!(json["images"][0]["name"], "wood.png");
    assert_eq!(image_bytes(&json, bin, 0), TINY_PNG.to_vec(), "the file's bytes, unchanged");

    let prims = json["meshes"][0]["primitives"].as_array().expect("primitives");
    assert_eq!(prims.len(), 2, "textured top and plain rest are separate primitives");
    let textured: Vec<_> = prims
        .iter()
        .filter(|p| json["materials"][p["material"].as_u64().expect("material") as usize]["pbrMetallicRoughness"]["baseColorTexture"].is_object())
        .collect();
    assert_eq!(textured.len(), 1);
    assert!(textured[0]["attributes"]["TEXCOORD_0"].is_u64(), "the textured primitive has UVs to sample with");
    let tex = json["materials"][textured[0]["material"].as_u64().expect("material") as usize]["pbrMetallicRoughness"]["baseColorTexture"]["index"]
        .as_u64()
        .expect("texture index") as usize;
    assert_eq!(json["textures"][tex]["source"], 0);
    assert_eq!(json["samplers"][0]["wrapS"], 10497, "repeat, so it tiles");
}

#[test]
fn all_faces_by_default_and_jpeg_is_accepted() {
    let s = run("p = box(2, 2, 2) | texture(\"glow.jpg\")").expect("script");
    let (json, _) = parse_glb(&s.export_scene_glb_bytes(true).expect("glb"));
    assert_eq!(json["meshes"][0]["primitives"].as_array().map(Vec::len), Some(1));
    assert_eq!(json["images"][0]["mimeType"], "image/jpeg");
}

#[test]
fn the_existing_material_carries_over_and_the_colour_factor_becomes_white() {
    let s = run("p = box(2, 2, 2) | mat(\"oak\", color=(0.5, 0.3, 0.1), metallic=0.2, roughness=0.7, alpha=0.9) | texture(\"wood.png\")")
        .expect("script");
    let part = s.get_part("p").expect("part");
    assert_eq!(part.materials.len(), 1);
    let m = &part.materials[0];
    assert_eq!((m.name.as_str(), m.metallic, m.roughness), ("oak", 0.2, 0.7));
    assert_eq!(m.color, [1.0, 1.0, 1.0, 0.9], "glTF multiplies the factor into the image: white keeps its colours");
    assert!(m.base_color_tex.is_some() && m.emissive_tex.is_none() && m.rough_tex.is_none());
}

#[test]
fn slots_pick_which_image_slot_is_filled() {
    let s = run("p = box(2, 2, 2) | texture(\"glow.jpg\", slot=emissive) | texture(\"wood.png\", slot=roughness)").expect("script");
    let m = &s.get_part("p").expect("part").materials[0];
    assert!(m.base_color_tex.is_none());
    assert_eq!(m.emissive_tex.as_ref().map(|t| t.mime), Some("image/jpeg"));
    assert_eq!(m.rough_tex.as_ref().map(|t| t.mime), Some("image/png"));
    assert_eq!(m.emissive, [1.0; 3], "an emissive image needs a non-zero emissive factor to show");

    let bare = run("p = box(2, 2, 2) | texture(\"glow.jpg\", slot=color) | texture(\"glow.jpg\", slot=emissive)").expect("bare words");
    assert!(bare.get_part("p").expect("part").materials[0].base_color_tex.is_some());
}

#[test]
fn faces_with_different_materials_each_keep_their_own() {
    let s = run("p = box(2, 2, 2) | mat(\"a\", color=(1,0,0), faces=top) | mat(\"b\", color=(0,0,1), faces=bottom) | texture(\"wood.png\", faces=all)")
        .expect("script");
    let part = s.get_part("p").expect("part");
    let names: Vec<&str> = part.materials.iter().filter(|m| m.base_color_tex.is_some()).map(|m| m.name.as_str()).collect();
    assert!(names.contains(&"a") && names.contains(&"b"), "{names:?}");
    // Both textured copies share one image allocation.
    let (images, _) = parse_glb(&s.export_scene_glb_bytes(true).expect("glb"));
    assert_eq!(images["images"].as_array().map(Vec::len), Some(1));
}

#[test]
fn uvs_run_along_the_long_axis_and_scale_sets_the_repeat() {
    let s = run("p = box(8, 2, 0.4) | texture(\"wood.png\", faces=top, scale=4)").expect("script");
    let part = s.get_part("p").expect("part");
    let top = part.faces.iter().find(|f| f.has_tag("top")).expect("top face");
    let us: Vec<f32> = top.uvs.iter().map(|uv| uv[0]).collect();
    let vs: Vec<f32> = top.uvs.iter().map(|uv| uv[1]).collect();
    let span = |v: &[f32]| v.iter().fold(f32::MIN, |a, &b| a.max(b)) - v.iter().fold(f32::MAX, |a, &b| a.min(b));
    assert!((span(&us) - 2.0).abs() < 1e-5, "8 long / 4 per repeat = 2 repeats along the grain");
    assert!((span(&vs) - 0.5).abs() < 1e-5, "2 wide / 4 per repeat = half a repeat across");
    let sides = part.faces.iter().filter(|f| !f.has_tag("top") && !f.uvs.is_empty()).count();
    assert_eq!(sides, 0, "faces outside the selection get no UVs");
}

#[test]
fn uv_keep_uses_existing_uvs_and_needs_them() {
    let err = run("p = box(2, 2, 2) | texture(\"wood.png\", uv=keep)").expect_err("no UVs yet");
    assert!(err.contains("unwrap"), "{err}");
    let s = run("p = box(2, 2, 2) | unwrap() | texture(\"wood.png\", uv=keep)").expect("unwrapped first");
    let uvs: Vec<[f32; 2]> = s.get_part("p").expect("part").faces.iter().flat_map(|f| f.uvs.clone()).collect();
    assert!(uvs.iter().all(|uv| uv.iter().all(|&c| (0.0..=1.0).contains(&c))), "atlas UVs left alone");
}

#[test]
fn functional_form_works_too() {
    let s = run("p = box(2, 2, 2)\nq = texture(p, \"wood.png\", faces=bottom)").expect("script");
    assert!(s.get_part("q").expect("part").materials.iter().any(|m| m.base_color_tex.is_some()));
}

#[test]
fn errors_say_what_is_wrong() {
    let cases = [
        ("p = box(1,1,1) | texture(\"missing.png\")", "missing.png"),
        ("p = box(1,1,1) | texture(\"notes.txt\")", "not a PNG or JPEG"),
        ("p = box(1,1,1) | texture()", "missing image path"),
        ("p = box(1,1,1) | texture(\"wood.png\", \"glow.jpg\")", "one image path"),
        ("p = box(1,1,1) | texture(\"wood.png\", scale=0)", "scale"),
        ("p = box(1,1,1) | texture(\"wood.png\", scale=-2)", "scale"),
        ("p = box(1,1,1) | texture(\"wood.png\", slot=\"normal\")", "slot"),
        ("p = box(1,1,1) | texture(\"wood.png\", uv=\"wrap\")", "uv must be"),
        ("p = box(1,1,1) | texture(\"wood.png\", sacle=2)", "scale"),
        ("p = box(1,1,1) | texture(\"wood.png\", faces=\"nothing_has_this_tag\")", "matches no faces"),
    ];
    for (src, expect) in cases {
        let err = run(src).expect_err(src);
        assert!(err.contains(expect), "{src}\n  -> {err}");
    }
}

#[test]
fn a_failed_texture_op_leaves_the_scene_as_it_was() {
    let mut s = scene();
    eval_script(&mut s, Dialect::Pipe, "p = box(1,1,1)").expect("first");
    assert!(eval_script(&mut s, Dialect::Pipe, "p = p | texture(\"notes.txt\")").is_err());
    assert!(s.get_part("p").expect("part").materials.iter().all(|m| m.base_color_tex.is_none()));
}

#[test]
fn sandboxed_scenes_cannot_read_files() {
    let mut s = Scene::new();
    s.allow_fs_import = false;
    let err = eval_script(&mut s, Dialect::Pipe, "p = box(1,1,1) | texture(\"/etc/hostname\")").expect_err("sandbox");
    assert!(err.contains("sandboxed"), "{err}");
}

#[test]
fn reads_a_file_from_disk_when_allowed() {
    let dir = std::env::temp_dir().join(format!("sculta_texture_op_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("plank.png");
    std::fs::write(&file, TINY_PNG).expect("write png");
    let mut s = Scene::new();
    let src = format!("p = box(1,1,1) | texture({:?})", file.to_string_lossy());
    let result = eval_script(&mut s, Dialect::Pipe, &src);
    std::fs::remove_dir_all(&dir).ok();
    result.expect("script");
    let m = &s.get_part("p").expect("part").materials[0];
    assert_eq!(m.base_color_tex.as_ref().map(|t| t.name.as_str()), Some("plank.png"));
}

#[test]
fn textures_survive_checkpoint_rollback_and_undo() {
    let mut s = scene();
    eval_script(&mut s, Dialect::Pipe, "p = box(2,2,2) | texture(\"wood.png\")\ncheckpoint(\"t\")").expect("build");
    eval_script(&mut s, Dialect::Pipe, "p = box(5,5,5)").expect("overwrite");
    assert!(s.get_part("p").expect("part").materials.is_empty());
    eval_script(&mut s, Dialect::Pipe, "rollback(\"t\")").expect("rollback");
    let m = &s.get_part("p").expect("part").materials[0];
    assert!(m.base_color_tex.is_some(), "the image came back with the checkpoint");
}

#[test]
fn the_part_serialises_with_its_texture() {
    let s = run("p = box(2, 2, 2) | texture(\"wood.png\", faces=top)").expect("script");
    let part = s.get_part("p").expect("part");
    let back: sculta_core::PolyMesh = serde_json::from_str(&serde_json::to_string(&**part).expect("ser")).expect("de");
    assert_eq!(back.materials, part.materials);
    assert_eq!(
        back.materials.iter().filter(|m| m.base_color_tex.as_ref().is_some_and(|t| *t.data == TINY_PNG[..])).count(),
        1
    );
}

#[cfg(not(feature = "art"))]
#[test]
fn generators_explain_themselves_when_the_add_on_is_not_built_in() {
    for op in ["wood", "grain", "noise"] {
        let err = run(&format!("p = box(1,1,1) | {op}()")).expect_err(op);
        assert!(err.contains("sculta-art") && err.contains("texture(\"file.png\")"), "{err}");
    }
}

#[cfg(feature = "art")]
mod generators {
    use super::*;

    #[test]
    fn wood_bakes_colour_and_roughness_and_exports_both() {
        let s = run("counter = box(4.5, 4.5, 0.4) | wood(faces=top, scale=4.5, res=64, seed=3)").expect("script");
        let m = s.get_part("counter").expect("part").materials.iter().find(|m| m.base_color_tex.is_some()).cloned().expect("textured");
        assert_eq!(m.rough_tex.as_ref().map(|t| t.mime), Some("image/png"));
        assert_eq!(m.color[..3], [1.0, 1.0, 1.0]);
        let glb = s.export_scene_glb_bytes(true).expect("glb");
        let (json, bin) = parse_glb(&glb);
        assert_eq!(json["images"].as_array().map(Vec::len), Some(2), "colour + roughness");
        for i in 0..2 {
            assert_eq!(&image_bytes(&json, bin, i)[1..4], b"PNG");
        }
    }

    #[test]
    fn same_script_same_glb() {
        let src = "c = box(4.5, 4.5, 2.5) | wood(faces=top, scale=4.5, res=64) | grain(faces=sides, scale=1, res=64, threads=24)";
        let a = run(src).expect("a").export_scene_glb_bytes(true).expect("glb a");
        let b = run(src).expect("b").export_scene_glb_bytes(true).expect("glb b");
        assert_eq!(a, b);
    }

    #[test]
    fn parameters_reach_the_generator_and_bad_ones_are_named() {
        let a = run("p = box(2,2,2) | wood(res=32, base=(1,0,0), ring=(0.5,0,0), dir=y, contrast=0.9)").expect("ok");
        assert!(a.get_part("p").expect("part").materials[0].base_color_tex.is_some());
        for (src, expect) in [
            ("p = box(2,2,2) | wood(res=2048)", "1024"),
            ("p = box(2,2,2) | wood(rings=4)", "unknown parameter"),
            ("p = box(2,2,2) | grain(spacing=0.1)", "unknown parameter"),
            ("p = box(2,2,2) | noise(kind=\"cloud\")", "kind must be"),
            ("p = box(2,2,2) | wood(base=3)", "colour"),
            ("p = box(2,2,2) | wood(\"x\")", "keyword arguments only"),
            ("p = box(2,2,2) | wood(slot=roughness)", "slot must be color or emissive"),
        ] {
            let err = run(src).expect_err(src);
            assert!(err.contains(expect), "{src}\n  -> {err}");
        }
    }

    #[test]
    fn noise_and_emissive_slot_work() {
        let s = run("p = box(2,2,2) | noise(res=32, kind=\"value\", freq=4, octaves=2, slot=emissive)").expect("script");
        let m = &s.get_part("p").expect("part").materials[0];
        assert!(m.emissive_tex.is_some() && m.base_color_tex.is_none() && m.rough_tex.is_none());
    }
}
