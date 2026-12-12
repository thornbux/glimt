//! The update check: whether glimt.pario.no names a newer Glimt than this one. It runs once a
//! day when `check_for_updates` is on, and from Help → Check for Updates… at any time. It only
//! tells; nothing is downloaded.

use crate::files::external::{open_url, run_limited, stoppable_command};
use crate::support::format::{Shown, ShownText};
use crate::support::lang::tr;
use crate::support::threads::{self, Busy, Receiving, Took, Unwaited};
use crate::tf;
use eframe::egui;
use std::time::{Duration, Instant};

/// Where each release names the newest version, as `{"version": "X.Y.Z"}`. Every Glimt that
/// has the update check reads it, so the website keeps it (docs/FROZEN.md).
const RELEASE_URL: &str = "https://glimt.pario.no/release.json";

/// curl's options for the check. `-q` comes first, because curl reads it only there: it then
/// reads no ~/.curlrc, whose `-o` would make every check fail and whose `-L` would follow a
/// redirect. A proxy set only in ~/.curlrc is not used, and one in the environment still is.
const CURL_OPTIONS: [&str; 6] = ["-q", "-fsS", "--proto", "=https", "--max-time", "10"];

/// The page that the status bar's offer opens.
const DOWNLOAD_URL: &str = "https://glimt.pario.no/download/";

/// How long after the start the first automatic check waits, so that it never slows the
/// first image.
const FIRST_LOOK_AFTER: Duration = Duration::from_secs(5);

/// How often the window looks whether a new day has come, for a window left open for days.
const LOOK_AGAIN_AFTER: Duration = Duration::from_secs(3600);

/// A version as three numbers, compared by number, so that 0.118.0 is newer than 0.99.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version(u64, u64, u64);

impl Version {
    /// Returns the version that `text` names as exactly X.Y.Z of digits. Returns `None` for
    /// anything else, a pre-release such as 1.0.0-rc1 among them, which is never offered.
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        });
        let version = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl Shown for Version {
    fn shown(&self) -> ShownText {
        let dot = ShownText::untranslated(".");
        let [a, b, c] = [self.0, self.1, self.2].map(ShownText::number);
        ShownText::concat([&a, &dot, &b, &dot, &c])
    }
}

/// What a check found.
#[derive(Debug, PartialEq)]
enum Answer {
    Newer(Version),
    UpToDate,
    /// The check could not be made or its answer not read, for the reason it holds.
    Failed(ShownText),
}

/// Who started a check, which decides whether its answer is told.
#[derive(Clone, Copy)]
enum Asked {
    /// The daily check, which is silent unless it finds a newer version.
    Automatically,
    /// Help → Check for Updates…, which tells every answer.
    ByTheUser,
}

/// The update check's state in the window.
pub(crate) struct UpdateCheck {
    asking: Receiving<Answer>,
    asked: Asked,
    /// The newer version found, offered in the status bar unless it was dismissed.
    found: Option<Version>,
    /// When the window looks next whether the daily check is due.
    next_look: Instant,
}

impl Default for UpdateCheck {
    fn default() -> Self {
        UpdateCheck {
            asking: Receiving::none(),
            asked: Asked::Automatically,
            found: None,
            next_look: Instant::now() + FIRST_LOOK_AFTER,
        }
    }
}

impl crate::App {
    /// Starts the daily check when it is on and due: a few seconds after the start, and then
    /// once a day, by the date in `last_update_check`. The date is saved before the check, so
    /// a check that fails waits until the next day too.
    pub(crate) fn look_for_updates(&mut self, ctx: &egui::Context) {
        let check = &mut self.update_check;
        if !self.config.check_for_updates || check.asking.is_some() {
            return;
        }
        let now = Instant::now();
        if now < check.next_look {
            ctx.request_repaint_after(check.next_look - now);
            return;
        }
        check.next_look = now + LOOK_AGAIN_AFTER;
        let today = today();
        if self.config.last_update_check != today {
            self.config.last_update_check = today;
            self.config.save();
            self.start_update_check(ctx, Asked::Automatically);
        }
    }

    /// Help → Check for Updates…, also with the daily check off. Its answer is told.
    pub(crate) fn check_for_updates_now(&mut self, ctx: &egui::Context) {
        self.start_update_check(ctx, Asked::ByTheUser);
    }

    fn start_update_check(&mut self, ctx: &egui::Context, asked: Asked) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_check.asking = Receiving::of(rx);
        self.update_check.asked = asked;
        let ctx = ctx.clone();
        threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
            // A window that is gone has no use for the answer.
            let _ = tx.send(ask());
            ctx.request_repaint();
        });
    }

    /// Takes the check's answer: a newer version is offered in the status bar, and the answer
    /// of a check the user asked for is told.
    pub(crate) fn receive_update_check(&mut self) {
        let answer = match self.update_check.asking.take() {
            Took::Nothing => return,
            Took::Answer(answer) => answer,
            Took::Gone => Answer::Failed(tr("the check stopped unexpectedly")),
        };
        let told = matches!(self.update_check.asked, Asked::ByTheUser);
        match answer {
            Answer::Newer(version) => {
                self.update_check.found = Some(version);
                if told {
                    self.notice
                        .give(tf!("Glimt {version} is available", version));
                }
            }
            Answer::UpToDate => {
                self.update_check.found = None;
                if told {
                    self.notice.give(tr("Glimt is up to date"));
                }
            }
            Answer::Failed(reason) if told => self
                .notice
                .give_error(tf!("Could not check for updates: {reason}", reason)),
            Answer::Failed(_) => {}
        }
    }

    /// Returns the newer version to offer: the one found, unless the user dismissed it.
    fn update_to_offer(&self) -> Option<Version> {
        let dismissed = &self.config.dismissed_update_version;
        (self.update_check.found).filter(|v| v.to_string() != *dismissed)
    }

    /// The status bar's offer of a newer version: a link to the download page, and Dismiss,
    /// which hides it until a still newer version is found.
    pub(crate) fn update_offer(&mut self, ui: &mut egui::Ui) {
        let Some(version) = self.update_to_offer() else {
            return;
        };
        ui.separator();
        let text = tf!("Glimt {version} is available", version);
        if crate::ui::menus::link(ui, text).clicked() {
            open_url(DOWNLOAD_URL);
        }
        if crate::ui::menus::small_button(ui, tr("Dismiss")).clicked() {
            self.config.dismissed_update_version = version.to_string();
            self.config.save();
        }
    }
}

