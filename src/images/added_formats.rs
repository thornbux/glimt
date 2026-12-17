//! Added formats: programs that turn a file of a format Glimt does not read itself (JPEG 2000,
//! FITS, DICOM, OpenEXR …) into an image, so they need no code or library in Glimt. Each is a
//! desktop file in `glimt/formats` in the XDG data folders (`~/.local/share/glimt/formats`
//! first), read once at start:
//!
//! ```text
//! [Glimt Format]
//! Name=JPEG 2000
//! Extensions=jp2;j2k
//! Exec=ffmpeg -v error -f j2k_pipe -i %f -frames:v 1 -f image2pipe -vcodec ppm -
//! ```
//!
//! The group's header is not checked, except that the header formats had before 0.76.0 is no
//! longer read (`parse`). In `Exec`, `%f` is the file, also inside a word that has no quotes,
//! and `%%` is a `%`.
//! The other `%` codes are kept for later meanings, so a file should not use them.
//!
//! The command gets the file's absolute path as one argument of its own, never through a shell,
//! and writes the image (PNM, PNG, TIFF, BMP …) to its standard output. It has 30 seconds and
//! at most `MAX_DECODE_BYTES` bytes, as ffmpeg has, and at most the memory of the setting
//! `added_format_memory_mb`, which it finds in `GLIMT_FORMAT_MEMORY_MB`.

use crate::files::external::Ended;
use crate::images::decode::{DecodeError, DecodeFailure};
use crate::support::format::ShownText;
use crate::support::format::escaped_name;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The default of the setting `added_format_memory_mb`, 4 GiB. The image a program writes is at
/// most `MAX_DECODE_BYTES`, and the rest is room for an interpreter and its libraries, such as
/// Python with NumPy, or Java.
pub const DEFAULT_MEMORY_MB: usize = 4096;

/// The most memory (address space) in MB that an added format's program, and each program it
/// starts, may take, from the setting `added_format_memory_mb`. Without a limit, a small
/// downloaded file whose header claims a huge picture made a script take gigabytes.
static MEMORY_LIMIT_MB: AtomicUsize = AtomicUsize::new(DEFAULT_MEMORY_MB);

/// The shell script that starts an added format's program under the memory limit in its first
/// argument, in MB. The program and its arguments follow. The limit is also given to the program
/// in `GLIMT_FORMAT_MEMORY_MB`, so that a program such as Java can keep its heap under it. When
/// the limit cannot be set, the program does not run, and the shell's error is told.
const LIMITED_PROGRAM: &str = "export GLIMT_FORMAT_MEMORY_MB=\"$1\"; \
                               ulimit -v \"$(($1 * 1024))\" || exit 1; shift; exec \"$@\"";

/// A format added by a desktop file, and the program that reads it.
pub struct AddedFormat {
    pub name: String,
    /// The endings it takes, with their dot and in lower case: ".jp2", ".nii.gz".
    exts: Vec<String>,
    exec: Vec<crate::features::tools::CommandWord>,
    /// The folder of the desktop file: a program there is found without being on the PATH.
    dir: PathBuf,
}

impl AddedFormat {
    /// Returns whether a file named `name` (in lower case) is of this format: by the end of the
    /// name, so an ending of two parts (".nii.gz") is found too.
    fn handles_name(&self, name: &str) -> bool {
        (self.exts.iter()).any(|e| name.ends_with(e.as_str()) && name != e)
    }

    /// The image the command writes for `path`.
    pub fn decode(&self, path: &Path) -> Result<image::DynamicImage, DecodeError> {
        let memory_mb = MEMORY_LIMIT_MB.load(Ordering::Relaxed);
        self.run(path, crate::files::external::PROGRAM_TIME_LIMIT, memory_mb)
    }

