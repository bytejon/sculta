# sculta-roblox

Opt-in Roblox add-on for this Sculta fork. It sits in `workspace.members` but not
`default-members`, so a plain `cargo build` and the WASM build are unchanged.

```bash
cargo build --release -p sculta-roblox
sculta-roblox check  tile.sculta [--budget 4000] [--json]
sculta-roblox export tile.sculta -o tile.glb [--fix] [--budget 4000]
sculta-roblox prelude
```

## Studs

Model numbers are studs: `box(4, 2, 1)` is a 4 x 2 x 1 stud part. Scripts that declare a
real unit (`units("mm")`, `"cm"`, `"in"`, `"ft"`) are converted at Roblox's convention of
1 stud = 0.28 m. `units("m")` can't be told apart from the default, so it also reads as studs.

The exported GLB's numbers are studs, so in Studio's 3D Importer set **Scale Unit** to
**Studs**. The file's own metadata still says metres; the importer setting is what counts.

## Check

Per part (named parts and instances):

| Finding | Level |
|---|---|
| Over 20,000 triangles (Roblox's per-mesh limit) | fail |
| Over 2,048 studs on any axis (MeshPart size limit) | fail |
| Empty mesh | fail |
| Over `--budget` triangles, or within 20% of 20,000 | warn |
| Flat on an axis (under 0.001 studs) | warn |
| Textured faces without UVs | warn |
| A texture over 1,024 px on a side | warn |

`check` exits 1 when anything fails. `export --fix` decimates parts over the budget first.

## Prelude

Every script gets these helpers first (skip with `--no-prelude`):

```
tile_size = 4.5
work_top = 2.5
def tile(nx=1, ny=1, h=2.5) = box(tile_size * nx, tile_size * ny, h, z0=0)
def grid(i, j, z=0) = (tile_size * i, tile_size * j, z)
```

## Textures

Textures are written into the exported GLB, which Studio's 3D Importer reads as the
mesh's colour (and roughness) maps. This build of `sculta-lang` has the `art` feature on, so
these pipeline ops work (`sculta-art` holds the generators; it has no Roblox code in it):

```
counter = tile(1, 1)
  | wood(faces=top, scale=tile_size, res=512, seed=3)      # grain along the long axis
  | grain(faces=sides, scale=1.5, base=(0.82, 0.78, 0.70)) # soft cabinet fabric
cap = box(1, 1, 1) | texture("logo.png", faces=top, scale=1)   # your own PNG/JPEG
```

All four ops share these arguments:

| Argument | Meaning |
|---|---|
| `faces` | Which faces: any face selector (`top`, `sides`, `all`, ...) or a tag. Default `all`. |
| `scale` | Model units (studs) one repeat of the image covers. Default 1. `scale=tile_size` makes the image repeat once per 4.5-stud tile. |
| `slot` | `color` (default), `emissive`, or `roughness` (`texture()` only). |
| `uv` | `project` (default): planar UVs with U along the longest axis of the selected faces, so wood grain follows the plank. `keep`: use the UVs already there, e.g. from `unwrap()`. |

The image goes on a copy of each selected face's current material, so `mat(...)` values
carry over. A colour image sets the material's colour factor to white, because glTF multiplies
the factor into the image. The preview renderer ignores images and will show that white.

### Generators

All are seeded (same script, same pixels), tile with no seam, and also bake a roughness map
so the grain catches light. `res` is 16 to 1024 (512 default); more than 1024 is an error.
Colours are `(r, g, b)` in 0..1. Text values need quotes, except `x`, `y`, `top` and the other
bare selector words.

| Op | Parameters beyond the common ones |
|---|---|
| `wood(...)` | `base` (light early wood), `ring` (dark late wood), `spacing` (ring spacing as a fraction of one repeat, 0.08: about 12 rings), `dir` (`x` grain along U, or `y`), `warp` (how far noise bends the rings, 0 to 1), `contrast`, `roughness`, `res`, `seed` |
| `grain(...)` | `base`, `ring` (crevice colour), `threads` (per repeat, rounded up to even, 48), `contrast` (0.35, soft), `roughness` (0.85), `res`, `seed` |
| `noise(...)` | `base`, `ring`, `freq` (cells per repeat, 8), `octaves` (4), `kind` (`"perlin"` or `"value"`), `contrast`, `roughness`, `res`, `seed` |

`texture("file.png")` reads the file as-is (PNG or JPEG, up to 16 MB), with no decoding or resizing.
`check` warns when an image is over 1,024 px.

Roughness maps use glTF's `metallicRoughnessTexture` layout: G is roughness and B is 255, so
`metallic` from `mat(...)` still applies. They are written to the GLB but not read back when a GLB
is imported again.