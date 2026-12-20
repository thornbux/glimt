//! Tools, as Geeqie's plugins: programs in desktop files (`*.desktop`), in the Edit → Tools menu,
//! run on the selected files. They are read from `glimt/tools` in the XDG data folders
//! (`~/.local/share/glimt/tools` first).
//! Geeqie's own plugins are not read: many of them ask a running Geeqie for things with
//! `geeqie --remote`. The desktop files of added formats are read with the same `desktop_files`
//! and `desktop_entry_values`.

use crate::support::format::ShownText;
use crate::support::format::{Piece, escaped_name, pieces};
use crate::support::threads::lock_even_if_poisoned;
use crate::support::threads::{self, Busy, Unwaited};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The field codes of a tool's `Exec` that stand for one file, without their `%`.
const TOOL_FILE_CODES: [&str; 2] = ["f", "u"];

/// The tools running, by name and process ID, for Stop in Edit → Tools: one may be an
/// editor that stays open for hours, or a script that never ends.
pub type RunningTools = std::sync::Arc<std::sync::Mutex<Vec<(String, u32)>>>;

/// The tools installed, read once in the background as the window opens, because their folders
/// are in the home folder. Tools added later show after a restart.
pub(crate) struct InstalledTools {
    tools: Vec<Tool>,
    answer: crate::support::threads::Receiving<Vec<Tool>>,
}

impl InstalledTools {
    /// Starts to read the tools in the background.
    pub(crate) fn new(ctx: &eframe::egui::Context) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        // The tools are read as the window opens, and shown in the menu when they come.
        threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
            let _ = tx.send(find());
            ctx.request_repaint();
        });
        InstalledTools {
            tools: Vec::new(),
            answer: crate::support::threads::Receiving::of(rx),
        }
    }

    /// Returns the tools, sorted by name, or none before they are read.
    pub(crate) fn listed(&mut self) -> &[Tool] {
        if let crate::support::threads::Took::Answer(tools) = self.answer.take() {
            self.tools = tools;
        }
        &self.tools
    }
}

#[derive(Clone)]
pub struct Tool {
    pub name: String,
    /// The command line, with %f, %F, %u or %U for the files.
    exec: String,
    /// The folder of the desktop file: a program there is found without being on the PATH.
    dir: PathBuf,
    /// The MIME types of the files it takes, from the desktop file's MimeType=, such as
    /// image/x-canon-cr2 or image/*. When the list is empty, the tool takes every file.
    types: Vec<String>,
}

impl Tool {
    /// Returns a tool named `name` that takes every file, for a test.
    #[cfg(test)]
    pub(crate) fn in_a_test(name: &str) -> Tool {
        Tool {
            name: name.to_owned(),
            exec: "true %F".to_owned(),
            dir: PathBuf::from("/"),
            types: Vec::new(),
        }
    }

    /// Returns the tool's name, from its desktop file, as the menu shows it: on one line.
    pub fn shown_name(&self) -> crate::support::format::ShownText {
        crate::support::format::ShownText::from_file_text_on_one_line(&self.name)
    }

    /// Returns whether the tool accepts `path`: every file when its desktop file names no
    /// MimeType, otherwise a file whose extension has one of those types in the desktop's
    /// MIME database. A file of a type the database does not know is not accepted then.
    pub fn accepts(&self, path: &Path) -> bool {
        if self.types.is_empty() {
            return true;
        }
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
        let Some(mime) = ext.and_then(|e| mime_types().get(&e)) else {
            return false;
        };
        (self.types.iter()).any(|t| match t.strip_suffix("/*") {
            Some(major) => mime.split('/').next() == Some(major),
            None => t == mime,
        })
    }