    /// Runs the command for `path` for at most `limit`, with at most `memory_mb` MB of memory,
    /// and returns the image it wrote.
    fn run(
        &self,
        path: &Path,
        limit: Duration,
        memory_mb: usize,
    ) -> Result<image::DynamicImage, DecodeError> {
        // Absolute, so the path never reads as an option or as ImageMagick's "format:" prefix.
        let path = std::path::absolute(path)?;
        let args = self.arguments(&path);
        let program = PathBuf::from(&args[0]);
        let local = self.dir.join(&program);
        // A program beside the desktop file that could not be looked at is run, and its failure
        // told, rather than another of its name from the PATH.
        let program = match crate::files::file_io::is_surely_gone(&local) {
            true => program,
            false => local,
        };
        // The image it writes stays in memory while its pixels are decoded, so it is taken from
        // the decodes' budget as it is written (`DecodeInput::grow_to`). Before, the most it
        // may write was taken before it started and held for its whole run, up to 30 seconds,
        // so three programs that made thumbnails or read ahead made the shown image wait. Then
        // it was taken only once the program had ended, and what it wrote meanwhile lay
        // outside the budget. The program's own memory still does.
        // shortcut: the program writes the whole picture also for a thumbnail, so it may write
        // the most for each; tell it the size shown (a new %-code or variable, which freezes)
        // if a folder of an added format takes too much memory for its thumbnails.
        let max = crate::images::decode::MAX_DECODE_BYTES + 64;
        // The shell sets the memory limit and then becomes the program, which inherits it, as
        // does what the program starts. The limit, the program and the file are arguments,
        // never part of the script's text. In a Flatpak the shell runs on the host through
        // flatpak-spawn, so the limit holds for the program there too.
        let name = escaped_name(&self.name);
        let program_name = escaped_name(&program);
        let mut child = crate::files::external::stoppable_host_command("sh")
            .args(["-c", LIMITED_PROGRAM, "sh", &memory_mb.to_string()])
            .arg(&program)
            .args(&args[1..])
            .spawn()
            .map_err(|e| {
                let cause = crate::untranslated!(
                    "{name} ({program}): {e}",
                    name,
                    program = program_name,
                    e
                );
                DecodeError::with_reason_of(&e, cause)
            })?;
        let named = |e: DecodeError| {
            DecodeError::new(
                e.why,
                crate::untranslated!("{name}: {e}", name, e = e.cause),
            )
        };
        let mut input = crate::images::decode::DecodeInput::reserve(0).map_err(named)?;
        let (image, err, ended) = crate::files::external::counted_output_of(
            &mut child,
            max,
            limit,
            |length| input.grow_to(length, max).is_ok(),
            None,
        );
        let image = image.ok_or_else(|| {
            let cause = crate::tf!("{name}: image too large", name);
            DecodeError::new(DecodeFailure::TooLarge, cause)
        })?;
        if ended != Ended::Well || image.is_empty() {
            return Err(failure_of_program(&name, &err, ended, memory_mb));
        }

        let image = input.holding(image).map_err(named)?;
        crate::images::decode::from_memory(&image).map_err(named)
    }

    /// Returns the command's words for the file at `path`: `%f` is the path, also inside a
    /// word without quotes, and `%%` is a `%`, as `tools::filled_in` fills a tool's. Another
    /// code stays as it is.
    fn arguments(&self, path: &Path) -> Vec<std::ffi::OsString> {
        let filled = |w| crate::features::tools::filled_in(w, &["f"], path);
        self.exec.iter().map(filled).collect()
    }
}

/// Returns the installed formats, read once, in the order of their files' names without
/// ".desktop". When two take the same ending, the one first by name does, so dicom.desktop comes
/// before dicom-imagemagick.desktop. A desktop file in the user's folder hides one of the same
/// name in the system's. New ones are seen after a restart, as tools are.
pub fn installed_formats() -> &'static [AddedFormat] {
    static ALL: std::sync::OnceLock<Vec<AddedFormat>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        (crate::features::tools::desktop_files("formats").into_iter())
            .filter_map(|(path, text)| {
                let format = parse(&text, path.parent()?)?;
                Some((path.file_stem()?.to_owned(), format))
            })
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_values()
            .collect()
    })
}

/// Makes `mb` megabytes the most memory an added format's program may take, from the setting
/// `added_format_memory_mb`, at start and when it changes in Preferences.
pub fn set_memory_limit(mb: usize) {
    #[cfg(test)]
    crate::support::test_support::shared_setting_set(MEMORY_LIMIT_MB.load(Ordering::Relaxed) != mb);
    MEMORY_LIMIT_MB.store(mb, Ordering::Relaxed);
}

