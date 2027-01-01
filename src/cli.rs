//! The command line: the start options around the files and folders (`Start`), and the
//! commands that answer and end without opening a window (--help, --version, --check-config,
//! --back-up and --action-list). The --remote commands are in remote.rs.

use crate::features::remote;
use crate::files::config::{self, Config, FADES};
use crate::support::choices::LAYOUTS;
use crate::support::format::escaped_name;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// In place of the standard ones, which panic when the reader has closed the pipe, as in
/// `glimt --action-list | head -1`. That is passed over. Any other failed write, as to a full disk,
/// is told and ends Glimt with 1.
macro_rules! print {
    ($($text:tt)*) => {{
        match std::io::Write::write_fmt(&mut std::io::stdout(), format_args!($($text)*)) {
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
                eprintln!("glimt: {e}");
                std::process::exit(1);
            }
            _ => {}
        }
    }};
}

macro_rules! println {
    ($($text:tt)*) => { print!("{}\n", format_args!($($text)*)) };
}

/// Before the file or folder, for --help.
pub(crate) const START_OPTIONS: &[(&str, &str)] = &[
    (
        "--slideshow",
        "Start the slideshow; of a list (.gqv, .txt, .m3u), in its order",
    ),
    ("--random", "Random order in the slideshow"),
    ("--fullscreen", "Start in full screen"),
    (
        "--kiosk",
        "Full screen, only the image, nothing changes files; ends by --remote quit",
    ),
    (
        "--lock-settings",
        "No Preferences, and changes to settings last only until Glimt closes",
    ),
    ("--layout 1|2x1|1x2|2x2", "Panes as in View → Layout"),
    ("--fade off|short|long", "Fade between slideshow images"),
    (
        "--name NAME",
        "Name this Glimt; glimt --name NAME --remote COMMAND reaches every Glimt of that name, and NAME may be the process ID of a Glimt, as %id% shows it",
    ),
    (
        "--wait",
        "With --remote or --remote-all: answer only when the work the command started has ended, its files written, up to 60 seconds; a write that failed meanwhile is not done (exit 3)",
    ),
    (
        "--check-config [FILE]",
        "Tell what is wrong in the settings file (or FILE), line by line",
    ),
    (
        "--back-up FOLDER",
        "Copy Glimt's data to a new folder glimt-backup-DATE in FOLDER",
    ),
    (
        "--action-list",
        "Print the actions that --remote run takes: the name, a tab and the label",
    ),
    ("-V, --version", "Print the version"),
    ("-h, --help", "Print this help"),
    (
        "--",
        "Every argument after it is a file or folder, also one starting with -",
    ),
];

/// --check-config with nothing wrong, --back-up, and --remote. The exit codes are frozen in 1.x, as
/// scripts read them.
pub(crate) const DONE: i32 = 0;

/// The exit code of --check-config when something is wrong in the settings file, or it cannot be
/// read. A problem in the desktop files of added formats and tools does not give it
/// (`config_report`).
pub(crate) const CHECK_CONFIG_PROBLEMS: i32 = 1;

pub(crate) const BACK_UP_FAILED: i32 = 1;

/// The exit code of --back-up without the folder to put the backup in.
pub(crate) const BACK_UP_NO_FOLDER: i32 = 2;

#[derive(Clone, Default)]
pub(crate) struct Start {
    pub(crate) slideshow: bool,
    random: bool,
    pub(crate) fullscreen: bool,
    layout: Option<&'static str>,
    pub(crate) name: Option<String>,
    pub(crate) kiosk: bool,
    pub(crate) lock_settings: bool,
    /// --wait: a --remote command is answered when the work it started has ended.
    pub(crate) wait: bool,
    /// An index in FADES.
    fade: Option<usize>,
    /// After the first folder, to show together.
    pub(crate) more_paths: Vec<PathBuf>,
    /// After `--` every argument is a file or folder, also one named like an option or a command,
    /// such as `-h` or `--remote`.
    pub(crate) files_only: bool,
}

