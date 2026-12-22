use crate::days::Date;
use crate::paths;
use serde::{Deserialize, Serialize};

/// A sentence somebody thought worth keeping, and where it stands.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Kept {
    pub words: String,
    pub book: u32,
    /// Which block of the book they stand in, since a few words may be
    /// said more than once.
    #[serde(default)]
    pub block: Option<u32>,
    pub title: String,
    pub author: String,
    /// The day it was kept: year, month and day.
    pub on: String,
}

impl Kept {
    /// Whose it is and when it was kept, with as much of that as there is
    /// room for.
    pub fn told(&self, room: usize) -> String {
        let when = match Date::read(&self.on) {
            Some(d) if d == Date::today() => " You kept this today.".to_string(),
            Some(d) => format!(" You kept this on {} {}.", d.name(), d.year),
            None => String::new(),
        };
        let who = if self.author.is_empty() { &self.title } else { &self.author };
        let of = if self.author.is_empty() { String::new() } else { format!(", {}", self.title) };
        let whole = [format!("{who}{of}.{when}"), format!("{who}{of}."), format!("{who}.{when}"), format!("{who}.")];
        let fits = |s: &&String| crate::paint::width(s) <= room;
        whole.iter().find(fits).unwrap_or(&whole[3]).clone()
    }
}

/// The lines kept so far, newest first. They are a plain file of words,
/// for anyone who wants to take them elsewhere.
pub fn load() -> Vec<Kept> {
    paths::read_kept(&paths::lines())
}

/// Changes the lines kept, starting from the file as it is now: frond may
/// be open in another window, keeping lines of its own.
pub fn change(how: impl FnOnce(&mut Vec<Kept>)) -> Vec<Kept> {
    let mut lines = load();
    how(&mut lines);
    if let Ok(json) = serde_json::to_vec_pretty(&lines) {
        let _ = paths::write_atomic(&paths::lines(), &json);
    }
    lines
}
