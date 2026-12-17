use std::io;
use std::path::{Path, PathBuf};

/// Where leaf keeps what it has been given: the catalog, the books, your place in them.
pub fn home() -> PathBuf {
    let p = match std::env::var_os("LEAF_HOME") {
        Some(p) => PathBuf::from(p),
        None => dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("leaf"),
    };
    let _ = std::fs::create_dir_all(p.join("books"));
    p
}

pub fn books() -> PathBuf {
    home().join("books")
}

pub fn catalog() -> PathBuf {
    home().join("catalog.tsv")
}

pub fn shelf() -> PathBuf {
    home().join("shelf.json")
}

pub fn prefs() -> PathBuf {
    home().join("prefs.json")
}

pub fn visits() -> PathBuf {
    home().join("visits")
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}