/// Returns the failure of the added format `name`, whose program ended as `ended`, with the
/// error output `err`, and wrote no image. Its reason is set here, from how the program ended
/// and from its own words (`ran_out_of_memory`, `decode::told_by_program`), never from the
/// cause, which is told in the user's language. A program that the time limit ended did not
/// end in time, whatever it wrote before, as in Glimt 0.111.
fn failure_of_program(name: &ShownText, err: &str, ended: Ended, memory_mb: usize) -> DecodeError {
    let error = crate::files::external::last_line(err, ShownText::untranslated("no image"));
    let (why, error) = match ended {
        Ended::TimedOut => (
            DecodeFailure::TimedOut,
            ShownText::untranslated(crate::files::external::TIMED_OUT),
        ),
        Ended::Failed if ran_out_of_memory(err) => {
            let mb = memory_mb;
            let cause = crate::tf!(
                "{name} ran out of memory under its limit of {mb} MB (Preferences → Memory \
                 and CPU): {error}",
                name,
                mb,
                error
            );
            return DecodeError::new(DecodeFailure::TooLarge, cause);
        }
        Ended::Well | Ended::Failed => (crate::images::decode::told_by_program(err), error),
    };
    DecodeError::new(why, crate::untranslated!("{name}: {error}", name, error))
}

/// Returns whether the error output `err` of a program that failed says that it ran out of
/// memory: an allocation that failed (C's "Cannot allocate memory", Python's MemoryError, C++'s
/// bad_alloc), or Java or a loader that could not reserve or map its space under the limit.
fn ran_out_of_memory(err: &str) -> bool {
    let err = err.to_lowercase();
    ["memory", "alloc", "reserve", "failed to map"]
        .iter()
        .any(|word| err.contains(word))
}

/// The added format of a desktop file. Returns `None` without a name, extensions, or %f in its
/// command (also inside a word without quotes, as ImageMagick's %f[0] for a file's first frame).
fn parse(text: &str, dir: &Path) -> Option<AddedFormat> {
    // Any other header is not checked, as before.
    if has_old_header(text) {
        return None;
    }
    let value = crate::features::tools::desktop_entry_values(text);
    let exts: Vec<String> = (value("Extensions")?.split(';'))
        .map(|e| e.trim().trim_start_matches('.').to_lowercase())
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{e}"))
        .collect();
    let exec = crate::features::tools::command_words(value("Exec")?);
    let has_file = |w| crate::features::tools::names_a_file(w, &["f"]);
    if exts.is_empty() || !exec.iter().any(has_file) {
        return None;
    }
    Some(AddedFormat {
        name: value("Name")?.to_owned(),
        exts,
        exec,
        dir: dir.to_owned(),
    })
}

/// Whether the desktop file `text` starts, after comments and blank lines, with the group
/// header that added formats had before 0.76.0, which is no longer read. Glimt tells such a
/// file at start and in `glimt --check-config` (`tools::old_desktop_files`).
pub fn has_old_header(text: &str) -> bool {
    let header = (text.lines()).find(|l| !(l.trim().is_empty() || l.starts_with('#')));
    header.map(str::trim) == Some("[Glimt Decoder]")
}

