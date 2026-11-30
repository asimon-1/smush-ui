#[path = "common/fs.rs"]
mod test_fs;

use std::{fs, io::Cursor, path::Path, process::Command};

use binrw::{BinReaderExt, BinWriterExt};
use smush_ui::bflyt::{
    Bflyt, Section,
    patch::{
        apply_bflyt_patch_document, create_bflyt_patch, create_bflyt_patch_document,
        patch_bflyt_file,
    },
    sections::{
        Bounding, Group, GroupEnd, GroupStart, LineTransform, Pane, PaneEnd, PaneFlags, PaneInfo,
        PaneOrigin, PaneStart, PaneUsageFlags, PartScalingFlags, Parts, PartsData,
        PartsMaterialUsageFlags, PartsPaneBasicInfo, PartsProperty, TextAlignment,
        TextHorizontalOrigin, TextOrigin, TextVerticalOrigin, Textbox, TextboxUsageFlags,
        TextureList, Vec2, Vec3, Window, WindowFrameMode,
    },
};
use test_fs::TestDirectory;

#[test]
fn patch_changes_only_selected_layout_fields() {
    let workspace = TestDirectory::new("bflyt-patch");
    let base = workspace.path().join("base.bflyt");
    let modified = workspace.path().join("modified.bflyt");
    let alternate = workspace.path().join("alternate.bflyt");
    let output = workspace.path().join("output.bflyt");
    let patch_dir = workspace.path().join("patch");
    fs::write(&base, BFLYT).unwrap();

    let original: Bflyt = Cursor::new(BFLYT).read_le().unwrap();
    let mut changed = serde_jsonc2::to_value(&original).unwrap();
    changed["sections"][0]["Layout"]["name"] = "Changed".into();
    let modified_layout: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    bytes.write_le(&modified_layout).unwrap();
    fs::write(&modified, bytes.into_inner()).unwrap();

    create_bflyt_patch(&base, &modified, &patch_dir).unwrap();
    let manifest: serde_json::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("bflyt-patch.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema_version"], 1);
    assert!(manifest.get("upsert").is_none());
    assert!(manifest.get("remove").is_none());
    assert_eq!(manifest["patch"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["patch"][0]["path"], "/sections/0/Layout/name");
    assert_eq!(manifest["patch"][0]["value"], "Changed");

    let mut other = serde_jsonc2::to_value(&original).unwrap();
    other["sections"][0]["Layout"]["height"] = 80.0.into();
    let other_layout: Bflyt = serde_jsonc2::from_value(other).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    bytes.write_le(&other_layout).unwrap();
    fs::write(&alternate, bytes.into_inner()).unwrap();
    patch_bflyt_file(&alternate, &patch_dir, &output).unwrap();
    let result: Bflyt = Cursor::new(fs::read(&output).unwrap()).read_le().unwrap();
    let result = serde_jsonc2::to_value(&result).unwrap();
    assert_eq!(result["sections"][0]["Layout"]["name"], "Changed");
    assert_eq!(result["sections"][0]["Layout"]["height"], 80.0);
}

#[test]
fn patch_replaces_a_field_without_requiring_the_original_value() {
    let workspace = TestDirectory::new("bflyt-patch-conflict");
    let base = workspace.path().join("base.bflyt");
    let modified = workspace.path().join("modified.bflyt");
    let patch_dir = workspace.path().join("patch");
    let output = workspace.path().join("output.bflyt");
    fs::write(&base, BFLYT).unwrap();
    let original: Bflyt = Cursor::new(BFLYT).read_le().unwrap();
    let mut changed = serde_jsonc2::to_value(&original).unwrap();
    changed["sections"][0]["Layout"]["name"] = "Changed".into();
    let layout: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    bytes.write_le(&layout).unwrap();
    fs::write(&modified, bytes.into_inner()).unwrap();
    create_bflyt_patch(&base, &modified, &patch_dir).unwrap();
    patch_bflyt_file(&modified, &patch_dir, &output).unwrap();
    let result: Bflyt = Cursor::new(fs::read(&output).unwrap()).read_le().unwrap();
    assert_eq!(
        serde_jsonc2::to_value(result).unwrap(),
        serde_jsonc2::to_value(layout).unwrap()
    );
}

