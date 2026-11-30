# smush-ui

`smush-ui` is a Rust library and command-line tool for Nintendo Switch UI files. It converts BFLYT layouts and BFLAN animations to editable JSON, reads and edits little-endian SARC archives, and provides binary and PNG workflows for version-4 NX BNTX texture containers.

JSON makes layouts editable without requiring users to work with binary offsets or packed fields. It represents pane and group nesting with `children` arrays. The binary writer recreates boundary sections and derives file metadata.

## Future goals

Planned formats:

- BFFNT (Fonts)
- BFLIM (Layout Images)

## What it supports

- BFLYT
  - Parsing and writing
  - Serialization to and from JSON
  - Selective patch generation and application
- BFLAN
  - Parsing and writing
  - Serialization to and from JSON
- BNTX
  - Parsing and writing
  - Lossless unpacking and repacking
  - Texture insertion or replacement
  - Texture patch generation and application
- SARC
  - Unpacking and repacking
  - Insertion or replacement of individual entries in an existing archive
  - Patch generation and application

## Installation

```sh
cargo build --release
```

Run the test suite with:

```sh
cargo test
```

## Command-line usage

```text
Usage: smush-ui.exe <COMMAND>

Commands:
  bflyt  Read and write BFLYT layouts
  bflan  Read and write BFLAN layout animations
  arc    Read and write SARC archives
  bntx   Read and write BNTX texture containers
  help   Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help

Command tree:
  bflyt
    to-json
    from-json
    patch
    create-patch
  bflan
    to-json
    from-json
  arc
    unpack
    pack
    add-file
    patch
    list
    diff
  bntx
    unpack
    pack
    add-texture
    patch
    create-patch
    create
    list
    diff

Run 'smush-ui <FILETYPE> --help' for required arguments, or 'smush-ui <FILETYPE> <COMMAND> --help' for options and examples.
```

Run `smush-ui.exe <FILETYPE> --help` to see the required arguments for that file type's commands. Run `smush-ui.exe <FILETYPE> <COMMAND> --help` for options and an example. The examples below use `cargo run --` to run a development build. `bntx create-patch` prints a summary and any binary source fallbacks. The list and diff commands print to stdout.

| Subcommand | Example | Purpose |
| --- | --- | --- |
| `bflyt to-json` | `smush-ui.exe bflyt to-json layout.bflyt layout.json` | Export a layout as JSON. |
| `bflyt from-json` | `smush-ui.exe bflyt from-json layout.json rebuilt.bflyt` | Write a layout from JSON. |
| `bflyt patch` | `smush-ui.exe bflyt patch layout.bflyt delta updated.bflyt` | Apply a layout patch directory. |
| `bflyt create-patch` | `smush-ui.exe bflyt create-patch original.bflyt modified.bflyt delta` | Generate a layout patch directory. |
| `bflan to-json` | `smush-ui.exe bflan to-json animation.bflan animation.json` | Export an animation as JSON. |
| `bflan from-json` | `smush-ui.exe bflan from-json animation.json rebuilt.bflan` | Write an animation from JSON. |
| `arc unpack` | `smush-ui.exe arc unpack archive.arc archive-files` | Extract archive files. |
| `arc pack` | `smush-ui.exe arc pack archive-files rebuilt.arc` | Build an archive from a directory. |
| `arc add-file` | `smush-ui.exe arc add-file archive.arc asset.bin assets/asset.bin updated.arc` | Insert a file at an archive path. |
| `arc patch` | `smush-ui.exe arc patch archive.arc patch.json updated.arc` | Apply an archive patch manifest. |
| `arc create-patch` | `smush-ui.exe arc create-patch original.arc modified.arc delta` | Generate an archive patch directory. |
| `arc list` | `smush-ui.exe arc list archive.arc` | List archive entries. |
| `arc diff` | `smush-ui.exe arc diff original.arc modified.arc` | Compare archive entries. |
| `bntx unpack` | `smush-ui.exe bntx unpack textures.bntx texture-bundle` | Extract a texture bundle. |
| `bntx pack` | `smush-ui.exe bntx pack texture-bundle rebuilt.bntx` | Rebuild a texture bundle. |
| `bntx add-texture` | `smush-ui.exe bntx add-texture textures.bntx image.png new_texture updated.bntx` | Insert or replace a PNG texture. |
| `bntx patch` | `smush-ui.exe bntx patch original.bntx delta updated.bntx` | Apply a texture patch directory. |
| `bntx create-patch` | `smush-ui.exe bntx create-patch original.bntx modified.bntx delta` | Generate a texture patch directory. |
| `bntx create` | `smush-ui.exe bntx create images textures.bntx` | Build a container from PNG files. |
| `bntx list` | `smush-ui.exe bntx list textures.bntx` | List textures. |
| `bntx diff` | `smush-ui.exe bntx diff original.bntx modified.bntx` | Compare textures. |

