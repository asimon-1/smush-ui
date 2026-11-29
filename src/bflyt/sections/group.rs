use binrw::binrw;
use serde::{Deserialize, Serialize};

use super::common::{fixed_string_to_string, string_to_fixed_string};

#[derive(Serialize, Deserialize)]
#[binrw]
#[brw(magic = b"grp1")]
pub struct Group {
    #[serde(skip)]
    #[bw(map = |_: &u32| 0x2c + 24 * members.len() as u32)]
    size: u32,
    /// Older BFLYT versions may use a shorter 24-byte header.
    #[br(try_map = fixed_string_to_string::<34>)]
    #[bw(try_map = string_to_fixed_string::<34>)]
    pub name: String,
    #[br(assert(size == 0x2c + 24 * u32::from(child_count)))]
    #[bw(try_map = |_: &u16| u16::try_from(members.len()))]
    #[serde(skip)]
    child_count: u16,
    #[br(count = child_count, try_map = |members: Vec<[u8; 24]>| members.into_iter().map(fixed_string_to_string::<24>).collect::<Result<Vec<_>, _>>())]
    #[bw(try_map = |members: &Vec<String>| members.iter().map(string_to_fixed_string::<24>).collect::<Result<Vec<_>, _>>())]
    /// Pane names belonging to this group; distinct from nested subgroup `children` in JSON.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
}

impl Group {
    pub fn new(name: String, members: Vec<String>) -> Self {
        Self {
            size: 0,
            name,
            child_count: 0,
            members,
        }
    }
}
