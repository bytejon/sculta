//! Roblox check: compares every part against the limits that make a Roblox import fail or
//! look wrong, measured in studs.

use crate::studs::studs_per_unit;
use sculta_core::{PolyMesh, Scene};
use serde::Serialize;

/// Roblox's triangle limit for one MeshPart.
pub const MAX_TRIS: usize = 20_000;
/// Roblox's size limit for a MeshPart, per axis, in studs.
pub const MAX_STUDS: f64 = 2_048.0;
/// Below this thickness (studs) a part is flat on one axis.
pub const FLAT_STUDS: f64 = 0.001;
/// Roblox's usual texture size ceiling, in pixels per side.
pub const MAX_TEXTURE_PX: u32 = 1024;

/// What to check against.
#[derive(Debug, Clone, Copy)]
pub struct CheckOptions {
    /// Per-part triangle budget. Defaults to the Roblox limit; set lower for a game's own budget.
    pub budget: usize,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self { budget: MAX_TRIS }
    }
}

/// How serious an issue is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Roblox will refuse or break the import.
    Fail,
    /// It imports, but probably not the way you want.
    Warn,
}

/// One finding on one part.
#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    pub level: Level,
    pub message: String,
}

/// The measurements and findings for one part.
#[derive(Debug, Clone, Serialize)]
pub struct PartReport {
    pub name: String,
    pub tris: usize,
    pub verts: usize,
    /// Size in studs, `[x, y, z]` in Sculta's Z-up axes.
    pub size_studs: [f64; 3],
    pub issues: Vec<Issue>,
}

/// The result for a whole scene.
#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    /// True when no part has a `fail` issue.
    pub ok: bool,
    pub budget: usize,
    pub studs_per_unit: f64,
    pub total_tris: usize,
    pub parts: Vec<PartReport>,
}

/// Triangles this mesh becomes on export.
pub fn tri_count(mesh: &PolyMesh) -> usize {
    (0..mesh.faces.len())
        .map(|fi| mesh.triangulate_face(fi).len())
        .sum()
}

fn check_part(name: &str, mesh: &PolyMesh, k: f64, opts: CheckOptions) -> PartReport {
    let tris = tri_count(mesh);
    let mut issues = Vec::new();
    let mut size_studs = [0.0; 3];
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        issues.push(Issue {
            level: Level::Fail,
            message: "empty mesh".into(),
        });
    } else {
        let bb = mesh.aabb();
        size_studs = [
            (bb.max.x - bb.min.x) * k,
            (bb.max.y - bb.min.y) * k,
            (bb.max.z - bb.min.z) * k,
        ];
    }

    if tris > MAX_TRIS {
        issues.push(Issue {
            level: Level::Fail,
            message: format!(
                "{tris} triangles is over Roblox's {MAX_TRIS} per mesh; split the part or export with --fix to decimate"
            ),
        });
    } else if tris > opts.budget {
        issues.push(Issue {
            level: Level::Warn,
            message: format!("{tris} triangles is over the budget of {}", opts.budget),
        });
    } else if opts.budget == MAX_TRIS && tris * 5 > MAX_TRIS * 4 {
        issues.push(Issue {
            level: Level::Warn,
            message: format!("{tris} triangles is close to Roblox's {MAX_TRIS} per mesh"),
        });
    }

    for (axis, &s) in ["X", "Y", "Z"].iter().zip(size_studs.iter()) {
        if s > MAX_STUDS {
            issues.push(Issue {
                level: Level::Fail,
                message: format!(
                    "{s:.1} studs along {axis} is over Roblox's {MAX_STUDS} per MeshPart"
                ),
            });
        }
    }
    if !mesh.faces.is_empty() {
        if let Some((axis, _)) = ["X", "Y", "Z"]
            .iter()
            .zip(size_studs.iter())
            .find(|(_, &s)| s < FLAT_STUDS)
        {
            issues.push(Issue {
                level: Level::Warn,
                message: format!("flat along {axis}; Roblox gives it no thickness to collide with"),
            });
        }
    }

    let textured: Vec<bool> = mesh
        .materials
        .iter()
        .map(|m| m.base_color_tex.is_some() || m.emissive_tex.is_some() || m.rough_tex.is_some())
        .collect();
    let mut oversize: Vec<String> = Vec::new();
    for tex in mesh
        .materials
        .iter()
        .flat_map(|m| [&m.base_color_tex, &m.emissive_tex, &m.rough_tex])
        .flatten()
    {
        if let Some((w, h)) = sculta_art::tex::png::png_size(&tex.data) {
            let label = format!("'{}' ({w}x{h})", tex.name);
            if w.max(h) > MAX_TEXTURE_PX && !oversize.contains(&label) {
                oversize.push(label);
            }
        }
    }
    if !oversize.is_empty() {
        issues.push(Issue {
            level: Level::Warn,
            message: format!(
                "texture {} is over Roblox's usual {MAX_TEXTURE_PX} px; Roblox may scale it down",
                oversize.join(", ")
            ),
        });
    }
    if textured.iter().any(|&t| t) {
        let missing = mesh.faces.iter().any(|f| {
            textured.get(f.mat_id as usize).copied().unwrap_or(false)
                && f.uvs.len() != f.verts.len()
        });
        if missing {
            issues.push(Issue {
                level: Level::Warn,
                message: "textured faces without UVs; add | unwrap() or the texture won't show"
                    .into(),
            });
        }
    }

    PartReport {
        name: name.to_owned(),
        tris,
        verts: mesh.verts.len(),
        size_studs,
        issues,
    }
}

/// Check every placed part (named parts and instances) in the scene.
pub fn check_scene(scene: &Scene, opts: CheckOptions) -> CheckReport {
    let k = studs_per_unit(scene.unit);
    let parts: Vec<PartReport> = scene
        .placed_nodes()
        .map(|node| check_part(node.name, &node.world_mesh(), k, opts))
        .collect();
    let ok = parts
        .iter()
        .all(|p| p.issues.iter().all(|i| i.level != Level::Fail));
    let total_tris = parts.iter().map(|p| p.tris).sum();
    CheckReport {
        ok,
        budget: opts.budget,
        studs_per_unit: k,
        total_tris,
        parts,
    }
}

impl CheckReport {
    /// Short text report, one line per part plus its issues.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "{} parts={} tris={} (1 model unit = {} stud{})\n",
            if self.ok { "OK" } else { "FAIL" },
            self.parts.len(),
            self.total_tris,
            trim_num(self.studs_per_unit),
            if self.studs_per_unit == 1.0 { "" } else { "s" },
        );
        for p in &self.parts {
            out.push_str(&format!(
                "- {}: tris={} size={:.2}x{:.2}x{:.2} studs\n",
                p.name, p.tris, p.size_studs[0], p.size_studs[1], p.size_studs[2]
            ));
            for i in &p.issues {
                let tag = match i.level {
                    Level::Fail => "FAIL",
                    Level::Warn => "warn",
                };
                out.push_str(&format!("    {tag}: {}\n", i.message));
            }
        }
        out
    }
}

fn trim_num(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}
