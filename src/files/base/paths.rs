//! The forms of a path that Glimt compares folders by and gives other programs.

use std::path::{Path, PathBuf};

/// The form Glimt keeps and compares folders by: the real path, as other programs (the trash,
/// `--remote select`'s client) record it too. A folder that is not there gets the real path of the
/// deepest folder above it that is, with the rest as written.
// It waits for the disk, so it is called only from background threads. The window-thread check in
// source_rules refuses it there.
pub fn real_dir(dir: &Path) -> PathBuf {
    let Ok(dir) = std::path::absolute(dir) else {
        return dir.to_path_buf();
    };
    // Made absolute only, a folder renamed under a link (/home on /var/home) would keep the link's
    // name, and be another folder to a collection's entry.
    for above in dir.ancestors() {
        if let Ok(real) = std::fs::canonicalize(above) {
            let rest = dir.strip_prefix(above).unwrap_or(Path::new(""));
            return match rest.as_os_str().is_empty() {
                true => real,
                false => real.join(rest),
            };
        }
    }
    dir
}

/// Percent-encoded as GLib's g_filename_to_uri does, so the cache names match other programs'. The
/// bytes left as they are are those of GLib's `acceptable` table that are safe in a path.
pub(crate) fn uri_path(path: &Path) -> String {
    path.as_os_str()
        .as_encoded_bytes()
        .iter()
        .map(|&b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => (b as char).to_string(),
            b'-' | b'_' | b'.' | b'~' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' => {
                (b as char).to_string()
            }
            b'+' | b',' | b'=' | b':' | b'@' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// Every printable ASCII byte, so the thumbnail's name is the one GNOME and KDE give the same
    /// file.
    #[test]
    fn escapes_a_path_as_glib_does() {
        let printable: String = (b' '..=b'~').map(char::from).collect();
        assert_eq!(
            super::uri_path(Path::new(&format!("/{printable}"))),
            "/%20!%22%23$%25&'()*+,-./0123456789:%3B%3C=%3E%3F@ABCDEFGHIJKLMNOPQRSTUVWXYZ\
             %5B%5C%5D%5E_%60abcdefghijklmnopqrstuvwxyz%7B%7C%7D~"
        );
        assert_eq!(super::uri_path(Path::new("/a\u{7f}\té")), "/a%7F%09%C3%A9");
    }
}