#[test]
fn empty_patch_keeps_original_bytes() {
    let workspace = TestDirectory::new("bflyt-patch-empty");
    let base = workspace.path().join("base.bflyt");
    let output = workspace.path().join("output.bflyt");
    let patch_dir = workspace.path().join("patch");
    fs::write(&base, BFLYT).unwrap();
    create_bflyt_patch(&base, &base, &patch_dir).unwrap();
    patch_bflyt_file(&base, &patch_dir, &output).unwrap();
    assert_eq!(fs::read(output).unwrap(), BFLYT);

    let manifest: serde_jsonc2::Value =
        serde_jsonc2::from_slice(&fs::read(patch_dir.join("bflyt-patch.json")).unwrap()).unwrap();
    assert_eq!(manifest, serde_jsonc2::jsonc!({"schema_version": 1}));
}

#[test]
fn patch_rejects_missing_section_removal_without_touching_output() {
    let workspace = TestDirectory::new("bflyt-patch-remove");
    let base = workspace.path().join("base.bflyt");
    let output = workspace.path().join("output.bflyt");
    let patch_dir = workspace.path().join("patch");
    fs::write(&base, BFLYT).unwrap();
    fs::create_dir(&patch_dir).unwrap();
    fs::write(
        patch_dir.join("bflyt-patch.json"),
        r#"{"schema_version":1,"remove":[99]}"#,
    )
    .unwrap();
    fs::write(&output, b"sentinel").unwrap();
    assert!(patch_bflyt_file(&base, &patch_dir, &output).is_err());
    assert_eq!(fs::read(output).unwrap(), b"sentinel");
}

#[test]
fn patch_accepts_section_upsert_patch_and_order() {
    let workspace = TestDirectory::new("bflyt-section-patch");
    let base = workspace.path().join("base.bflyt");
    let output = workspace.path().join("output.bflyt");
    let patch_dir = workspace.path().join("patch");
    fs::write(&base, BFLYT).unwrap();
    fs::create_dir(&patch_dir).unwrap();
    let original: Bflyt = Cursor::new(BFLYT).read_le().unwrap();
    let section = serde_json::to_value(&original).unwrap()["sections"][0].clone();
    let mut added = section;
    added["Layout"]["name"] = "New".into();
    let patch = serde_jsonc2::jsonc!({
        "schema_version": 1,
        "upsert": [added],
        "patch": [{"path": "/sections/0/Layout/name", "value": "Changed"}],
        "final_section_order": [
            {"source": "upsert", "index": 0},
            {"source": "original", "index": 0}
        ]
    });
    fs::write(
        patch_dir.join("bflyt-patch.json"),
        serde_json::to_vec(&patch).unwrap(),
    )
    .unwrap();
    patch_bflyt_file(&base, &patch_dir, &output).unwrap();
    let result: Bflyt = Cursor::new(fs::read(output).unwrap()).read_le().unwrap();
    let result = serde_json::to_value(result).unwrap();
    assert_eq!(result["sections"].as_array().unwrap().len(), 2);
    assert_eq!(result["sections"][0]["Layout"]["name"], "New");
    assert_eq!(result["sections"][1]["Layout"]["name"], "Changed");
}

