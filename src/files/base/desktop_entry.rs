//! Reading a desktop file, and the words of its command: for the tools, the added formats and the
//! video player's command.

use crate::files::base::paths::uri_path;
use crate::support::format::{Piece, pieces};
use std::path::{Path, PathBuf};

/// Of a desktop file's Exec line or of the video player's command, without its quotes.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandWord {
    pub text: String,
    /// Any of the word was written in "quotes".
    is_quoted: bool,
}

impl CommandWord {
    /// Whether `code` (such as "f" for `%f`) in this word is filled in with a file: inside a word
    /// only when nothing of the word was quoted. A quoted word is often a shell script, as in `sh
    /// -c "exiftool %f"`, and a downloaded `x$(cmd).jpg` put into it would run `cmd`. The desktop
    /// entry specification does not allow a code inside a quoted word either. A quoted word that is
    /// only the code, `"%f"`, is still the file, as one argument.
    fn fills(&self, code: &str, file_codes: &[&str]) -> bool {
        file_codes.contains(&code) && (!self.is_quoted || self.text.strip_prefix('%') == Some(code))
    }
}

/// The desktop files in the folder `kind` ("tools" or "formats") of Glimt's folder in the user's
/// data folder and the system's, with their text.
pub fn desktop_files(kind: &str) -> Vec<(PathBuf, String)> {
    let home = crate::files::base::xdg::xdg_dir("XDG_DATA_HOME", ".local/share", "glimt");
    let system = system_data_dirs().into_iter().map(|d| d.join("glimt"));
    desktop_files_in(home.into_iter().chain(system), kind)
}

/// The first file of a name counts, so an earlier folder of `glimt_dirs` hides a later one.
fn desktop_files_in(
    glimt_dirs: impl Iterator<Item = PathBuf>,
    kind: &str,
) -> Vec<(PathBuf, String)> {
    let mut seen = std::collections::HashSet::new();
    glimt_dirs
        .map(|d| d.join(kind))
        .flat_map(|dir| std::fs::read_dir(&dir).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
        .filter(|p| seen.insert(p.file_name().map(|n| n.to_owned())))
        .filter_map(|p| {
            // Fed by survives_broken_desktop_files and survives_broken_format_files.
            let text = crate::files::base::read::read_system_file(&p).ok()?;
            Some((p, String::from_utf8(text).ok()?))
        })
        .collect()
}

/// From $XDG_DATA_DIRS. Tools, added formats and the MIME database are read from them after the
/// user's own.
pub(crate) fn system_data_dirs() -> Vec<PathBuf> {
    data_dirs_of(std::env::var("XDG_DATA_DIRS").ok())
}

/// The absolute folders of $XDG_DATA_DIRS. When it is not set or is empty, they are
/// /usr/local/share and /usr/share, as the XDG spec says.
fn data_dirs_of(value: Option<String>) -> Vec<PathBuf> {
    let value = value.filter(|v| !v.is_empty());
    let value = value.as_deref().unwrap_or("/usr/local/share:/usr/share");
    absolute_dirs(value).map(Path::to_path_buf).collect()
}

/// The XDG spec says to ignore a relative path. An empty entry ("/usr/share:") would otherwise be
/// the current folder, and a downloaded folder there could hold an added format that runs by
/// itself.
fn absolute_dirs(list: &str) -> impl Iterator<Item = &Path> {
    list.split(':').map(Path::new).filter(|d| d.is_absolute())
}

/// By key, of the first group (a tool's [Desktop Entry] or an added format's [Glimt Format],
/// whatever its header says). The groups after it, such as a tool's actions, are not read.
pub fn desktop_entry_values<'a>(text: &'a str) -> impl Fn(&str) -> Option<&'a str> + 'a {
    // Comments and blank lines may come before its header.
    let mut rest = text;
    while let Some(line) = rest.lines().next()
        && (line.trim().is_empty() || line.starts_with('#'))
    {
        rest = rest.split_once('\n').map_or("", |(_, r)| r);
    }
    let entry = rest.split("\n[").next().unwrap_or_default();
    move |key| {
        (entry.lines())
            .find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('='))
            .map(str::trim)
    }
}

/// Of a desktop file's Exec line or the video player's command: separated by spaces, "quoted" ones
/// may hold them.
pub fn command_words(exec: &str) -> Vec<CommandWord> {
    let new_word = || CommandWord {
        text: String::new(),
        is_quoted: false,
    };
    let (mut out, mut word, mut quoted, mut chars) =
        (Vec::new(), None::<CommandWord>, false, exec.chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_with(new_word).is_quoted = true;
            }
            '\\' if quoted => word.get_or_insert_with(new_word).text.extend(chars.next()),
            ' ' | '\t' if !quoted => out.extend(word.take()),
            c => word.get_or_insert_with(new_word).text.push(c),
        }
    }
    out.extend(word);
    out
}

/// Whether `word` holds one of `file_codes` that is filled in (`CommandWord::fills`), read from
/// left to right, so `%%f` holds none.
pub fn names_a_file(word: &CommandWord, file_codes: &[&str]) -> bool {
    pieces(&word.text, None).any(|p| matches!(p, Piece::Code(code) if word.fills(code, file_codes)))
}

