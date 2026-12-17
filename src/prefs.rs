use crate::paths;
use serde::{Deserialize, Serialize};

/// How you like to read. Kept between sittings.
#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct Prefs {
    /// Light type on a dark page.
    pub night: bool,
    /// A clear line between paragraphs, in place of the indent.
    pub loose: bool,
    /// One page at a time, however wide the screen.
    pub single: bool,
}

/// Counts this sitting, and says how many there have been.
pub fn visit() -> u64 {
    let path = paths::visits();
    let before = std::fs::read_to_string(&path).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
    let now = before.saturating_add(1);
    let _ = paths::write_atomic(&path, now.to_string().as_bytes());
    now
}

impl Prefs {
    pub fn load() -> Prefs {
        std::fs::read(paths::prefs())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = paths::write_atomic(&paths::prefs(), &json);
        }
    }
}
