use sculta_roblox::{
    check::tri_count, check_scene, load_script, to_stud_scene, CheckOptions, Level, LoadOptions,
};

fn load(src: &str) -> sculta_core::Scene {
    load_script(src, LoadOptions::default()).expect("script loads")
}

#[test]
fn prelude_tiles_are_in_studs() {
    let scene = load("a = tile(2, 1)\nb = box(1, 1, 1, at=grid(1, 0, work_top))");
    let report = check_scene(&scene, CheckOptions::default());
    assert!(report.ok);
    let a = report.parts.iter().find(|p| p.name == "a").unwrap();
    assert_eq!(a.size_studs, [9.0, 4.5, 2.5]);
    assert_eq!(a.tris, 12);
}

#[test]
fn script_errors_keep_their_own_line_numbers() {
    let err = load_script("a = box(1, 1, 1)\nb = nope(2)", LoadOptions::default()).unwrap_err();
    assert!(err.starts_with("line 2:"), "{err}");
}

#[test]
fn no_prelude_has_no_tile_helper() {
    assert!(load_script("a = tile(1)", LoadOptions { no_prelude: true }).is_err());
}

#[test]
fn centimetres_convert_at_0_28_m_per_stud() {
    let scene = load("units(\"cm\")\nslab = box(28, 56, 28)");
    let report = check_scene(&scene, CheckOptions::default());
    let s = report.parts[0].size_studs;
    assert!((s[0] - 1.0).abs() < 1e-9 && (s[1] - 2.0).abs() < 1e-9 && (s[2] - 1.0).abs() < 1e-9);

    let studs = to_stud_scene(&scene);
    let bb = studs.get_part("slab").unwrap().aabb();
    assert!((bb.max.y - bb.min.y - 2.0).abs() < 1e-9);
}

#[test]
fn oversize_part_fails() {
    let scene = load("big = box(3000, 2, 2)");
    let report = check_scene(&scene, CheckOptions::default());
    assert!(!report.ok);
    assert_eq!(report.parts[0].issues[0].level, Level::Fail);
}

#[test]
fn flat_part_warns_but_passes() {
    let scene = load("decal = box(4, 4, 0.0001)");
    let report = check_scene(&scene, CheckOptions::default());
    assert!(report.ok);
    assert!(report.parts[0]
        .issues
        .iter()
        .any(|i| i.level == Level::Warn));
}

#[test]
fn budget_warns_and_decimate_meets_it() {
    let scene = load("ball = sphere(2, segs=200)");
    let report = check_scene(&scene, CheckOptions { budget: 2000 });
    assert!(report.ok);
    assert!(report.parts[0].tris > 2000);
    assert_eq!(report.parts[0].issues[0].level, Level::Warn);

    let studs = to_stud_scene(&scene);
    let mesh = studs.get_part("ball").unwrap();
    let fixed = sculta_core::ops::decimate_mesh(mesh, 1.0, Some(2000), 0).unwrap();
    assert!(tri_count(&fixed) <= 2000);
}

// ---- textures ----

use sculta_art::tex::png::{decode_png, encode_png};
use sculta_core::Texture;

fn glb_json_and_bin(glb: &[u8]) -> (serde_json::Value, Vec<u8>) {
    let json_len = u32::from_le_bytes(glb[12..16].try_into().expect("json length")) as usize;
    let json = serde_json::from_slice(&glb[20..20 + json_len]).expect("glb json");
    (json, glb[20 + json_len + 8..].to_vec())
}

fn glb_image(json: &serde_json::Value, bin: &[u8], i: usize) -> Vec<u8> {
    let view = &json["bufferViews"][json["images"][i]["bufferView"].as_u64().expect("bufferView") as usize];
    let at = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    bin[at..at + view["byteLength"].as_u64().expect("byteLength") as usize].to_vec()
}

fn textured(scene: &sculta_core::Scene, part: &str) -> Vec<Texture> {
    scene
        .get_part(part)
        .expect("part")
        .materials
        .iter()
        .flat_map(|m| [&m.base_color_tex, &m.emissive_tex, &m.rough_tex])
        .flatten()
        .cloned()
        .collect()
}

#[test]
fn counter_gets_wood_top_and_fabric_cabinet_in_the_exported_glb() {
    let scene = load(
        "counter = tile(1, 1) | wood(faces=top, scale=tile_size, res=64, seed=2) | grain(faces=sides, scale=1.5, res=64)",
    );
    let report = check_scene(&scene, CheckOptions::default());
    assert!(report.ok);
    assert!(report.parts[0].issues.is_empty(), "{:?}", report.parts[0].issues);

    let glb = to_stud_scene(&scene).export_scene_glb_bytes(true).unwrap();
    let (json, bin) = glb_json_and_bin(&glb);
    let images = json["images"].as_array().unwrap().len();
    assert_eq!(images, 4, "colour + roughness for the wood and for the fabric");
    for i in 0..images {
        let img = decode_png(&glb_image(&json, &bin, i)).expect("embedded image is a valid PNG");
        assert_eq!((img.width, img.height), (64, 64));
    }
    let with_rough = json["materials"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["pbrMetallicRoughness"]["metallicRoughnessTexture"].is_object())
        .count();
    assert_eq!(with_rough, 2);
}

