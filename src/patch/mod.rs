mod fs;
pub mod manifest;

use std::{
    collections::{HashMap, HashSet},
    fs as std_fs,
    io::{self, Cursor, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use binrw::{BinReaderExt, BinWriterExt};

use crate::common::{invalid_data, invalid_input, path_error};

use self::{
    fs::{
        manifest_directory, parse_json_document, read_json_document, read_source,
        safe_relative_path, source_directory,
    },
    manifest::{PatchEntry, PatchKind, PatchManifest, RemoveEntry, UpsertEntry, UpsertKind},
};
use crate::{
    bflan::Bflan,
    bflyt::{
        Bflyt,
        patch::{BflytPatchManifest, apply_bflyt_patch_document, create_bflyt_patch_document},
    },
    bntx::{
        Bntx, ChannelMode,
        fs::{PackOptions, UnpackOptions, unpack_to_directory},
        patch::{PatchSourceFormat, apply_bntx_patch, create_bntx_patch},
    },
    sarc::{
        SarcArchive,
        fs::{
            archive_name_to_path, named_entry_index, remove_named, upsert_named,
            write_archive_atomic,
        },
    },
};

#[derive(Clone, Copy, Debug, Default)]
pub struct PatchArcOptions;

#[derive(Clone, Copy, Debug, Default)]
pub struct CreateArcPatchOptions {
    pub expand_bflyt: bool,
    pub expand_bflan: bool,
    pub expand_bntx: bool,
}

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

pub fn create_arc_patch(
    base: impl AsRef<Path>,
    modified: impl AsRef<Path>,
    destination: impl AsRef<Path>,
) -> io::Result<()> {
    create_arc_patch_with_options(
        base,
        modified,
        destination,
        CreateArcPatchOptions::default(),
    )
}

pub fn create_arc_patch_with_options(
    base: impl AsRef<Path>,
    modified: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    options: CreateArcPatchOptions,
) -> io::Result<()> {
    let read_archive = |path: &Path| -> io::Result<SarcArchive> {
        let bytes =
            std_fs::read(path).map_err(|error| path_error("read SARC input", path, error))?;
        SarcArchive::from_bytes(&bytes)
            .map_err(|error| invalid_data(format!("{}: invalid SARC: {error}", path.display())))
    };
    let base = read_archive(base.as_ref())?;
    let modified = read_archive(modified.as_ref())?;
    if base.version != modified.version || base.padding != modified.padding {
        return Err(invalid_data(
            "SARC header differs; patch schema version 1 cannot represent it",
        ));
    }
    let old = named_entries(&base)?;
    let new = named_entries(&modified)?;
    if base
        .entries
        .iter()
        .filter(|entry| entry.name.is_none())
        .collect::<Vec<_>>()
        != modified
            .entries
            .iter()
            .filter(|entry| entry.name.is_none())
            .collect::<Vec<_>>()
    {
        return Err(invalid_data(
            "hash-only SARC entries differ; patch schema version 1 cannot represent them",
        ));
    }
    let destination = destination.as_ref();
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("patch destination {} already exists", destination.display()),
        ));
    }
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = destination
        .file_name()
        .ok_or_else(|| invalid_input("patch destination needs a directory name"))?
        .to_string_lossy();
    let staged = loop {
        let next = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".{name}.tmp-{}-{next}", std::process::id()));
        match std_fs::create_dir(&path) {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(path_error("create SARC patch directory", &path, error)),
        }
    };
    let result = (|| -> io::Result<()> {
        let mut manifest = PatchManifest {
            schema_version: 1,
            upsert: Vec::new(),
            patch: Vec::new(),
            remove: Vec::new(),
        };
        for (index, entry) in modified.entries.iter().enumerate() {
            let Some(name) = entry.name.as_deref() else {
                continue;
            };
            let previous = old.get(name).copied();
            if previous.is_some_and(|old| old.data == entry.data && old.hash == entry.hash) {
                continue;
            }
            if entry.hash != crate::sarc::SarcEntry::new(name, Vec::new()).hash {
                return Err(invalid_data(format!(
                    "SARC entry {name:?} has a hash the patch cannot reproduce"
                )));
            }
            if let Some(previous) = previous
                && options.expand_bflyt
                && let Some(source) = create_embedded_bflyt_patch(previous, entry, name, &staged)?
            {
                manifest.patch.push(PatchEntry {
                    archive_path: name.into(),
                    kind: PatchKind::Bflyt,
                    source,
                });
                continue;
            }
            if let Some(previous) = previous
                && let Some(source) = create_embedded_bntx_patch(
                    previous,
                    entry,
                    name,
                    &staged,
                    index,
                    options.expand_bntx,
                )?
            {
                manifest.patch.push(PatchEntry {
                    archive_path: name.into(),
                    kind: PatchKind::Bntx,
                    source,
                });
                continue;
            }
            let (kind, source) = create_upsert_source(entry, name, &staged, options)?;
            manifest.upsert.push(UpsertEntry {
                archive_path: name.into(),
                kind,
                source,
            });
        }
        for entry in &base.entries {
            if let Some(name) = &entry.name
                && !new.contains_key(name.as_str())
            {
                manifest.remove.push(RemoveEntry {
                    archive_path: name.clone(),
                });
            }
        }
        let mut json = serde_jsonc2::to_vec_pretty(&manifest)
            .map_err(|error| invalid_data(format!("serialize SARC patch manifest: {error}")))?;
        json.push(b'\n');
        std_fs::write(staged.join("patch.json"), json)?;
        std_fs::rename(&staged, destination)
    })();
    if result.is_err() {
        let _ = std_fs::remove_dir_all(&staged);
    }
    result
}

