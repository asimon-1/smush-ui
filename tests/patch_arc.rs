#[path = "common/fs.rs"]
mod test_fs;

use binrw::BinReaderExt;
use smush_ui::{
    bflan::{Bflan, Pat1, Section as BflanSection},
    bflyt::Bflyt,
    bntx::{
        Bntx, ImageFormat, UserDataValue,
        fs::{UnpackOptions, unpack_to_directory},
        patch::{BntxPatchManifest, BntxUpsertEntry, PatchSourceFormat, create_bntx_patch},
        read_png, write_png,
    },
    patch::{
        CreateArcPatchOptions, PatchArcOptions, create_arc_patch, create_arc_patch_with_options,
        patch_archive,
    },
    sarc::{SarcArchive, SarcEntry},
};
use std::{fs, io::Cursor, path::Path, process::Command};
#[path = "common/bntx.rs"]
mod test_bntx;
use test_fs::TestDirectory;

fn archive(path: &Path) -> SarcArchive {
    SarcArchive::from_bytes(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn expanded_archive_patch_changes_existing_bflyt_without_upsert() {
    let workspace = TestDirectory::new("arc-bflyt-patch");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let patch_dir = workspace.path().join("delta");
    let output = workspace.path().join("output.arc");
    let layout = Bflyt {
        version: [1, 0, 0, 0],
        filesize: 0,
        num_sections: 0,
        sections: vec![],
    };
    let changed = Bflyt {
        version: [2, 0, 0, 0],
        filesize: 0,
        num_sections: 0,
        sections: vec![],
    };
    let mut before = Cursor::new(Vec::new());
    let mut after = Cursor::new(Vec::new());
    binrw::BinWriterExt::write_le(&mut before, &layout).unwrap();
    binrw::BinWriterExt::write_le(&mut after, &changed).unwrap();
    let original = SarcArchive::new(vec![
        SarcEntry::new("blyt/layout.bflyt", before.into_inner()),
        SarcEntry::new("other.bin", b"keep".to_vec()),
    ]);
    let modified = SarcArchive::new(vec![
        SarcEntry::new("blyt/layout.bflyt", after.into_inner()),
        SarcEntry::new("other.bin", b"keep".to_vec()),
    ]);
    fs::write(&base_path, original.to_bytes().unwrap()).unwrap();
    fs::write(&modified_path, modified.to_bytes().unwrap()).unwrap();
    create_arc_patch_with_options(
        &base_path,
        &modified_path,
        &patch_dir,
        CreateArcPatchOptions {
            expand_bflyt: true,
            ..Default::default()
        },
    )
    .unwrap();
    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(manifest["patch"][0]["kind"], "bflyt");
    assert!(manifest.get("upsert").is_none());
    assert!(
        patch_dir
            .join("files/blyt/layout.bflyt/bflyt-patch.json")
            .is_file()
    );
    patch_archive(
        &base_path,
        patch_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    assert_eq!(archive(&output).entries, archive(&modified_path).entries);
}

fn base_archive(path: &Path) {
    let original = SarcArchive::new(vec![
        SarcEntry::new("anim/keep.bflan", b"keep exactly".to_vec()),
        SarcEntry::new("anim/old.bflan", b"old".to_vec()),
        SarcEntry::new("anim/replace.bflan", b"before".to_vec()),
    ]);
    fs::write(path, original.to_bytes().unwrap()).unwrap();
}

#[test]
fn create_patch_cli_rebuilds_changed_added_and_removed_entries() {
    let workspace = TestDirectory::new("create-patch-arc");
    let base = workspace.path().join("base.arc");
    let modified = workspace.path().join("modified.arc");
    let patch = workspace.path().join("delta");
    let rebuilt = workspace.path().join("rebuilt.arc");
    let original = SarcArchive::new(vec![
        SarcEntry::new("same.bin", b"same".to_vec()),
        SarcEntry::new("changed.bin", b"before".to_vec()),
        SarcEntry::new("removed.bin", b"gone".to_vec()),
        SarcEntry::hash_only(7, b"anonymous".to_vec()),
    ]);
    let changed = SarcArchive::new(vec![
        SarcEntry::new("same.bin", b"same".to_vec()),
        SarcEntry::new("changed.bin", b"after".to_vec()),
        SarcEntry::new("added.bin", b"new".to_vec()),
        SarcEntry::hash_only(7, b"anonymous".to_vec()),
    ]);
    fs::write(&base, original.to_bytes().unwrap()).unwrap();
    fs::write(&modified, changed.to_bytes().unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_smush-ui"))
        .args(["arc", "create-patch"])
        .arg(&base)
        .arg(&modified)
        .arg(&patch)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch.join("patch.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema_version"], 1);
    assert_eq!(manifest["upsert"].as_array().unwrap().len(), 2);
    assert!(
        manifest["upsert"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["source"] == "files/changed.bin")
    );
    assert!(
        manifest["upsert"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["source"] == "files/added.bin")
    );
    assert_eq!(manifest["remove"][0]["archive_path"], "removed.bin");
    patch_archive(&base, patch.join("patch.json"), &rebuilt, PatchArcOptions).unwrap();
    assert_eq!(archive(&rebuilt).entries, archive(&modified).entries);
}

#[test]
fn create_patch_rejects_unrepresentable_changes_without_output() {
    let workspace = TestDirectory::new("create-patch-arc-hash-only");
    let base = workspace.path().join("base.arc");
    let modified = workspace.path().join("modified.arc");
    let patch = workspace.path().join("delta");
    fs::write(
        &base,
        SarcArchive::new(vec![SarcEntry::hash_only(7, b"old".to_vec())])
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    fs::write(
        &modified,
        SarcArchive::new(vec![SarcEntry::hash_only(7, b"new".to_vec())])
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    let error = create_arc_patch(&base, &modified, &patch).unwrap_err();
    assert!(error.to_string().contains("hash-only"));
    assert!(!patch.exists());
}

#[test]
fn create_patch_uses_editable_sources_for_embedded_formats() {
    let workspace = TestDirectory::new("create-patch-arc-formats");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let patch_dir = workspace.path().join("delta");
    let output = workspace.path().join("rebuilt.arc");
    let layout = Bflyt {
        version: [8, 0, 0, 0],
        filesize: 0,
        num_sections: 0,
        sections: Vec::new(),
    };
    let mut layout_bytes = Cursor::new(Vec::new());
    binrw::BinWriterExt::write_le(&mut layout_bytes, &layout).unwrap();
    let animation = Bflan::new(vec![BflanSection::Pat1(Pat1 {
        order: 1,
        user_data: None,
        start_frame: 0,
        end_frame: 5,
        child_binding: false,
        name: "Edited".into(),
        groups: vec![],
        group_record_size: Default::default(),
    })]);
    let texture_base = test_bntx::synthetic_bntx();
    let mut texture_modified = texture_base.clone();
    texture_modified.textures[0].user_data[0].value = UserDataValue::String(vec!["edited".into()]);
    let base = SarcArchive::new(vec![
        SarcEntry::new("anim/main.bflan", Bflan::new(vec![]).to_bytes().unwrap()),
        SarcEntry::new("timg/main.bntx", texture_base.to_bytes().unwrap()),
    ]);
    let modified = SarcArchive::new(vec![
        SarcEntry::new("anim/main.bflan", animation.to_bytes().unwrap()),
        SarcEntry::new("blyt/new.bflyt", layout_bytes.into_inner()),
        SarcEntry::new("timg/main.bntx", texture_modified.to_bytes().unwrap()),
        SarcEntry::new("timg/new.bntx", texture_base.to_bytes().unwrap()),
    ]);
    fs::write(&base_path, base.to_bytes().unwrap()).unwrap();
    fs::write(&modified_path, modified.to_bytes().unwrap()).unwrap();
    create_arc_patch(&base_path, &modified_path, &patch_dir).unwrap();
    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("patch.json")).unwrap()).unwrap();
    let upserts = manifest["upsert"].as_array().unwrap();
    assert!(upserts.iter().any(|entry| entry["kind"] == "bflan-json"));
    assert!(upserts.iter().any(|entry| entry["kind"] == "bflyt-json"));
    assert!(upserts.iter().any(|entry| entry["kind"] == "bntx-bundle"));
    assert!(
        upserts
            .iter()
            .any(|entry| entry["source"] == "files/anim/main.bflan.json")
    );
    assert!(
        upserts
            .iter()
            .any(|entry| entry["source"] == "files/blyt/new.bflyt.json")
    );
    assert!(
        upserts
            .iter()
            .any(|entry| entry["source"] == "files/timg/new.bntx")
    );
    assert_eq!(manifest["patch"][0]["kind"], "bntx");
    assert_eq!(manifest["patch"][0]["source"], "files/timg/main.bntx");
    patch_archive(
        &base_path,
        patch_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    assert_eq!(archive(&output).entries, archive(&modified_path).entries);
}

#[test]
fn create_patch_keeps_bntx_delta_when_container_layout_differs() {
    let workspace = TestDirectory::new("create-patch-bntx-layout");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let patch_dir = workspace.path().join("delta");
    let output = workspace.path().join("rebuilt.arc");
    let base = test_bntx::synthetic_bntx();
    let mut modified = base.clone();
    modified.textures[0].user_data[0].value = UserDataValue::String(vec!["edited".into()]);
    let mut modified_bytes = modified.to_bytes().unwrap();
    modified_bytes[0x58] = 0x7f; // The NX memory pool is ignored by the BNTX model.
    assert_eq!(Bntx::from_bytes(&modified_bytes).unwrap(), modified);
    fs::write(
        &base_path,
        SarcArchive::new(vec![SarcEntry::new(
            "timg/main.bntx",
            base.to_bytes().unwrap(),
        )])
        .to_bytes()
        .unwrap(),
    )
    .unwrap();
    fs::write(
        &modified_path,
        SarcArchive::new(vec![SarcEntry::new("timg/main.bntx", modified_bytes)])
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    create_arc_patch(&base_path, &modified_path, &patch_dir).unwrap();
    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(manifest["patch"][0]["kind"], "bntx");
    assert!(manifest.get("upsert").is_none());
    patch_archive(
        &base_path,
        patch_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    assert_eq!(
        Bntx::from_bytes(&archive(&output).entries[0].data).unwrap(),
        Bntx::from_bytes(&archive(&modified_path).entries[0].data).unwrap()
    );
}

#[test]
fn create_patch_keeps_bytes_when_layout_json_cannot_reproduce_them() {
    let workspace = TestDirectory::new("create-patch-arc-fallback");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let patch_dir = workspace.path().join("delta");
    let output = workspace.path().join("rebuilt.arc");
    let layout = Bflyt {
        version: [8, 0, 0, 0],
        filesize: 0,
        num_sections: 0,
        sections: Vec::new(),
    };
    let mut bytes = Cursor::new(Vec::new());
    binrw::BinWriterExt::write_le(&mut bytes, &layout).unwrap();
    let mut modified_bytes = bytes.into_inner();
    modified_bytes.push(0xaa);
    fs::write(&base_path, SarcArchive::new(vec![]).to_bytes().unwrap()).unwrap();
    fs::write(
        &modified_path,
        SarcArchive::new(vec![SarcEntry::new("blyt/layout.bflyt", modified_bytes)])
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    create_arc_patch(&base_path, &modified_path, &patch_dir).unwrap();
    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(manifest["upsert"][0]["kind"], "file");
    assert_eq!(manifest["upsert"][0]["source"], "files/blyt/layout.bflyt");
    patch_archive(
        &base_path,
        patch_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    assert_eq!(archive(&output).entries, archive(&modified_path).entries);
}

#[test]
fn create_patch_can_expand_semantically_stable_bflyt_json() {
    let workspace = TestDirectory::new("create-patch-expand-bflyt");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let default_dir = workspace.path().join("default");
    let expanded_dir = workspace.path().join("expanded");
    let output = workspace.path().join("rebuilt.arc");
    let mut layout = Vec::new();
    layout.extend_from_slice(b"FLYT\xff\xfe\x14\x00");
    layout.extend_from_slice(&[2, 2, 0, 0]);
    layout.extend_from_slice(&53u32.to_le_bytes());
    layout.extend_from_slice(&1u32.to_le_bytes());
    layout.extend_from_slice(b"lyt1");
    layout.extend_from_slice(&33u32.to_le_bytes());
    layout.extend_from_slice(&[1, 0x7f, 0, 0]);
    for value in [10.0f32, 20.0, 30.0, 40.0] {
        layout.extend_from_slice(&value.to_le_bytes());
    }
    layout.extend_from_slice(b"Main\0");
    assert_eq!(layout.len(), 53);
    fs::write(&base_path, SarcArchive::new(vec![]).to_bytes().unwrap()).unwrap();
    fs::write(
        &modified_path,
        SarcArchive::new(vec![SarcEntry::new("blyt/main.bflyt", layout.clone())])
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    create_arc_patch(&base_path, &modified_path, &default_dir).unwrap();
    let default_manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(default_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(default_manifest["upsert"][0]["kind"], "file");

    let result = Command::new(env!("CARGO_BIN_EXE_smush-ui"))
        .args(["arc", "create-patch"])
        .arg(&base_path)
        .arg(&modified_path)
        .arg(&expanded_dir)
        .arg("--expand-bflyt")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let expanded_manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(expanded_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(expanded_manifest["upsert"][0]["kind"], "bflyt-json");
    assert_eq!(
        expanded_manifest["upsert"][0]["source"],
        "files/blyt/main.bflyt.json"
    );
    assert!(expanded_dir.join("files/blyt/main.bflyt.json").is_file());
    patch_archive(
        &base_path,
        expanded_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    let rebuilt = &archive(&output).entries[0].data;
    assert_ne!(rebuilt, &layout);
    let source: Bflyt = Cursor::new(&layout).read_le().unwrap();
    let restored: Bflyt = Cursor::new(rebuilt).read_le().unwrap();
    assert_eq!(
        serde_jsonc2::to_vec_pretty(&source).unwrap(),
        serde_jsonc2::to_vec_pretty(&restored).unwrap()
    );
}

#[test]
fn create_patch_can_expand_semantically_stable_bflan_json() {
    let workspace = TestDirectory::new("create-patch-expand-bflan");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let default_dir = workspace.path().join("default");
    let expanded_dir = workspace.path().join("expanded");
    let output = workspace.path().join("rebuilt.arc");
    let mut animation = Bflan::new(vec![]).to_bytes().unwrap();
    animation[18] = 0x7f;
    assert_eq!(Bflan::from_bytes(&animation).unwrap(), Bflan::new(vec![]));
    fs::write(&base_path, SarcArchive::new(vec![]).to_bytes().unwrap()).unwrap();
    fs::write(
        &modified_path,
        SarcArchive::new(vec![SarcEntry::new("anim/main.bflan", animation.clone())])
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    create_arc_patch(&base_path, &modified_path, &default_dir).unwrap();
    let default_manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(default_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(default_manifest["upsert"][0]["kind"], "file");

    let result = Command::new(env!("CARGO_BIN_EXE_smush-ui"))
        .args(["arc", "create-patch"])
        .arg(&base_path)
        .arg(&modified_path)
        .arg(&expanded_dir)
        .arg("--expand-bflan")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let expanded_manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(expanded_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(expanded_manifest["upsert"][0]["kind"], "bflan-json");
    assert_eq!(
        expanded_manifest["upsert"][0]["source"],
        "files/anim/main.bflan.json"
    );
    patch_archive(
        &base_path,
        expanded_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    let rebuilt = &archive(&output).entries[0].data;
    assert_ne!(rebuilt, &animation);
    assert_eq!(
        Bflan::from_bytes(rebuilt).unwrap(),
        Bflan::from_bytes(&animation).unwrap()
    );
}

#[test]
fn create_patch_uses_png_source_for_changed_bntx() {
    let workspace = TestDirectory::new("create-patch-expand-bntx");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let patch_dir = workspace.path().join("delta");
    let output = workspace.path().join("rebuilt.arc");
    let edited_output = workspace.path().join("edited.arc");
    let base = test_bntx::synthetic_bntx();
    let mut modified = base.clone();
    modified.textures[0].user_data[0].value = UserDataValue::String(vec!["edited".into()]);
    fs::write(
        &base_path,
        SarcArchive::new(vec![SarcEntry::new(
            "timg/main.bntx",
            base.to_bytes().unwrap(),
        )])
        .to_bytes()
        .unwrap(),
    )
    .unwrap();
    fs::write(
        &modified_path,
        SarcArchive::new(vec![SarcEntry::new(
            "timg/main.bntx",
            modified.to_bytes().unwrap(),
        )])
        .to_bytes()
        .unwrap(),
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_smush-ui"))
        .args(["arc", "create-patch"])
        .arg(&base_path)
        .arg(&modified_path)
        .arg(&patch_dir)
        .arg("--expand-bntx")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("patch.json")).unwrap()).unwrap();
    assert!(manifest.get("upsert").is_none());
    assert_eq!(manifest["patch"][0]["kind"], "bntx");
    assert_eq!(manifest["patch"][0]["source"], "files/timg/main.bntx");
    let bundle_dir = patch_dir.join("files/timg/main.bntx");
    let bundle: BntxPatchManifest =
        serde_jsonc2::from_slice(&fs::read(bundle_dir.join("bntx-patch.json")).unwrap()).unwrap();
    assert_eq!(bundle.upsert.len(), 1);
    let BntxUpsertEntry::Png { name, source, .. } = &bundle.upsert[0] else {
        panic!("changed texture needs a PNG source");
    };
    assert_eq!(name, &modified.textures[0].name);
    assert!(bundle_dir.join(source).is_file());
    assert_eq!(
        fs::read_dir(bundle_dir.join("textures")).unwrap().count(),
        1
    );
    patch_archive(
        &base_path,
        patch_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    let rebuilt = Bntx::from_bytes(&archive(&output).entries[0].data).unwrap();
    assert_eq!(rebuilt.textures[0].info, modified.textures[0].info);
    assert_eq!(
        rebuilt.textures[0].user_data,
        modified.textures[0].user_data
    );
    assert_eq!(&rebuilt.textures[1..], &modified.textures[1..]);

    let png_path = bundle_dir.join(source);
    let mut image = read_png(&fs::read(&png_path).unwrap()).unwrap();
    for pixel in image.pixels.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[12, 220, 44, 180]);
    }
    fs::write(&png_path, write_png(&image).unwrap()).unwrap();
    patch_archive(
        &base_path,
        patch_dir.join("patch.json"),
        &edited_output,
        PatchArcOptions,
    )
    .unwrap();
    let edited = Bntx::from_bytes(&archive(&edited_output).entries[0].data).unwrap();
    assert_ne!(
        edited.textures[0].image_data,
        modified.textures[0].image_data
    );
    for index in [1, 2, 3] {
        assert_eq!(edited.textures[index], modified.textures[index]);
    }
}

#[test]
fn expanded_added_bntx_uses_one_source_per_texture() {
    let workspace = TestDirectory::new("create-patch-added-bntx-png");
    let base_path = workspace.path().join("base.arc");
    let modified_path = workspace.path().join("modified.arc");
    let patch_dir = workspace.path().join("delta");
    let output = workspace.path().join("rebuilt.arc");
    let mut bntx = test_bntx::synthetic_bntx();
    let mut unsupported = bntx.textures[0].clone();
    unsupported.name = "unsupported".into();
    unsupported.info.format = ImageFormat::from_raw(0x1a02);
    bntx.textures.push(unsupported);
    fs::write(&base_path, SarcArchive::new(vec![]).to_bytes().unwrap()).unwrap();
    fs::write(
        &modified_path,
        SarcArchive::new(vec![SarcEntry::new(
            "timg/new.bntx",
            bntx.to_bytes().unwrap(),
        )])
        .to_bytes()
        .unwrap(),
    )
    .unwrap();
    create_arc_patch_with_options(
        &base_path,
        &modified_path,
        &patch_dir,
        CreateArcPatchOptions {
            expand_bntx: true,
            ..Default::default()
        },
    )
    .unwrap();
    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("patch.json")).unwrap()).unwrap();
    assert_eq!(manifest["upsert"][0]["kind"], "bntx-png-bundle");
    let bundle_dir = patch_dir.join("files/timg/new.bntx");
    let bundle: smush_ui::bntx::fs::BundleManifest =
        serde_jsonc2::from_slice(&fs::read(bundle_dir.join("bntx.json")).unwrap()).unwrap();
    assert_eq!(bundle.textures.len(), bntx.textures.len());
    for texture in &bundle.textures[..4] {
        assert!(texture.raw_path.is_empty());
        assert!(bundle_dir.join(&texture.preview_path).is_file());
    }
    let unsupported = &bundle.textures[4];
    assert!(bundle_dir.join(&unsupported.raw_path).is_file());
    assert!(!bundle_dir.join(&unsupported.preview_path).exists());
    assert_eq!(
        fs::read_dir(bundle_dir.join("textures")).unwrap().count(),
        bntx.textures.len()
    );
    patch_archive(
        &base_path,
        patch_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    let rebuilt = Bntx::from_bytes(&archive(&output).entries[0].data).unwrap();
    for (actual, expected) in rebuilt.textures.iter().zip(&bntx.textures) {
        assert_eq!(actual.info, expected.info);
        assert_eq!(actual.user_data, expected.user_data);
    }
    assert_eq!(rebuilt.textures[4], bntx.textures[4]);
}

fn write_layout_json(path: &Path) {
    let layout = Bflyt {
        version: [8, 0, 0, 0],
        filesize: 0,
        num_sections: 0,
        sections: Vec::new(),
    };
    fs::write(path, serde_jsonc2::to_vec_pretty(&layout).unwrap()).unwrap();
}

#[test]
fn patches_bflan_json_without_changing_other_payloads() {
    let workspace = TestDirectory::new("patch-arc-bflan");
    let input = workspace.path().join("input.arc");
    let animation = Bflan::new(vec![BflanSection::Pat1(Pat1 {
        order: 1,
        user_data: None,
        start_frame: 0,
        end_frame: 5,
        child_binding: false,
        name: "Edited".into(),
        groups: vec![],
        group_record_size: Default::default(),
    })]);
    let original = SarcArchive::new(vec![
        SarcEntry::new("anim/open.bflan", b"old".to_vec()),
        SarcEntry::new("blyt/keep.bflyt", b"unchanged".to_vec()),
    ]);
    fs::write(&input, original.to_bytes().unwrap()).unwrap();
    let patch_dir = workspace.path().join("patch");
    fs::create_dir_all(&patch_dir).unwrap();
    fs::write(
        patch_dir.join("animation.json"),
        serde_jsonc2::to_vec_pretty(&animation).unwrap(),
    )
    .unwrap();
    fs::write(patch_dir.join("patch.json"), r#"{"schema_version":1,"upsert":[{"archive_path":"anim/open.bflan","kind":"bflan-json","source":"animation.json"}]}"#).unwrap();
    let output = workspace.path().join("output.arc");
    patch_archive(
        &input,
        patch_dir.join("patch.json"),
        &output,
        PatchArcOptions,
    )
    .unwrap();
    let result = archive(&output);
    assert_eq!(result.entries[1].data, b"unchanged");
    assert_eq!(
        Bflan::from_bytes(&result.entries[0].data).unwrap(),
        animation
    );
}

#[test]
fn patches_raw_and_bflyt_entries_in_one_atomic_command() {
    let workspace = TestDirectory::new("patch-arc-mixed");
    let input = workspace.path().join("input.arc");
    base_archive(&input);
    let patch_dir = workspace.path().join("patch");
    fs::create_dir_all(patch_dir.join("files")).unwrap();
    fs::write(patch_dir.join("files/opaque.bflan"), b"opaque bytes\0\xff").unwrap();
    write_layout_json(&patch_dir.join("layout.json"));
    let manifest = r#"{
      "schema_version": 1,
      "upsert": [
        {"archive_path":"anim/replace.bflan","kind":"file","source":"files/opaque.bflan"},
        {"archive_path":"anim/new.bflan","kind":"file","source":"files/opaque.bflan"},
        {"archive_path":"blyt/info_training.bflyt","kind":"bflyt-json","source":"layout.json"},
        {"archive_path":"blyt/new_1.bflyt","kind":"bflyt-json","source":"layout.json"},
        {"archive_path":"blyt/new_2.bflyt","kind":"bflyt-json","source":"layout.json"},
        {"archive_path":"blyt/new_3.bflyt","kind":"bflyt-json","source":"layout.json"},
        {"archive_path":"blyt/new_4.bflyt","kind":"bflyt-json","source":"layout.json"},
        {"archive_path":"blyt/new_5.bflyt","kind":"bflyt-json","source":"layout.json"}
      ],
      "remove": [{"archive_path":"anim/old.bflan"}]
    }"#;
    fs::write(patch_dir.join("patch.json"), manifest).unwrap();
    let first = workspace.path().join("first.arc");
    let second = workspace.path().join("second.arc");
    patch_archive(
        &input,
        patch_dir.join("patch.json"),
        &first,
        PatchArcOptions,
    )
    .unwrap();
    patch_archive(
        &input,
        patch_dir.join("patch.json"),
        &second,
        PatchArcOptions,
    )
    .unwrap();
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    let patched = archive(&first);
    assert_eq!(patched.entries.len(), 9);
    for name in ["anim/replace.bflan", "anim/new.bflan"] {
        assert_eq!(
            patched
                .entries
                .iter()
                .find(|entry| entry.name.as_deref() == Some(name))
                .unwrap()
                .data,
            b"opaque bytes\0\xff"
        );
    }
    assert_eq!(
        patched
            .entries
            .iter()
            .find(|entry| entry.name.as_deref() == Some("anim/keep.bflan"))
            .unwrap()
            .data,
        b"keep exactly"
    );
    assert!(
        !patched
            .entries
            .iter()
            .any(|entry| entry.name.as_deref() == Some("anim/old.bflan"))
    );
    for name in ["info_training", "new_1", "new_2", "new_3", "new_4", "new_5"] {
        let path = format!("blyt/{name}.bflyt");
        let layout_bytes = &patched
            .entries
            .iter()
            .find(|entry| entry.name.as_deref() == Some(path.as_str()))
            .unwrap()
            .data;
        let layout: Bflyt = Cursor::new(layout_bytes).read_le().unwrap();
        assert_eq!(layout.version, [8, 0, 0, 0]);
        assert!(layout.sections.is_empty());
    }

    let cli = Command::new(env!("CARGO_BIN_EXE_smush-ui"))
        .current_dir(workspace.path())
        .args(["arc", "patch"])
        .arg(&input)
        .arg(patch_dir.join("patch.json"))
        .arg(&second)
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    patch_archive(
        &input,
        patch_dir.join("patch.json"),
        &input,
        PatchArcOptions,
    )
    .unwrap();
    assert_eq!(archive(&input).entries, patched.entries);
}

#[test]
fn json_and_jsonc_share_comment_grammar() {
    let workspace = TestDirectory::new("patch-arc-jsonc");
    let input = workspace.path().join("input.arc");
    base_archive(&input);
    for extension in ["json", "jsonc"] {
        let manifest = workspace.path().join(format!("patch.{extension}"));
        fs::write(&manifest, b"{/* block */\"schema_version\":1,// line\n\"remove\":[{\"archive_path\":\"anim/old.bflan\"}]}").unwrap();
        let output = workspace.path().join(format!("out-{extension}.arc"));
        patch_archive(&input, &manifest, &output, PatchArcOptions).unwrap();
        assert_eq!(archive(&output).entries.len(), 2);
    }
    for extension in ["json", "jsonc"] {
        let manifest = workspace.path().join(format!("bad.{extension}"));
        fs::write(&manifest, r#"{"schema_version":1,"remove":[],}"#).unwrap();
        assert!(
            patch_archive(
                &input,
                &manifest,
                workspace.path().join("bad.arc"),
                PatchArcOptions
            )
            .is_err()
        );
    }
}

#[test]
fn rejects_bad_manifests_before_replacing_output() {
    let workspace = TestDirectory::new("patch-arc-invalid");
    let input = workspace.path().join("input.arc");
    base_archive(&input);
    let output = workspace.path().join("output.arc");
    fs::write(&output, b"sentinel").unwrap();
    let manifest = workspace.path().join("patch.json");
    let cases = [
        r#"{"schema_version":2}"#,
        r#"{"schema_version":1,"typo":0}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"new","kind":"file","source":"x","typo":0}]}"#,
        r#"{"schema_version":1,"remove":[{"archive_path":"anim/old.bflan","kind":"file"}]}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"new","kind":"bntx","source":"x"}]}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"../bad","kind":"file","source":"x"}]}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"CON.txt","kind":"file","source":"x"}]}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"new","kind":"file","source":"../x"}]}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"new","kind":"file","source":"x"},{"archive_path":"new","kind":"file","source":"y"}]}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"anim/old.bflan","kind":"file","source":"x"}],"remove":[{"archive_path":"anim/old.bflan"}]}"#,
        r#"{"schema_version":1,"remove":[{"archive_path":"missing"}]}"#,
        r#"{"schema_version":1,"patch":[{"archive_path":"missing","kind":"bntx","source":"x"}]}"#,
        r#"{"schema_version":1,"patch":[{"archive_path":"anim/old.bflan","kind":"file","source":"x"}]}"#,
        r#"{"schema_version":"1"}"#,
        r#"{"schema_version":1,"schema_version":1}"#,
        r#"{"schema_version":1} true"#,
        r#"{schema_version:1}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"new","kind":"file","source":"CON.txt"}]}"#,
        r#"{"schema_version":1,"upsert":[{"archive_path":"a//b","kind":"file","source":"x"}]}"#,
    ];
    for (index, case) in cases.iter().enumerate() {
        fs::write(&manifest, case).unwrap();
        assert!(
            patch_archive(&input, &manifest, &output, PatchArcOptions).is_err(),
            "case {index}"
        );
        assert_eq!(fs::read(&output).unwrap(), b"sentinel", "case {index}");
    }
    let unsupported = workspace.path().join("patch.yaml");
    fs::write(&unsupported, r#"{"schema_version":1}"#).unwrap();
    assert!(patch_archive(&input, unsupported, &output, PatchArcOptions).is_err());
    assert_eq!(fs::read(&output).unwrap(), b"sentinel");
}

#[test]
fn rejects_ambiguous_named_entries_before_replacing_output() {
    let workspace = TestDirectory::new("patch-arc-duplicate-names");
    let input = workspace.path().join("input.arc");
    let duplicate = SarcArchive::new(vec![
        SarcEntry::new("dup.bin", b"first".to_vec()),
        SarcEntry::new("dup.bin", b"second".to_vec()),
    ]);
    fs::write(&input, duplicate.to_bytes().unwrap()).unwrap();
    assert_eq!(archive(&input).entries.len(), 2);
    fs::write(workspace.path().join("source.bin"), b"replacement").unwrap();
    let output = workspace.path().join("output.arc");
    fs::write(&output, b"sentinel").unwrap();
    let manifest = workspace.path().join("patch.json");

    for document in [
        r#"{"schema_version":1,"upsert":[{"archive_path":"dup.bin","kind":"file","source":"source.bin"}]}"#,
        r#"{"schema_version":1,"remove":[{"archive_path":"dup.bin"}]}"#,
    ] {
        fs::write(&manifest, document).unwrap();
        let error = patch_archive(&input, &manifest, &output, PatchArcOptions).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("duplicate named SARC entries"));
        assert_eq!(fs::read(&output).unwrap(), b"sentinel");
    }
}

#[test]
fn late_bad_bflyt_source_preserves_input_and_output() {
    let workspace = TestDirectory::new("patch-arc-late");
    let input = workspace.path().join("input.arc");
    base_archive(&input);
    let original = fs::read(&input).unwrap();
    fs::write(workspace.path().join("raw.bin"), b"ready").unwrap();
    fs::write(workspace.path().join("bad.json"), b"not JSON").unwrap();
    let manifest = workspace.path().join("patch.json");
    fs::write(&manifest, r#"{"schema_version":1,"upsert":[{"archive_path":"new","kind":"file","source":"raw.bin"},{"archive_path":"blyt/bad.bflyt","kind":"bflyt-json","source":"bad.json"}]}"#).unwrap();
    let output = workspace.path().join("out.arc");
    fs::write(&output, b"sentinel").unwrap();
    assert!(patch_archive(&input, &manifest, &output, PatchArcOptions).is_err());
    assert_eq!(fs::read(&input).unwrap(), original);
    assert_eq!(fs::read(&output).unwrap(), b"sentinel");
    assert!(patch_archive(&input, &manifest, &input, PatchArcOptions).is_err());
    assert_eq!(fs::read(&input).unwrap(), original);
}

fn nested_bntx_inputs(root: &Path) -> (Bntx, Bntx) {
    let base = test_bntx::synthetic_bntx();
    let mut changed = base.clone();
    changed.textures[0].user_data[0].value =
        UserDataValue::String(vec!["edited through SARC".into()]);
    fs::write(root.join("base.bntx"), base.to_bytes().unwrap()).unwrap();
    fs::write(root.join("changed.bntx"), changed.to_bytes().unwrap()).unwrap();
    create_bntx_patch(
        root.join("base.bntx"),
        root.join("changed.bntx"),
        root.join("delta"),
        PatchSourceFormat::Bin,
    )
    .unwrap();
    unpack_to_directory(
        &changed,
        root.join("bundle"),
        UnpackOptions {
            write_previews: false,
            ..UnpackOptions::default()
        },
    )
    .unwrap();
    (base, changed)
}

#[test]
fn applies_bntx_delta_and_complete_bundle_with_other_archive_edits() {
    let workspace = TestDirectory::new("patch-arc-nested");
    let root = workspace.path();
    let (base, changed) = nested_bntx_inputs(root);
    let input = root.join("input.arc");
    let unchanged = b"untouched opaque payload".to_vec();
    let entries = vec![
        SarcEntry::new("timg/delta.bntx", base.to_bytes().unwrap()),
        SarcEntry::new("timg/existing.bntx", base.to_bytes().unwrap()),
        SarcEntry::new("anim/replace.bflan", b"old".to_vec()),
        SarcEntry::new("anim/keep.bflan", unchanged.clone()),
        SarcEntry::new("anim/remove.bflan", b"remove".to_vec()),
    ];
    fs::write(&input, SarcArchive::new(entries).to_bytes().unwrap()).unwrap();
    fs::write(root.join("opaque.bflan"), b"exact replacement\0\xff").unwrap();
    write_layout_json(&root.join("layout.json"));
    let manifest = root.join("patch.json");
    fs::write(
        &manifest,
        r#"{"schema_version":1,"upsert":[{"archive_path":"anim/replace.bflan","kind":"file","source":"opaque.bflan"},{"archive_path":"blyt/new.bflyt","kind":"bflyt-json","source":"layout.json"},{"archive_path":"timg/existing.bntx","kind":"bntx-bundle","source":"bundle"},{"archive_path":"timg/new.bntx","kind":"bntx-bundle","source":"bundle"}],"patch":[{"archive_path":"timg/delta.bntx","kind":"bntx","source":"delta"}],"remove":[{"archive_path":"anim/remove.bflan"}]}"#,
    )
    .unwrap();
    let output = root.join("output.arc");
    patch_archive(&input, &manifest, &output, PatchArcOptions).unwrap();
    let result = archive(&output);
    assert_eq!(result.entries.len(), 6);
    let payload = |name: &str| {
        result
            .entries
            .iter()
            .find(|entry| entry.name.as_deref() == Some(name))
            .unwrap()
            .data
            .clone()
    };
    assert_eq!(payload("anim/keep.bflan"), unchanged);
    assert_eq!(payload("anim/replace.bflan"), b"exact replacement\0\xff");
    assert!(
        !result
            .entries
            .iter()
            .any(|entry| entry.name.as_deref() == Some("anim/remove.bflan"))
    );
    assert_eq!(
        Cursor::new(payload("blyt/new.bflyt"))
            .read_le::<Bflyt>()
            .unwrap()
            .version,
        [8, 0, 0, 0]
    );
    for name in ["timg/delta.bntx", "timg/existing.bntx", "timg/new.bntx"] {
        let model = Bntx::from_bytes(&payload(name)).unwrap();
        assert_eq!(model.textures, changed.textures);
    }
}

#[test]
fn late_nested_bntx_failure_keeps_existing_destination() {
    let workspace = TestDirectory::new("patch-arc-nested-failure");
    let root = workspace.path();
    let (base, _) = nested_bntx_inputs(root);
    let input = root.join("input.arc");
    fs::write(
        &input,
        SarcArchive::new(vec![SarcEntry::new(
            "timg/base.bntx",
            base.to_bytes().unwrap(),
        )])
        .to_bytes()
        .unwrap(),
    )
    .unwrap();
    let original = fs::read(&input).unwrap();
    fs::write(root.join("opaque.bflan"), b"ready").unwrap();
    fs::remove_file(root.join("delta/bntx-patch.json")).unwrap();
    let manifest = root.join("patch.json");
    fs::write(&manifest, r#"{"schema_version":1,"upsert":[{"archive_path":"anim/new.bflan","kind":"file","source":"opaque.bflan"}],"patch":[{"archive_path":"timg/base.bntx","kind":"bntx","source":"delta"}]}"#).unwrap();
    let output = root.join("output.arc");
    fs::write(&output, b"sentinel").unwrap();
    let error = patch_archive(&input, &manifest, &output, PatchArcOptions).unwrap_err();
    assert!(error.to_string().contains("patch[0]"));
    assert!(error.to_string().contains("timg/base.bntx"));
    assert_eq!(fs::read(&input).unwrap(), original);
    assert_eq!(fs::read(&output).unwrap(), b"sentinel");
}

#[test]
fn source_symlink_is_rejected_before_output_changes() {
    let workspace = TestDirectory::new("patch-arc-symlink");
    let input = workspace.path().join("input.arc");
    base_archive(&input);
    let real = workspace.path().join("real.bin");
    let link = workspace.path().join("link.bin");
    fs::write(&real, b"payload").unwrap();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&real, &link).is_ok();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&real, &link).is_ok();
    if !linked {
        return;
    }
    let manifest = workspace.path().join("patch.json");
    fs::write(&manifest, r#"{"schema_version":1,"upsert":[{"archive_path":"new","kind":"file","source":"link.bin"}]}"#).unwrap();
    let output = workspace.path().join("output.arc");
    fs::write(&output, b"sentinel").unwrap();
    let error = patch_archive(&input, &manifest, &output, PatchArcOptions).unwrap_err();
    assert!(error.to_string().contains("symbolic link"));
    assert_eq!(fs::read(&output).unwrap(), b"sentinel");
}

#[test]
fn full_archive_can_replace_one_name_with_a_remove_and_upsert() {
    let workspace = TestDirectory::new("patch-arc-count");
    let input = workspace.path().join("input.arc");
    let entries = (0..0x3fff)
        .map(|index| SarcEntry::new(format!("f/{index:05}.bin"), vec![1]))
        .collect();
    fs::write(&input, SarcArchive::new(entries).to_bytes().unwrap()).unwrap();
    fs::write(workspace.path().join("new.bin"), b"new").unwrap();
    let manifest = workspace.path().join("patch.json");
    fs::write(&manifest, r#"{"schema_version":1,"upsert":[{"archive_path":"f/new.bin","kind":"file","source":"new.bin"}],"remove":[{"archive_path":"f/00000.bin"}]}"#).unwrap();
    let output = workspace.path().join("output.arc");
    patch_archive(&input, &manifest, &output, PatchArcOptions).unwrap();
    let patched = archive(&output);
    assert_eq!(patched.entries.len(), 0x3fff);
    assert!(
        patched
            .entries
            .iter()
            .any(|entry| entry.name.as_deref() == Some("f/new.bin") && entry.data == b"new")
    );
    assert!(
        !patched
            .entries
            .iter()
            .any(|entry| entry.name.as_deref() == Some("f/00000.bin"))
    );
}
