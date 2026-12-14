//! sculta-art: opt-in, engine-neutral game-art helpers for Sculta.
//!
//! Planned modules (see the fork plan; none are implemented yet):
//! - `tex`: seeded procedural textures (noise, wood, soft fabric grain) baked to PNG.
//! - `bake`: high-to-low normal map baking over a UV atlas.
//! - `sdf`: signed-distance grids, smooth union/cut/intersect and rounding.
//!
//! This crate depends only on `sculta-core`, is left out of the workspace's
//! `default-members`, and adds nothing to the core `sculta` binary or WASM build.

/// Crate version, so callers can report which add-on build they ran.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert!(!super::VERSION.is_empty());
    }
}
