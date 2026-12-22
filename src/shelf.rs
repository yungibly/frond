use crate::paths;
use serde::{Deserialize, Serialize};

/// A book you sent for, and where you left off in it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Volume {
    pub id: u32,
    pub title: String,
    pub author: String,
    pub file: String,
    #[serde(default)]
    pub block: u32,
    #[serde(default)]
    pub line: u32,
    /// How many letters of the block come before the place. Lines fall
    /// differently in another window, and letters do not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u32>,
    #[serde(default)]
    pub page: usize,
    #[serde(default)]
    pub pages: usize,
    /// The address it came from, when that was not the library.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// The words at the place where you left off, for the first screen to
    /// show. Before you have begun, the words it begins with.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
}

impl Volume {
    /// True for a page kept from the web, not a book from the library.
    pub fn is_page(&self) -> bool {
        !self.from.is_empty()
    }
}

/// The number a page goes by on the shelf. Books from the library keep
/// the low numbers, so pages take theirs from the top half.
pub fn number(url: &str) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for b in url.bytes() {
        h = (h ^ b as u32).wrapping_mul(16_777_619);
    }
    h | 0x8000_0000
}

#[derive(Serialize, Deserialize, Default)]
pub struct Shelf {
    /// Most recently opened first: the top of the pile.
    pub volumes: Vec<Volume>,
}

impl Shelf {
    pub fn load() -> Shelf {
        paths::read_kept(&paths::shelf())
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = paths::write_atomic(&paths::shelf(), &json);
        }
    }

    pub fn find(&self, id: u32) -> Option<usize> {
        self.volumes.iter().position(|v| v.id == id)
    }
}