    /// Run the tool on `files` and wait for it: once for each file with %f or %u (also inside
    /// a word), once for all with %F or %U, and once in `folder` without any. Each run is in
    /// `running` while it runs; one taken out of it there was stopped, and the runs after it are
    /// not made. The error output if it failed.
    pub fn run(
        &self,
        files: &[PathBuf],
        folder: &Path,
        running: &RunningTools,
    ) -> Result<(), ShownText> {
        let words = command_words(&self.exec);
        let each = words.iter().any(|w| names_a_file(w, &TOOL_FILE_CODES));
        let runs: Vec<&[PathBuf]> = if each {
            files.chunks(1).collect()
        } else {
            vec![files]
        };
        for run in runs {
            let args = arguments(&words, run);
            let Some(program) = args.first().cloned() else {
                return Err(ShownText::untranslated("no command"));
            };
            let local = self.dir.join(&program);
            // A program beside the desktop file that could not be looked at is run, and its
            // failure told, rather than another of its name from the PATH.
            let program = if !crate::files::file_io::is_surely_gone(&local) {
                local.into()
            } else {
                program
            };
            // Its output is not read: a converter writing the image to stdout would else be
            // kept whole in memory; its errors are. In a process group of its own, so Stop ends
            // what it started too (in a Flatpak through INT, see `external::stop_process_group`).
            // Not `stoppable_command`: its --watch-bus would end an editor on the host when the
            // Flatpak's Glimt closes, with its unsaved work.
            use crate::files::external::{host_command, start_users_program};
            use std::os::unix::process::CommandExt;
            let mut child = start_users_program(
                host_command(&program)
                    .process_group(0)
                    .args(&args[1..])
                    .current_dir(folder)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped()),
            )
            .map_err(|e| crate::untranslated!("{name}: {e}", name = escaped_name(&program), e))?;
            let pid = child.id();
            lock_even_if_poisoned(running).push((self.name.clone(), pid));
            // Its errors are read in a thread of their own, and only the last of them are kept.
            // A program the tool started in the background (an editor, `xdg-open`) may hold
            // them open for hours, so the tool is waited for, not the end of its errors.
            let errors = child.stderr.take().map(|e| {
                let (tx, rx) = std::sync::mpsc::channel();
                threads::spawn(Busy::NoPointer(Unwaited::CallerWaits), move || {
                    tx.send(crate::files::external::last_text(e, 64 << 10))
                });
                rx
            });
            #[allow(clippy::disallowed_methods)] // the user's own program, which may take long
            let status = child.wait();
            let mut now = lock_even_if_poisoned(running);
            match now.iter().position(|r| r.1 == pid) {
                Some(at) => drop(now.remove(at)),
                None => return Err(crate::support::lang::tr("stopped")),
            }
            drop(now);
            let status = status.map_err(|e| {
                crate::untranslated!("{name}: {e}", name = escaped_name(&program), e)
            })?;
            if !status.success() {
                let wait = std::time::Duration::from_millis(500);
                let err = errors.and_then(|rx| rx.recv_timeout(wait).ok());
                let err = err.unwrap_or_default();
                return Err(ShownText::of_message(
                    err.lines().last().unwrap_or("failed"),
                ));
            }
        }
        Ok(())
    }
}

/// A word of a desktop file's Exec line or of the video player's command, without its quotes.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandWord {
    pub text: String,
    /// Whether any of the word was written in "quotes".
    pub is_quoted: bool,
}

impl CommandWord {
    /// Returns whether `code` (such as "f" for `%f`) in this word is filled in with a file: it
    /// is one of `file_codes`, and inside a word only when nothing of the word was quoted. A
    /// quoted word is often a shell script, as in `sh -c "exiftool %f"`, and a file's name put
    /// into it would be read as the script's text, so a downloaded `x$(cmd).jpg` would run
    /// `cmd`. The desktop entry specification does not allow a code inside a quoted word
    /// either. A quoted word that is only the code, `"%f"`, is still the file, as one argument.
    fn fills(&self, code: &str, file_codes: &[&str]) -> bool {
        file_codes.contains(&code) && (!self.is_quoted || self.text.strip_prefix('%') == Some(code))
    }
}

