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
    #[serde(default)]
    pub page: usize,
    #[serde(default)]
    pub pages: usize,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Shelf {
    /// Most recently opened first: the top of the pile.
    pub volumes: Vec<Volume>,
}

impl Shelf {
    pub fn load() -> Shelf {
        std::fs::read(paths::shelf())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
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