#[test]
fn a_wood_tile_repeats_exactly_once_over_the_4_5_stud_counter_and_has_no_seam() {
    let scene = load("top = tile(1, 1) | wood(faces=top, scale=tile_size, res=128, seed=5)");
    let part = scene.get_part("top").unwrap();
    let face = part.faces.iter().find(|f| f.has_tag("top")).unwrap();
    let span = |k: usize| {
        let v: Vec<f32> = face.uvs.iter().map(|uv| uv[k]).collect();
        v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min)
    };
    assert!((span(0) - 1.0).abs() < 1e-5 && (span(1) - 1.0).abs() < 1e-5, "one repeat per 4.5-stud tile");

    // Two copies side by side: the join is no rougher than the worst step inside one copy.
    let tex = textured(&scene, "top").into_iter().next().unwrap();
    let img = decode_png(&tex.data).unwrap();
    let (w, h) = (img.width as usize, img.height as usize);
    let step = |a: usize, b: usize| -> f64 {
        (0..h)
            .map(|y| (0..3).map(|c| (f64::from(img.pixels[(y * w + a) * 3 + c]) - f64::from(img.pixels[(y * w + b) * 3 + c])).abs()).sum::<f64>())
            .sum::<f64>()
            / (h * 3) as f64
    };
    let worst_inside = (0..w - 1).map(|x| step(x, x + 1)).fold(0.0, f64::max);
    assert!(step(w - 1, 0) <= worst_inside * 1.25 + 0.5, "seam {} vs worst {}", step(w - 1, 0), worst_inside);
}

#[test]
fn check_warns_about_textures_over_1024_px_but_not_at_1024() {
    let dir = std::env::temp_dir().join(format!("sculta_roblox_tex_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, size) in [("big.png", 2048u32), ("ok.png", 1024)] {
        std::fs::write(dir.join(name), encode_png(size, size, 1, &vec![90u8; (size * size) as usize]).unwrap()).unwrap();
    }
    let run = |name: &str| {
        let src = format!("p = box(2, 2, 2) | texture({:?})", dir.join(name).to_string_lossy());
        check_scene(&load(&src), CheckOptions::default())
    };
    let (big, ok) = (run("big.png"), run("ok.png"));
    std::fs::remove_dir_all(&dir).ok();
    assert!(big.ok, "a warning, not a failure");
    assert!(big.parts[0].issues.iter().any(|i| i.level == Level::Warn && i.message.contains("2048x2048")));
    assert!(ok.parts[0].issues.is_empty(), "{:?}", ok.parts[0].issues);
}

#[test]
fn textures_without_uvs_still_warn_and_projected_ones_do_not() {
    let mut scene = sculta_core::Scene::new();
    let mut mesh = sculta_core::primitives::make_box(2.0, 2.0, 2.0, 1);
    mesh.materials = vec![sculta_core::Material {
        rough_tex: Some(Texture {
            name: "r".into(),
            mime: "image/png",
            data: encode_png(2, 2, 3, &[255; 12]).unwrap().into(),
            sampler: [0; 4],
        }),
        ..Default::default()
    }];
    scene.set_part("p", mesh).unwrap();
    let report = check_scene(&scene, CheckOptions::default());
    assert!(report.parts[0].issues.iter().any(|i| i.message.contains("without UVs")));

    let fixed = load("p = box(2, 2, 2) | wood(res=32)");
    assert!(check_scene(&fixed, CheckOptions::default()).parts[0].issues.is_empty());
}

#[test]
fn the_cli_exports_a_glb_with_embedded_images() {
    let dir = std::env::temp_dir().join(format!("sculta_roblox_cli_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("counter.sculta");
    let out = dir.join("counter.glb");
    std::fs::write(&script, "counter = tile(1, 1) | wood(faces=top, scale=tile_size, res=64)\n").unwrap();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_sculta-roblox"))
        .args(["export", script.to_str().unwrap(), "-o", out.to_str().unwrap()])
        .output()
        .unwrap();
    let glb = std::fs::read(&out);
    std::fs::remove_dir_all(&dir).ok();
    assert!(run.status.success(), "{}{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    let (json, bin) = glb_json_and_bin(&glb.unwrap());
    assert_eq!(json["images"].as_array().map(Vec::len), Some(2));
    assert_eq!(&glb_image(&json, &bin, 0)[1..4], b"PNG");
}

#[test]
fn bad_generator_arguments_report_the_script_line() {
    let err = load_script("a = box(1, 1, 1)\nb = box(1, 1, 1) | wood(res=4096)", LoadOptions::default()).unwrap_err();
    assert!(err.starts_with("line 2:") && err.contains("1024"), "{err}");
}