fn create_embedded_bflyt_patch(
    previous: &crate::sarc::SarcEntry,
    modified: &crate::sarc::SarcEntry,
    name: &str,
    staged: &Path,
) -> io::Result<Option<String>> {
    if !previous.data.starts_with(b"FLYT\xff\xfe\x14\x00")
        || !modified.data.starts_with(b"FLYT\xff\xfe\x14\x00")
    {
        return Ok(None);
    }
    let mut before_reader = Cursor::new(&previous.data);
    let mut after_reader = Cursor::new(&modified.data);
    let (Ok(before), Ok(after)) = (
        before_reader.read_le::<Bflyt>(),
        after_reader.read_le::<Bflyt>(),
    ) else {
        return Ok(None);
    };
    if before_reader.position() != previous.data.len() as u64
        || after_reader.position() != modified.data.len() as u64
    {
        return Ok(None);
    }
    let Ok(patch) = create_bflyt_patch_document(&before, &after) else {
        return Ok(None);
    };
    if !apply_bflyt_patch_document(&before, &patch).is_ok_and(|patched| {
        serde_jsonc2::to_value(patched).ok() == serde_jsonc2::to_value(&after).ok()
    }) {
        return Ok(None);
    }
    let source = format!("files/{name}");
    let json =
        serde_json::to_vec_pretty(&patch).map_err(|error| invalid_data(error.to_string()))?;
    write_generated_file(staged, &format!("{source}/bflyt-patch.json"), &json)?;
    Ok(Some(source))
}

fn create_embedded_bntx_patch(
    previous: &crate::sarc::SarcEntry,
    modified: &crate::sarc::SarcEntry,
    name: &str,
    staged: &Path,
    index: usize,
    expand_bntx: bool,
) -> io::Result<Option<String>> {
    let Ok(base) = Bntx::from_bytes(&previous.data) else {
        return Ok(None);
    };
    let Ok(after) = Bntx::from_bytes(&modified.data) else {
        return Ok(None);
    };
    let source = format!("files/{name}");
    let directory = staged.join(&source);
    std_fs::create_dir_all(directory.parent().unwrap())?;
    if directory.exists() {
        return Err(invalid_input(format!(
            "patch source {} already exists",
            directory.display()
        )));
    }
    let base_path = staged.join(format!(".base-{index:05}.bntx"));
    let modified_path = staged.join(format!(".modified-{index:05}.bntx"));
    std_fs::write(&base_path, &previous.data)?;
    std_fs::write(&modified_path, &modified.data)?;
    let generated = create_bntx_patch(
        &base_path,
        &modified_path,
        &directory,
        if expand_bntx {
            PatchSourceFormat::Png
        } else {
            PatchSourceFormat::Bin
        },
    );
    std_fs::remove_file(&base_path)?;
    std_fs::remove_file(&modified_path)?;
    if generated.is_ok()
        && apply_bntx_patch(&base, &directory).is_ok_and(|patched| {
            patched.to_bytes().is_ok()
                && if expand_bntx {
                    same_bntx_metadata(&patched, &after)
                } else {
                    patched == after
                }
        })
    {
        return Ok(Some(source));
    }
    if directory.exists() {
        std_fs::remove_dir_all(directory)?;
    }
    Ok(None)
}