/// The tools, sorted by name. A desktop file in the user's folder hides one of the same name
/// in the system's.
pub fn find() -> Vec<Tool> {
    let mut tools: Vec<Tool> = (desktop_files("tools").into_iter())
        .filter_map(|(path, text)| parse(&text, path.parent()?))
        .collect();
    tools.sort_by_key(|t| t.name.to_lowercase());
    tools
}

/// Returns the desktop files in the folder `kind` ("tools" or "formats") of Glimt's folder in
/// the user's data folder and the system's, with their text. One in the user's hides one of the
/// same name in the system's.
pub fn desktop_files(kind: &str) -> Vec<(PathBuf, String)> {
    let home = crate::files::config::xdg_dir("XDG_DATA_HOME", ".local/share", "glimt");
    let system = system_data_dirs().into_iter().map(|d| d.join("glimt"));
    desktop_files_in(home.into_iter().chain(system), kind)
}

/// Returns the desktop files in the folder `kind` of each of `glimt_dirs`, with their text. The
/// first file of a name counts, so an earlier folder of `glimt_dirs` hides a later one.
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
        .filter_map(|p| Some((p.clone(), crate::images::decode::read_text(&p).ok()?)))
        .collect()
}

/// The system's data folders, from $XDG_DATA_DIRS, which tools, added formats and the MIME
/// database are read from after the user's own.
fn system_data_dirs() -> Vec<PathBuf> {
    data_dirs_of(std::env::var("XDG_DATA_DIRS").ok())
}

/// Returns the absolute folders of `value`, the text of $XDG_DATA_DIRS. When it is not set or
/// is empty, they are /usr/local/share and /usr/share, as the XDG spec says. An empty value
/// read as no folders lost the system's tools and MIME types.
fn data_dirs_of(value: Option<String>) -> Vec<PathBuf> {
    let value = value.filter(|v| !v.is_empty());
    let value = value.as_deref().unwrap_or("/usr/local/share:/usr/share");
    absolute_dirs(value).map(Path::to_path_buf).collect()
}

/// Returns the folders of a list such as $XDG_DATA_DIRS that are absolute paths. The XDG spec
/// says to ignore a relative one. An empty entry ("/usr/share:") would otherwise be the current
/// folder, and a downloaded folder there could hold an added format that runs by itself.
fn absolute_dirs(list: &str) -> impl Iterator<Item = &Path> {
    list.split(':').map(Path::new).filter(|d| d.is_absolute())
}

/// The values of a desktop file's first group (a tool's [Desktop Entry] or an added format's
/// [Glimt Format], whatever its header says), by key. The groups after it, such as a tool's
/// actions, are not read.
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

/// Returns the tool of a desktop file, or `None` if it is hidden or has no command.
fn parse(text: &str, dir: &Path) -> Option<Tool> {
    let value = desktop_entry_values(text);
    if value("Hidden") == Some("true") || value("NoDisplay") == Some("true") {
        return None;
    }
    let types = value("MimeType")
        .unwrap_or_default()
        .split(';')
        .map(str::trim);
    Some(Tool {
        name: value("Name")?.to_owned(),
        exec: value("Exec")?.to_owned(),
        dir: dir.to_owned(),
        types: types.filter(|t| !t.is_empty()).map(str::to_owned).collect(),
    })
}

/// The MIME type of each file name extension, lowercase, from shared-mime-info's `mime/globs2`
/// in the XDG data folders, read once, in the thread of the first tool run. The user's own
/// folder comes first, as the spec says.
fn mime_types() -> &'static HashMap<String, String> {
    static TYPES: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
    TYPES.get_or_init(|| {
        let home = crate::files::config::xdg_dir("XDG_DATA_HOME", ".local/share", "mime");
        let system = system_data_dirs().into_iter().map(|d| d.join("mime"));
        let all = home.into_iter().chain(system);
        let mut types = HashMap::new();
        for dir in all {
            let Ok(text) = crate::images::decode::read_text(dir.join("globs2")) else {
                continue;
            };
            for (ext, mime) in globs(&text) {
                types.entry(ext).or_insert(mime);
            }
        }
        types
    })
}

