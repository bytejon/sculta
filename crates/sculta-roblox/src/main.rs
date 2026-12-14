//! `sculta-roblox`: check a model against Roblox's limits and export a stud-scaled GLB.

use sculta_roblox::{
    check::tri_count, check_scene, load_path, to_stud_scene, CheckOptions, LoadOptions,
};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
sculta-roblox: Roblox add-on for Sculta

USAGE:
  sculta-roblox check  <file> [--budget N] [--json] [--no-prelude]
  sculta-roblox export <file> -o <out.glb> [--fix] [--budget N] [--no-prelude]
  sculta-roblox prelude

<file> is a .sculta script (model numbers are studs) or a .glb, .obj or .stl mesh.

check    Lists each part's triangles and size in studs, and flags what Roblox will refuse
         (over 20,000 triangles or 2,048 studs) or show badly (flat parts, textures without UVs).
         Exits 1 when any part fails.
export   Writes a GLB whose numbers are studs. In Studio's 3D Importer, set Scale Unit to Studs.
         --fix decimates parts over the budget (default 20,000) before writing.
prelude  Prints the helper macros added before every script (tile, grid, tile_size, work_top).
";

struct Args {
    cmd: String,
    input: Option<PathBuf>,
    out: Option<PathBuf>,
    budget: Option<usize>,
    json: bool,
    fix: bool,
    no_prelude: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().ok_or_else(|| USAGE.to_owned())?;
    let mut args = Args {
        cmd,
        input: None,
        out: None,
        budget: None,
        json: false,
        fix: false,
        no_prelude: false,
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" | "--out" => args.out = Some(it.next().ok_or("-o needs a path")?.into()),
            "--budget" => {
                let v = it.next().ok_or("--budget needs a number")?;
                let n: usize = v
                    .parse()
                    .map_err(|_| format!("--budget: '{v}' is not a whole number"))?;
                if n == 0 {
                    return Err("--budget must be above 0".into());
                }
                args.budget = Some(n);
            }
            "--json" => args.json = true,
            "--fix" => args.fix = true,
            "--no-prelude" => args.no_prelude = true,
            "-h" | "--help" => return Err(USAGE.to_owned()),
            s if s.starts_with('-') => return Err(format!("unknown flag '{s}'\n\n{USAGE}")),
            s => {
                if args.input.is_some() {
                    return Err(format!("unexpected argument '{s}'"));
                }
                args.input = Some(s.into());
            }
        }
    }
    Ok(args)
}

fn run() -> Result<bool, String> {
    let args = parse_args()?;
    if args.cmd == "prelude" {
        print!("{}", sculta_roblox::PRELUDE);
        return Ok(true);
    }
    if args.cmd == "-h" || args.cmd == "--help" || args.cmd == "help" {
        print!("{USAGE}");
        return Ok(true);
    }
    let input = args
        .input
        .as_ref()
        .ok_or_else(|| format!("missing <file>\n\n{USAGE}"))?;
    let opts = CheckOptions {
        budget: args.budget.unwrap_or(sculta_roblox::check::MAX_TRIS),
    };
    let scene = load_path(
        input,
        LoadOptions {
            no_prelude: args.no_prelude,
        },
    )?;

    match args.cmd.as_str() {
        "check" => {
            let report = check_scene(&scene, opts);
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
                );
            } else {
                print!("{}", report.to_text());
            }
            Ok(report.ok)
        }
        "export" => {
            let out = args.out.as_ref().ok_or("export needs -o <out.glb>")?;
            if out
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .as_deref()
                != Some("glb")
            {
                return Err("export writes .glb only".into());
            }
            let mut studs = to_stud_scene(&scene);
            if args.fix {
                let names: Vec<String> = studs.part_names();
                for name in names {
                    let mesh = studs.get_part(&name).map_err(|e| e.to_string())?;
                    let before = tri_count(mesh);
                    if before > opts.budget {
                        let fixed =
                            sculta_core::ops::decimate_mesh(mesh, 1.0, Some(opts.budget), 0)
                                .map_err(|e| format!("{name}: {e}"))?;
                        let after = tri_count(&fixed);
                        studs
                            .set_part(name.clone(), fixed)
                            .map_err(|e| format!("{name}: {e}"))?;
                        eprintln!("fixed {name}: {before} -> {after} triangles");
                    }
                }
            }
            let report = check_scene(&studs, opts);
            print!("{}", report.to_text());
            let bytes = studs
                .export_scene_glb_bytes(true)
                .map_err(|e| e.to_string())?;
            std::fs::write(out, bytes).map_err(|e| format!("{}: {e}", out.display()))?;
            println!("wrote {} (import with Scale Unit: Studs)", out.display());
            Ok(report.ok)
        }
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
