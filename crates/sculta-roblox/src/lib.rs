//! sculta-roblox: opt-in Roblox add-on for Sculta.
//!
//! Piece 1 of the fork plan:
//! - **Studs**: model numbers are read as studs. A script that declares a real unit with
//!   `units(...)` (mm, cm, in, ...) is converted at Roblox's convention of 1 stud = 0.28 m.
//! - **Roblox check**: per-part triangle count against the 20,000-triangle mesh limit (or a
//!   tighter budget), size against the 2,048-stud MeshPart limit, flat parts, and textures
//!   without UVs.
//! - **Export**: a GLB whose numbers are studs 1:1 (import with the 3D Importer's Scale Unit set
//!   to Studs), optionally decimating parts that are over budget.
//!
//! The crate sits in `workspace.members` but not `default-members`, like `sculta-print`, so the
//! core `sculta` binary and WASM build don't change.

pub mod check;
pub mod studs;

pub use check::{check_scene, CheckOptions, CheckReport, Issue, Level, PartReport};
pub use studs::{studs_per_unit, to_stud_scene, METERS_PER_STUD};

use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};
use std::path::Path;

/// Tile helpers evaluated before every `.sculta` script (`tile()`, `grid()`, `tile_size`, `work_top`).
pub const PRELUDE: &str = include_str!("prelude.sculta");

/// How to load a script.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoadOptions {
    /// Skip the Roblox prelude macros.
    pub no_prelude: bool,
}

/// Evaluate a Sculta-Pipe script (with the Roblox prelude unless disabled) into a scene.
pub fn load_script(src: &str, opts: LoadOptions) -> Result<Scene, String> {
    let mut scene = Scene::new();
    scene.strict_manifold = false;
    if opts.no_prelude {
        eval_script(&mut scene, Dialect::Pipe, src)?;
    } else {
        // `def` macros live only for one evaluation, so the prelude runs in the same call as
        // the script. Error line numbers are shifted back to the script's own lines.
        let prefix = format!("{PRELUDE}\n");
        let offset = prefix.matches('\n').count();
        let joined = format!("{prefix}{src}");
        eval_script(&mut scene, Dialect::Pipe, &joined).map_err(|e| shift_line(&e, offset))?;
    }
    if scene.placed_nodes().next().is_none() {
        return Err("script produced no parts".into());
    }
    Ok(scene)
}

/// Turn "line N: ..." from the joined source into the script's own line number.
fn shift_line(err: &str, offset: usize) -> String {
    let Some(rest) = err.strip_prefix("line ") else {
        return err.to_owned();
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<usize>() {
        Ok(n) if n > offset => format!("line {}{}", n - offset, &rest[digits.len()..]),
        Ok(_) => format!("roblox prelude: {err}"),
        Err(_) => err.to_owned(),
    }
}

/// Load a `.sculta` script, or a `.glb`/`.obj`/`.stl` mesh as a one-part scene.
pub fn load_path(path: &Path, opts: LoadOptions) -> Result<Scene, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "sculta" => {
            let src =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            load_script(&src, opts)
        }
        "glb" | "obj" | "stl" => {
            let mut scene = Scene::new();
            scene.strict_manifold = false;
            if ext == "glb" {
                let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("part");
                scene.insert_asset(stem, bytes);
                let src = format!("load_scene(\"{stem}\")");
                eval_script(&mut scene, Dialect::Pipe, &src)?;
            } else {
                let mesh = scene.load_asset_mesh(&path.to_string_lossy())?;
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("part");
                scene.set_part(stem, mesh).map_err(|e| e.to_string())?;
            }
            Ok(scene)
        }
        other => Err(format!(
            "unsupported input '.{other}' (expected .sculta, .glb, .obj or .stl)"
        )),
    }
}