/// The extensions and their MIME types in the text of a globs2 file, whose lines are
/// `weight:type:glob[:flags]`, the heaviest first, as `*.cr2`. A glob that is more than an
/// extension, a line that is not of that form, and a case-sensitive glob (flag `cs`) with
/// capitals, such as C++'s `*.C`, which would take the place of `*.c`, are passed over. Returns
/// each extension once, lowercase, with the type of its heaviest line.
fn globs(text: &str) -> HashMap<String, String> {
    let mut found: HashMap<String, (u32, String)> = HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut parts = line.split(':');
        let (Some(weight), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(weight), Some(ext)) = (weight.parse::<u32>(), glob.strip_prefix("*.")) else {
            continue;
        };
        let flags = parts.next().unwrap_or_default();
        if flags.split(',').any(|f| f == "cs") && ext.chars().any(char::is_uppercase) {
            continue;
        }
        if ext.is_empty() || ext.contains(['*', '?', '[', '.']) || !mime.contains('/') {
            continue;
        }
        let ext = ext.to_lowercase();
        if found.get(&ext).is_none_or(|(w, _)| weight > *w) {
            found.insert(ext, (weight, mime.to_owned()));
        }
    }
    found
        .into_iter()
        .map(|(ext, (_, mime))| (ext, mime))
        .collect()
}

/// The words of a desktop file's Exec line or the video player's command: separated by spaces,
/// "quoted" ones may hold them.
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

/// The command line of `words` (a desktop file's Exec) for `files`: %F and %U are the files,
/// a word with %f or %u in it is given once for each file, filled in by `filled_in`, %% is a %,
/// and other field codes as words of their own (%i, %c, %k) are left out, as the specification
/// says.
fn arguments(words: &[CommandWord], files: &[PathBuf]) -> Vec<std::ffi::OsString> {
    let mut args = Vec::new();
    for w in words {
        match w.text.as_str() {
            "%F" | "%U" => args.extend(files.iter().map(|f| f.as_os_str().to_owned())),
            _ if names_a_file(w, &TOOL_FILE_CODES) => {
                args.extend(files.iter().map(|f| filled_in(w, &TOOL_FILE_CODES, f)))
            }
            code if code.len() == 2 && code.starts_with('%') && code != "%%" => {}
            text => args.push(text.replace("%%", "%").into()),
        }
    }
    args
}

/// Returns whether `word` of a desktop file's `Exec` holds one of `file_codes` (such as "f" for
/// `%f`) that is filled in (`CommandWord::fills`), read from left to right
/// (`format::pieces`), so `%%f` holds none.
pub fn names_a_file(word: &CommandWord, file_codes: &[&str]) -> bool {
    pieces(&word.text, None).any(|p| matches!(p, Piece::Code(code) if word.fills(code, file_codes)))
}

/// Returns whether the command `words` gives its program no file because each of `file_codes`
/// in it is inside a "quoted" word, where it is not filled in (`CommandWord::fills`), as in
/// `sh -c "convert %f ppm:-"`. In 0.79 an added format filled such a word.
fn file_code_only_in_quotes(words: &[CommandWord], file_codes: &[&str]) -> bool {
    let not_filled = |w: &CommandWord| {
        pieces(&w.text, None).any(
            |p| matches!(p, Piece::Code(code) if file_codes.contains(&code) && !w.fills(code, file_codes)),
        )
    };
    words.iter().any(not_filled) && !words.iter().any(|w| names_a_file(w, file_codes))
}

