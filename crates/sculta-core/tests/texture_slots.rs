//! Textures on materials: they survive serialisation, the roughness map reaches the GLB, and
//! `project_long_axis` lays UVs along a plank.

use sculta_core::export::write_glb_bytes;
use sculta_core::primitives::make_box;
use sculta_core::uv::project_long_axis;
use sculta_core::{Material, PolyMesh, Texture};
use std::sync::Arc;

fn png(tag: u8) -> Vec<u8> {
    // Not decoded anywhere: the signature is all the kernel looks at.
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.extend((0..=tag).map(|i| i.wrapping_mul(37)));
    bytes
}

fn texture(name: &str, tag: u8) -> Texture {
    Texture { name: name.into(), mime: "image/png", data: Arc::from(png(tag)), sampler: [9729, 9987, 10497, 10497] }
}

fn parse_glb(bytes: &[u8]) -> (serde_json::Value, &[u8]) {
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().expect("json len")) as usize;
    let json = serde_json::from_slice(&bytes[20..20 + json_len]).expect("glb json");
    let bin_start = 20 + json_len + 8;
    (json, &bytes[bin_start..])
}

fn image_bytes(json: &serde_json::Value, bin: &[u8], image: usize) -> Vec<u8> {
    let view = &json["bufferViews"][json["images"][image]["bufferView"].as_u64().expect("bufferView") as usize];
    let at = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    bin[at..at + view["byteLength"].as_u64().expect("byteLength") as usize].to_vec()
}

fn textured_plank() -> PolyMesh {
    let mut m = make_box(8.0, 2.0, 0.4, 1);
    let faces: Vec<usize> = (0..m.faces.len()).collect();
    project_long_axis(&mut m, &faces, 2.0).expect("project");
    m.materials = vec![Material {
        name: "oak".into(),
        color: [1.0; 4],
        metallic: 0.25,
        base_color_tex: Some(texture("oak_color", 40)),
        emissive_tex: Some(texture("oak_glow", 7)),
        rough_tex: Some(texture("oak_rough", 90)),
        ..Material::default()
    }];
    m
}

#[test]
fn all_three_textures_survive_a_serde_round_trip() {
    let m = textured_plank();
    let json = serde_json::to_string(&m).expect("serialize");
    let back: PolyMesh = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.materials, m.materials, "materials, textures included, come back equal");
    let t = back.materials[0].rough_tex.as_ref().expect("roughness map kept");
    assert_eq!((t.name.as_str(), t.mime, t.sampler), ("oak_rough", "image/png", [9729, 9987, 10497, 10497]));
    assert_eq!(&*t.data, &png(90)[..]);
}

#[test]
fn every_byte_length_round_trips_through_base64() {
    for len in 0..12usize {
        let data: Vec<u8> = (0..len).map(|i| (i * 53 + 11) as u8).collect();
        let t = Texture { name: String::new(), mime: "image/jpeg", data: Arc::from(&data[..]), sampler: [0; 4] };
        let json = serde_json::to_string(&t).expect("serialize");
        let back: Texture = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(&*back.data, &data[..], "{len} bytes");
        assert_eq!(back.mime, "image/jpeg");
    }
}

#[test]
fn a_material_without_textures_serialises_as_before_and_old_json_still_loads() {
    let json = serde_json::to_value(Material::default()).expect("serialize");
    let keys = json.as_object().expect("object");
    assert!(!keys.contains_key("base_color_tex") && !keys.contains_key("emissive_tex") && !keys.contains_key("rough_tex"));
    let back: Material = serde_json::from_value(json).expect("old shape loads");
    assert_eq!(back, Material::default());
}

#[test]
fn corrupt_texture_json_is_rejected() {
    let good = serde_json::to_value(texture("t", 3)).expect("serialize");
    for (field, value) in [("mime", "image/gif"), ("data", "not base64!"), ("data", "QUJD=")] {
        let mut bad = good.clone();
        bad[field] = serde_json::json!(value);
        assert!(serde_json::from_value::<Texture>(bad).is_err(), "{field}={value}");
    }
}

