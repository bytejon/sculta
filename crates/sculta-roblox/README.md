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

`check` exits 1 when anything fails. `export --fix` decimates parts over the budget first.

## Prelude

Every script gets these helpers first (skip with `--no-prelude`):

```
tile_size = 4.5
work_top = 2.5
def tile(nx=1, ny=1, h=2.5) = box(tile_size * nx, tile_size * ny, h, z0=0)
def grid(i, j, z=0) = (tile_size * i, tile_size * j, z)
```