### BFLYT layouts

Convert a BFLYT file to formatted JSON:

```sh
cargo run -- bflyt to-json layout.bflyt layout.json
```

Convert edited JSON back to BFLYT:

```sh
cargo run -- bflyt from-json layout.json rebuilt-layout.bflyt
```

Generate and apply a layout patch. The generator writes `delta/bflyt-patch.json`:

```sh
cargo run -- bflyt create-patch original.bflyt modified.bflyt delta
cargo run -- bflyt patch original.bflyt delta updated.bflyt
```

`bflyt-patch.json` uses `append` for values added to the end of an array, such as texture names or materials. `pane_additions` places a pane inside a named parent. Omit `before` and `after` to append it as the last child. Set one of them to a sibling name to control draw order. Parent and anchor names must each identify exactly one pane. For example:

```json
{
  "schema_version": 1,
  "append": [{"path": "/sections/2/TextureList/filenames", "values": ["MyNewFile"]}],
  "pane_additions": [{
    "parent": "RootPane",
    "before": "OldPane",
    "clone": "OldPane",
    "patch": [{"path": "/Pane/pane/name", "value": "NewPane"}]
  }]
}
```

Use `value` instead of `clone` when the new pane has no suitable source. Clone patch paths start at the cloned pane. Clones can refer to panes added earlier in the same patch. The generator uses clones for repeated new panes.

`upsert` adds whole top-level sections. `patch` changes fields by JSON pointer, and `remove` deletes original top-level sections by index. Generated `final_section_order` and `child_section_order` record reordering. `array_edits` handles changes beyond appending. Original indices refer to the original layout. Upsert indices refer to the `upsert` list.

### BFLAN animations

Convert a BFLAN file to editable JSON and back:

```sh
cargo run -- bflan to-json animation.bflan animation.json
cargo run -- bflan from-json animation.json rebuilt-animation.bflan
```

The JSON contains animation tags, groups, textures, tracks, and keyframes. The writer derives file sizes, counts, and offsets from those fields. Unknown section payloads remain available as bytes. Other BFLAN versions and byte orders are rejected.

### SARC archives

Unpack a raw SARC archive into a directory:

```sh
cargo run -- arc unpack archive.arc archive-files
```

Pack a directory tree into a raw SARC archive:

```sh
cargo run -- arc pack archive-files rebuilt.arc
```

Add a file under a chosen archive path, leaving the input archive unchanged:

```sh
cargo run -- arc add-file archive.arc asset.bin assets/asset.bin updated.arc
```

Pass `--replace` to replace an existing entry with the same archive path. The input and output paths may be identical for this command. Replacement is atomic.

Apply several archive edits from a JSON or JSONC manifest:

```sh
cargo run -- arc patch archive.arc patch.json updated.arc
```

Generate a patch from two archives, then apply it:

