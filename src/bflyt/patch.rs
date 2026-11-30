use std::{
    cmp::Reverse,
    collections::HashSet,
    fs,
    io::{self, Cursor, Write},
    path::Path,
};

use atomic_write_file::AtomicWriteFile;
use binrw::{BinReaderExt, BinWriterExt};
use serde::{Deserialize, Serialize};
use serde_jsonc2::Value;

use super::Bflyt;

const PATCH_FILE: &str = "bflyt-patch.json";

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BflytPatchManifest {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upsert: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patch: Vec<FieldPatch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub child_section_order: Vec<ChildSectionOrder>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub array_edits: Vec<ArrayEdit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub append: Vec<ArrayAppend>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pane_additions: Vec<PaneAddition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_section_order: Option<Vec<SectionSource>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FieldPatch {
    pub path: String,
    pub value: Value,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChildSectionOrder {
    pub path: String,
    pub indices: Vec<usize>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArrayEdit {
    pub path: String,
    pub items: Vec<ArrayItem>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArrayAppend {
    pub path: String,
    pub values: Vec<Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PaneAddition {
    pub parent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patch: Vec<FieldPatch>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ArrayItem {
    Original(usize),
    Added { value: Value },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "lowercase", deny_unknown_fields)]
pub enum SectionSource {
    Original { index: usize },
    Upsert { index: usize },
}

impl BflytPatchManifest {
    pub fn is_empty(&self) -> bool {
        self.upsert.is_empty()
            && self.patch.is_empty()
            && self.remove.is_empty()
            && self.child_section_order.is_empty()
            && self.array_edits.is_empty()
            && self.append.is_empty()
            && self.pane_additions.is_empty()
            && self.final_section_order.is_none()
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn read_layout(path: &Path) -> io::Result<Bflyt> {
    let bytes = fs::read(path)?;
    Cursor::new(bytes)
        .read_le()
        .map_err(|error| invalid(format!("{}: {error}", path.display())))
}

fn json_value(layout: &Bflyt) -> io::Result<Value> {
    serde_jsonc2::to_value(layout).map_err(|error| invalid(error.to_string()))
}

fn same_represented_value(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, value)| {
                    right
                        .get(key)
                        .is_some_and(|other| same_represented_value(value, other))
                })
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(a, b)| same_represented_value(a, b))
        }
        (Value::Number(left), Value::Number(right)) => {
            if let (Some(a), Some(b)) = (left.as_i64(), right.as_i64()) {
                a == b
            } else if let (Some(a), Some(b)) = (left.as_u64(), right.as_u64()) {
                a == b
            } else {
                left.as_f64()
                    .zip(right.as_f64())
                    .is_some_and(|(a, b)| (a as f32).to_bits() == (b as f32).to_bits())
            }
        }
        _ => left == right,
    }
}

fn sections(value: &Value) -> io::Result<&Vec<Value>> {
    value["sections"]
        .as_array()
        .ok_or_else(|| invalid("BFLYT JSON sections must be an array"))
}

fn section_kind(section: &Value) -> Option<&str> {
    let object = section.as_object()?;
    (object.len() == 1).then(|| object.keys().next().map(String::as_str))?
}

fn section_name(section: &Value) -> Option<&str> {
    if let Some(name) = section.get("name").and_then(Value::as_str) {
        return Some(name);
    }
    let payload = section.as_object()?.values().next()?;
    payload
        .get("name")
        .or_else(|| payload.get("pane")?.get("name"))?
        .as_str()
}

fn pane_paths(value: &Value, name: &str) -> Vec<String> {
    fn visit(sections: &[Value], prefix: &str, name: &str, paths: &mut Vec<String>) {
        for (index, section) in sections.iter().enumerate() {
            let Some(kind) = section_kind(section) else {
                continue;
            };
            let path = format!("{prefix}/{index}");
            if is_pane_kind(kind) && section_name(section) == Some(name) {
                paths.push(path.clone());
            }
            if let Some(children) = section[kind]["children"].as_array() {
                visit(children, &format!("{path}/{kind}/children"), name, paths);
            }
        }
    }
    let mut paths = Vec::new();
    if let Some(sections) = value["sections"].as_array() {
        visit(sections, "/sections", name, &mut paths);
    }
    paths
}

fn is_pane_kind(kind: &str) -> bool {
    matches!(
        kind,
        "Pane" | "Bounding" | "Picture" | "Textbox" | "Window" | "Parts"
    )
}

fn unique_pane_names(items: &[ArrayItem], original: &[Value]) -> bool {
    let mut names = HashSet::new();
    items.iter().all(|item| {
        let value = match item {
            ArrayItem::Original(index) => &original[*index],
            ArrayItem::Added { value } => value,
        };
        section_name(value).is_some_and(|name| names.insert(name.to_owned()))
    })
}

fn pointer_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

fn match_sections(before: &[Value], after: &[Value]) -> (Vec<Option<usize>>, Vec<bool>) {
    let mut matched = vec![None; after.len()];
    let mut used = vec![false; before.len()];
    // Prefer exact matches so a moved section does not generate field patches.
    for (new_index, section) in after.iter().enumerate() {
        if let Some(old_index) = before
            .iter()
            .enumerate()
            .position(|(index, old)| !used[index] && same_represented_value(old, section))
        {
            matched[new_index] = Some(old_index);
            used[old_index] = true;
        }
    }
    for (new_index, section) in after.iter().enumerate() {
        if matched[new_index].is_some() {
            continue;
        }
        let kind = section_kind(section);
        let name = section_name(section);
        if let Some(old_index) = before.iter().enumerate().position(|(index, old)| {
            !used[index] && section_kind(old) == kind && name.is_some() && section_name(old) == name
        }) {
            matched[new_index] = Some(old_index);
            used[old_index] = true;
        }
    }
    for (new_index, section) in after.iter().enumerate() {
        if matched[new_index].is_some() {
            continue;
        }
        if let Some(old_index) = before
            .iter()
            .enumerate()
            .position(|(index, old)| !used[index] && section_kind(old) == section_kind(section))
        {
            matched[new_index] = Some(old_index);
            used[old_index] = true;
        }
    }
    (matched, used)
}

fn collect_changes(
    before: &Value,
    after: &Value,
    path: &str,
    patch: &mut Vec<FieldPatch>,
    child_section_order: &mut Vec<ChildSectionOrder>,
    array_edits: &mut Vec<ArrayEdit>,
) {
    if same_represented_value(before, after) {
        return;
    }
    if let (Some(before), Some(after)) = (before.as_object(), after.as_object())
        && (before.keys().eq(after.keys())
            || (!before.contains_key("children")
                && after
                    .get("children")
                    .and_then(Value::as_array)
                    .is_some_and(|children| !children.is_empty())
                && after.len() == before.len() + 1
                && before.keys().all(|key| after.contains_key(key))))
    {
        let empty_children = Value::Array(Vec::new());
        for (key, after_value) in after {
            let field_path = format!("{path}/{}", pointer_token(key));
            collect_changes(
                before.get(key).unwrap_or(&empty_children),
                after_value,
                &field_path,
                patch,
                child_section_order,
                array_edits,
            );
        }
        return;
    }
    if let (Some(before), Some(after)) = (before.as_array(), after.as_array()) {
        let (matched, _) = match_sections(before, after);
        if before.len() == after.len() {
            let indices = matched.iter().copied().collect::<Option<Vec<_>>>();
            if let Some(indices) = indices {
                let reordered = indices.iter().enumerate().any(|(index, old)| index != *old);
                if path.ends_with("/children") || reordered {
                    for (new_index, &old_index) in indices.iter().enumerate() {
                        collect_changes(
                            &before[old_index],
                            &after[new_index],
                            &format!("{path}/{old_index}"),
                            patch,
                            child_section_order,
                            array_edits,
                        );
                    }
                    if reordered {
                        if path.ends_with("/children") {
                            child_section_order.push(ChildSectionOrder {
                                path: path.to_owned(),
                                indices,
                            });
                        } else {
                            array_edits.push(ArrayEdit {
                                path: path.to_owned(),
                                items: indices.into_iter().map(ArrayItem::Original).collect(),
                            });
                        }
                    }
                    return;
                }
            }
            for (index, (old, new)) in before.iter().zip(after).enumerate() {
                collect_changes(
                    old,
                    new,
                    &format!("{path}/{index}"),
                    patch,
                    child_section_order,
                    array_edits,
                );
            }
            return;
        }
        let items = after
            .iter()
            .enumerate()
            .map(|(index, value)| match matched[index] {
                Some(old_index) => ArrayItem::Original(old_index),
                None => ArrayItem::Added {
                    value: value.clone(),
                },
            })
            .collect();
        for (index, old_index) in matched.into_iter().enumerate() {
            if let Some(old_index) = old_index {
                collect_changes(
                    &before[old_index],
                    &after[index],
                    &format!("{path}/{old_index}"),
                    patch,
                    child_section_order,
                    array_edits,
                );
            }
        }
        array_edits.push(ArrayEdit {
            path: path.to_owned(),
            items,
        });
        return;
    }
    patch.push(FieldPatch {
        path: path.to_owned(),
        value: after.clone(),
    });
}

fn compact_pane_children(value: &mut Value, target: &Value) -> Vec<PaneAddition> {
    let Some(parent) = section_name(value).map(str::to_owned) else {
        return Vec::new();
    };
    let Some(kind) = section_kind(value).map(str::to_owned) else {
        return Vec::new();
    };
    let Some(children) = value[kind.as_str()]["children"].as_array() else {
        return Vec::new();
    };
    let original = children.clone();
    let mut names = HashSet::new();
    if pane_paths(target, &parent).len() != 1
        || original.iter().any(|child| {
            section_name(child).is_none_or(|name| {
                !names.insert(name.to_owned()) || pane_paths(target, name).len() != 1
            })
        })
    {
        return Vec::new();
    }
    let mut kept = Vec::new();
    let mut clones = Vec::new();
    for (index, child) in original.iter().enumerate() {
        let full_size = serde_jsonc2::to_vec_pretty(child)
            .expect("JSON value")
            .len();
        let best = original[..index]
            .iter()
            .filter(|source| section_kind(source) == section_kind(child))
            .filter_map(|source| {
                let mut patch = Vec::new();
                let mut orders = Vec::new();
                let mut edits = Vec::new();
                collect_changes(source, child, "", &mut patch, &mut orders, &mut edits);
                if !orders.is_empty()
                    || !edits.is_empty()
                    || patch.iter().any(|item| item.path.is_empty())
                {
                    return None;
                }
                let size = serde_jsonc2::to_vec_pretty(&patch)
                    .expect("JSON value")
                    .len();
                let source_name = section_name(source)?;
                (size + 100 < full_size).then(|| (size, source_name.to_owned(), patch))
            })
            .min_by_key(|(size, _, _)| *size);
        if let Some((_, source, patch)) = best {
            clones.push(PaneAddition {
                parent: parent.clone(),
                before: None,
                after: section_name(&original[index - 1]).map(str::to_owned),
                value: None,
                clone: Some(source),
                patch,
            });
        } else {
            kept.push(child.clone());
        }
    }
    value[kind.as_str()]["children"] = Value::Array(kept);
    clones
}

/// Create a section-oriented patch over the public BFLYT JSON model.
pub fn create_bflyt_patch_document(
    base: &Bflyt,
    modified: &Bflyt,
) -> io::Result<BflytPatchManifest> {
    let before = json_value(base)?;
    let after = json_value(modified)?;
    let old_sections = sections(&before)?;
    let new_sections = sections(&after)?;
    let (matched, used) = match_sections(old_sections, new_sections);

    let mut manifest = BflytPatchManifest {
        schema_version: 1,
        upsert: Vec::new(),
        patch: Vec::new(),
        remove: Vec::new(),
        child_section_order: Vec::new(),
        array_edits: Vec::new(),
        append: Vec::new(),
        pane_additions: Vec::new(),
        final_section_order: None,
    };
    if !same_represented_value(&before["version"], &after["version"]) {
        manifest.patch.push(FieldPatch {
            path: "/version".into(),
            value: after["version"].clone(),
        });
    }
    let mut intended_order = Vec::with_capacity(new_sections.len());
    for (new_index, section) in new_sections.iter().enumerate() {
        if let Some(old_index) = matched[new_index] {
            intended_order.push(SectionSource::Original { index: old_index });
            collect_changes(
                &old_sections[old_index],
                section,
                &format!("/sections/{old_index}"),
                &mut manifest.patch,
                &mut manifest.child_section_order,
                &mut manifest.array_edits,
            );
        } else {
            let index = manifest.upsert.len();
            manifest.upsert.push(section.clone());
            intended_order.push(SectionSource::Upsert { index });
        }
    }
    for (index, matched) in used.iter().enumerate() {
        if !matched {
            manifest.remove.push(index);
        }
    }
    let projected_order = used
        .iter()
        .enumerate()
        .filter(|(_, used)| **used)
        .map(|(index, _)| SectionSource::Original { index })
        .chain((0..manifest.upsert.len()).map(|index| SectionSource::Upsert { index }))
        .collect::<Vec<_>>();
    if intended_order != projected_order {
        manifest.final_section_order = Some(intended_order);
    }
    let mut remaining_edits = Vec::new();
    for edit in std::mem::take(&mut manifest.array_edits) {
        let empty = Vec::new();
        let Some(original) = before
            .pointer(&edit.path)
            .and_then(Value::as_array)
            .or_else(|| edit.path.ends_with("/children").then_some(&empty))
        else {
            remaining_edits.push(edit);
            continue;
        };
        let original_indices = edit
            .items
            .iter()
            .filter_map(|item| match item {
                ArrayItem::Original(index) => Some(*index),
                _ => None,
            })
            .collect::<Vec<_>>();
        let prefix_is_original = edit.items.len() >= original.len()
            && edit
                .items
                .iter()
                .take(original.len())
                .enumerate()
                .all(|(index, item)| matches!(item, ArrayItem::Original(old) if *old == index));
        if !edit.path.ends_with("/children")
            && prefix_is_original
            && edit
                .items
                .iter()
                .skip(original.len())
                .all(|item| matches!(item, ArrayItem::Added { .. }))
        {
            manifest.append.push(ArrayAppend {
                path: edit.path,
                values: edit
                    .items
                    .into_iter()
                    .skip(original.len())
                    .map(|item| match item {
                        ArrayItem::Added { value } => value,
                        _ => unreachable!("checked append items"),
                    })
                    .collect(),
            });
            continue;
        }
        if let Some(parent_path) = edit.path.strip_suffix("/children")
            && let Some((wrapper_path, _)) = parent_path.rsplit_once('/')
            && let Some(parent) = before.pointer(wrapper_path).and_then(section_name)
            && pane_paths(&before, parent).len() == 1
            && pane_paths(&after, parent).len() == 1
            && !manifest
                .patch
                .iter()
                .any(|patch| patch.path.starts_with(parent_path) && patch.path.ends_with("/name"))
            && unique_pane_names(&edit.items, original)
            && !edit.items.is_empty()
            && original_indices.len() == original.len()
            && original_indices.iter().collect::<HashSet<_>>().len() == original.len()
            && edit.items.iter().all(|item| match item {
                ArrayItem::Added { value } => section_kind(value).is_some_and(is_pane_kind),
                _ => true,
            })
        {
            if original_indices
                .iter()
                .enumerate()
                .any(|(index, old)| index != *old)
            {
                manifest.child_section_order.push(ChildSectionOrder {
                    path: edit.path.clone(),
                    indices: original_indices,
                });
            }
            for (index, item) in edit.items.iter().enumerate() {
                if let ArrayItem::Added { value } = item {
                    let before_name =
                        edit.items
                            .iter()
                            .skip(index + 1)
                            .find_map(|next| match next {
                                ArrayItem::Original(old) => section_name(&original[*old]),
                                _ => None,
                            });
                    let mut value = value.clone();
                    let clones = compact_pane_children(&mut value, &after);
                    manifest.pane_additions.push(PaneAddition {
                        parent: parent.to_owned(),
                        before: before_name.map(str::to_owned),
                        after: None,
                        value: Some(value),
                        clone: None,
                        patch: Vec::new(),
                    });
                    manifest.pane_additions.extend(clones);
                }
            }
            continue;
        }
        remaining_edits.push(edit);
    }
    manifest.array_edits = remaining_edits;
    Ok(manifest)
}

/// Apply field patches, section additions and removals, and optional ordering.
pub fn apply_bflyt_patch_document(
    original: &Bflyt,
    manifest: &BflytPatchManifest,
) -> io::Result<Bflyt> {
    if manifest.schema_version != 1 {
        return Err(invalid(format!(
            "unsupported BFLYT patch schema version {}",
            manifest.schema_version
        )));
    }
    let mut value = json_value(original)?;
    for entry in &manifest.patch {
        if entry.path.is_empty() || entry.path == "/sections" {
            return Err(invalid(format!(
                "invalid BFLYT patch path {:?}",
                entry.path
            )));
        }
        let target = value
            .pointer_mut(&entry.path)
            .ok_or_else(|| invalid(format!("BFLYT patch path {:?} does not exist", entry.path)))?;
        *target = entry.value.clone();
    }
    let mut appends = manifest.append.iter().collect::<Vec<_>>();
    appends.sort_by_key(|entry| Reverse(entry.path.matches('/').count()));
    let mut appended_paths = HashSet::new();
    for entry in appends {
        if entry.path == "/sections"
            || !appended_paths.insert(entry.path.as_str())
            || manifest
                .array_edits
                .iter()
                .any(|edit| edit.path == entry.path)
            || manifest
                .child_section_order
                .iter()
                .any(|order| order.path == entry.path)
        {
            return Err(invalid(format!("invalid append path {:?}", entry.path)));
        }
        let array = value
            .pointer_mut(&entry.path)
            .and_then(Value::as_array_mut)
            .ok_or_else(|| invalid(format!("append path {:?} does not exist", entry.path)))?;
        array.extend(entry.values.iter().cloned());
    }
    let mut child_orders = manifest.child_section_order.iter().collect::<Vec<_>>();
    child_orders.sort_by_key(|entry| Reverse(entry.path.matches('/').count()));
    let mut ordered_paths = HashSet::new();
    for entry in child_orders {
        if !ordered_paths.insert(entry.path.as_str()) {
            return Err(invalid(format!(
                "duplicate child section order path {:?}",
                entry.path
            )));
        }
        if !entry.path.ends_with("/children") {
            return Err(invalid(format!(
                "invalid child section order path {:?}",
                entry.path
            )));
        }
        let children = value
            .pointer_mut(&entry.path)
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                invalid(format!(
                    "child section path {:?} does not exist",
                    entry.path
                ))
            })?;
        if entry.indices.len() != children.len()
            || entry.indices.iter().copied().collect::<HashSet<_>>().len() != children.len()
            || entry.indices.iter().any(|index| *index >= children.len())
        {
            return Err(invalid(format!(
                "invalid child section order at {:?}",
                entry.path
            )));
        }
        let mut slots = std::mem::take(children)
            .into_iter()
            .map(Some)
            .collect::<Vec<_>>();
        *children = entry
            .indices
            .iter()
            .map(|index| slots[*index].take().expect("validated child permutation"))
            .collect();
    }
    let mut array_edits = manifest.array_edits.iter().collect::<Vec<_>>();
    array_edits.sort_by_key(|entry| Reverse(entry.path.matches('/').count()));
    let mut edited_paths = HashSet::new();
    for entry in array_edits {
        if !edited_paths.insert(entry.path.as_str())
            || ordered_paths.contains(entry.path.as_str())
            || entry.path == "/sections"
        {
            return Err(invalid(format!("invalid array edit path {:?}", entry.path)));
        }
        if value.pointer(&entry.path).is_none()
            && let Some(parent_path) = entry.path.strip_suffix("/children")
        {
            let parent = value
                .pointer_mut(parent_path)
                .and_then(Value::as_object_mut)
                .ok_or_else(|| {
                    invalid(format!("array edit path {:?} does not exist", entry.path))
                })?;
            parent.insert("children".to_owned(), Value::Array(Vec::new()));
        }
        let array = value
            .pointer_mut(&entry.path)
            .and_then(Value::as_array_mut)
            .ok_or_else(|| invalid(format!("array edit path {:?} does not exist", entry.path)))?;
        let mut originals = std::mem::take(array)
            .into_iter()
            .map(Some)
            .collect::<Vec<_>>();
        for item in &entry.items {
            array.push(match item {
                ArrayItem::Original(index) => originals
                    .get_mut(*index)
                    .and_then(Option::take)
                    .ok_or_else(|| {
                        invalid(format!(
                            "invalid or duplicate array index {index} at {:?}",
                            entry.path
                        ))
                    })?,
                ArrayItem::Added { value } => value.clone(),
            });
        }
    }
    let old_sections = std::mem::take(
        value["sections"]
            .as_array_mut()
            .ok_or_else(|| invalid("BFLYT JSON sections must be an array"))?,
    );
    let old_count = old_sections.len();
    let mut removed = HashSet::new();
    for &index in &manifest.remove {
        if index >= old_count || !removed.insert(index) {
            return Err(invalid(format!(
                "invalid or duplicate section removal index {}",
                index
            )));
        }
    }
    let mut originals = old_sections.into_iter().map(Some).collect::<Vec<_>>();
    let mut upserts = manifest
        .upsert
        .iter()
        .map(|value| Some(value.clone()))
        .collect::<Vec<_>>();
    let final_count = old_count - removed.len() + upserts.len();
    let order = manifest.final_section_order.clone().unwrap_or_else(|| {
        (0..old_count)
            .filter(|index| !removed.contains(index))
            .map(|index| SectionSource::Original { index })
            .chain((0..upserts.len()).map(|index| SectionSource::Upsert { index }))
            .collect()
    });
    if order.len() != final_count {
        return Err(invalid(
            "final_section_order must name every final section exactly once",
        ));
    }
    let mut result = Vec::with_capacity(final_count);
    for source in &order {
        let section = match *source {
            SectionSource::Original { index } if !removed.contains(&index) => {
                originals.get_mut(index).and_then(Option::take)
            }
            SectionSource::Upsert { index } => upserts.get_mut(index).and_then(Option::take),
            _ => None,
        }
        .ok_or_else(|| invalid(format!("invalid or duplicate section source {source:?}")))?;
        result.push(section);
    }
    if originals
        .iter()
        .enumerate()
        .any(|(index, section)| !removed.contains(&index) && section.is_some())
        || upserts.iter().any(Option::is_some)
    {
        return Err(invalid("final_section_order omits a section"));
    }
    value["sections"] = Value::Array(result);
    for entry in &manifest.pane_additions {
        if entry.value.is_some() == entry.clone.is_some()
            || (entry.value.is_some() && !entry.patch.is_empty())
        {
            return Err(invalid("pane addition needs exactly one value or clone"));
        }
        let mut added = if let Some(source) = &entry.clone {
            let paths = pane_paths(&value, source);
            if paths.len() != 1 {
                return Err(invalid(format!(
                    "pane clone {source:?} is missing or ambiguous"
                )));
            }
            value
                .pointer(&paths[0])
                .expect("located pane clone")
                .clone()
        } else {
            entry.value.clone().expect("validated pane value")
        };
        for patch in &entry.patch {
            if patch.path.is_empty() {
                return Err(invalid("pane clone patch path must not be empty"));
            }
            let field = added.pointer_mut(&patch.path).ok_or_else(|| {
                invalid(format!(
                    "pane clone patch path {:?} does not exist",
                    patch.path
                ))
            })?;
            *field = patch.value.clone();
        }
        let Some(kind) = section_kind(&added) else {
            return Err(invalid("pane addition must contain one section"));
        };
        if !is_pane_kind(kind) || (entry.before.is_some() && entry.after.is_some()) {
            return Err(invalid("pane addition needs a pane and at most one anchor"));
        }
        let paths = pane_paths(&value, &entry.parent);
        if paths.len() != 1 {
            return Err(invalid(format!(
                "pane parent {:?} is missing or ambiguous",
                entry.parent
            )));
        }
        let parent = value.pointer_mut(&paths[0]).expect("located pane parent");
        let parent_kind = section_kind(parent)
            .expect("located pane section")
            .to_owned();
        let payload = parent[parent_kind.as_str()]
            .as_object_mut()
            .ok_or_else(|| invalid("pane parent has no payload"))?;
        let children = payload
            .entry("children")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| invalid("pane parent children must be an array"))?;
        let anchor = entry.before.as_ref().or(entry.after.as_ref());
        let index = if let Some(name) = anchor {
            let matches = children
                .iter()
                .enumerate()
                .filter(|(_, child)| section_name(child) == Some(name))
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            if matches.len() != 1 {
                return Err(invalid(format!(
                    "pane anchor {name:?} is missing or ambiguous"
                )));
            }
            matches[0] + usize::from(entry.after.is_some())
        } else {
            children.len()
        };
        children.insert(index, added);
    }
    let layout: Bflyt =
        serde_jsonc2::from_value(value.clone()).map_err(|error| invalid(error.to_string()))?;
    if !same_represented_value(&json_value(&layout)?, &value) {
        return Err(invalid(
            "BFLYT patch contains fields the layout cannot represent",
        ));
    }
    Ok(layout)
}

