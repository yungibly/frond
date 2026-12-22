use crate::paths;
use serde::{Deserialize, Serialize};

/// A book you sent for, and where you left off in it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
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
    /// The books as they were when the file was last read or written.
    #[serde(skip)]
    was: Vec<Volume>,
}

impl Shelf {
    pub fn load() -> Shelf {
        let mut shelf: Shelf = paths::read_kept(&paths::shelf());
        shelf.was = shelf.volumes.clone();
        shelf
    }

    /// Writes the shelf down. frond may be open in another window, and
    /// what was done there is kept too.
    pub fn save(&mut self) {
        let volumes = self.beside(Shelf::load().volumes);
        if let Ok(json) = serde_json::to_vec_pretty(&Shelf { volumes, was: Vec::new() }) {
            let _ = paths::write_atomic(&paths::shelf(), &json);
        }
        self.was = self.volumes.clone();
    }

    /// The books here and the books in the file as one shelf. Of a book
    /// that has not been touched here, the file knows better. One that is
    /// only in the file was put there from another window, unless it was
    /// taken off the shelf in this one.
    fn beside(&self, there: Vec<Volume>) -> Vec<Volume> {
        let same = |v: &&Volume| self.was.iter().any(|w| w == *v);
        let mut all: Vec<Volume> = self
            .volumes
            .iter()
            .map(|v| Some(v).filter(same).and_then(|v| there.iter().find(|t| t.id == v.id)).unwrap_or(v).clone())
            .collect();
        let new = |t: &Volume| !self.volumes.iter().chain(&self.was).any(|v| v.id == t.id);
        all.extend(there.iter().filter(|t| new(t)).cloned());
        all
    }

    pub fn find(&self, id: u32) -> Option<usize> {
        self.volumes.iter().position(|v| v.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(id: u32, page: usize) -> Volume {
        serde_json::from_value(serde_json::json!({"id": id, "title": "", "author": "", "file": "", "page": page})).unwrap()
    }

    #[test]
    fn two_windows_share_a_shelf() {
        let was = vec![at(1, 10), at(2, 20), at(3, 30)];
        // Here the first was read on in and the third was taken away. In
        // the other window the second was read on in and a fourth came.
        let here = Shelf { volumes: vec![at(1, 11), at(2, 20)], was };
        let there = vec![at(4, 0), at(1, 10), at(2, 25), at(3, 30)];
        assert_eq!(here.beside(there), [at(1, 11), at(2, 25), at(4, 0)]);
        // A file that has gone missing takes nothing with it.
        assert_eq!(here.beside(Vec::new()), [at(1, 11), at(2, 20)]);
    }
}