/// Asks glimt.pario.no for the newest version, with curl, which is in every desktop. It waits
/// for the network, so it runs in a thread of its own.
fn ask() -> Answer {
    let mut curl = stoppable_command("curl");
    curl.args(CURL_OPTIONS).arg(RELEASE_URL);
    match run_limited(curl, 4096, Duration::from_secs(15)) {
        Ok(out) => answer_to(&String::from_utf8_lossy(&out), env!("CARGO_PKG_VERSION")),
        Err(reason) => Answer::Failed(reason),
    }
}

/// Returns what `json`, the website's release.json, says to a Glimt of version `own`.
fn answer_to(json: &str, own: &str) -> Answer {
    match version_in(json) {
        None => Answer::Failed(tr("the answer could not be read")),
        Some(newest) => match Version::parse(newest) {
            // A Glimt whose own version cannot be read is offered nothing.
            Some(newest) if Version::parse(own).is_some_and(|own| newest > own) => {
                Answer::Newer(newest)
            }
            _ => Answer::UpToDate,
        },
    }
}

/// Returns the text of the `"version"` field in `json`, read as the website writes it. Returns
/// `None` when there is none. It reads only that, so no JSON crate is needed.
fn version_in(json: &str) -> Option<&str> {
    let (_, after) = json.split_once("\"version\"")?;
    let after = after.trim_start().strip_prefix(':')?.trim_start();
    let (value, _) = after.strip_prefix('"')?.split_once('"')?;
    Some(value)
}

/// Returns today's date in UTC, as YYYY-MM-DD, which `last_update_check` holds.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    crate::support::format::utc_time(secs)
        .chars()
        .take(10)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Answer, CURL_OPTIONS, Version, answer_to, version_in};

    const SAMPLE: &str = "{\"version\": \"0.118.0\"}\n";

    /// Risk: curl reads the user's ~/.curlrc, whose options can break the check (#374).
    #[test]
    fn curl_reads_no_curlrc() {
        assert_eq!(CURL_OPTIONS[0], "-q");
    }

    /// Risk: a version is compared as text, so 0.100.0 counts as older than 0.99.0.
    #[test]
    fn versions_compare_by_number() {
        let newer = |json: &str, own| matches!(answer_to(json, own), Answer::Newer(_));
        assert!(newer(SAMPLE, "0.117.0"));
        assert!(newer("{\"version\":\"0.100.0\"}", "0.99.0"));
        assert!(newer("{\"version\":\"1.0.0\"}", "0.200.9"));
        assert!(!newer(SAMPLE, "0.118.0"));
        assert!(!newer(SAMPLE, "0.119.0"));
        assert!(!newer(SAMPLE, "0.100.0-dev"));
        for junk in [
            "1.0.0-rc1",
            "1.0",
            "1.0.0.0",
            "",
            "1..0",
            "+1.0.0",
            "99999999999999999999.0.0",
        ] {
            let json = format!("{{\"version\": \"{junk}\"}}");
            assert_eq!(answer_to(&json, "0.117.0"), Answer::UpToDate, "{junk}");
        }
        assert!(matches!(answer_to("<html>", "0.117.0"), Answer::Failed(_)));
        assert_eq!(
            Version::parse("0.118.0").map(|v| v.to_string()),
            Some("0.118.0".into())
        );
    }

    /// Risk: a broken answer from the server panics the check.
    #[test]
    fn survives_broken_release_json() {
        assert_eq!(version_in(SAMPLE), Some("0.118.0"));
        for broken in crate::support::test_support::broken(SAMPLE.as_bytes()) {
            let _ = answer_to(&String::from_utf8_lossy(&broken), "0.117.0");
        }
    }

    /// Risk: a dismissed version is offered again, or a newer one after it is not.
    #[test]
    fn a_dismissed_version_is_offered_again_only_when_newer() {
        let name = format!("glimt-test-update-offer-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, _ctx) = crate::support::test_support::app_on(&dir);
        assert_eq!(app.update_to_offer(), None);
        app.update_check.found = Version::parse("0.200.0");
        assert_eq!(app.update_to_offer(), Version::parse("0.200.0"));
        app.config.dismissed_update_version = "0.200.0".into();
        assert_eq!(app.update_to_offer(), None);
        app.update_check.found = Version::parse("0.201.0");
        assert_eq!(app.update_to_offer(), Version::parse("0.201.0"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