#[test]
fn the_roughness_map_reaches_the_glb_as_metallic_roughness() {
    let glb = write_glb_bytes(&textured_plank(), true).expect("export");
    let (json, bin) = parse_glb(&glb);
    let pbr = &json["materials"][0]["pbrMetallicRoughness"];
    let rough_index = pbr["metallicRoughnessTexture"]["index"].as_u64().expect("metallicRoughnessTexture") as usize;
    let source = json["textures"][rough_index]["source"].as_u64().expect("source") as usize;
    assert_eq!(image_bytes(&json, bin, source), png(90));
    assert_eq!(pbr["roughnessFactor"], 1.0, "the map holds absolute roughness");
    assert!((pbr["metallicFactor"].as_f64().expect("metallic") - 0.25).abs() < 1e-6, "metal stays a factor");
    assert!(pbr["baseColorTexture"].is_object() && json["materials"][0]["emissiveTexture"].is_object());
    assert_eq!(json["images"].as_array().map(Vec::len), Some(3));
}

#[test]
fn materials_that_differ_only_in_their_roughness_map_stay_separate() {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let faces: Vec<usize> = (0..m.faces.len()).collect();
    project_long_axis(&mut m, &faces, 1.0).expect("project");
    let base = Material { name: "same".into(), base_color_tex: Some(texture("c", 1)), ..Material::default() };
    let rough_a = Material { rough_tex: Some(texture("a", 2)), ..base.clone() };
    let rough_b = Material { rough_tex: Some(texture("b", 3)), ..base };
    m.materials = vec![rough_a, rough_b];
    for (i, f) in m.faces.iter_mut().enumerate() {
        f.mat_id = (i % 2) as u16;
    }
    let (json, _) = parse_glb(&write_glb_bytes(&m, true).expect("export"));
    assert_eq!(json["materials"].as_array().map(Vec::len), Some(2));
}

/// 2D signed area of a face's UV polygon: positive when it winds counter-clockwise.
fn uv_area(m: &PolyMesh, fi: usize) -> f64 {
    let uvs = &m.faces[fi].uvs;
    (0..uvs.len())
        .map(|i| {
            let (a, b) = (uvs[i], uvs[(i + 1) % uvs.len()]);
            f64::from(a[0]) * f64::from(b[1]) - f64::from(b[0]) * f64::from(a[1])
        })
        .sum::<f64>()
        / 2.0
}

fn uv_extent(m: &PolyMesh, fi: usize) -> ([f32; 2], [f32; 2]) {
    let uvs = &m.faces[fi].uvs;
    let min = [0, 1].map(|k| uvs.iter().map(|uv| uv[k]).fold(f32::MAX, f32::min));
    let max = [0, 1].map(|k| uvs.iter().map(|uv| uv[k]).fold(f32::MIN, f32::max));
    (min, max)
}

#[test]
fn projection_runs_u_along_the_long_axis_at_the_requested_repeat() {
    for (dims, long_u) in [((8.0, 2.0, 0.4), 8.0), ((2.0, 8.0, 0.4), 8.0), ((0.4, 2.0, 8.0), 8.0)] {
        let mut m = make_box(dims.0, dims.1, dims.2, 1);
        let all: Vec<usize> = (0..m.faces.len()).collect();
        project_long_axis(&mut m, &all, 2.0).expect("project");
        // Faces that are not end caps put the long axis on U: its extent is long / repeat.
        let wide = all.iter().filter(|&&fi| {
            let (lo, hi) = uv_extent(&m, fi);
            (f64::from(hi[0] - lo[0]) - long_u / 2.0).abs() < 1e-4
        });
        assert_eq!(wide.count(), 4, "four faces run the full length along U for {dims:?}");
        for &fi in &all {
            assert!(m.faces[fi].uvs.len() == m.faces[fi].verts.len());
            assert!(uv_area(&m, fi) > 0.0, "face {fi} of {dims:?} is not mirrored");
        }
    }
}

#[test]
fn projection_only_touches_the_selected_faces_and_bounds_them() {
    let mut m = make_box(8.0, 2.0, 0.4, 1);
    let top: Vec<usize> = (0..m.faces.len()).filter(|&fi| m.face_normal(fi).z > 0.9).collect();
    assert!(!top.is_empty());
    project_long_axis(&mut m, &top, 4.0).expect("project");
    for (fi, face) in m.faces.iter().enumerate() {
        assert_eq!(!face.uvs.is_empty(), top.contains(&fi), "face {fi}");
    }
    let (lo, hi) = uv_extent(&m, top[0]);
    assert_eq!(lo, [0.0, 0.0]);
    assert!((hi[0] - 2.0).abs() < 1e-5 && (hi[1] - 0.5).abs() < 1e-5, "8x2 top at 4 per repeat is 2 x 0.5, got {hi:?}");
}

#[test]
fn projection_rejects_a_bad_repeat() {
    let mut m = make_box(1.0, 1.0, 1.0, 1);
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(project_long_axis(&mut m, &[0], bad).is_err(), "{bad}");
    }
}