/// Returns a line for each added format and tool whose desktop file gives its program no file,
/// because its file code is only inside a "quoted" word (`file_code_only_in_quotes`). Such a
/// format is not loaded, and such a tool runs without files. Each line names the desktop file
/// and the form to write instead. Glimt tells them at start, and `glimt --check-config` too.
pub fn desktop_file_problems() -> Vec<crate::support::format::ShownText> {
    let given_no_file = |kind: &str, file_codes: &'static [&'static str]| {
        desktop_files(kind)
            .into_iter()
            .filter_map(move |(path, text)| {
                let exec = desktop_entry_values(&text)("Exec")?;
                file_code_only_in_quotes(&command_words(exec), file_codes).then_some(path)
            })
    };
    let formats = given_no_file("formats", &["f"]).map(|path| {
        crate::tf!(
            "{file} is not loaded: %f inside quotes is not the file. Give %f as a word of its own, as in {example}",
            file = escaped_name(path),
            example = crate::support::format::ShownText::untranslated(
                "sh -c \"convert \\\"$1\\\" ppm:-\" sh %f"
            )
        )
    });
    let tools = given_no_file("tools", &["f", "u", "F", "U"]).map(|path| {
        crate::tf!(
            "{file} gets no files: %f inside quotes is not the file. Give %f as a word of its own, as in {example}",
            file = escaped_name(path),
            example = crate::support::format::ShownText::untranslated(
                "sh -c \"exiftool \\\"$1\\\"\" sh %f"
            )
        )
    });
    formats.chain(tools).collect()
}

/// Returns a line for each desktop file that Glimt no longer reads, as `old_desktop_files_in`
/// finds them in the user's Glimt folder and in the tools and added formats found. Glimt tells
/// them at start, as an ordinary notice, and `glimt --check-config` too. Nothing is moved or
/// removed, as they are the user's.
pub fn old_desktop_files() -> Vec<crate::support::format::ShownText> {
    let home = crate::files::config::xdg_dir("XDG_DATA_HOME", ".local/share", "glimt");
    let mut found = desktop_files("formats");
    found.extend(desktop_files("tools"));
    old_desktop_files_in(home.as_deref(), &found)
}

/// Returns a line for each folder of the old names, plugins and decoders, in `glimt_home` that
/// holds desktop files, which line names the folder to move them to, and a line for each
/// desktop file of `found` with the header that added formats had before 0.76.0.
fn old_desktop_files_in(
    glimt_home: Option<&Path>,
    found: &[(PathBuf, String)],
) -> Vec<crate::support::format::ShownText> {
    let old_folders = [("plugins", "tools"), ("decoders", "formats")];
    let folders = old_folders.into_iter().filter_map(|(old, new)| {
        let (folder, new_folder) = (glimt_home?.join(old), glimt_home?.join(new));
        let mut entries = std::fs::read_dir(&folder).into_iter().flatten().flatten();
        let holds_desktop_files =
            entries.any(|e| e.path().extension().is_some_and(|x| x == "desktop"));
        holds_desktop_files.then(|| {
            crate::tf!(
                "{folder} holds tools or added formats that Glimt no longer reads: move their desktop files to {new_folder}",
                folder = escaped_name(folder),
                new_folder = escaped_name(new_folder)
            )
        })
    });
    let headers = (found.iter())
        .filter(|(_, text)| crate::images::added_formats::has_old_header(text))
        .map(|(path, _)| {
            crate::tf!(
                "{file} is not loaded: its header [Glimt Decoder] is no longer read. Write [Glimt Format] instead",
                file = escaped_name(path)
            )
        });
    folders.chain(headers).collect()
}

/// Returns `word` of a desktop file's `Exec` with each of `file_codes` in it filled in with
/// `file`, also inside a word without quotes (`CommandWord::fills`), and `%%` as a `%`, read
/// from left to right (`format::pieces`). Another code stays as it is. Tools and added formats
/// both fill their words here, so `--file=%f` means the same in both.
pub fn filled_in(word: &CommandWord, file_codes: &[&str], file: &Path) -> std::ffi::OsString {
    let mut arg = std::ffi::OsString::new();
    for piece in pieces(&word.text, None) {
        match piece {
            Piece::Code(code) if word.fills(code, file_codes) => arg.push(file),
            Piece::Code(other) => arg.push(format!("%{other}")),
            Piece::Text(text) => arg.push(text),
        }
    }
    arg
}

