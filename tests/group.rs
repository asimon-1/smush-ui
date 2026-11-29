use std::io::Cursor;

use binrw::{BinReaderExt, BinWriterExt};
use smush_ui::bflyt::{Bflyt, sections::Group};

#[test]
fn round_trips_fixed_width_group_names() {
    let group = Group::new("root".to_owned(), vec!["child".to_owned()]);
    let mut output = Cursor::new(Vec::new());
    output.write_be(&group).expect("group should write");
    let bytes = output.into_inner();

    assert_eq!(&bytes[..4], b"grp1");
    assert_eq!(u16::from_be_bytes(bytes[0x2a..0x2c].try_into().unwrap()), 1);
    assert_eq!(bytes.len(), 0x44);

    let parsed: Group = Cursor::new(bytes).read_be().expect("group should parse");
    assert_eq!(parsed.name, "root");
    assert_eq!(parsed.members[0], "child");

    let json = serde_jsonc2::to_string(&parsed).expect("group should serialize to JSON");
    assert!(json.contains("\"members\":[\"child\"]"));
    let without_members: Group =
        serde_jsonc2::from_str(r#"{"name":"root"}"#).expect("members should default to empty");
    assert!(without_members.members.is_empty());
}

#[test]
fn reads_version_nine_group_members_and_preserves_bytes() {
    let members = ["set_main_00", "set_main_01", "set_main_02"];
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"grp1");
    bytes.extend_from_slice(&(0x2c_u32 + 24 * members.len() as u32).to_le_bytes());
    let mut name = [0; 34];
    name[.."selector_menu".len()].copy_from_slice(b"selector_menu");
    bytes.extend_from_slice(&name);
    bytes.extend_from_slice(&(members.len() as u16).to_le_bytes());
    for member in members {
        let mut name = [0; 24];
        name[..member.len()].copy_from_slice(member.as_bytes());
        bytes.extend_from_slice(&name);
    }

    let group: Group = Cursor::new(&bytes).read_le().expect("group should parse");
    assert_eq!(group.name, "selector_menu");
    assert_eq!(group.members, members);

    let mut output = Cursor::new(Vec::new());
    output.write_le(&group).expect("group should write");
    assert_eq!(output.into_inner(), bytes);

    let mut layout = b"FLYT\xff\xfe\x14\x00\x00\x00\x00\x09".to_vec();
    layout.extend_from_slice(&(0x14_u32 + bytes.len() as u32).to_le_bytes());
    layout.extend_from_slice(&1_u32.to_le_bytes());
    layout.extend_from_slice(&bytes);
    let parsed: Bflyt = Cursor::new(&layout).read_le().expect("layout should parse");
    let json = serde_jsonc2::to_string(&parsed).expect("layout should serialize");
    let rebuilt: Bflyt = serde_jsonc2::from_str(&json).expect("layout should deserialize");
    let mut output = Cursor::new(Vec::new());
    output.write_le(&rebuilt).expect("layout should write");
    assert_eq!(output.into_inner(), layout);
}

#[test]
fn rejects_group_size_that_disagrees_with_member_count() {
    let mut bytes = vec![0; 0x2c];
    bytes[..4].copy_from_slice(b"grp1");
    bytes[4..8].copy_from_slice(&0x2d_u32.to_le_bytes());
    bytes[8..13].copy_from_slice(b"root\0");

    assert!(Cursor::new(bytes).read_le::<Group>().is_err());
}

#[test]
fn rejects_member_count_that_exceeds_u16() {
    let group = Group::new("root".to_owned(), vec!["pane".to_owned(); 65536]);
    assert!(Cursor::new(Vec::new()).write_le(&group).is_err());
}
