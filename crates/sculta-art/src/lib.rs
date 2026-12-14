//! sculta-art: opt-in, engine-neutral game-art helpers for Sculta.
//!
//! - [`tex`]: seeded procedural textures (noise, wood, soft fabric grain) baked to tileable
//!   PNG, plus the PNG encoder they use.
//!
//! Planned, not implemented yet (see the fork plan):
//! - `bake`: high-to-low normal map baking over a UV atlas.
//! - `sdf`: signed-distance grids, smooth union/cut/intersect and rounding.
//!
//! This crate depends only on `sculta-core`, is left out of the workspace's
//! `default-members`, and adds nothing to the core `sculta` binary or WASM build. It has no
//! engine-specific code: textures are plain PNGs in `sculta_core::Texture`s.

pub mod tex;

/// Crate version, so callers can report which add-on build they ran.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert!(!super::VERSION.is_empty());
    }
}