/// The added format of `path`, by its extension, unless Glimt reads that format itself.
pub fn for_path(path: &Path) -> Option<&'static AddedFormat> {
    // No added formats, as for most: no work for each file of a folder of 500,000.
    if installed_formats().is_empty() {
        return None;
    }
    if crate::model::listing::built_in_format(path) {
        return None;
    }
    // Lossy: a name in another encoding (a Latin-1 "røntgen.dcm") still has its ending.
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    installed_formats().iter().find(|f| f.handles_name(&name))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    /// A format's desktop file read, a program run on a file of its format and its image taken;
    /// one that takes too long stopped, also when it ignores TERM; a file without %f or
    /// extensions left out.
    #[test]
    fn decodes_through_a_program() {
        let dir = std::env::temp_dir().join(format!("glimt-test-formats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A PPM under another name: `cat` is the program, the path given inside a word (x%f).
        let file = dir.join("a picture.xyz");
        image::RgbImage::new(6, 3)
            .write_to(
                &mut std::fs::File::create(&file).unwrap(),
                image::ImageFormat::Pnm,
            )
            .unwrap();
        let cat = super::parse(
            "[Glimt Format]\nName=Test\nExtensions=xyz; .XY2\nExec=sh -c \"cat \\\"${0#x}\\\"\" x%f\n",
            &dir,
        )
        .unwrap();
        assert_eq!(cat.exts, [".xyz", ".xy2"]);
        let nifti = super::parse("Name=NIfTI\nExtensions=nii;nii.gz\nExec=x %f", &dir).unwrap();
        assert!(nifti.handles_name("brain.nii.gz") && nifti.handles_name("brain.nii"));
        assert!(
            !nifti.handles_name("notes.gz")
                && !nifti.handles_name(".nii")
                && !nifti.handles_name("a.niigz")
        );
        let job = crate::images::decode::start_decode_job();
        let img = cat.decode(&file).unwrap();
        assert_eq!((img.width(), img.height()), (6, 3));
        // What it wrote was taken from the decodes' budget, as that stays in memory beside the
        // pixels, and no more than that. Before 0.86, only the pixels were. In the first
        // version of 0.86, the most a program may write was, for its whole run.
        let written = std::fs::metadata(&file).unwrap().len();
        let held = crate::images::decode::held_by_this_job().unwrap();
        assert!(held >= written + 6 * 3 * 3 && held < 1 << 20, "{held}");
        drop(job);
        // Nothing written: an error that names the format.
        let empty = super::parse("Name=Empty\nExtensions=xyz\nExec=true %f", &dir).unwrap();
        assert!(empty.decode(&file).unwrap_err().cause.starts_with("Empty"));
        // What it wrote before the time limit ended it changes nothing, also a word of memory.
        // Before, such a program was taken to have run out of memory, and was too large.
        let slow = "Name=Slow\nExtensions=xyz\nExec=sh -c \"echo reserve memory >&2; sleep 30\" %f";
        let slow = super::parse(slow, &dir).unwrap();
        let start = std::time::Instant::now();
        let error = slow
            .run(&file, Duration::from_millis(300), 4096)
            .unwrap_err();
        assert_eq!(
            error.cause,
            format!("Slow: {}", crate::files::external::TIMED_OUT)
        );
        assert_eq!(error.why, crate::images::decode::DecodeFailure::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
        // One that ignores TERM: killed a second later.
        let stubborn = "Name=Stubborn\nExtensions=xyz\nExec=sh -c \"trap '' TERM; sleep 30\" %f";
        let stubborn = super::parse(stubborn, &dir).unwrap();
        let start = std::time::Instant::now();
        assert!(
            stubborn
                .run(&file, Duration::from_millis(300), 4096)
                .is_err()
        );
        assert!(start.elapsed() < Duration::from_secs(5));
        // One that leaves a helper holding its errors open: stopped too, not waited for.
        let left = "Name=Left\nExtensions=xyz\nExec=sh -c \"sleep 30 >/dev/null & exit 0\" %f";
        let left = super::parse(left, &dir).unwrap();
        let start = std::time::Instant::now();
        assert!(left.run(&file, Duration::from_millis(300), 4096).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
        // Its memory is limited, and that of what it starts. Before, it had no limit, and a
        // script took gigabytes for a small file whose header claimed a huge picture.
        // The limit is the setting's, also told to it in GLIMT_FORMAT_MEMORY_MB.
        let limit = "Name=Limit\nExtensions=xyz\n\
                     Exec=sh -c \"echo $(ulimit -v) $GLIMT_FORMAT_MEMORY_MB >&2; exit 1\" %f";
        let limit = super::parse(limit, &dir).unwrap();
        assert_eq!(
            limit.decode(&file).unwrap_err().cause,
            "Limit: 4194304 4096"
        );
        let ten_seconds = Duration::from_secs(10);
        let error = limit.run(&file, ten_seconds, 1500).unwrap_err();
        assert_eq!(error.cause, "Limit: 1536000 1500");
        // A program that ran out of memory is told so, with the limit that stopped it.
        let full = "Name=Full\nExtensions=xyz\n\
                    Exec=sh -c \"echo x: Cannot allocate memory >&2; exit 1\" %f";
        let full = super::parse(full, &dir).unwrap();
        let error = full.run(&file, ten_seconds, 1500).unwrap_err();
        assert_eq!(
            error.cause,
            "Full ran out of memory under its limit of 1500 MB (Preferences → Memory and CPU): \
             x: Cannot allocate memory"
        );
        assert_eq!(error.why, crate::images::decode::DecodeFailure::TooLarge);
        // A %f inside a quoted word, a shell script here, stays as it is. Before, the file's
        // name was put into the script's text, and a downloaded x$(cmd).xyz ran cmd.
        let quoted = "Name=Quoted\nExtensions=xyz\nExec=sh -c \": %f; exit 1\" %f";
        let quoted = super::parse(quoted, &dir).unwrap();
        let injected = dir.join("x$(echo injected >&2).xyz");
        assert_eq!(
            quoted.decode(&injected).unwrap_err().cause,
            "Quoted: no image"
        );
        assert!(super::parse("Name=No file\nExtensions=xyz\nExec=cat", &dir).is_none());
        assert!(super::parse("Name=No ext\nExec=cat %f", Path::new("/")).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// While an added format's program runs for a thumbnail or an image read ahead, the shown
    /// image takes the whole budget at once. Before, each run held 512 MB of the budget until
    /// its program ended, up to 30 seconds, and the shown image waited behind it.
    #[test]
    fn a_running_program_holds_none_of_the_budget() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-running-format-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("slow.xyz");
        image::RgbImage::new(6, 3)
            .write_to(
                &mut std::fs::File::create(&file).unwrap(),
                image::ImageFormat::Pnm,
            )
            .unwrap();
        let slow = "Name=Slow\nExtensions=xyz\nExec=sh -c \"sleep 2; cat \\\"$0\\\"\" %f";
        let slow = super::parse(slow, &dir).unwrap();
        let share_budget = crate::images::decode::share_this_threads_budget();
        let thumbnail = crate::support::threads::spawn_in_a_test(move || {
            share_budget();
            slow.decode(&file).map(|img| img.width())
        });
        std::thread::sleep(Duration::from_millis(300));
        let start = std::time::Instant::now();
        let whole =
            crate::images::decode::reserve_from_budget(crate::images::decode::DECODE_BUDGET)
                .unwrap();
        let waited = start.elapsed();
        drop(whole);
        assert_eq!(thumbnail.join().unwrap(), Ok(6));
        assert!(waited < Duration::from_secs(1), "waited {waited:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What an added format's program writes counts in the decodes' budget while the program
    /// still runs. Before, it counted only once the program had ended, and meanwhile each
    /// decoding thread could hold up to 512 MB outside the budget.
    #[test]
    fn a_running_programs_output_counts_in_the_budget() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-format-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("writes.xyz");
        std::fs::write(&file, b"x").unwrap();
        let writes = "Name=Writes\nExtensions=xyz\n\
                      Exec=sh -c \"head -c 3000000 /dev/zero; sleep 2\" %f";
        let writes = super::parse(writes, &dir).unwrap();
        let share_budget = crate::images::decode::share_this_threads_budget();
        let decode = crate::support::threads::spawn_in_a_test(move || {
            share_budget();
            writes.decode(&file).is_err()
        });
        std::thread::sleep(Duration::from_secs(1));
        let free = crate::images::decode::free_in_this_threads_budget();
        assert!(decode.join().unwrap());
        let total = crate::images::decode::DECODE_BUDGET;
        assert!(free <= total - 3_000_000, "{} bytes counted", total - free);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A format whose program is not installed, or whose script lacks a module, fails with an
    /// error that says nothing about the file. Before, the shell's "exec: convert: not found"
    /// was taken for a broken file, and Check Images listed every such file as broken. The
    /// reason is set from the program's own words, not from the cause told to the user.
    #[test]
    fn a_missing_program_or_module_is_not_the_files_fault() {
        use crate::images::decode::DecodeFailure::{NotOfTheFile, OfTheFile};
        let dir =
            std::env::temp_dir().join(format!("glimt-test-no-program-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.xyz");
        std::fs::write(&file, b"not read").unwrap();
        let ten_seconds = Duration::from_secs(10);
        let missing = [
            "Exec=glimt-test-no-such-program %f",
            "Exec=sh -c \"glimt-test-no-such-program\" %f",
            "Exec=sh -c \"echo \\\"ModuleNotFoundError: No module named 'nibabel'\\\" >&2; \
             exit 1\" %f",
        ];
        for exec in missing {
            let format = super::parse(&format!("Name=X\nExtensions=xyz\n{exec}"), &dir).unwrap();
            let error = format.run(&file, ten_seconds, 4096).unwrap_err();
            assert_eq!(error.why, NotOfTheFile, "{exec}: {}", error.cause);
        }
        // A program that ran and found the file broken says so.
        let broken =
            "Name=X\nExtensions=xyz\nExec=sh -c \"echo 'IHDR chunk missing' >&2; exit 1\" %f";
        let error = super::parse(broken, &dir)
            .unwrap()
            .run(&file, ten_seconds, 4096);
        assert_eq!(error.unwrap_err().why, OfTheFile);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A format's desktop files broken in thousands of ways: read without a panic.
    #[test]
    fn survives_broken_format_files() {
        let seed = b"[Glimt Format]\nName=JPEG 2000\nExtensions=jp2;j2k\n\
                     Exec=ffmpeg -v error -i \"%f\" -f image2pipe -vcodec ppm -\n";
        for bytes in crate::support::test_support::broken(seed) {
            super::parse(&String::from_utf8_lossy(&bytes), Path::new("/"));
        }
    }

    /// The desktop file of an added format is frozen in 1.x: Name, Extensions (separated by ;,
    /// the dot optional, endings of two parts) and Exec, with %f for the file, also inside a
    /// word, and %% for a %, under [Glimt Format] as the examples write it. The header of
    /// before 0.76.0, [Glimt Decoder], is not read.
    #[test]
    fn a_formats_desktop_keys_and_codes_are_kept() {
        let dir = Path::new("/formats");
        let entry = "Name=Test\nExtensions=a; .B;nii.gz\nExec=conv %f[0] 100%%\n";
        let format = super::parse(&format!("# A comment\n\n[Glimt Format]\n{entry}"), dir).unwrap();
        assert_eq!(format.name, "Test");
        assert_eq!(format.exts, [".a", ".b", ".nii.gz"]);
        let words = format.arguments(Path::new("/p/a.b"));
        assert_eq!(
            words,
            ["conv", "/p/a.b[0]", "100%"].map(std::ffi::OsString::from)
        );
        assert!(super::parse(&format!("[Glimt Decoder]\n{entry}"), dir).is_none());
        // A `%%` is read before the `f` after it, so `%%f` is the text "%f", and a command
        // with no `%f` but that one is no format.
        let text = "[Glimt Format]\nName=T\nExtensions=a\nExec=conv %f x%%f\n";
        let words = super::parse(text, dir)
            .unwrap()
            .arguments(Path::new("/p/a.a"));
        assert_eq!(
            words,
            ["conv", "/p/a.a", "x%f"].map(std::ffi::OsString::from)
        );
        let text = "[Glimt Format]\nName=T\nExtensions=a\nExec=conv %%f\n";
        assert!(super::parse(text, dir).is_none());
        // Words without `%%` are given as 0.75.0 gave them: `%f` the path, any other `%` kept.
        let exec = "conv x%f %f[0] 100% %d% -vf scale=50%:-1 % %f%f";
        let text = format!("[Glimt Format]\nName=T\nExtensions=a\nExec={exec}\n");
        let words = super::parse(&text, dir)
            .unwrap()
            .arguments(Path::new("/p/a.a"));
        let old: Vec<std::ffi::OsString> = (exec.split(' '))
            .map(|w| w.split("%f").collect::<Vec<_>>().join("/p/a.a").into())
            .collect();
        assert_eq!(words, old);
    }
}