#[cfg(test)]
mod tests {
    /// A tool's desktop file broken in thousands of ways: no panic.
    #[test]
    fn survives_broken_desktop_files() {
        let seed = b"[Desktop Entry]\nName=Stamp\nExec=stamp %f \"a b\" %%\nType=Application\n";
        for bytes in crate::support::test_support::broken(seed) {
            super::parse(
                &String::from_utf8_lossy(&bytes),
                std::path::Path::new("/tmp"),
            );
        }
    }

    /// A command whose %f is only inside a quoted word, as an added format of 0.79 could have,
    /// is found, so that the user is told. One that gives the file as a word of its own is not.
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

    /// A globs2 file broken in thousands of ways does not make the parser panic.
    #[test]
    fn survives_broken_globs() {
        let seed = b"# comment\n50:image/jpeg:*.jpg\n50:image/x-canon-cr2:*.cr2:cs\n10:a/b:*.x\n";
        for bytes in crate::support::test_support::broken(seed) {
            super::globs(&String::from_utf8_lossy(&bytes));
        }
    }

    /// A tool with MimeType= takes the files of those types, a type such as image/* all of
    /// its kind, and one of an unknown type none; without MimeType it takes every file.
    #[test]
    fn takes_the_types_it_names() {
        let text = "60:image/x-canon-cr2:*.cr2\n50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n\
                    40:text/plain:*.jpg\n50:video/mp4:*.mp4\n50:image/x:*.tar.gz\n10:bad\n\
                    60:text/x-c++src:*.C:cs\n50:text/x-csrc:*.c\n";
        let types = super::globs(text);
        assert_eq!(types.get("jpg").map(String::as_str), Some("image/jpeg"));
        assert_eq!(
            types.get("cr2").map(String::as_str),
            Some("image/x-canon-cr2")
        );
        assert_eq!(types.get("tar.gz"), None);
        assert_eq!(types.get("c").map(String::as_str), Some("text/x-csrc"));
        assert_eq!(types.len(), 5);
        // Spaces around the types are not part of them.
        let spaced = "[Desktop Entry]\nName=S\nExec=s\nMimeType=image/png; image/jpeg ;\n";
        let spaced = super::parse(spaced, std::path::Path::new("/tmp")).unwrap();
        assert_eq!(spaced.types, ["image/png", "image/jpeg"]);
        let dir = std::path::Path::new("/tmp");
        let raw = super::parse(
            "[Desktop Entry]\nName=R\nExec=r\nMimeType=image/x-canon-cr2;\n",
            dir,
        );
        let raw = raw.unwrap();
        assert_eq!(raw.types, ["image/x-canon-cr2"]);
        let any = super::parse("[Desktop Entry]\nName=A\nExec=a\n", dir).unwrap();
        assert!(any.accepts(std::path::Path::new("/x/notes.weird")));
        let images = super::parse("[Desktop Entry]\nName=I\nExec=i\nMimeType=image/*\n", dir);
        let images = images.unwrap();
        // The database of this computer: a JPEG is an image everywhere it is installed, and
        // no type is known for a made-up extension.
        if super::mime_types().contains_key("jpg") {
            assert!(images.accepts(std::path::Path::new("/x/a.JPG")));
            assert!(!raw.accepts(std::path::Path::new("/x/a.jpg")));
        }
        assert!(!images.accepts(std::path::Path::new("/x/a.no-such-type")));
        assert!(!images.accepts(std::path::Path::new("/x/no-extension")));
    }

    /// The files where %F stands, %% as a %, other field codes left out.
    #[test]
    fn builds_the_command_line() {
        let words = super::command_words("printf %% %i 100%% %F");
        let files = [
            std::path::PathBuf::from("/a.jpg"),
            std::path::PathBuf::from("/b c.jpg"),
        ];
        let args = super::arguments(&words, &files);
        assert_eq!(args, ["printf", "%", "100%", "/a.jpg", "/b c.jpg"]);
    }

    use super::*;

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