fn same_bntx_metadata(left: &Bntx, right: &Bntx) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    for bntx in [&mut left, &mut right] {
        for texture in &mut bntx.textures {
            if crate::bntx::supports_image_format(texture.info.format) {
                texture.image_data.clear();
                texture.mip_offsets.clear();
            }
        }
    }
    left == right
}

fn create_upsert_source(
    entry: &crate::sarc::SarcEntry,
    name: &str,
    staged: &Path,
    options: CreateArcPatchOptions,
) -> io::Result<(UpsertKind, String)> {
    let data = entry.data.as_slice();
    let mut input = Cursor::new(data);
    if data.starts_with(b"FLYT\xff\xfe\x14\x00")
        && data.len() >= 20
        && u32::from_le_bytes([data[16], data[17], data[18], data[19]]) as usize
            <= (data.len() - 20) / 8
        && let Ok(layout) = input.read_le::<Bflyt>()
        && input.position() == data.len() as u64
        && let Ok(json) = serde_jsonc2::to_vec_pretty(&layout)
    {
        let rebuilt: Result<Bflyt, _> = serde_jsonc2::from_slice(&json);
        let mut output = Cursor::new(Vec::new());
        if rebuilt.is_ok_and(|layout| output.write_le(&layout).is_ok()) {
            let bytes = output.into_inner();
            let json_is_stable = options.expand_bflyt && {
                let mut reader = Cursor::new(&bytes);
                reader.read_le::<Bflyt>().ok().is_some_and(|rebuilt| {
                    reader.position() == bytes.len() as u64
                        && serde_jsonc2::to_vec_pretty(&rebuilt)
                            .is_ok_and(|rebuilt_json| rebuilt_json == json)
                })
            };
            if bytes == data || json_is_stable {
                let source = format!("files/{name}.json");
                write_generated_file(staged, &source, &json)?;
                return Ok((UpsertKind::BflytJson, source));
            }
        }
    }
    if let Ok(animation) = Bflan::from_bytes(data)
        && let Ok(json) = serde_jsonc2::to_vec_pretty(&animation)
    {
        let rebuilt: Result<Bflan, _> = serde_jsonc2::from_slice(&json);
        if rebuilt.is_ok_and(|animation| {
            animation.to_bytes().is_ok_and(|bytes| {
                bytes == data
                    || (options.expand_bflan
                        && Bflan::from_bytes(&bytes).is_ok_and(|reparsed| {
                            serde_jsonc2::to_vec_pretty(&reparsed)
                                .is_ok_and(|rebuilt_json| rebuilt_json == json)
                        }))
            })
        }) {
            let source = format!("files/{name}.json");
            write_generated_file(staged, &source, &json)?;
            return Ok((UpsertKind::BflanJson, source));
        }
    }
    if let Ok(bntx) = Bntx::from_bytes(data) {
        let source = format!("files/{name}");
        let directory = staged.join(&source);
        std_fs::create_dir_all(directory.parent().unwrap())?;
        if directory.exists() {
            return Err(invalid_input(format!(
                "patch source {} already exists",
                directory.display()
            )));
        }
        let created = if options.expand_bntx {
            crate::bntx::fs::unpack_png_sources_to_directory(&bntx, &directory)
        } else {
            unpack_to_directory(
                &bntx,
                &directory,
                UnpackOptions {
                    write_previews: false,
                    channel_mode: ChannelMode::Raw,
                },
            )
        };
        if created.is_ok()
            && crate::bntx::fs::read_bundle(
                &directory,
                PackOptions {
                    from_png: options.expand_bntx,
                },
            )
            .is_ok_and(|bundle| {
                if options.expand_bntx {
                    same_bntx_metadata(&bundle, &bntx) && bundle.to_bytes().is_ok()
                } else {
                    bundle.to_bytes().is_ok_and(|bytes| bytes == data)
                }
            })
        {
            return Ok((
                if options.expand_bntx {
                    UpsertKind::BntxPngBundle
                } else {
                    UpsertKind::BntxBundle
                },
                source,
            ));
        }
        if directory.exists() {
            std_fs::remove_dir_all(directory)?;
        }
    }
    let source = format!("files/{name}");
    write_generated_file(staged, &source, data)?;
    Ok((UpsertKind::File, source))
}