```sh
cargo run -- arc create-patch original.arc modified.arc delta
cargo run -- arc patch original.arc delta/patch.json rebuilt.arc
```

The generated directory contains `patch.json` and sources for changed entries. Existing BNTX entries use texture patches with binary sources by default. New BNTX entries use bundles with binary sidecars. BFLYT and BFLAN entries use JSON when rebuilding them reproduces the modified bytes. Other entries use exact binary payloads.

Generated source paths follow archive paths under `files/`. For example, `anim/rotate_360.bflan` becomes `files/anim/rotate_360.bflan.json`. Binary sources keep their archive filename. BNTX patch and bundle sources use directories such as `files/textures/texture_a.bntx/`.

By default, BFLYT and BFLAN JSON sources must reproduce the modified bytes exactly. BNTX texture patches preserve modeled texture content, but the rebuilt container may use different padding or string-pool ordering. The command cannot represent changes to hash-only entries or archive header fields.

Use `--expand-bflyt` to generate a selective BFLYT patch for a changed entry when both versions parse and the patch reproduces the modified JSON. Note that the generated patch may not be exactly byte-identical. Entries that cannot be parsed or whose parsed fields change on write remain binary sources.

Use `--expand-bflan` to permit BFLAN JSON when parsed fields round trip but bytes differ. Use `--expand-bntx` to write PNG sources for supported changed textures in existing BNTX files. Unchanged textures stay in the base archive. Added BNTX files use bundles with PNG sources for supported textures. Formats without PNG support use binary sources. Applying PNG sources re-encodes the texture data and may change container layout bytes.

For example, a `patch.json` beside `asset.bin` can insert that file:

```json
{
  "schema_version": 1,
  "upsert": [
    {"archive_path": "assets/asset.bin", "kind": "file", "source": "asset.bin"}
  ]
}
```

Source paths are relative to the manifest. `upsert` also accepts `bflyt-json`, `bflan-json`, `bntx-bundle`, and `bntx-png-bundle` sources. Use `remove` to delete an entry. Use `patch` with kind `bflyt` or `bntx` to apply a patch directory to an existing entry.

Inspect an archive without extracting it, or compare two archives by entry identity and SHA-256:

```sh
cargo run -- arc list archive.arc
cargo run -- arc diff original.arc modified.arc
```

For an archive containing `a.bin` with the bytes `abc`, `arc list` prints:

```text
entries: 1
[0] a.bin size=3 sha256=ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad kind=opaque extension=bin
```

If `a.bin` changes from `01` to `02`, `arc diff` prints:

```text
entries: 1 -> 1; added=0 removed=0 changed=1
~ a.bin size=1->1 sha256=4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a->dbc1b4c900ffe48d575b5da5c638040125f65db0fe3e24494b76ea986457d986
```

Pass `--format json` for versioned JSON output in a stable format for CI. `arc diff` accepts `--expand-bflyt`, `--expand-bflan`, and `--expand-bntx` to show field or texture changes when both payloads parse as the selected format. Use `--check` with either diff command to return status `3` when files differ. Parse and I/O failures return status `1`.

SARC entries are extracted and packed as raw files. JSON and bundle upserts convert their sources when patching an archive. The opt-in `arc diff` expansion flags parse embedded BFLYT, BFLAN, or BNTX payloads. If parsing fails, the command reports the outer payload difference. Decompress zstd `.zs` files and Yaz0 files before using these commands.

The writer aligns the data section and ordinary entry payloads to absolute `0x10` boundaries. If an archive contains `.bntx` or `.bnsh` entries, it aligns the data section and those payloads to absolute `0x1000` boundaries.

### BNTX texture containers

Inspect a BNTX container or compare two containers by texture name:

```sh
cargo run -- bntx list textures.bntx
cargo run -- bntx diff original.bntx modified.bntx
```

For a container with one 9 by 7 BC4 texture, `bntx list` prints:

```text
textures: 1
[0] example_texture 9x7x1 format=0x00001d01 Bc4/Unorm mips=1 image_size=<bytes> sha256=<digest>
```

If one image changes in a four-texture container, `bntx diff` prints:

```text
textures: 4 -> 4; added=0 removed=0 changed=1 unchanged=3
~ example_texture index=0->0 image=true metadata=false mips=false user_data=false order=false
```

The diff reports image, metadata, mip layout, user data, and texture order changes separately. Both commands accept `--format json`. `bntx diff --check` uses the status described above.

Unpack a BNTX into a self-contained editable bundle:

```sh
cargo run -- bntx unpack textures.bntx texture-bundle
```

The bundle has this layout:

```text
texture-bundle/
  bntx.json
  textures/
    0000-texture-a.bin
    0000-texture-a.png
    0001-texture-b.bin
    0001-texture-b.png
```

`bntx.json` stores the container and texture settings needed to rebuild the file. Each `.bin` holds the original image data. Each `.png` is a view that you can open and edit with image software.

#### Why bundles contain both `.bin` and `.png` files

BNTX textures store compressed image data. Converting a texture to PNG and back changes its compressed bytes and can reduce image quality, even if you did not edit the visible image. Some BNTX texture types cannot be converted to PNG.

The `.bin` files preserve the original data during unpacking and repacking. They also retain textures that the PNG converter does not support. PNG files are optional copies that can be edited as desired.

This affects normal usage as follows:

- To inspect or repack a BNTX without changes, use the default unpack and pack commands. Packing ignores PNG edits and uses the original `.bin` data.
- To apply PNG edits, pack with `--from-png`. The tool re-encodes only changed previews. Other textures keep their original `.bin` data.
- Use `--no-preview` to create a lossless bundle without PNG files. This also works for textures that the PNG converter cannot read.
- Previews show channels as the game uses them. Use `--raw-channels` when you need to view the stored channels separately. The bundle records this choice for PNG import.

Repack a bundle losslessly, or explicitly encode changed PNG previews:

```sh
cargo run -- bntx pack texture-bundle rebuilt.bntx
cargo run -- bntx pack texture-bundle rebuilt.bntx --from-png
```

With `--from-png`, edited previews must keep their original dimensions. The tool rebuilds additional image levels. It reports missing or invalid PNGs and unsupported texture types. Re-encoding changes the compressed bytes, so edited textures will differ from their original `.bin` files.

Before a PNG can be added, it needs a BNTX storage profile: how the image is compressed and how its color channels are used. Use `--like` to copy that profile from an existing texture. PNG additions and replacements generate one image level. The new PNG supplies the name, dimensions, and visible image:

```sh
cargo run -- bntx add-texture textures.bntx image.png new_texture updated.bntx \
  --like template_texture
```

Use this when a new texture needs the same storage profile as an existing texture. If none fits, choose a compression format:

```sh
cargo run -- bntx add-texture textures.bntx image.png new_texture updated.bntx \
  --format bc7-srgb
```

New additions default to `bc7-unorm` when neither `--like` nor `--format` is supplied.

Duplicate texture names are rejected unless `--replace` is present. Replacement without `--like` or `--format` preserves the existing texture's storage profile. The input and output paths may be identical for replacement.

Generate a texture patch directory from two containers, then apply it:

```sh
cargo run -- bntx create-patch original.bntx modified.bntx delta
cargo run -- bntx patch original.bntx delta updated.bntx
```

`create-patch` writes `bntx-patch.json` and its texture sources into `delta`. It uses PNG sources for supported textures and binary sources for the rest. PNG sources are re-encoded when applied. Pass `--source-format bin` to store all changed textures as binary sources. `bntx patch` also accepts a directory containing `bntx-patch.jsonc`.

Create a new container from the regular PNG files directly inside one directory:

```sh
cargo run -- bntx create images textures.bntx \
  --name texture_container --format bc7-unorm
```