impl Start {
    /// --layout, --random and --fade, for this window only. They are not saved, so a script's start
    /// does not change the starts after it.
    pub(crate) fn apply_to(&self, config: &mut Config) {
        config.change_for_this_start_only(self.layout, self.random, self.fade);
    }

    /// Returns the start options and the other arguments. The options come before the files and
    /// folders, and also after them, as Geeqie reads its own. After a file or folder only the start
    /// options are read: `--remote`, a command or an unknown `--word` there is a file or folder.
    /// `--` ends the options. An argument that names a file or folder in the current folder is one,
    /// also when it looks like an option, so that `glimt *` in a folder with a file named "--kiosk"
    /// does not start a kiosk.
    pub(crate) fn parse(args: Vec<OsString>) -> Result<(Start, Vec<OsString>), String> {
        Start::parse_in(args, Path::new(""))
    }

    /// With `folder` as the current folder.
    fn parse_in(mut args: Vec<OsString>, folder: &Path) -> Result<(Start, Vec<OsString>), String> {
        let mut start = Start::default();
        while let Some(arg) = args.first().and_then(|a| a.to_str()).map(str::to_owned) {
            if crate::files::file_io::is_surely_there(&folder.join(&arg)) {
                break;
            }
            if let Some(taken) = start.take_option(&arg, args.get(1))? {
                args.drain(..taken);
                continue;
            }
            match arg.as_str() {
                "--" => {
                    start.files_only = true;
                    args.remove(0);
                    return Ok((start, args));
                }
                remote::REMOTE | remote::REMOTE_ALL => return Ok((start, args)),
                a if Command::named(a).is_some() => return Ok((start, args)),
                a if a.starts_with("--") => return Err(format!("unknown option {a}")),
                _ => break,
            }
        }
        // The first file or folder is here. A start option after it is still read as one.
        let mut paths = Vec::with_capacity(args.len());
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].to_str().unwrap_or_default().to_owned();
            if arg == "--" {
                start.files_only = true;
                paths.extend(args.drain(i + 1..));
                break;
            }
            let is_file = crate::files::file_io::is_surely_there(&folder.join(&arg));
            let taken = match is_file {
                true => None,
                false => start.take_option(&arg, args.get(i + 1))?,
            };
            match taken {
                Some(taken) => i += taken,
                None => {
                    paths.push(args[i].clone());
                    i += 1;
                }
            }
        }
        Ok((start, paths))
    }

    /// Those that only `--remote` takes, for the window that `--remote open` starts when no Glimt
    /// runs: a --name of a process ID, as the new window opens the path under its own, and --wait,
    /// as nothing waits for the window.
    pub(crate) fn forget_remote_options(&mut self) {
        if self.name.as_deref().is_some_and(remote::is_process_id) {
            self.name = None;
        }
        self.wait = false;
    }

    /// Ends Glimt with exit code 2 when a window starts with a --name of only digits, or --wait,
    /// which only `--remote` takes.
    pub(crate) fn refuse_remote_options(&self) {
        let why = match (self.name.as_deref(), self.wait) {
            (Some(name), _) if remote::is_process_id(name) => {
                "a --name of only digits is a process ID, which only --remote takes"
            }
            (_, true) => "--wait goes only with --remote or --remote-all",
            _ => return,
        };
        eprintln!("glimt: {why}");
        std::process::exit(2);
    }

    /// `value` is the argument after `arg`, for an option that has one. Returns how many arguments
    /// it took, or `None` when `arg` is no start option.
    fn take_option(
        &mut self,
        arg: &str,
        value: Option<&OsString>,
    ) -> Result<Option<usize>, String> {
        let value = value.and_then(|a| a.to_str()).unwrap_or_default();
        match arg {
            "--slideshow" => self.slideshow = true,
            "--random" => self.random = true,
            "--fullscreen" => self.fullscreen = true,
            "--kiosk" => self.kiosk = true,
            "--lock-settings" => self.lock_settings = true,
            "--wait" => self.wait = true,
            "--fade" => {
                let k = FADES.iter().position(|f| f.0 == value);
                self.fade = Some(k.ok_or("--fade takes off, short or long")?);
                return Ok(Some(2));
            }
            "--layout" => {
                let layout = LAYOUTS.iter().find(|l| l.0 == value).ok_or_else(|| {
                    let all: Vec<&str> = LAYOUTS.iter().map(|l| l.0).collect();
                    format!("--layout takes one of {}", all.join(", "))
                })?;
                self.layout = Some(layout.0);
                return Ok(Some(2));
            }
            "--name" => {
                if value.is_empty() || !(remote::valid_name(value) || remote::is_process_id(value))
                {
                    return Err(
                        "--name takes letters, digits, - and _, at most 64 bytes, or with \
                         --remote the process ID of a Glimt"
                            .into(),
                    );
                }
                if !remote::name_fits(value) {
                    return Err(format!(
                        "--name {} is too long for remote control here",
                        escaped_name(value)
                    ));
                }
                self.name = Some(value.to_owned());
                return Ok(Some(2));
            }
            _ => return Ok(None),
        }
        Ok(Some(1))
    }
}

