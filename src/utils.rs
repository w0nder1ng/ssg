use std::path::{Path, PathBuf};

pub const SOURCES: &[&str] = &["png", "jpg", "heic"];
pub const DESTS: &[&str] = &["avif", "webp", "jpg"];

pub(crate) fn all_files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    glob::glob(dir.join("**/*").to_str().unwrap())
        .unwrap()
        .filter_map(|f| f.ok().filter(|f| f.is_file()))
}

pub(crate) fn empty_dir(dir: &Path) {
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    for path in glob::glob_with(dir.join("**/*").to_str().unwrap(), options).unwrap() {
        let path = path.unwrap();
        let _ = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
    }
}

pub(crate) fn to_hex(bytes: impl AsRef<[u8]>) -> String {
    let table = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
    ];
    let bytes = bytes.as_ref();
    let mut out = String::with_capacity(2 * bytes.len());
    for b in bytes {
        out.push(table[(b >> 4) as usize]);
        out.push(table[(b & 0b1111) as usize]);
    }

    out
}

pub(crate) fn to_absolute(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if path.is_absolute() {
        path.into()
    } else {
        std::env::current_dir().unwrap().join(path)
    }
}
