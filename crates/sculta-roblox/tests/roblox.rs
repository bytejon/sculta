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