/// One that answers and ends without opening a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Command {
    Version,
    CheckConfig,
    BackUp,
    Help,
    ActionList,
}

impl Command {
    /// The parser stops at these names and `answer_without_window` acts on them, so both read the
    /// one list that the frozen options are checked against.
    pub(crate) fn named(arg: &str) -> Option<Command> {
        Some(match arg {
            "--version" | "-V" => Command::Version,
            "--check-config" => Command::CheckConfig,
            "--back-up" => Command::BackUp,
            "--help" | "-h" => Command::Help,
            "--action-list" => Command::ActionList,
            _ => return None,
        })
    }
}

/// Returns true when a command was given, and Glimt has nothing more to do. After `--` the
/// arguments are files, never a command.
pub(crate) fn answer_without_window(start: &Start, args_os: &[OsString]) -> bool {
    let first = (args_os.first().filter(|_| !start.files_only)).and_then(|a| a.to_str());
    match first.and_then(Command::named) {
        Some(Command::Version) => println!("glimt {}", env!("CARGO_PKG_VERSION")),
        Some(Command::CheckConfig) => check_config(args_os.get(1).map(PathBuf::from)),
        Some(Command::BackUp) => back_up(args_os.get(1)),
        Some(Command::Help) => print_help(),
        Some(Command::ActionList) => print!("{}", action_list()),
        None => return false,
    }
    true
}

/// For glimt --check-config [FILE]: what is wrong in the settings file, or FILE, and in the desktop
/// files of added formats and tools (`config_report`). It exits with 1 only when something is wrong
/// in the settings file.
fn check_config(file: Option<PathBuf>) -> ! {
    let given = file.is_some();
    let Some(path) = file.or_else(config::config_path) else {
        eprintln!("glimt: no home folder, so no settings file");
        std::process::exit(CHECK_CONFIG_PROBLEMS);
    };
    let mut desktop_file_problems = crate::features::tools::desktop_file_problems();
    desktop_file_problems.extend(crate::features::tools::old_desktop_files());
    let desktop_file_problems: Vec<String> = desktop_file_problems
        .iter()
        .map(ToString::to_string)
        .collect();
    let (out, err, code) = config_report(config_check(&path, given), &desktop_file_problems);
    out.iter().for_each(|line| println!("{line}"));
    // The window tells it at its start too. It is no problem of the settings file, so it changes no
    // exit code.
    #[cfg(feature = "marks")]
    if let Some(left) = crate::metadata::marks::old_marks_file_left() {
        println!("{left}");
    }
    err.iter().for_each(|line| eprintln!("{line}"));
    std::process::exit(code)
}