Files are processed in deterministic filename order and their exact UTF-8 stems become texture names. `--name` defaults to the output filename stem, and `--format` defaults to `bc7-unorm`. The accepted formats are `bc1-unorm`, `bc1-srgb`, `bc4-unorm`, `bc5-unorm`, `bc7-unorm`, and `bc7-srgb`.

Packing, adding, replacing, and creating finish serialization before replacing the destination. They replace it atomically, so a failure leaves an existing destination unchanged. Unpacking checks all paths first and rejects symlinks, traversal, and file conflicts.

PNG editing currently supports the listed formats for ordinary 2D NX textures. Other image formats and texture types can still be unpacked and repacked losslessly through their `.bin` files.

## Library usage

### BFLYT

Use `Bflyt` with `binrw` to read and write binary layouts. Use `serde_jsonc2` to edit their JSON:

```rust
use std::io::Cursor;

use binrw::{BinReaderExt, BinWriterExt};
use smush_ui::bflyt::Bflyt;

let bytes = std::fs::read("input.bflyt")?;
let layout: Bflyt = Cursor::new(bytes).read_le()?;

let json = serde_jsonc2::to_string_pretty(&layout)?;
let edited: Bflyt = serde_jsonc2::from_str(&json)?;

let mut output = Cursor::new(Vec::new());
output.write_le(&edited)?;
std::fs::write("output.bflyt", output.into_inner())?;
```

### BFLAN

Use `Bflan::from_bytes` and `Bflan::to_bytes` to convert animations. The model also supports `serde_jsonc2`:

```rust
use smush_ui::bflan::Bflan;

let animation = Bflan::from_bytes(&std::fs::read("input.bflan")?)?;
let json = serde_jsonc2::to_string_pretty(&animation)?;
std::fs::write("animation.json", &json)?;
let edited: Bflan = serde_jsonc2::from_str(&json)?;
std::fs::write("rebuilt.bflan", edited.to_bytes()?)?;
```

### SARC

Use `SarcEntry::new` to calculate the filename hash when adding a named entry:

```rust
use smush_ui::sarc::{SarcArchive, SarcEntry};

let mut archive = SarcArchive::from_bytes(&std::fs::read("input.arc")?)?;
archive.entries.push(SarcEntry::new("assets/new.bin", std::fs::read("new.bin")?));
std::fs::write("updated.arc", archive.to_bytes()?)?;
```

### BNTX

Use `Bntx::from_bytes` to inspect textures and `Bntx::to_bytes` to write the model:

```rust
use smush_ui::bntx::Bntx;

let bntx = Bntx::from_bytes(&std::fs::read("textures.bntx")?)?;
for texture in &bntx.textures {
    println!("{}: {}x{}", texture.name, texture.info.width, texture.info.height);
}
std::fs::write("rebuilt.bntx", bntx.to_bytes()?)?;
```

## References

The following projects were used as references:

- [3DSkit](https://github.com/Tyulis/3DSkit)
- [bflyt-rs](https://github.com/ultimate-research/bflyt-rs)
- [Colony](https://github.com/KibbeWater/Colony)
- [Nintendo-File-Formats](https://github.com/kinnay/Nintendo-File-Formats)
- [Nintendo-UI-Studio](https://github.com/Arulo165/Nintendo-UI-Studio)
- [nnbfl](https://github.com/crackheadakira/nnbfl)
- [tomo](https://github.com/alexislours/tomo)
- [Toolbox-Cli](https://github.com/crashbandicode/Toolbox-Cli)

## A note on AI Usage

Large Language Models (LLMs) were heavily used in the design, research, implementation, verification, and documentation of this project. I've decided to use these tools partly because I need them for work and am actively honing my skills via personal projects, and partly because its exciting to be able to do the work of months in hours. I recognize that there are many valid concerns with utilizing the product of LLM's; please see the above references if you'd prefer to use an alternative tool which was developed by hand.