#[test]
fn reordered_sections_only_need_final_order() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
        Section::Pane(Pane::new(pane("C"))),
    ]);
    let after = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("C"))),
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
    ]);
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert!(manifest.upsert.is_empty());
    assert!(manifest.patch.is_empty());
    assert!(manifest.remove.is_empty());
    assert_eq!(manifest.final_section_order.as_ref().unwrap().len(), 4);
    let rebuilt = apply_bflyt_patch_document(&before, &manifest).unwrap();
    assert_eq!(
        serde_jsonc2::to_value(rebuilt).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn removed_sections_do_not_require_reordering() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
    ]);
    let after = synthetic_bflyt(vec![Section::Pane(Pane::new(pane("A")))]);
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert!(manifest.upsert.is_empty());
    assert!(manifest.patch.is_empty());
    assert_eq!(manifest.remove.len(), 1);
    assert_eq!(manifest.remove[0], 2);
    assert!(manifest.final_section_order.is_none());
    let rebuilt = apply_bflyt_patch_document(&before, &manifest).unwrap();
    assert_eq!(
        serde_jsonc2::to_value(rebuilt).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn reordered_children_are_applied_with_their_parent() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let after = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("B"))),
        Section::Pane(Pane::new(pane("A"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert!(manifest.upsert.is_empty());
    assert!(manifest.remove.is_empty());
    assert!(manifest.patch.is_empty());
    assert_eq!(manifest.child_section_order.len(), 1);
    assert_eq!(
        manifest.child_section_order[0].path,
        "/sections/1/Pane/children"
    );
    assert_eq!(manifest.child_section_order[0].indices, [1, 0]);
    let rebuilt = apply_bflyt_patch_document(&before, &manifest).unwrap();
    assert_eq!(
        serde_jsonc2::to_value(rebuilt).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn reordered_and_edited_child_keeps_a_field_patch() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let mut changed = serde_jsonc2::to_value(&before).unwrap();
    let children = changed["sections"][1]["Pane"]["children"]
        .as_array_mut()
        .unwrap();
    children.swap(0, 1);
    children[0]["Pane"]["pane"]["name"] = "B2".into();
    let after: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert!(manifest.upsert.is_empty());
    assert!(manifest.remove.is_empty());
    assert_eq!(manifest.patch.len(), 1);
    assert_eq!(
        manifest.patch[0].path,
        "/sections/1/Pane/children/1/Pane/pane/name"
    );
    assert_eq!(manifest.child_section_order.len(), 1);
    assert_eq!(manifest.child_section_order[0].indices, [1, 0]);
    let rebuilt = apply_bflyt_patch_document(&before, &manifest).unwrap();
    assert_eq!(
        serde_jsonc2::to_value(rebuilt).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn edited_child_does_not_replace_siblings() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let mut changed = serde_jsonc2::to_value(&before).unwrap();
    changed["sections"][1]["Pane"]["children"][0]["Pane"]["pane"]["name"] = "A2".into();
    let after: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert_eq!(manifest.patch.len(), 1);
    assert_eq!(
        manifest.patch[0].path,
        "/sections/1/Pane/children/0/Pane/pane/name"
    );
    assert_eq!(
        serde_jsonc2::to_value(apply_bflyt_patch_document(&before, &manifest).unwrap()).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn adding_first_child_preserves_other_parent_edits() {
    let before = synthetic_bflyt(vec![Section::Pane(Pane::new(pane("Parent")))]);
    let mut changed = serde_jsonc2::to_value(&before).unwrap();
    let mut child = changed["sections"][1].clone();
    child["Pane"]["pane"]["name"] = "Child".into();
    changed["sections"][1]["Pane"]["children"] = serde_jsonc2::jsonc!([child]);
    let after: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();

    let mut alternate = serde_jsonc2::to_value(&before).unwrap();
    alternate["sections"][1]["Pane"]["pane"]["alpha"] = 128.into();
    let mut existing_child = alternate["sections"][1].clone();
    existing_child["Pane"]["pane"]["name"] = "Existing".into();
    alternate["sections"][1]["Pane"]["children"] = serde_jsonc2::jsonc!([existing_child]);
    let alternate: Bflyt = serde_jsonc2::from_value(alternate).unwrap();
    let result = apply_bflyt_patch_document(&alternate, &manifest).unwrap();
    let result = serde_jsonc2::to_value(result).unwrap();
    assert_eq!(result["sections"][1]["Pane"]["pane"]["alpha"], 128);
    assert_eq!(
        result["sections"][1]["Pane"]["children"][0]["Pane"]["pane"]["name"],
        "Existing"
    );
    assert_eq!(
        result["sections"][1]["Pane"]["children"][1]["Pane"]["pane"]["name"],
        "Child"
    );
}

#[test]
fn inserted_and_reordered_children_reuse_original_values() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let mut changed = serde_jsonc2::to_value(&before).unwrap();
    let children = changed["sections"][1]["Pane"]["children"]
        .as_array_mut()
        .unwrap();
    children.swap(0, 1);
    let mut added = children[0].clone();
    added["Pane"]["pane"]["name"] = "C".into();
    children.insert(1, added);
    let after: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert!(manifest.array_edits.is_empty());
    assert_eq!(manifest.pane_additions.len(), 1);
    assert_eq!(manifest.pane_additions[0].parent, "Parent");
    assert_eq!(manifest.pane_additions[0].before.as_deref(), Some("A"));
    assert_eq!(manifest.child_section_order[0].indices, [1, 0]);
    assert!(manifest.patch.is_empty());
    assert_eq!(
        serde_jsonc2::to_value(apply_bflyt_patch_document(&before, &manifest).unwrap()).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn appended_resources_keep_existing_indices() {
    let before = synthetic_bflyt(vec![Section::TextureList(TextureList::new(vec![
        "alpha".into(),
        "beta".into(),
    ]))]);
    let after = synthetic_bflyt(vec![Section::TextureList(TextureList::new(vec![
        "alpha".into(),
        "beta".into(),
        "hud".into(),
    ]))]);
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert!(manifest.array_edits.is_empty());
    assert_eq!(manifest.append.len(), 1);
    assert_eq!(manifest.append[0].path, "/sections/1/TextureList/filenames");
    assert_eq!(manifest.append[0].values, [serde_jsonc2::jsonc!("hud")]);
    assert_eq!(
        serde_jsonc2::to_value(apply_bflyt_patch_document(&before, &manifest).unwrap()).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn nested_append_precedes_parent_reordering() {
    let property = |name: &str| PartsProperty {
        name: name.to_owned(),
        usage_flags: TextboxUsageFlags::default(),
        basic_usage_flags: PaneUsageFlags::default(),
        material_usage_flags: PartsMaterialUsageFlags::default(),
        user_data_type: 0,
        pane_override: None,
        user_data_override: None,
        is_user_data_sentinel: false,
        pane_basic_info: None,
    };
    let part = |name: &str| {
        Section::Parts(Parts::new(
            pane(name),
            Vec2 { x: 1.0, y: 1.0 },
            vec![property(name)],
            PartsData {
                part_name: name.to_owned(),
            },
        ))
    };
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        part("A"),
        part("B"),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let mut extra = serde_jsonc2::to_value(&before).unwrap()["sections"][1]["Pane"]["children"][0]
        ["Parts"]["properties"][0]
        .clone();
    extra["name"] = "extra".into();
    let manifest = serde_jsonc2::from_value(serde_jsonc2::jsonc!({
        "schema_version": 1,
        "append": [{"path": "/sections/1/Pane/children/0/Parts/properties", "values": [extra]}],
        "child_section_order": [{"path": "/sections/1/Pane/children", "indices": [1, 0]}]
    }))
    .unwrap();
    let result =
        serde_jsonc2::to_value(apply_bflyt_patch_document(&before, &manifest).unwrap()).unwrap();
    let children = result["sections"][1]["Pane"]["children"]
        .as_array()
        .unwrap();
    assert_eq!(children[0]["Parts"]["pane"]["name"], "B");
    assert_eq!(
        children[0]["Parts"]["properties"].as_array().unwrap().len(),
        1
    );
    assert_eq!(children[1]["Parts"]["pane"]["name"], "A");
    assert_eq!(
        children[1]["Parts"]["properties"].as_array().unwrap().len(),
        2
    );
}

#[test]
fn pane_addition_uses_parent_and_sibling_name() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let mut added =
        serde_jsonc2::to_value(&before).unwrap()["sections"][1]["Pane"]["children"][0].clone();
    added["Pane"]["pane"]["name"] = "C".into();
    let manifest = serde_jsonc2::from_value(serde_jsonc2::jsonc!({
        "schema_version": 1,
        "pane_additions": [{"parent": "Parent", "after": "A", "value": added}]
    }))
    .unwrap();
    let result =
        serde_jsonc2::to_value(apply_bflyt_patch_document(&before, &manifest).unwrap()).unwrap();
    let children = result["sections"][1]["Pane"]["children"]
        .as_array()
        .unwrap();
    assert_eq!(
        children
            .iter()
            .map(|child| child["Pane"]["pane"]["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["A", "C", "B"]
    );
}

#[test]
fn pane_addition_rejects_unknown_anchor() {
    let before = synthetic_bflyt(vec![Section::Pane(Pane::new(pane("Parent")))]);
    let added = serde_jsonc2::to_value(&before).unwrap()["sections"][1].clone();
    let manifest = serde_jsonc2::from_value(serde_jsonc2::jsonc!({
        "schema_version": 1,
        "pane_additions": [{"parent": "Parent", "before": "missing", "value": added}]
    }))
    .unwrap();
    assert!(apply_bflyt_patch_document(&before, &manifest).is_err());
}

#[test]
fn pane_addition_creates_children_when_parent_has_none() {
    let before = synthetic_bflyt(vec![Section::Pane(Pane::new(pane("Parent")))]);
    let added = serde_jsonc2::to_value(&before).unwrap()["sections"][1].clone();
    let manifest = serde_jsonc2::from_value(serde_jsonc2::jsonc!({
        "schema_version": 1,
        "pane_additions": [{"parent": "Parent", "value": added}]
    }))
    .unwrap();
    let result = apply_bflyt_patch_document(&before, &manifest).unwrap();
    assert_eq!(
        serde_jsonc2::to_value(&result).unwrap()["sections"][1]["Pane"]["children"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn generated_pane_addition_clones_repeated_children() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Root"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("Existing"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let mut changed = serde_jsonc2::to_value(&before).unwrap();
    let children = changed["sections"][1]["Pane"]["children"]
        .as_array_mut()
        .unwrap();
    let mut group = children[0].clone();
    group["Pane"]["pane"]["name"] = "Group".into();
    let mut first = children[0].clone();
    first["Pane"]["pane"]["name"] = "A".into();
    let mut second = first.clone();
    second["Pane"]["pane"]["name"] = "B".into();
    group["Pane"]["children"] = serde_jsonc2::jsonc!([first, second]);
    children.push(group);
    let after: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert!(
        manifest
            .pane_additions
            .iter()
            .any(|entry| entry.clone.as_deref() == Some("A"))
    );
    assert_eq!(
        serde_jsonc2::to_value(apply_bflyt_patch_document(&before, &manifest).unwrap()).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn reordered_texture_names_use_original_array_entries() {
    let before = synthetic_bflyt(vec![Section::TextureList(TextureList::new(vec![
        "alpha".into(),
        "beta".into(),
        "gamma".into(),
    ]))]);
    let after = synthetic_bflyt(vec![Section::TextureList(TextureList::new(vec![
        "gamma".into(),
        "alpha".into(),
        "beta2".into(),
    ]))]);
    let manifest = create_bflyt_patch_document(&before, &after).unwrap();
    assert_eq!(manifest.patch.len(), 1);
    assert_eq!(
        manifest.patch[0].path,
        "/sections/1/TextureList/filenames/1"
    );
    assert_eq!(manifest.array_edits.len(), 1);
    assert_eq!(
        manifest.array_edits[0].path,
        "/sections/1/TextureList/filenames"
    );
    assert_eq!(
        serde_jsonc2::to_value(apply_bflyt_patch_document(&before, &manifest).unwrap()).unwrap(),
        serde_jsonc2::to_value(after).unwrap()
    );
}

#[test]
fn invalid_child_order_is_rejected() {
    let before = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("Parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Pane(Pane::new(pane("A"))),
        Section::Pane(Pane::new(pane("B"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);
    let manifest = serde_jsonc2::from_value(serde_jsonc2::jsonc!({
        "schema_version": 1,
        "child_section_order": [{
            "path": "/sections/1/Pane/children",
            "indices": [0, 0]
        }]
    }))
    .unwrap();
    assert!(apply_bflyt_patch_document(&before, &manifest).is_err());
}

#[test]
fn cli_creates_and_applies_bflyt_patch() {
    let workspace = TestDirectory::new("bflyt-patch-cli");
    let base = workspace.path().join("base.bflyt");
    let modified = workspace.path().join("modified.bflyt");
    let output = workspace.path().join("output.bflyt");
    let patch_dir = workspace.path().join("patch");
    fs::write(&base, BFLYT).unwrap();
    let original: Bflyt = Cursor::new(BFLYT).read_le().unwrap();
    let mut changed = serde_jsonc2::to_value(&original).unwrap();
    changed["sections"][0]["Layout"]["name"] = "Changed".into();
    let layout: Bflyt = serde_jsonc2::from_value(changed).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    bytes.write_le(&layout).unwrap();
    fs::write(&modified, bytes.into_inner()).unwrap();
    let cli = env!("CARGO_BIN_EXE_smush-ui");
    assert!(
        Command::new(cli)
            .args(["bflyt", "create-patch"])
            .arg(&base)
            .arg(&modified)
            .arg(&patch_dir)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(cli)
            .args(["bflyt", "patch"])
            .arg(&base)
            .arg(&patch_dir)
            .arg(&output)
            .status()
            .unwrap()
            .success()
    );
    let result: Bflyt = Cursor::new(fs::read(output).unwrap()).read_le().unwrap();
    assert_eq!(
        serde_jsonc2::to_value(result).unwrap(),
        serde_jsonc2::to_value(layout).unwrap()
    );
}

#[rustfmt::skip]
const BFLYT: &[u8] = &[
    b'F', b'L', b'Y', b'T', // Magic
    0xff, 0xfe, // BOM
    0x14, 0x00, // Header size
    0x02, 0x02, 0x00, 0x00, // Version
    0x35, 0x00, 0x00, 0x00, // Filesize
    0x01, 0x00, // Number of sections
    0x00, 0x00, // Padding
    // lyt1 section
    b'l', b'y', b't', b'1', // Magic
    0x21, 0x00, 0x00, 0x00, // Section Size
    0x01, // Is Drawn from Middle
    0x00, 0x00, 0x00, // Padding
    0x41, 0x20, 0x00, 0x00, // Width
    0x42, 0x48, 0x00, 0x00, // Height
    0x43, 0x16, 0x00, 0x00, // Maximum parts height
    0x43, 0x48, 0x00, 0x00, // Maximum parts width
    b'M', b'a', b'i', b'n', 0x00, // NUL-terminated layout name
];

fn pane(name: &str) -> PaneInfo {
    PaneInfo {
        flags: PaneFlags::default(),
        origin: PaneOrigin::default(),
        alpha: 0xff,
        part_scaling: PartScalingFlags::default(),
        name: name.to_owned(),
        user_name: String::new(),
        position: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        rotation: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        scale: Vec2 { x: 1.0, y: 1.0 },
        size: Vec2 { x: 100.0, y: 50.0 },
    }
}

fn synthetic_bflyt(sections: Vec<Section>) -> Bflyt {
    let mut fixture: Bflyt = Cursor::new(BFLYT)
        .read_le()
        .expect("base fixture should parse");
    fixture.sections.extend(sections);

    let mut output = Cursor::new(Vec::new());
    output
        .write_le(&fixture)
        .expect("synthetic BFLYT should write");
    Cursor::new(output.into_inner())
        .read_le()
        .expect("synthetic BFLYT should parse")
}

#[test]
fn reads_a_bflyt_layout() {
    let mut input = Cursor::new(BFLYT);

    let bflyt: Bflyt = input.read_le().expect("fixture should parse");

    assert!(
        bflyt.sections[0]
            .as_layout()
            .expect("section should be a layout")
            .is_drawn_from_middle
    );

    assert_eq!(input.position(), BFLYT.len() as u64);
}

#[test]
fn writes_the_original_bflyt_bytes() {
    let mut input = Cursor::new(BFLYT);
    let bflyt: Bflyt = input.read_le().expect("fixture should parse");
    let mut output = Cursor::new(Vec::new());

    output.write_le(&bflyt).expect("parsed layout should write");

    assert_eq!(output.into_inner(), BFLYT);
}

#[test]
fn parses_fields() {
    let mut input = Cursor::new(BFLYT);
    let _bflyt: Bflyt = input.read_le().expect("fixture should parse");
    assert_eq!(_bflyt.version, [0x2, 0x2, 0x0, 0x0]);
    assert_eq!(_bflyt.filesize, 0x35);
    assert_eq!(_bflyt.num_sections, 1);
    assert_eq!(_bflyt.sections.len(), 1);
    assert_eq!(
        _bflyt.sections[0]
            .as_layout()
            .expect("section couldn't parse as layout")
            .name,
        "Main"
    );
}

#[test]
fn serializes_to_json_and_back() {
    let mut input = Cursor::new(BFLYT);
    let bflyt: Bflyt = input.read_le().expect("fixture should parse");

    let json = serde_jsonc2::to_string_pretty(&bflyt).expect("layout should serialize to JSON");
    assert!(!json.contains("\"filesize\""));
    assert!(!json.contains("\"num_sections\""));
    assert!(json.contains("\"is_drawn_from_middle\": true"));
    let restored: Bflyt =
        serde_jsonc2::from_str(&json).expect("JSON should deserialize to a layout");
    let mut output = Cursor::new(Vec::new());

    output
        .write_le(&restored)
        .expect("JSON layout should write");
    assert_eq!(output.into_inner(), BFLYT);
}

#[test]
fn derives_filesize_after_json_changes_section_size() {
    let bflyt: Bflyt = Cursor::new(BFLYT).read_le().expect("fixture should parse");
    let mut json = serde_jsonc2::to_value(&bflyt).expect("layout should serialize to JSON");
    json["sections"][0]["Layout"]["name"] = "A longer layout name".into();
    let restored: Bflyt = serde_jsonc2::from_value(json).expect("edited JSON should deserialize");
    assert_eq!(restored.filesize, 0);

    let mut output = Cursor::new(Vec::new());
    output
        .write_le(&restored)
        .expect("edited JSON layout should write");
    let bytes = output.into_inner();
    assert_eq!(
        u32::from_le_bytes(bytes[0x0c..0x10].try_into().unwrap()) as usize,
        bytes.len()
    );
    let reparsed: Bflyt = Cursor::new(bytes.clone())
        .read_le()
        .expect("written layout should parse");
    assert_eq!(reparsed.filesize as usize, bytes.len());
}

#[test]
fn every_real_bflyt_fixture_round_trips_through_json() {
    let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/test_assets/bflyt");
    let fixtures: Vec<_> = fs::read_dir(&fixture_dir)
        .expect("test_assets directory should exist")
        .map(|entry| {
            entry
                .expect("fixture directory entries should be readable")
                .path()
        })
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "bflyt")
        })
        .collect();

    assert!(
        !fixtures.is_empty(),
        "test_assets should contain at least one .bflyt fixture"
    );

    for path in fixtures {
        let bytes = fs::read(&path)
            .unwrap_or_else(|error| panic!("{} should be readable: {error}", path.display()));
        let mut input = Cursor::new(bytes.as_slice());
        let bflyt: Bflyt = input
            .read_le()
            .unwrap_or_else(|error| panic!("{} should parse: {error}", path.display()));

        assert_eq!(
            input.position(),
            bytes.len() as u64,
            "{} should be consumed completely",
            path.display()
        );
        assert_eq!(
            bflyt.filesize as usize,
            bytes.len(),
            "{} should have an accurate header filesize",
            path.display()
        );

        let json = serde_jsonc2::to_vec(&bflyt)
            .unwrap_or_else(|error| panic!("{} should serialize to JSON: {error}", path.display()));
        let restored: Bflyt = serde_jsonc2::from_slice(&json)
            .unwrap_or_else(|error| panic!("{} JSON should deserialize: {error}", path.display()));
        let mut output = Cursor::new(Vec::new());

        output.write_le(&restored).unwrap_or_else(|error| {
            panic!("{} JSON should write as BFLYT: {error}", path.display())
        });
        let written = output.into_inner();
        let reparsed: Bflyt = Cursor::new(written.as_slice())
            .read_le()
            .unwrap_or_else(|error| panic!("{} JSON output should parse: {error}", path.display()));
        assert_eq!(
            serde_jsonc2::to_value(&reparsed).expect("reparsed layout should serialize"),
            serde_jsonc2::to_value(&restored).expect("restored layout should serialize"),
            "{} should survive binary -> JSON -> binary",
            path.display()
        );
    }
}

#[test]
fn pane_boundaries_are_a_json_children_hierarchy() {
    let bflyt = synthetic_bflyt(vec![
        Section::Pane(Pane::new(pane("parent"))),
        Section::PaneStart(PaneStart::new()),
        Section::Bounding(Bounding::new(pane("child"))),
        Section::PaneEnd(PaneEnd::new()),
    ]);

    let json = serde_jsonc2::to_string_pretty(&bflyt).expect("layout should serialize to JSON");
    assert!(!json.contains("PaneStart"));
    assert!(!json.contains("PaneEnd"));
    assert!(json.contains("\"children\""));

    let restored: Bflyt =
        serde_jsonc2::from_str(&json).expect("nested pane JSON should deserialize");
    assert_eq!(restored.sections.len(), bflyt.sections.len());
    assert_eq!(restored.num_sections as usize, restored.sections.len());
    let marker_counts = |layout: &Bflyt| {
        layout.sections.iter().fold((0, 0), |counts, section| {
            (
                counts.0 + usize::from(section.as_pane_start().is_some()),
                counts.1 + usize::from(section.as_pane_end().is_some()),
            )
        })
    };
    assert_eq!(marker_counts(&restored), marker_counts(&bflyt));
}

#[test]
fn group_boundaries_are_a_json_children_hierarchy() {
    let bflyt = synthetic_bflyt(vec![
        Section::Group(Group::new("RootGroup".to_owned(), Vec::new())),
        Section::GroupStart(GroupStart::new()),
        Section::Group(Group::new("ChildGroup".to_owned(), Vec::new())),
        Section::GroupEnd(GroupEnd::new()),
    ]);

    let json = serde_jsonc2::to_string_pretty(&bflyt).expect("layout should serialize to JSON");
    assert!(!json.contains("GroupStart"));
    assert!(!json.contains("GroupEnd"));
    assert!(json.contains("\"name\": \"RootGroup\""));
    assert!(!json.contains("\"members\""));
    assert!(json.contains("\"children\""));

    let restored: Bflyt =
        serde_jsonc2::from_str(&json).expect("nested group JSON should deserialize");
    let marker_counts = |layout: &Bflyt| {
        layout.sections.iter().fold((0, 0), |counts, section| {
            (
                counts.0 + usize::from(section.as_group_start().is_some()),
                counts.1 + usize::from(section.as_group_end().is_some()),
            )
        })
    };
    assert_eq!(marker_counts(&restored), marker_counts(&bflyt));
}

#[test]
fn parts_overrides_are_typed_in_json() {
    let property = PartsProperty {
        name: "target".to_owned(),
        usage_flags: TextboxUsageFlags::default(),
        basic_usage_flags: PaneUsageFlags::default(),
        material_usage_flags: PartsMaterialUsageFlags::default(),
        user_data_type: 0,
        pane_override: Some(Box::new(Section::Bounding(Bounding::new(pane("override"))))),
        user_data_override: None,
        is_user_data_sentinel: false,
        pane_basic_info: Some(PartsPaneBasicInfo::new(
            "user".to_owned(),
            Vec3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            Vec3 {
                x: 4.0,
                y: 5.0,
                z: 6.0,
            },
            Vec2 { x: 2.0, y: 3.0 },
            Vec2 { x: 4.0, y: 5.0 },
            0x80,
        )),
    };
    let bflyt = synthetic_bflyt(vec![Section::Parts(Parts::new(
        pane("parts"),
        Vec2 { x: 1.0, y: 1.0 },
        vec![property],
        PartsData {
            part_name: "Part".to_owned(),
        },
    ))]);

    let json = serde_jsonc2::to_string(&bflyt).expect("layout should serialize to JSON");
    assert!(!json.contains("referenced_data"));
    assert!(!json.contains("property_offset"));
    assert!(!json.contains("ext_user_data_offset"));
    assert!(!json.contains("pane_basic_info_offset"));
    assert_eq!(json.matches("\"pane_override\"").count(), 1);
    assert_eq!(json.matches("\"pane_basic_info\"").count(), 1);

    let restored: Bflyt =
        serde_jsonc2::from_str(&json).expect("typed parts JSON should deserialize");
    assert_eq!(restored.sections.len(), bflyt.sections.len());
    let property = &restored.sections[1].as_parts().unwrap().properties[0];
    assert!(matches!(
        property.pane_override.as_deref(),
        Some(Section::Bounding(_))
    ));
    assert_eq!(property.pane_basic_info.as_ref().unwrap().alpha, 0x80);
}

#[test]
fn window_metrics_and_flags_are_typed_in_json() {
    let mut window = Window::new(pane("window"));
    window.content_expansion_left = -1;
    window.frame_thickness_bottom = 8;
    window
        .flags
        .set_frame_mode(WindowFrameMode::HorizontalFrameOnly);
    let bflyt = synthetic_bflyt(vec![Section::Window(window)]);

    let json = serde_jsonc2::to_string(&bflyt).expect("layout should serialize to JSON");
    assert!(!json.contains("\"rectangle\""));
    assert_eq!(json.matches("\"content_expansion_left\"").count(), 1);
    assert_eq!(json.matches("\"frame_thickness_bottom\"").count(), 1);
    assert!(json.contains("\"frame_mode\":\"HorizontalFrameOnly\""));

    let restored: Bflyt =
        serde_jsonc2::from_str(&json).expect("typed window JSON should deserialize");
    assert_eq!(restored.sections.len(), bflyt.sections.len());
    let window = restored.sections[1].as_window().unwrap();
    assert_eq!(window.content_expansion_left, -1);
    assert_eq!(window.frame_thickness_bottom, 8);
}

#[test]
fn textbox_metadata_is_typed_in_json() {
    let mut textbox = Textbox::new(pane("textbox"));
    textbox.origin = TextOrigin::new(TextVerticalOrigin::Center, TextHorizontalOrigin::Left);
    textbox.line_alignment = TextAlignment::Synchronous;
    textbox.flags.set_enable_line_transform(true);
    textbox.data.text = "text".to_owned();
    textbox.data.line_transforms = Some(vec![
        LineTransform {
            offset: 1.0,
            width: 2.0,
        },
        LineTransform {
            offset: 3.0,
            width: 4.0,
        },
    ]);
    let bflyt = synthetic_bflyt(vec![Section::Textbox(textbox)]);

    let json = serde_jsonc2::to_string(&bflyt).expect("layout should serialize to JSON");
    assert!(!json.contains("\"active_shadows\""));
    assert!(json.contains("\"vertical\":\"Center\""));
    assert!(json.contains("\"line_alignment\":\"Synchronous\""));
    assert_eq!(json.matches("\"line_transforms\"").count(), 1);

    let restored: Bflyt =
        serde_jsonc2::from_str(&json).expect("typed textbox JSON should deserialize");
    assert_eq!(restored.sections.len(), bflyt.sections.len());
    let textbox = restored.sections[1].as_textbox().unwrap();
    assert_eq!(textbox.origin.vertical(), TextVerticalOrigin::Center);
    assert_eq!(textbox.line_alignment, TextAlignment::Synchronous);
    assert_eq!(textbox.data.line_transforms.as_ref().unwrap().len(), 2);
}

#[test]
fn smaller_scalar_fields_are_typed_in_json() {
    let bflyt = synthetic_bflyt(vec![Section::Parts(Parts::new(
        pane("parts"),
        Vec2 { x: 1.0, y: 1.0 },
        Vec::new(),
        PartsData {
            part_name: "Part".to_owned(),
        },
    ))]);

    let json = serde_jsonc2::to_string(&bflyt).expect("layout should serialize to JSON");
    assert!(!json.contains("\"num_sections\""));
    assert!(json.contains("\"is_drawn_from_middle\":true"));
    assert!(json.contains("\"part_scaling\":{\"unk1\":false"));

    let restored: Bflyt =
        serde_jsonc2::from_str(&json).expect("typed scalar JSON should deserialize");
    assert_eq!(restored.sections.len(), bflyt.sections.len());
}