/// What --check-config prints on its output and on its errors, and its exit code. The
/// `desktop_file_problems` are printed under a heading of their own and leave the exit code as it
/// is, because a script reads exit 1 as a problem in the settings file.
fn config_report(
    checked: Result<String, Vec<String>>,
    desktop_file_problems: &[String],
) -> (Vec<String>, Vec<String>, i32) {
    let (mut out, err, code) = match checked {
        Ok(line) => (vec![line], Vec::new(), DONE),
        Err(problems) => (Vec::new(), problems, CHECK_CONFIG_PROBLEMS),
    };
    if !desktop_file_problems.is_empty() {
        out.push(crate::support::lang::tr("Added formats and tools:").to_string());
        out.extend(desktop_file_problems.iter().cloned());
    }
    (out, err, code)
}

/// Returns the line that says it is fine, or a line for each problem. A settings file that is not
/// there yet is fine, as Glimt then uses the defaults, unless `given` says that the command line
/// named it.
fn config_check(path: &Path, given: bool) -> Result<String, Vec<String>> {
    let shown = escaped_name(path);
    // Parsed by `parse_checked`, which config's survives_broken_files feeds broken input.
    let problems = match crate::images::decode::read_text(path) {
        Ok(text) => Config::parse_checked(&text).1,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !given => {
            return Ok(format!("{shown}: no settings file; the defaults are used"));
        }
        Err(e) => vec![format!("cannot be read ({e})")],
    };
    match problems.is_empty() {
        true => Ok(format!("{shown}: OK")),
        false => Err(problems.iter().map(|p| format!("{shown}: {p}")).collect()),
    }
}

/// For glimt --back-up DIR. It ends Glimt with exit code 2 when the folder is missing, and with 1
/// when the backup fails.
fn back_up(dir: Option<&OsString>) {
    let Some(dir) = dir else {
        eprintln!("glimt: --back-up takes the folder to put the backup in");
        std::process::exit(BACK_UP_NO_FOLDER);
    };
    match crate::files::backup::back_up_to(Path::new(dir)) {
        Ok(done) => println!("{done}"),
        Err(e) => {
            eprintln!("glimt: {e}");
            std::process::exit(BACK_UP_FAILED);
        }
    }
}

fn print_help() {
    println!(
        "Usage: glimt [OPTIONS] [FILE_OR_FOLDER …]   several folders show as one list\n       glimt --remote COMMAND      to the Glimt used last\n       glimt --remote-all COMMAND  to every running Glimt\n\nOptions:"
    );
    for (option, does) in START_OPTIONS {
        println!("  {option:<24} {does}");
    }
    println!("\nCommands:");
    for (command, does) in remote::COMMANDS {
        println!("  {command:<12} {does}");
    }
    // Their names alone would fill a screen here.
    println!("\nThe actions for run: glimt --action-list");
    println!(
        "\nExit status of --remote: {} done, {} no Glimt took it or none answered in time, {} \
         it cannot be sent, {} a window did not do it, or with --remote-all did not answer in \
         time while another did (the reason on standard error)",
        DONE,
        remote::NOT_TAKEN,
        remote::NOT_SENT,
        remote::NOT_DONE
    );
}

/// A line for each action that `--remote run` takes, in the order of `SCRIPT_ACTIONS`: its name, a
/// tab and its menu label in English. Scripts read this format, so it is frozen in 1.x, and new
/// actions only add lines.
fn action_list() -> String {
    let lines = crate::ui::actions::SCRIPT_ACTIONS.iter();
    lines.map(|a| format!("{a:?}\t{}\n", a.english())).collect()
}

#[cfg(test)]
mod tests {
    use super::Start;
    use crate::support::test_support::temp_dir;
    use std::ffi::OsString;
    use std::fs;

    /// It is printed under its heading. Exit 1 stays a problem in the settings file, as scripts
    /// read it.
    #[test]
    fn a_desktop_file_problem_alone_keeps_check_config_at_0() {
        let problem = ["t.desktop gets no files".to_owned()];
        let (out, err, code) = super::config_report(Ok("settings: OK".into()), &problem);
        assert_eq!(code, super::DONE);
        assert!(err.is_empty() && out.ends_with(&problem) && out.len() == 3);
        let (_, err, code) = super::config_report(Err(vec!["bad line".into()]), &problem);
        assert_eq!((code, err.len()), (super::CHECK_CONFIG_PROBLEMS, 1));
        let (out, _, _) = super::config_report(Ok("settings: OK".into()), &[]);
        assert_eq!(out, ["settings: OK"]);
    }