/// Whether the command gives its program no file because each file code in it is inside a "quoted"
/// word, where it is not filled in (`CommandWord::fills`), as in `sh -c "convert %f ppm:-"`.
pub(crate) fn file_code_only_in_quotes(words: &[CommandWord], file_codes: &[&str]) -> bool {
    let not_filled = |w: &CommandWord| {
        pieces(&w.text, None).any(
            |p| matches!(p, Piece::Code(code) if file_codes.contains(&code) && !w.fills(code, file_codes)),
        )
    };
    words.iter().any(not_filled) && !words.iter().any(|w| names_a_file(w, file_codes))
}

pub(crate) fn file_uri(file: &Path) -> std::ffi::OsString {
    format!("file://{}", uri_path(file)).into()
}

/// %f is the file and %u its URI, also inside a word without quotes (`CommandWord::fills`), and
/// `%%` as a `%`, read from left to right. Another code stays as it is. Tools and added formats
/// both fill their words here.
pub fn filled_in(word: &CommandWord, file_codes: &[&str], file: &Path) -> std::ffi::OsString {
    let mut arg = std::ffi::OsString::new();
    for piece in pieces(&word.text, None) {
        match piece {
            Piece::Code("u") if word.fills("u", file_codes) => arg.push(file_uri(file)),
            Piece::Code(code) if word.fills(code, file_codes) => arg.push(file),
            Piece::Code(other) => arg.push(format!("%{other}")),
            Piece::Text(text) => arg.push(text),
        }
    }
    arg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::test_support::temp_dir;
    use std::fs;

    /// Risk: an added format or a tool gets no file, and the user is not told.
    #[test]
    fn a_file_code_only_in_quotes_is_found() {
        let only_in_quotes =
            |exec, codes| super::file_code_only_in_quotes(&super::command_words(exec), codes);
        let format = &["f"][..];
        assert!(only_in_quotes("sh -c \"convert %f ppm:-\"", format));
        assert!(only_in_quotes(
            "convert \"fits:%f[0]\" -depth 8 ppm:-",
            format
        ));
        assert!(!only_in_quotes(
            "sh -c \"convert \\\"$1\\\" ppm:-\" sh %f",
            format
        ));
        assert!(!only_in_quotes("convert \"%f\" ppm:-", format));
        assert!(!only_in_quotes("sh -c \"x %f\" sh %f", format));
        assert!(!only_in_quotes("convert x%f ppm:- \"%%f\"", format));
        let tool = &["f", "u", "F", "U"][..];
        assert!(only_in_quotes("sh -c \"exiftool %F\"", tool));
        assert!(!only_in_quotes("exiftool %F", tool));
        assert!(!only_in_quotes("gimp", tool));
    }

    #[test]
    fn reads_only_absolute_data_dirs() {
        let dirs: Vec<&Path> = absolute_dirs("/usr/share::glimt:/opt/x/").collect();
        assert_eq!(dirs, [Path::new("/usr/share"), Path::new("/opt/x/")]);
        assert_eq!(absolute_dirs("").count(), 0);
        // Not set and set but empty are both the spec's default.
        let default = [
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ];
        assert_eq!(data_dirs_of(None), default);
        assert_eq!(data_dirs_of(Some(String::new())), default);
        assert_eq!(
            data_dirs_of(Some("/opt/x".into())),
            [PathBuf::from("/opt/x")]
        );
    }

    /// The folders' old names, plugins and decoders, are not read.
    #[test]
    fn the_users_folder_hides_the_systems() {
        let dir = temp_dir();
        let (user, system) = (dir.join("user"), dir.join("system"));
        let write = |folder: &Path, name: &str, text: &str| {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join(name), text).unwrap();
        };
        write(&user.join("tools"), "both.desktop", "the user's");
        write(&system.join("tools"), "both.desktop", "the system's");
        write(&system.join("tools"), "system.desktop", "the system's only");
        write(&user.join("tools"), "notes.txt", "not a desktop file");
        write(&user.join("plugins"), "old.desktop", "in the old folder");
        write(
            &user.join("decoders"),
            "format.desktop",
            "in the old folder",
        );
        let mut found: Vec<(String, String)> =
            desktop_files_in([user.clone(), system.clone()].into_iter(), "tools")
                .into_iter()
                .map(|(path, text)| (path.strip_prefix(&dir).unwrap().display().to_string(), text))
                .collect();
        found.sort();
        let expected = [
            ("system/tools/system.desktop", "the system's only"),
            ("user/tools/both.desktop", "the user's"),
        ];
        assert_eq!(found, expected.map(|(p, t)| (p.to_owned(), t.to_owned())));
        assert!(desktop_files_in([user, system].into_iter(), "formats").is_empty());
    }

    #[test]
    fn a_word_keeps_whether_it_was_quoted() {
        let words = command_words(r#"sh -c "echo \"a b\" >> log" x %F"#);
        assert_eq!(
            words
                .iter()
                .map(|w| (w.text.as_str(), w.is_quoted))
                .collect::<Vec<_>>(),
            [
                ("sh", false),
                ("-c", false),
                ("echo \"a b\" >> log", true),
                ("x", false),
                ("%F", false)
            ]
        );
    }
}