fn write_generated_file(staged: &Path, source: &str, bytes: &[u8]) -> io::Result<()> {
    let path = staged.join(source);
    std_fs::create_dir_all(path.parent().unwrap())?;
    let mut file = std_fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| path_error("create SARC patch source", &path, error))?;
    file.write_all(bytes)
        .map_err(|error| path_error("write SARC patch source", &path, error))
}

fn named_entries(archive: &SarcArchive) -> io::Result<HashMap<&str, &crate::sarc::SarcEntry>> {
    let mut named = HashMap::new();
    for entry in &archive.entries {
        if let Some(name) = &entry.name {
            archive_name_to_path(name)?;
            if named.insert(name.as_str(), entry).is_some() {
                return Err(invalid_data(format!(
                    "duplicate named SARC entries {name:?}"
                )));
            }
        }
    }
    Ok(named)
}

pub fn patch_archive(
    input: impl AsRef<Path>,
    manifest_path: impl AsRef<Path>,
    output: impl AsRef<Path>,
    _options: PatchArcOptions,
) -> io::Result<()> {
    let input = input.as_ref();
    let manifest_path = manifest_path.as_ref();
    let output = output.as_ref();
    let bytes =
        std::fs::read(input).map_err(|error| path_error("read SARC input", input, error))?;
    let original = SarcArchive::from_bytes(&bytes)
        .map_err(|error| invalid_data(format!("{}: invalid SARC: {error}", input.display())))?;
    let manifest: PatchManifest = read_json_document(manifest_path)?;
    if manifest.schema_version != 1 {
        return Err(invalid_data(format!(
            "{}: unsupported SARC patch schema version {}",
            manifest_path.display(),
            manifest.schema_version
        )));
    }
    let root = manifest_directory(manifest_path)?;
    let mut targets = HashSet::new();
    for (index, entry) in manifest.upsert.iter().enumerate() {
        let context = format!(
            "{} upsert[{index}] {:?}",
            manifest_path.display(),
            entry.archive_path
        );
        validate_target(&entry.archive_path, &context, &mut targets)?;
        named_entry_index(&original, &entry.archive_path)
            .map_err(|error| invalid_data(format!("{context}: {error}")))?;
        safe_relative_path(&entry.source)
            .map_err(|error| invalid_input(format!("{context}: {error}")))?;
    }
    for (index, entry) in manifest.patch.iter().enumerate() {
        let context = format!(
            "{} patch[{index}] {:?}",
            manifest_path.display(),
            entry.archive_path
        );
        validate_target(&entry.archive_path, &context, &mut targets)?;
        safe_relative_path(&entry.source)
            .map_err(|error| invalid_input(format!("{context}: {error}")))?;
        require_original(&original, &entry.archive_path, &context)?;
    }
    for (index, entry) in manifest.remove.iter().enumerate() {
        let context = format!(
            "{} remove[{index}] {:?}",
            manifest_path.display(),
            entry.archive_path
        );
        validate_target(&entry.archive_path, &context, &mut targets)?;
        require_original(&original, &entry.archive_path, &context)?;
    }
    let additions = manifest
        .upsert
        .iter()
        .filter(|entry| {
            !original
                .entries
                .iter()
                .any(|existing| existing.name.as_deref() == Some(entry.archive_path.as_str()))
        })
        .count();
    let final_count = original
        .entries
        .len()
        .checked_add(additions)
        .and_then(|count| count.checked_sub(manifest.remove.len()))
        .ok_or_else(|| invalid_input("SARC patch entry count overflow"))?;
    if final_count > 0x3fff {
        return Err(invalid_input("SARC patch result exceeds 0x3fff entries"));
    }
    let mut prepared_upserts = Vec::with_capacity(manifest.upsert.len());
    for (index, entry) in manifest.upsert.iter().enumerate() {
        let context = format!(
            "{} upsert[{index}] {:?}",
            manifest_path.display(),
            entry.archive_path
        );
        let data = match entry.kind {
            UpsertKind::File => read_source(&root, &entry.source, &context)?,
            UpsertKind::BflytJson => {
                let path = root.join(safe_relative_path(&entry.source)?);
                let source = read_source(&root, &entry.source, &context)?;
                let layout: Bflyt = parse_json_document(&path, &source)
                    .map_err(|error| invalid_data(format!("{context}: {error}")))?;
                let mut writer = Cursor::new(Vec::new());
                writer.write_le(&layout).map_err(|error| {
                    invalid_data(format!(
                        "{context} source {}: failed to serialize BFLYT: {error}",
                        path.display()
                    ))
                })?;
                writer.into_inner()
            }
            UpsertKind::BflanJson => {
                let path = root.join(safe_relative_path(&entry.source)?);
                let source = read_source(&root, &entry.source, &context)?;
                let animation: Bflan = parse_json_document(&path, &source)
                    .map_err(|error| invalid_data(format!("{context}: {error}")))?;
                animation.to_bytes().map_err(|error| {
                    invalid_data(format!(
                        "{context} source {}: failed to serialize BFLAN: {error}",
                        path.display()
                    ))
                })?
            }
            UpsertKind::BntxBundle | UpsertKind::BntxPngBundle => {
                let directory = source_directory(&root, &entry.source, &context)?;
                let bntx = crate::bntx::fs::read_bundle(
                    &directory,
                    PackOptions {
                        from_png: matches!(entry.kind, UpsertKind::BntxPngBundle),
                    },
                )
                .map_err(|error| io::Error::new(error.kind(), format!("{context}: {error}")))?;
                bntx.to_bytes().map_err(|error| {
                    invalid_data(format!(
                        "{context}: failed to serialize BNTX bundle: {error}"
                    ))
                })?
            }
        };
        prepared_upserts.push((entry.archive_path.clone(), data));
    }
    let mut prepared_patches = Vec::with_capacity(manifest.patch.len());
    for (index, entry) in manifest.patch.iter().enumerate() {
        let context = format!(
            "{} patch[{index}] {:?}",
            manifest_path.display(),
            entry.archive_path
        );
        let directory = source_directory(&root, &entry.source, &context)?;
        let original_index =
            named_entry_index(&original, &entry.archive_path)?.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{context}: archive entry does not exist"),
                )
            })?;
        let original_data = &original.entries[original_index].data;
        let data = match entry.kind {
            PatchKind::Bntx => {
                let bntx = Bntx::from_bytes(original_data)
                    .map_err(|error| invalid_data(format!("{context}: invalid BNTX: {error}")))?;
                let patched = apply_bntx_patch(&bntx, &directory)
                    .map_err(|error| io::Error::new(error.kind(), format!("{context}: {error}")))?;
                patched.to_bytes().map_err(|error| {
                    invalid_data(format!(
                        "{context}: failed to serialize patched BNTX: {error}"
                    ))
                })?
            }
            PatchKind::Bflyt => {
                let layout: Bflyt = Cursor::new(original_data)
                    .read_le()
                    .map_err(|error| invalid_data(format!("{context}: invalid BFLYT: {error}")))?;
                let path = directory.join("bflyt-patch.json");
                let source = format!("{}/bflyt-patch.json", entry.source);
                let patch: BflytPatchManifest =
                    serde_jsonc2::from_slice(&read_source(&root, &source, &context)?)
                        .map_err(|error| invalid_data(format!("{}: {error}", path.display())))?;
                if patch.schema_version != 1 {
                    return Err(invalid_data(format!(
                        "{}: unsupported BFLYT patch schema version {}",
                        path.display(),
                        patch.schema_version
                    )));
                }
                if patch.is_empty() {
                    original_data.clone()
                } else {
                    let result = apply_bflyt_patch_document(&layout, &patch)?;
                    let mut writer = Cursor::new(Vec::new());
                    writer.write_le(&result).map_err(|error| {
                        invalid_data(format!("{context}: failed to serialize BFLYT: {error}"))
                    })?;
                    writer.into_inner()
                }
            }
        };
        prepared_patches.push((entry.archive_path.clone(), data));
    }
    let mut result = original.clone();
    for (name, data) in prepared_upserts.into_iter().chain(prepared_patches) {
        upsert_named(&mut result, name, data)?;
    }
    for entry in &manifest.remove {
        remove_named(&mut result, &entry.archive_path)?;
    }
    write_archive_atomic(&result, output)
}

fn validate_target<'a>(
    name: &'a str,
    context: &str,
    targets: &mut HashSet<&'a str>,
) -> io::Result<()> {
    archive_name_to_path(name).map_err(|error| invalid_input(format!("{context}: {error}")))?;
    if !targets.insert(name) {
        return Err(invalid_input(format!(
            "{context}: duplicate archive target"
        )));
    }
    Ok(())
}

fn require_original(archive: &SarcArchive, name: &str, context: &str) -> io::Result<()> {
    let index = named_entry_index(archive, name)
        .map_err(|error| invalid_data(format!("{context}: {error}")))?;
    if index.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{context}: archive entry does not exist"),
        ));
    }
    Ok(())
}
