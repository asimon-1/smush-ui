use std::{
    fs,
    io::{self, Cursor, Write},
    path::Path,
};

use atomic_write_file::AtomicWriteFile;
use binrw::{BinReaderExt, BinWriterExt};
use json_patch::Patch;

use super::Bflyt;

const PATCH_FILE: &str = "bflyt-patch.json";

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn read_layout(path: &Path) -> io::Result<Bflyt> {
    let bytes = fs::read(path)?;
    Cursor::new(bytes)
        .read_le()
        .map_err(|error| invalid(format!("{}: {error}", path.display())))
}

fn json_value(layout: &Bflyt) -> io::Result<serde_json::Value> {
    serde_json::to_value(layout).map_err(|error| invalid(error.to_string()))
}

fn same_represented_value(left: &serde_json::Value, right: &serde_json::Value) -> bool {
    use serde_json::Value;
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

/// Create an RFC 6902 patch over the public BFLYT JSON model.
pub fn create_bflyt_patch_document(base: &Bflyt, modified: &Bflyt) -> io::Result<Patch> {
    Ok(json_patch::diff(&json_value(base)?, &json_value(modified)?))
}

/// Apply an RFC 6902 patch and validate the resulting BFLYT model.
pub fn apply_bflyt_patch_document(original: &Bflyt, patch: &Patch) -> io::Result<Bflyt> {
    let mut value = json_value(original)?;
    json_patch::patch(&mut value, patch).map_err(|error| invalid(error.to_string()))?;
    let layout: Bflyt =
        serde_json::from_value(value.clone()).map_err(|error| invalid(error.to_string()))?;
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
    let result = serde_json::to_vec_pretty(&patch)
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
    let patch: Patch = serde_json::from_slice(&fs::read(&patch_path)?)
        .map_err(|error| invalid(format!("{}: {error}", patch_path.display())))?;
    if patch.0.is_empty() {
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