pub fn create_bflyt_patch(
    base: impl AsRef<Path>,
    modified: impl AsRef<Path>,
    destination: impl AsRef<Path>,
) -> io::Result<()> {
    let patch = create_bflyt_patch_document(
        &read_layout(base.as_ref())?,
        &read_layout(modified.as_ref())?,
    )?;
    let destination = destination.as_ref();
    fs::create_dir(destination)?;
    let result = serde_jsonc2::to_vec_pretty(&patch)
        .map_err(|error| invalid(error.to_string()))
        .and_then(|bytes| fs::write(destination.join(PATCH_FILE), bytes));
    if result.is_err() {
        let _ = fs::remove_file(destination.join(PATCH_FILE));
        let _ = fs::remove_dir(destination);
    }
    result
}

pub fn patch_bflyt_file(
    input: impl AsRef<Path>,
    patch_directory: impl AsRef<Path>,
    output: impl AsRef<Path>,
) -> io::Result<()> {
    let input_bytes = fs::read(input.as_ref())?;
    let original: Bflyt = Cursor::new(&input_bytes)
        .read_le()
        .map_err(|error| invalid(error.to_string()))?;
    let patch_path = patch_directory.as_ref().join(PATCH_FILE);
    let patch: BflytPatchManifest = serde_jsonc2::from_slice(&fs::read(&patch_path)?)
        .map_err(|error| invalid(format!("{}: {error}", patch_path.display())))?;
    if patch.is_empty() {
        if patch.schema_version != 1 {
            return Err(invalid(format!(
                "unsupported BFLYT patch schema version {}",
                patch.schema_version
            )));
        }
        return write_output(output.as_ref(), &input_bytes);
    }
    let layout = apply_bflyt_patch_document(&original, &patch)?;
    let mut writer = Cursor::new(Vec::new());
    writer
        .write_le(&layout)
        .map_err(|error| invalid(error.to_string()))?;
    write_output(output.as_ref(), &writer.into_inner())
}

fn write_output(output: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = AtomicWriteFile::options().open(output)?;
    file.write_all(bytes)?;
    file.commit()
}