    /// In front of the file or folder. The rest is left as it was.
    #[test]
    fn parses_start_options() {
        let args = |a: &[&str]| a.iter().map(Into::into).collect::<Vec<OsString>>();
        let (s, rest) = Start::parse(args(&[
            "--fullscreen",
            "--layout",
            "2x2",
            "--slideshow",
            "d",
        ]))
        .unwrap();
        assert!(s.fullscreen && s.slideshow && !s.random && s.layout == Some("2x2"));
        assert_eq!(rest, args(&["d"]));
        let (s, rest) = Start::parse(args(&["--random", "--remote", "next"])).unwrap();
        assert!(s.random && s.layout.is_none() && !s.wait);
        assert_eq!(rest, args(&["--remote", "next"]));
        let (s, rest) = Start::parse(args(&["--wait", "--remote", "run", "Toolbar"])).unwrap();
        assert!(s.wait);
        assert_eq!(rest, args(&["--remote", "run", "Toolbar"]));
        assert!(Start::parse(args(&["--layout", "3x3"])).is_err());
        assert!(Start::parse(args(&["--layout"])).is_err());
        assert!(Start::parse(args(&["--bogus"])).is_err());
        let (s, rest) = Start::parse(args(&["--name", "left", "--remote", "next"])).unwrap();
        assert_eq!(
            (s.name.as_deref(), rest),
            (Some("left"), args(&["--remote", "next"]))
        );
        // Only digits are a process ID, which main takes only with --remote.
        assert_eq!(
            Start::parse(args(&["--name", "123"]))
                .unwrap()
                .0
                .name
                .as_deref(),
            Some("123")
        );
        assert!(Start::parse(args(&["--name", "12345678901"])).is_err());
        assert!(Start::parse(args(&["--name", "a/b"])).is_err());
        // The limit counts bytes, as the error says: 33 letters of two bytes each are too many.
        let told = Start::parse(args(&["--name", &"æ".repeat(33)]))
            .err()
            .unwrap();
        assert!(told.contains("at most 64 bytes"), "{told}");
        assert!(Start::parse(args(&["--name"])).is_err());
        assert!(Start::parse(args(&["--kiosk", "d"])).unwrap().0.kiosk);
        assert!(
            Start::parse(args(&["--lock-settings"]))
                .unwrap()
                .0
                .lock_settings
        );
        assert_eq!(
            Start::parse(args(&["--fade", "long"])).unwrap().0.fade,
            Some(2)
        );
        assert!(Start::parse(args(&["--fade", "slow"])).is_err());
        let (_, rest) = Start::parse(args(&["--version"])).unwrap();
        assert_eq!(rest, args(&["--version"]));
    }

    /// As its name, a tab and a label. The format is frozen in 1.x, so one line of it is pinned
    /// here.
    #[test]
    fn the_action_list_has_every_script_action_once() {
        let text = super::action_list();
        let lines: Vec<(&str, &str)> = (text.lines())
            .map(|line| line.split_once('\t').expect(line))
            .collect();
        let script = crate::ui::actions::SCRIPT_ACTIONS;
        assert_eq!(lines.len(), script.len());
        for action in script {
            let name = format!("{action:?}");
            let found = lines.iter().filter(|(n, _)| *n == name);
            assert_eq!(found.count(), 1, "{name}");
        }
        assert!(lines.iter().all(|(_, label)| !label.is_empty()));
        assert!(text.contains("\nZoomIn\tZoom In\n"));
    }