    /// A folder of an old name that holds desktop files is told, with the folder to move them
    /// to, and so is a desktop file with the old header of added formats. An old folder without
    /// desktop files, and a file with another header, are not. Nothing is moved.
    #[test]
    fn old_folders_and_headers_are_told() {
        let dir = std::env::temp_dir().join(format!("glimt-test-old-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::create_dir_all(dir.join("decoders")).unwrap();
        std::fs::write(dir.join("plugins/notes.txt"), "not a desktop file").unwrap();
        std::fs::write(dir.join("decoders/jp2.desktop"), "[Glimt Format]\n").unwrap();
        let found = [
            (
                dir.join("formats/old.desktop"),
                "# Mine\n[Glimt Decoder]\nName=Old\n".to_owned(),
            ),
            (
                dir.join("formats/new.desktop"),
                "[Glimt Format]\nName=New\n".to_owned(),
            ),
        ];
        let lines = old_desktop_files_in(Some(&dir), &found);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with(&dir.join("decoders").display().to_string()));
        assert!(lines[0].contains(&dir.join("formats").display().to_string()));
        assert!(lines[1].starts_with(&found[0].0.display().to_string()));
        assert!(dir.join("decoders/jp2.desktop").exists());
        assert!(old_desktop_files_in(None, &found[1..]).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A desktop file of the user's hides the system's of the same name. The folders' old
    /// names, plugins and decoders, are not read.
    #[test]
    fn the_users_folder_hides_the_systems() {
        let dir = std::env::temp_dir().join(format!("glimt-test-folders-{}", std::process::id()));
        let (user, system) = (dir.join("user"), dir.join("system"));
        let write = |folder: &Path, name: &str, text: &str| {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join(name), text).unwrap();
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_and_runs_a_tool() {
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
        let dir = std::env::temp_dir().join(format!("glimt-test-tools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = "[Desktop Entry]\nName=Mark\nExec=sh -c \"echo \\$0 >> log\" %f\n\
                    [Desktop Action x]\nName=Other\n";
        let tool = parse(text, &dir).unwrap();
        assert_eq!(tool.name, "Mark");
        assert!(parse("[Desktop Entry]\nName=A\nExec=a\nNoDisplay=true\n", &dir).is_none());
        // Written by hand, with a comment first.
        let commented = parse("# mine\n\n[Desktop Entry]\nName=C\nExec=c\n", &dir);
        assert_eq!(commented.unwrap().name, "C");
        // Once for each file, in the folder given.
        let files = [dir.join("a b.jpg"), dir.join("c.jpg")];
        tool.run(&files, &dir, &RunningTools::default()).unwrap();
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert_eq!(
            log.lines().collect::<Vec<_>>(),
            files.clone().map(|f| f.display().to_string())
        );
        let failing = parse(
            "[Desktop Entry]\nName=F\nExec=sh -c \"echo no >&2; exit 1\"\n",
            &dir,
        );
        assert_eq!(
            failing.unwrap().run(&files, &dir, &RunningTools::default()),
            Err("no".into())
        );
        // One that leaves a program running in the background with its errors open: done once
        // the tool itself has ended.
        let helper = "[Desktop Entry]\nName=Helper\nExec=sh -c \"sleep 5 & exit 0\"\n";
        let start = std::time::Instant::now();
        let ran = parse(helper, &dir)
            .unwrap()
            .run(&files, &dir, &RunningTools::default());
        assert_eq!(ran, Ok(()));
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
        // One that does not end, stopped from the menu: ended with what it started, and told.
        let endless = "[Desktop Entry]\nName=Endless\nExec=sh -c \"sleep 30; sleep 30\"\n";
        let endless = parse(endless, &dir).unwrap();
        let running = RunningTools::default();
        let start = std::time::Instant::now();
        let stopping = {
            let running = running.clone();
            crate::support::threads::spawn_in_a_test(move || {
                while lock_even_if_poisoned(&running).is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let (_, pid) = lock_even_if_poisoned(&running).remove(0);
                crate::files::external::stop_process_group(pid);
            })
        };
        assert_eq!(endless.run(&files, &dir, &running), Err("stopped".into()));
        stopping.join().unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A tool, and an application that Open With or Play Video starts (`run_telling`), note
    /// that a program starts on the user's files, so that Glimt's own reading of a share gives
    /// way to it. Before, only Play Video and the default application did.
    #[test]
    fn a_program_started_on_files_is_noted() {
        use crate::model::listing::PROGRAMS_STARTED;
        let dir =
            std::env::temp_dir().join(format!("glimt-test-tool-noted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tool = parse("[Desktop Entry]\nName=T\nExec=true %f\n", &dir).unwrap();
        let before = PROGRAMS_STARTED.get();
        let files = [dir.join("a.jpg"), dir.join("b.jpg")];
        tool.run(&files, &dir, &RunningTools::default()).unwrap();
        assert_eq!(
            PROGRAMS_STARTED.get(),
            before + 2,
            "a tool, once for each file"
        );
        let ran =
            crate::files::external::run_telling("true", crate::files::external::command("true"));
        assert_eq!(ran, Ok(()));
        assert_eq!(
            PROGRAMS_STARTED.get(),
            before + 3,
            "Open With's application"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The desktop file of a tool is frozen in 1.x: [Desktop Entry] with Name, Exec, MimeType
    /// (image/* too), and Hidden or NoDisplay to leave it out, and in Exec %f, %F, %u and %U
    /// for the files and %% for a %. The other codes of the specification are dropped.
    #[test]
    fn a_tools_desktop_keys_and_codes_are_kept() {
        use std::ffi::OsString;
        let dir = Path::new("/tools");
        let text = "[Desktop Entry]\nName=Turn\nExec=turn %f\nMimeType=image/png;image/*;\n";
        let tool = super::parse(text, dir).unwrap();
        assert_eq!(
            (tool.name.as_str(), tool.exec.as_str()),
            ("Turn", "turn %f")
        );
        assert_eq!(tool.types, ["image/png", "image/*"]);
        for hidden in ["Hidden=true", "NoDisplay=true"] {
            assert!(
                super::parse(&format!("{text}{hidden}\n"), dir).is_none(),
                "{hidden}"
            );
        }
        let files = [PathBuf::from("/a.png"), PathBuf::from("/b.png")];
        let words = |exec: &str| super::arguments(&super::command_words(exec), &files);
        for code in ["%f", "%F", "%u", "%U"] {
            let all = ["x", "/a.png", "/b.png"].map(OsString::from);
            assert_eq!(words(&format!("x {code}")), all, "{code}");
        }
        assert_eq!(words("x 100%% %i %c %k"), ["x", "100%"].map(OsString::from));
        // A file code inside a word is filled in too, once for each file, as an added
        // format's is. Before, the word went to the tool as it was, with no file.
        let each = [
            "x",
            "--file=/a.png",
            "--file=/b.png",
            "/a.png[0]",
            "/b.png[0]",
        ];
        assert_eq!(words("x --file=%f %u[0]"), each.map(OsString::from));
        assert_eq!(words("x a%%f %F%"), ["x", "a%f", "%F%"].map(OsString::from));
        // A code inside a quoted word stays as it is, as the specification says. Such a word
        // is often a shell script, and a downloaded file named x$(cmd).jpg would run cmd. A
        // quoted word that is only the code is still the file, one argument of its own.
        let script = ["sh", "-c", "exiftool %f | head 100%", "/a.png", "/b.png"];
        assert_eq!(
            words("sh -c \"exiftool %f | head 100%%\" %F"),
            script.map(OsString::from)
        );
        let quoted = ["x", "/a.png", "/b.png", "-o", "a b%u"];
        assert_eq!(words("x \"%f\" -o \"a b%u\""), quoted.map(OsString::from));
        let injected = [PathBuf::from("/x$(echo injected >&2).jpg")];
        let tool = super::parse("Name=Q\nExec=sh -c \": %f; exit 1\"\n", dir).unwrap();
        let ran = tool.run(&injected, Path::new("/"), &RunningTools::default());
        assert_eq!(ran, Err("failed".into()));
    }
}
