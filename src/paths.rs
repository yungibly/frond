use std::io;
use std::path::{Path, PathBuf};

/// Where frond keeps what it has been given: the catalog, the books, your place in them.
pub fn home() -> PathBuf {
    #[cfg(test)]
    if let Some(p) = tests::HOME.with_borrow(|h| h.clone()) {
        return p;
    }
    let p = match std::env::var_os("FROND_HOME") {
        Some(p) => PathBuf::from(p),
        None => house(&dirs::data_dir().unwrap_or_else(|| PathBuf::from("."))),
    };
    let _ = std::fs::create_dir_all(p.join("books"));
    p
}

/// The folder of frond's own among everybody's data. frond was called leaf
/// once, and kept its things under that name, so the first time they are
/// brought along. If they won't be moved, they are used where they are.
fn house(data: &Path) -> PathBuf {
    let (old, new) = (data.join("leaf"), data.join("frond"));
    if !new.exists() && old.join("books").is_dir() && std::fs::rename(&old, &new).is_err() && !new.exists() {
        return old;
    }
    new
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

pub fn day() -> PathBuf {
    home().join("day")
}

pub fn lines() -> PathBuf {
    home().join("lines.json")
}

/// Reads something kept as json. A file that cannot be made sense of is
/// put to one side, so that nothing written afterwards takes its place.
pub fn read_kept<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = std::fs::read(path) else { return T::default() };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let aside = (0..100).map(|n| path.with_extension(format!("unread-{n}"))).find(|p| !p.exists());
        if let Some(aside) = aside {
            let _ = std::fs::rename(path, aside);
        }
        T::default()
    })
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    thread_local! {
        /// A place of its own for a test that needs a whole house.
        pub static HOME: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    pub fn move_in(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("frond-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("books")).unwrap();
        HOME.set(Some(dir.clone()));
        dir
    }

    #[test]
    fn a_file_that_cannot_be_read_is_put_aside_and_not_written_over() {
        let dir = std::env::temp_dir().join(format!("frond-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lines.json");
        assert!(read_kept::<Vec<u32>>(&path).is_empty());
        write_atomic(&path, b"[1, 2]").unwrap();
        assert_eq!(read_kept::<Vec<u32>>(&path), [1, 2]);
        write_atomic(&path, b"[1, 2,]").unwrap();
        assert!(read_kept::<Vec<u32>>(&path).is_empty());
        assert_eq!(std::fs::read(dir.join("lines.unread-0")).unwrap(), b"[1, 2,]");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_was_kept_under_the_old_name_comes_along() {
        let data = std::env::temp_dir().join(format!("frond-house-{}", std::process::id()));
        // Nothing there yet, and somebody else's folder is left alone.
        std::fs::create_dir_all(data.join("leaf")).unwrap();
        assert_eq!(house(&data), data.join("frond"));
        assert!(data.join("leaf").exists());
        std::fs::create_dir_all(data.join("leaf/books")).unwrap();
        std::fs::write(data.join("leaf/shelf.json"), "a shelf").unwrap();
        assert_eq!(house(&data), data.join("frond"));
        assert_eq!(std::fs::read_to_string(data.join("frond/shelf.json")).unwrap(), "a shelf");
        assert!(!data.join("leaf").exists());
        // Once is enough: what is in the new place is never replaced.
        std::fs::create_dir_all(data.join("leaf/books")).unwrap();
        assert_eq!(house(&data), data.join("frond"));
        assert!(data.join("leaf").exists() && data.join("frond/shelf.json").exists());
        let _ = std::fs::remove_dir_all(data);
    }
}