    /// On a new account: it says that the defaults are used and exits with 0. A file named on the
    /// command line that is not there is still a problem.
    #[test]
    fn checks_a_settings_file_that_is_not_there_yet() {
        let dir = temp_dir();
        let none = dir.join("config");
        assert_eq!(
            super::config_check(&none, false),
            Ok(format!(
                "{}: no settings file; the defaults are used",
                none.display()
            ))
        );
        assert!(super::config_check(&none, true).is_err());
        fs::write(&none, "thumbnails=true\n").unwrap();
        assert_eq!(
            super::config_check(&none, false),
            Ok(format!("{}: OK", none.display()))
        );
        fs::write(&none, "thumbnail=true\n").unwrap();
        assert_eq!(super::config_check(&none, true).unwrap_err().len(), 1);
    }

    /// Also `-h`, or one named like an option, which could otherwise not be opened from the command
    /// line.
    #[test]
    fn files_follow_two_dashes() {
        let args = |a: &[&str]| a.iter().map(Into::into).collect::<Vec<OsString>>();
        let (s, rest) = Start::parse(args(&["--slideshow", "--", "-h", "--x.jpg"])).unwrap();
        assert!(s.slideshow && s.files_only);
        assert_eq!(rest, args(&["-h", "--x.jpg"]));
        assert!(
            !super::answer_without_window(&s, &rest),
            "-h after -- was taken as --help"
        );
        let (s, rest) = Start::parse(args(&["--", "--remote", "next"])).unwrap();
        assert!(s.files_only && !super::answer_without_window(&s, &rest));
        assert_eq!(rest, args(&["--remote", "next"]));
        assert!(!Start::parse(args(&["d"])).unwrap().0.files_only);
    }

    /// As Geeqie reads its options. Anything else after a file stays a file, and `--` still ends
    /// the options.
    #[test]
    fn start_options_after_the_files_are_read() {
        let args = |a: &[&str]| a.iter().map(Into::into).collect::<Vec<OsString>>();
        let (s, rest) =
            Start::parse(args(&["a.jpg", "--fullscreen", "b", "--fade", "long"])).unwrap();
        assert!(s.fullscreen && s.fade == Some(2));
        assert_eq!(rest, args(&["a.jpg", "b"]));
        let (s, rest) = Start::parse(args(&["a.jpg", "--remote", "--x", "-h"])).unwrap();
        assert!(!s.fullscreen);
        assert_eq!(rest, args(&["a.jpg", "--remote", "--x", "-h"]));
        let (s, rest) = Start::parse(args(&["a.jpg", "--", "--random", "c"])).unwrap();
        assert!(s.files_only && !s.random);
        assert_eq!(rest, args(&["a.jpg", "--random", "c"]));
        assert!(Start::parse(args(&["a.jpg", "--layout", "9x9"])).is_err());
        // The arguments of --remote are its own.
        let (s, rest) = Start::parse(args(&["--remote", "open", "a", "--random"])).unwrap();
        assert!(!s.random);
        assert_eq!(rest, args(&["--remote", "open", "a", "--random"]));
    }

    /// As a shell's `*` gives it from a downloaded folder, before and after the other files. Risk:
    /// a file named "--kiosk" starts a kiosk that only `--remote quit` ends.
    #[test]
    fn a_file_named_like_an_option_is_a_file() {
        let args = |a: &[&str]| a.iter().map(Into::into).collect::<Vec<OsString>>();
        let dir = temp_dir();
        for name in ["--kiosk", "--layout"] {
            fs::write(dir.join(name), b"").unwrap();
        }
        let (s, rest) = Start::parse_in(args(&["a.jpg", "--kiosk", "--layout"]), &dir).unwrap();
        assert!(!s.kiosk && s.layout.is_none());
        assert_eq!(rest, args(&["a.jpg", "--kiosk", "--layout"]));
        let (s, rest) = Start::parse_in(args(&["--kiosk", "a.jpg", "--fullscreen"]), &dir).unwrap();
        assert!(!s.kiosk && s.fullscreen);
        assert_eq!(rest, args(&["--kiosk", "a.jpg"]));
    }
}
