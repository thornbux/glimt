//! Remote control, as with `geeqie --remote`. `glimt --remote next` sends a command to the Glimt
//! window used last, and `glimt --remote-all quit` sends one to every window. Each Glimt listens on
//! its own Unix socket in `$XDG_RUNTIME_DIR/glimt`, which only the user can reach, and the one that
//! gets the focus writes its ID to `focused` there. A Glimt started with `--name left` listens as
//! `left` instead of its process ID. Both ends are here: `client` sends, and `listen` receives.

use crate::features::remote;
use crate::images::decode::{copy_limited, read_line_limited};
use crate::support::format::{ShownText, escaped_name};
use crate::support::lang::tr;
#[cfg(feature = "test-hooks")]
use crate::support::test_hooks;
use crate::support::threads::lock_even_if_poisoned;
use crate::support::threads::{self, Busy, Unwaited};
use crate::support::threads::{
    Answered, Broke, KeptAnswerSender, Receiving, Took, Working, kept_answer_channel,
};
use crate::tf;
use crate::ui::actions::Action;
use eframe::egui;
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;

/// For `glimt --help`.
pub const COMMANDS: &[(&str, &str)] = &[
    ("next", "Show the next image"),
    ("previous", "Show the previous image"),
    ("first", "Show the first image"),
    ("last", "Show the last image"),
    (
        "slideshow [on|off]",
        "Start or stop the slideshow; without the word, the other of the two",
    ),
    (
        "random [on|off]",
        "Random order on or off; without the word, the other",
    ),
    (
        "fullscreen [on|off]",
        "Enter or leave full screen; without the word, the other",
    ),
    (
        "subfolders on|off",
        "Include the images of the subfolders in the list for this session, or not (View → Include \
         Subfolders This Session)",
    ),
    (
        "open PATH",
        "Show a file, folder or collection, or mount a network location such as \
         smb://nas/photos (starts Glimt if it is not running)",
    ),
    (
        "title [TEXT…]",
        "This window's title, a template as in Preferences (%name%, %path%, %folder%, %app%, %id%); without the text, the one in Preferences",
    ),
    (
        "name [NAME]",
        "Give this window a new --name, which --remote reaches it by from now on; without NAME, none, so its process ID does, or nothing when remote control is off in Preferences",
    ),
    (
        "identify",
        "Show this window's ID (%id%: its --name or process ID, or both, as left (4242), when it shares its name) large over the image for a few seconds",
    ),
    ("quit", "Close Glimt"),
    (
        "run ACTION",
        "Do an action by its name, one of those glimt --action-list lists, which change no file, sidecar, mark or collection",
    ),
    (
        "current",
        "Print the path of the image shown, ending in a NUL byte",
    ),
    (
        "selection",
        "Print the selected files (or the one shown), each ending in a NUL byte",
    ),
    (
        "select PATH…",
        "Select these files of the list and show the first; prints those not in it",
    ),
    (
        "info [FILE…]",
        "Print what Glimt knows about the image shown, or about these files: a key, a tab and a value to a line, with a backslash, tab, line break and a keyword's ; written as \\\\, \\t, \\n or \\r and \\;, and a blank line after each file",
    ),
    #[cfg(feature = "test-hooks")]
    (
        "where LABEL",
        "Print where the menu item, button or choice with that text is, as x y (the release tests' build only)",
    ),
];

/// The option that sends a command to the Glimt used last.
pub const REMOTE: &str = "--remote";
pub const REMOTE_ALL: &str = "--remote-all";

/// The exit code when a command cannot be sent: unknown, with the wrong arguments, a `run` of an
/// action that is not for scripts, more than `MAX_SELECT` files, or a path that cannot go in the
/// text sent (not UTF-8, or with a line break or carriage return in it).
pub const NOT_SENT: i32 = 2;

/// The exit code when no Glimt takes the command, or none of those that took it answers in time.
/// `exit_code` chooses between this and `NOT_DONE`.
pub const NOT_TAKEN: i32 = 1;

/// The exit code when a window took the command but did not do it: a `run` refused while a dialog
/// is open or a text field has the focus, or a command that window does not know (an older Glimt
/// than the client). With `--remote-all` it is enough that one window did not do it, or did not
/// answer in time while another one answered.
pub const NOT_DONE: i32 = 3;

/// Before the reason. Every other answer of a command is empty, and that of a query is paths, which
/// start with "/".
const NOT_DONE_ANSWER: &str = "not done: ";

/// Before a command that `--wait` sends. The window then answers only when the work that the
/// command started has ended. A window older than `--wait` does not know the line, and does
/// nothing: one of 0.76 or newer answers that it does not know the command, and one of 0.75 or
/// older answers nothing.
const WAIT_WORD: &str = "wait ";

/// The answer to a command sent with `--wait` that was done, with no write failing while its work
/// ran. It is not empty, because an empty answer is that of a window of 0.75 or older, which did
/// nothing.
const OUTCOME_DONE: &str = "done\n";

/// How long a command sent with `--wait` may take, with the work it started. A folder of 500,000
/// files on a slow share is read within it.
const OUTCOME_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// As `--remote name` prints it.
const NOT_A_NAME: &str =
    "a name holds letters, digits, - and _, not only digits, and at most 64 bytes";

/// As `--remote name` prints it when the naming panicked.
const NAMING_BROKE: &str = "Glimt met an error while it named the window";

/// The keys of `--remote info`'s answer before the EXIF rows, in their order. Scripts read them, so
/// they stay as they are, and a new one goes at the end.
const INFO_KEYS: [&str; 13] = [
    "path",
    "file_size",
    "modified",
    "width",
    "height",
    "format",
    "orientation",
    "stars",
    "marks",
    "keywords",
    "comment",
    "alt_text",
    "extended_description",
];

/// How long `--remote identify` shows the window's ID.
pub(crate) const IDENTIFY_TIME: std::time::Duration = std::time::Duration::from_secs(3);

/// Holds the name of the Glimt that had the focus last.
pub const FOCUSED_FILE: &str = "focused";

/// The most files `select` and `info` take, because the window finds a select's files in its own
/// thread. Glimt's client checks it, and the window too, for any other program that sends on the
/// socket.
pub const MAX_SELECT: usize = 100_000;

const TOO_MANY_FILES: &str = "more than 100000 files";

/// In bytes, for a command other than `select` and `info`: room for a path or a title.
const MOST_LINE: u64 = 64 * 1024;

/// For a `select` or `info`, in bytes. It holds `MAX_SELECT` files of 670 bytes on average, and one
/// client holds no more memory than about twice this.
const MOST_FILES_LINE: u64 = 64 << 20;

/// In bytes, so that a program on the socket that sends without end does not fill the memory. It
/// holds the `info` of `MAX_SELECT` files.
const MOST_ANSWER: u64 = 1 << 30;

/// A command whose line was cut off by the end of the client's time is never run. A line that the
/// client ended by closing its side is whole, and runs.
const CUT_OFF: &str = "the command did not come whole";

/// Served at once, each by a thread of its own.
const MOST_CLIENTS: usize = 16;

/// Accepted, and waiting for a place among `MOST_CLIENTS`. One more waits in the socket's queue,
/// unaccepted.
const MOST_ACCEPTED_WAITING: usize = 64;

/// The most commands sent with `--wait` whose work is waited for at once. Such a command gives its
/// client's place among `MOST_CLIENTS` to the next client and takes one of these instead, so that
/// sixteen of them do not keep every query out. One more is told at once that it is not done.
const MOST_WAITING: usize = 64;

/// `MOST_WAITING` of them.
const TOO_MANY_WAITING: &str = "too many commands wait for their work";

/// How long a client waits for each part of an answer, and the window for a client's command.
/// `info` sends each file's record as soon as it is read, so its whole answer may take as long as
/// its files take.
const WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long before its client stops waiting the window gives up a command that still waits, so that
/// the answer "not done" reaches the client in time. A command done after its client was told "no
/// answer" would be done twice when the script tries again.
const TIME_TO_ANSWER: std::time::Duration = std::time::Duration::from_secs(1);

const TIME_RAN_OUT: &str = "its time ran out while it waited";

/// How long a look for a running Glimt on a socket waits for the connection. A Glimt that runs
/// takes it at once, unless it hangs.
const PROBE_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Each with a new connection, before the socket counts as answered. Under heavy load the thread
/// that connects may not run within one `PROBE_WAIT`, which says nothing about the socket.
const PROBE_TRIES: u32 = 2;

/// From `--name`, or later `--remote name` and Window → Set Window Name….
static GIVEN_NAME: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The ID of the socket this Glimt listens on: `socket_id()`, or `NAME.ID` for a window that shares
/// its --name with one that listens as `NAME` already.
static LISTENING_AS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// A window took a command but gave no answer in time.
static TIMED_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A window took a command and answered it in time, whether it did it or not.
static ANSWERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A window answered that it did not do the command.
static WAS_NOT_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This Glimt listens on its socket, so it removes it when it closes.
static LISTENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The listening socket's file number, -1 when this Glimt does not listen.
static LISTENER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// Found once (`find_instance_id`), because every new thumbnail asks.
static INSTANCE_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Held while the window's name is changed or its socket made, so that one change waits for the one
/// before it, each in a thread of its own.
static NAMING: std::sync::Mutex<()> = std::sync::Mutex::new(());

static WAITING_PLACES: WaitingPlaces = WaitingPlaces::new(MOST_WAITING);

/// Clients connected, and queries sent to the window whose answers are not written yet.
static UNFINISHED_ANSWERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// For a query's answer: paths, each ending in a NUL byte, as `find -print0` writes them, because a
/// file name can hold a line break.
pub type Reply = mpsc::Sender<Vec<u8>>;

/// A command from a client: its line, where its answer goes, and the time after which the window no
/// longer does it, a moment before its client stops waiting.
pub type Sent = (String, Option<Reply>, std::time::Instant);

/// Whom the answer goes back to.
pub(crate) enum NameAskedBy {
    /// Window → Set Window Name…, which tells a refusal in a notice.
    Dialog,
    /// `--remote name`, answered where there is a client to answer.
    Remote(Option<Reply>),
    /// The window's start, which listens as its --name, or as its name and process ID when another
    /// window has that name already.
    Start,
}

/// Who asked, and `Err(None)` for a name that a window cannot take, `Err(Some(why))` for one
/// refused for another reason, or `Broke` when the naming panicked.
pub(crate) type NameAnswer = Answered<NameAskedBy, Result<(), Option<ShownText>>>;

/// One of `UNFINISHED_ANSWERS` while it lives.
struct UnfinishedAnswer;

impl UnfinishedAnswer {
    fn new() -> Self {
        UNFINISHED_ANSWERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        UnfinishedAnswer
    }
}

impl Drop for UnfinishedAnswer {
    fn drop(&mut self) {
        UNFINISHED_ANSWERS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Each read waits only for the time left until `until`, the end of the client's time for its
/// command, so a client that sends a byte now and then holds its thread no longer than that.
struct ReadBefore {
    stream: UnixStream,
    until: std::time::Instant,
}

impl std::io::Read for ReadBefore {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self
            .until
            .saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        std::io::Read::read(&mut self.stream, buf)
    }
}

/// A client's place among those served at once, given back when it is dropped, and when the client
/// was accepted.
struct ClientPlace {
    free: mpsc::Sender<()>,
    accepted: std::time::Instant,
}

impl Drop for ClientPlace {
    fn drop(&mut self) {
        let _ = self.free.send(());
    }
}

/// For the commands sent with `--wait`, at most `most` at once.
struct WaitingPlaces {
    taken: std::sync::atomic::AtomicUsize,
    most: usize,
}

impl WaitingPlaces {
    const fn new(most: usize) -> Self {
        WaitingPlaces {
            taken: std::sync::atomic::AtomicUsize::new(0),
            most,
        }
    }

    /// `None` when all places are taken.
    fn take(&self) -> Option<WaitingPlace<'_>> {
        // Taken first, and given back as it is dropped when it was one too many, so that two
        // clients at once never both take the last place.
        let place = WaitingPlace(self);
        let taken_before = (self.taken).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        (taken_before < self.most).then_some(place)
    }
}

/// Given back when it is dropped.
struct WaitingPlace<'a>(&'a WaitingPlaces);

impl Drop for WaitingPlace<'_> {
    fn drop(&mut self) {
        (self.0.taken).fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A command sent with `--wait`, whose answer waits until the work it started has ended.
struct AwaitedOutcome {
    /// As without `--wait`.
    command_answer: mpsc::Receiver<Vec<u8>>,
    /// Only its work is waited for then.
    was_done: bool,
    /// Its outcome is told as the window closes, after the last writes, or when a write fails and
    /// keeps the window open.
    closes_the_window: bool,
    /// To the client.
    reply: Reply,
    /// How many failed writes the window had told when the command came. One that fails after that,
    /// while the work runs, makes the command not done.
    failed_writes_before: u64,
    /// The client has then stopped waiting, and the outcome is dropped.
    until: std::time::Instant,
}

pub(crate) struct Listener {
    rx: mpsc::Receiver<Sent>,
    /// For a window that starts to listen when it is given a name.
    tx: mpsc::Sender<Sent>,
    /// The commands that came while the place to open was looked up, a select that came while the
    /// folder was read or while Delete or Rename asked, and those after it that may open another
    /// folder (`must_wait`). They are done in the order they came, unless their time runs out
    /// first.
    waiting_commands: Vec<Sent>,
    /// `--remote identify` shows the window's ID over the image until then.
    identify_until: Option<std::time::Instant>,
    /// See `listens`.
    listens_without_name: bool,
    /// In the background, because the socket is renamed for a name.
    name_sender: KeptAnswerSender<NameAnswer>,
    name_answers: Receiving<(NameAnswer, Working)>,
    /// The commands sent with `--wait` that were taken.
    awaiting_outcome: Vec<AwaitedOutcome>,
}

impl Listener {
    /// Listens when the window does without a name, or when it was started with --name. The socket
    /// is made in the background.
    pub(crate) fn new(
        ctx: &egui::Context,
        busy: &std::sync::Arc<std::sync::atomic::AtomicUsize>,
        listens_without_name: bool,
    ) -> Self {
        let start_listening =
            listens(listens_without_name, given_name().is_some()).then_some(listen);
        Self::start(ctx, busy, listens_without_name, start_listening)
    }

    /// Its answer comes back as a name's does, because the title shows the ID that the window
    /// listens as, which is known only once the socket is made. It holds the busy pointer until
    /// then, because a command can come once the socket listens, and its `--wait` waits for the
    /// title's ID.
    fn start(
        ctx: &egui::Context,
        busy: &std::sync::Arc<std::sync::atomic::AtomicUsize>,
        listens_without_name: bool,
        start_listening: Option<
            impl FnOnce(mpsc::Sender<Sent>, egui::Context) -> Result<(), ShownText> + Send + 'static,
        >,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let (name_sender, name_answers) = kept_answer_channel(busy);
        if let Some(start_listening) = start_listening {
            let (tx, listener_ctx) = (tx.clone(), ctx.clone());
            threads::spawn_answering_to(&name_sender, ctx, NameAskedBy::Start, move |_| {
                let taken = {
                    let _one_at_a_time = lock_even_if_poisoned(&NAMING);
                    start_listening(tx, listener_ctx)
                };
                if let Err(why) = &taken {
                    eprintln!("{why}");
                }
                taken.map_err(Some)
            });
        }
        Listener {
            rx,
            tx,
            waiting_commands: Vec::new(),
            identify_until: None,
            listens_without_name,
            name_sender,
            name_answers: Receiving::of(name_answers),
            awaiting_outcome: Vec::new(),
        }
    }

    pub(crate) fn awaits_an_outcome(&self) -> bool {
        !self.awaiting_outcome.is_empty()
    }

    /// `None` when it has run out, or when no window was asked to show its ID.
    pub(crate) fn identify_time_left(&self) -> Option<std::time::Duration> {
        let now = std::time::Instant::now();
        self.identify_until
            .and_then(|until| until.checked_duration_since(now))
    }
}

impl crate::App {
    /// While the place that an `open` named is looked up or mounted, every command but `quit`
    /// waits, and a `select` waits too while the folder is read or a dialog asks about the
    /// selection.
    pub(crate) fn receive_remote(&mut self, ctx: &egui::Context) {
        // The background work's answers first, because a hidden window runs no `ui`, which takes
        // them too, and a waiting command and a `--wait` answer wait for them.
        self.receive_answers(ctx);
        // A command whose client has stopped waiting is never done, so that a script that tries
        // again does not get it twice.
        let now = std::time::Instant::now();
        let (late, waiting): (Vec<Sent>, _) = std::mem::take(&mut self.remote.waiting_commands)
            .into_iter()
            .partition(|(_, _, until)| *until <= now);
        self.remote.waiting_commands = waiting;
        answer_not_done(late, TIME_RAN_OUT);
        // The waiting ones are done in the order they came, until one (an `open`) makes them wait
        // again. Each gets its own answer, from the list as it was when it was sent.
        while let Some((command, reply, _)) = self.remote.waiting_commands.first()
            && !self.must_wait(command, reply.is_some())
        {
            let (command, reply, _) = self.remote.waiting_commands.remove(0);
            self.handle_remote(ctx, &command, reply);
        }
        while let Ok((command, reply, until)) = self.remote.rx.try_recv() {
            // Taken late, as by a window that was held up.
            if until <= std::time::Instant::now() {
                answer_not_done(vec![(command, reply, until)], TIME_RAN_OUT);
                continue;
            }
            let (command, reply) = self.await_outcome(ctx, command, reply);
            // An `open` replaces a look-up that has not answered, so that a script can leave a
            // share that stopped answering. The commands that waited were sent for a place that
            // will not open, so they are not done.
            if is_open(&command) && self.folder.is_opening() {
                self.cancel_waiting_commands("the place is no longer being opened");
            }
            // A command behind a waiting one that may open another folder would otherwise act on
            // the list from before that folder.
            let behind_an_open =
                (self.remote.waiting_commands.iter()).any(|(waiting, ..)| may_relist(waiting));
            // A quit does not read the list, and a look-up on a share that stopped answering would
            // otherwise hold it for ever.
            let wait = command.trim() != "quit"
                && (self.must_wait(&command, reply.is_some())
                    || (!self.remote.waiting_commands.is_empty()
                        && (may_relist(&command) || behind_an_open)));
            if !wait {
                self.handle_remote(ctx, &command, reply);
            } else if self.remote.waiting_commands.len() < 64 {
                self.remote.waiting_commands.push((command, reply, until));
            }
            // When more than that are waiting, the answer is dropped, and the client is told "no
            // answer" (serve), so the script tries again.
        }
        // A hidden window draws no frame of its own, so it looks again when a waiting command's
        // time runs out.
        if let Some(first) = self.remote.waiting_commands.iter().map(|c| c.2).min() {
            ctx.request_repaint_after(first.saturating_duration_since(std::time::Instant::now()));
        }
        self.answer_awaited_outcomes(ctx, false);
    }

    /// A command sent with `--wait` loses its word, and its answer goes to `awaiting_outcome`. A
    /// query, and a command sent without `--wait`, are returned as they came.
    fn await_outcome(
        &mut self,
        ctx: &egui::Context,
        command: String,
        reply: Option<Reply>,
    ) -> (String, Option<Reply>) {
        let (Some(waited), Some(reply)) = (command.strip_prefix(WAIT_WORD), reply.clone()) else {
            return (command, reply);
        };
        if is_query(waited) {
            return (waited.to_owned(), Some(reply));
        }
        // The sidecars that nobody asked for would hold the answer until all are made (#438).
        self.put_off_new_sidecars();
        // A failed write told before the command came is taken first, so that it does not count as
        // the command's.
        self.take_saves(ctx);
        let (command_reply, command_answer) = mpsc::channel();
        self.remote.awaiting_outcome.push(AwaitedOutcome {
            command_answer,
            was_done: false,
            closes_the_window: closes_the_window(waited),
            reply,
            failed_writes_before: self.window.failed_writes_told(),
            until: std::time::Instant::now() + OUTCOME_WAIT,
        });
        (waited.to_owned(), Some(command_reply))
    }

    /// Answers each command sent with `--wait` whose work has ended: no place is opened, no folder
    /// read, no thread works for the window and no file is written, and the window has taken the
    /// failed writes. A command that closes the window waits for `closing`, which `on_exit` gives
    /// after its last writes. Another command is not done when the window closes while a place is
    /// still opened or a folder read.
    pub(crate) fn answer_awaited_outcomes(&mut self, ctx: &egui::Context, closing: bool) {
        if self.remote.awaiting_outcome.is_empty() {
            return;
        }
        let is_writing = self.take_saves_and_check_writing(ctx);
        // A marks file read again (Select Mark) stops counting as writing once it has sent its
        // answer, before `receive_marks` takes it and selects again, so it is waited for too.
        #[cfg(feature = "marks")]
        let is_reading_marks = self.marks.is_reading();
        #[cfg(not(feature = "marks"))]
        let is_reading_marks = false;
        let at_rest = !is_writing
            && !is_reading_marks
            && !self.folder.is_opening()
            && !self.working_besides_image();
        let folder_unread = self.folder.is_opening() || self.folder.is_listing();
        let failed_writes = self.window.failed_writes_told();
        let last_failure =
            (self.window.last_failed_write()).map_or_else(String::new, |f| f.answer_text());
        let now = std::time::Instant::now();
        self.remote.awaiting_outcome.retain_mut(|awaited| {
            if !awaited.was_done {
                match awaited.command_answer.try_recv() {
                    Ok(answer) if answer.is_empty() => awaited.was_done = true,
                    // Not done, as without `--wait`.
                    Ok(answer) => {
                        let _ = awaited.reply.send(answer);
                        return false;
                    }
                    Err(mpsc::TryRecvError::Empty) if closing => {
                        let _ = awaited.reply.send(not_done_answer("this Glimt is closing"));
                        return false;
                    }
                    Err(mpsc::TryRecvError::Empty) => return now < awaited.until,
                    // Dropped, so the client is told "no answer" (serve).
                    Err(mpsc::TryRecvError::Disconnected) => return false,
                }
            }
            let failed = failed_writes != awaited.failed_writes_before;
            let ended = match closing {
                true => true,
                false => at_rest && (!awaited.closes_the_window || failed),
            };
            if !ended {
                return now < awaited.until;
            }
            let unread = closing && folder_unread && !awaited.closes_the_window;
            let outcome = match (failed, closing && is_writing, unread) {
                (true, ..) => not_done_answer(&last_failure),
                (false, true, _) => {
                    not_done_answer("this Glimt closed before its writes were done")
                }
                (false, false, true) => {
                    not_done_answer("this Glimt closed before the folder was read")
                }
                (false, false, false) => OUTCOME_DONE.as_bytes().to_vec(),
            };
            let _ = awaited.reply.send(outcome);
            false
        });
        // A write ends in its own thread, which asks for no frame, so the window looks again. It
        // does so after the last answer too, for the new sidecars that were put off.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    /// Every command waits while the place to open is looked up. A select (with a reply,
    /// `is_query`) also waits while the folder is read, because its files are not all listed yet,
    /// and while a dialog asks about the selection, which is answered for the files it asked about.
    /// An `open` does not wait for the look-up or the mount: it replaces them.
    fn must_wait(&self, command: &str, is_query: bool) -> bool {
        let select = is_query && command.starts_with("select ");
        (self.folder.is_opening() && !is_open(command))
            || (select && (self.folder.is_listing() || self.asking_about_selection()))
    }

    /// At closing: those still waiting, and those sent just before and not yet taken from the
    /// channel. A select and any other command are not done, because a closed socket without an
    /// answer would read as done, and for a select as "all found".
    pub(crate) fn answer_waiting_selects(&mut self) {
        let sent: Vec<_> = self.remote.rx.try_iter().collect();
        let waiting = std::mem::take(&mut self.remote.waiting_commands);
        let ctx = self.ctx.clone();
        for (command, reply, _) in waiting.into_iter().chain(sent) {
            let Some(reply) = reply else { continue };
            // A query other than a select is answered as at any other time.
            match is_query(&command) && !command.starts_with("select ") {
                true => self.handle_remote(&ctx, &command, Some(reply)),
                false => {
                    let _ = reply.send(not_done_answer("this Glimt is closing"));
                }
            }
        }
    }

    /// Each is answered that it was not done, for the reason `why`.
    fn cancel_waiting_commands(&mut self, why: &str) {
        answer_not_done(std::mem::take(&mut self.remote.waiting_commands), why);
    }

    /// A query is answered with what it asks for, and any other command with nothing when it was
    /// done, or with `NOT_DONE_ANSWER` and the reason.
    pub(crate) fn handle_remote(
        &mut self,
        ctx: &egui::Context,
        command: &str,
        reply: Option<Reply>,
    ) {
        if let Some(name) = name_asked(command) {
            return self.set_window_name(ctx, name, NameAskedBy::Remote(reply));
        }
        match reply {
            Some(reply) if command.starts_with("select ") => {
                let _ = reply.send(self.remote_select(ctx, command));
            }
            #[cfg(feature = "test-hooks")]
            Some(reply) if command.starts_with("where ") => {
                let _ = reply.send(test_hooks::label_position(
                    command.trim_start_matches("where "),
                ));
            }
            Some(reply) if is_info(command) => self.remote_info(command, reply),
            Some(reply) if is_query(command) => drop(reply.send(self.remote_query(command))),
            Some(reply) => {
                let answer = match self.remote_command(ctx, command) {
                    Ok(()) => Vec::new(),
                    Err(why) => not_done_answer(&why),
                };
                let _ = reply.send(answer);
            }
            None => {
                let _ = self.remote_command(ctx, command);
            }
        }
    }

    /// Returns the reason when the command is not done: an action refused (`why_refused`, such as a
    /// kiosk's), or a command this window does not know, such as one of a newer Glimt.
    pub(crate) fn remote_command(
        &mut self,
        ctx: &egui::Context,
        command: &str,
    ) -> Result<(), String> {
        let fullscreen = ctx.input(|i| i.viewport().fullscreen).unwrap_or(false);
        let command = command.trim_start();
        let action = match command.trim_end() {
            "next" => Some(Action::Next),
            "previous" => Some(Action::Previous),
            "first" => Some(Action::First),
            "last" => Some(Action::Last),
            // With on or off, a script can count on the state, and nothing happens when it is so
            // already.
            "slideshow on" if self.slideshow.is_running() => None,
            "slideshow off" if !self.slideshow.is_running() => None,
            "slideshow" | "slideshow on" | "slideshow off" => Some(Action::Slideshow),
            "random" => Some(Action::RandomOrder),
            "random on" => {
                self.set_random_order(ctx, true);
                None
            }
            "random off" => {
                self.set_random_order(ctx, false);
                None
            }
            "fullscreen on" if fullscreen => None,
            "fullscreen off" if !fullscreen => None,
            "fullscreen" | "fullscreen on" | "fullscreen off" => Some(Action::FullScreen),
            "quit" => {
                // The only way out of a kiosk.
                self.window.let_kiosk_quit();
                Some(Action::Quit)
            }
            "subfolders on" => {
                self.set_subfolders(ctx, true);
                None
            }
            "subfolders off" => {
                self.set_subfolders(ctx, false);
                None
            }
            "title" => {
                self.set_window_title(ctx, "");
                None
            }
            "identify" => {
                self.remote.identify_until = Some(std::time::Instant::now() + IDENTIFY_TIME);
                ctx.request_repaint();
                None
            }
            // Not while a dialog asks the user or a text field has the focus, as the keys are not
            // then either: an action could take the dialog's place or the field's focus. Only `run`
            // is refused, as it stands for the keys. The named commands are a remote control's
            // buttons, which must not stop because a field kept the focus.
            _ if command.trim().starts_with("run ")
                && (self.dialog_open() || ctx.text_edit_focused()) =>
            {
                return Err("a dialog is open or a text field has the focus".into());
            }
            other if other.starts_with("run ") => {
                let name = other["run ".len()..].trim();
                let action = Action::for_script(name);
                Some(action.ok_or_else(|| format!("{name} is not an action a script may run"))?)
            }
            other if other.starts_with("title ") => {
                self.set_window_title(ctx, other["title ".len()..].trim());
                None
            }
            other if other.starts_with("open ") => {
                // The path is taken as it was sent, not trimmed, because a folder's name may end in
                // a space. A network location is mounted, as on the command line.
                if let Some(path) = command.trim_start().strip_prefix("open ") {
                    match crate::files::external::network_location(path) {
                        Some(uri) => self.mount(ctx, uri.to_owned()),
                        None => self.visit(ctx, PathBuf::from(path)),
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                None
            }
            // The words of a newer Glimt, or a choice this one does not have.
            other => return Err(format!("this Glimt does not know the command “{other}”")),
        };
        if let Some(action) = action {
            if let Some(why) = self.why_refused(action) {
                return Err(why.into());
            }
            self.run(ctx, action);
        }
        Ok(())
    }

    /// None when `name` is empty. In the background, because the socket is renamed for it. The
    /// title shows it once it is taken, and `asked_by` gets the answer then.
    pub(crate) fn set_window_name(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        asked_by: NameAskedBy,
    ) {
        let name = Some(name.to_owned()).filter(|n| !n.is_empty());
        let (commands, naming_ctx) = (self.remote.tx.clone(), ctx.clone());
        let listens_without_name = self.remote.listens_without_name;
        threads::spawn_answering_to(&self.remote.name_sender, ctx, asked_by, move |_| {
            let _one_at_a_time = lock_even_if_poisoned(&NAMING);
            name_this_window(name.as_deref(), listens_without_name, commands, &naming_ctx)
        });
    }

    /// The title shows a name taken, and whoever asked is answered.
    pub(crate) fn receive_window_name(&mut self, ctx: &egui::Context) {
        while let Took::Answer((answer, _pointer)) = self.remote.name_answers.next() {
            // A naming that panicked is refused as one the system refused.
            let taken = (answer.done)
                .unwrap_or_else(|Broke| Err(Some(ShownText::untranslated(NAMING_BROKE))));
            if taken.is_ok() {
                self.update_window_title(ctx);
            }
            match (answer.asked, taken) {
                (NameAskedBy::Remote(Some(reply)), Ok(())) => drop(reply.send(Vec::new())),
                (NameAskedBy::Remote(Some(reply)), Err(why)) => {
                    let why = why.unwrap_or(ShownText::untranslated(NOT_A_NAME));
                    drop(reply.send(not_done_answer(&why)));
                }
                // A start that could not listen printed why in its thread.
                (NameAskedBy::Remote(None) | NameAskedBy::Start, _)
                | (NameAskedBy::Dialog, Ok(())) => {}
                // The name typed is told in the user's language. The other reasons come from the
                // system, rarely, and are the English ones that `--remote name` prints too.
                (NameAskedBy::Dialog, Err(None)) => self.notice.give_error(tr(
                    "Could not name this window: a name holds letters, digits, - and _, not \
                     only digits, and at most 64 bytes",
                )),
                (NameAskedBy::Dialog, Err(Some(why))) => self
                    .notice
                    .give_error(tf!("Could not name this window: {why}", why)),
            }
        }
    }

    /// For `current` or `selection`. Nothing changes.
    // shortcut: the paths of a selection are made in the window's thread, which takes some 10 ms
    // for 500,000 selected; make them in a thread of their own if scripts ask for large selections
    // often.
    pub(crate) fn remote_query(&self, command: &str) -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;
        let files = match command.trim() {
            "current" => vec![self.list.shown()],
            // When the search hides every selected file, the answer names none of them, and not the
            // shown image in their place.
            _ => self.targets_without_notice().unwrap_or_default(),
        };
        // One path is made again for each file, as `path` makes it, without a new one each time.
        let (mut answer, mut path) = (Vec::new(), PathBuf::new());
        for i in files.into_iter().filter(|&i| i < self.list.files().len()) {
            path.as_mut_os_string().clear();
            path.push(self.folder.dir());
            path.push(&self.list.files()[i]);
            answer.extend_from_slice(path.as_os_str().as_bytes());
            answer.push(0);
        }
        answer
    }

    /// An `info_record` of each file named (after a NUL each), or of the image shown. The files are
    /// read in a thread of their own. Any readable file may be named, listed or not, as nothing is
    /// written. The marks and stars are this window's, with the stars a file holds itself
    /// (`read_xmp_stars`).
    pub(crate) fn remote_info(&self, command: &str, reply: Reply) {
        let paths: Vec<PathBuf> = match command.strip_prefix("info ") {
            Some(paths) => (paths.split('\0').filter(|p| !p.is_empty()))
                .map(PathBuf::from)
                .collect(),
            None if self.list.shown() < self.list.files().len() => {
                vec![self.path(self.list.shown())]
            }
            None => return drop(reply.send(not_done_answer("no image is shown"))),
        };
        if paths.is_empty() {
            return drop(reply.send(not_done_answer("no file is named")));
        }
        #[cfg(feature = "marks")]
        let marks: Vec<_> = paths.iter().map(|p| Some(self.marks.get(p))).collect();
        #[cfg(not(feature = "marks"))]
        let marks = vec![None; paths.len()];
        #[cfg(feature = "marks")]
        let reads_stars = self.config.read_xmp_stars;
        // Each record is sent as soon as it is read, so the client's time limit (`WAIT`) holds for
        // each file and not for all of them. The thread stops when the client is gone.
        threads::spawn(Busy::NoPointer(Unwaited::AClient), move || {
            for (path, marks) in paths.iter().zip(marks) {
                // A blank line ends each record, so the answers of several windows (--remote-all)
                // stay apart too.
                #[cfg(feature = "marks")]
                let marks = marks.map(|own| {
                    match reads_stars && !crate::metadata::marks::decides_the_stars(own) {
                        true => (
                            own.0,
                            crate::metadata::file_stars::stars_held(path).unwrap_or(0),
                        ),
                        false => own,
                    }
                });
                let mut record = info_record(path, marks);
                record.push(b'\n');
                if reply.send(record).is_err() {
                    return;
                }
            }
        });
    }

    /// The paths come after a NUL each. Selects those of the list and shows the first. The answer
    /// is the paths that are not in the list. When the search hides one of the files, nothing
    /// changes, and the answer is every path.
    pub(crate) fn remote_select(&mut self, ctx: &egui::Context, command: &str) -> Vec<u8> {
        let paths = command.strip_prefix("select ").unwrap_or_default();
        let paths: Vec<&str> = paths.split('\0').filter(|p| !p.is_empty()).collect();
        // The list's name of `p`, relative to the folder shown.
        fn name<'a>(dir: &Path, p: &'a str) -> Option<&'a std::ffi::OsStr> {
            Some(Path::new(p).strip_prefix(dir).ok()?.as_os_str())
        }
        let dir = self.folder.dir().to_path_buf();
        let names: HashSet<&std::ffi::OsStr> = paths.iter().filter_map(|p| name(&dir, p)).collect();
        let found: std::collections::BTreeSet<usize> = (self.list.files().iter().enumerate())
            .filter(|(_, f)| names.contains(f.as_os_str()))
            .map(|(i, _)| i)
            .collect();
        let listed: HashSet<&std::ffi::OsStr> = found
            .iter()
            .map(|&i| self.list.files()[i].as_os_str())
            .collect();
        let missing: Vec<u8> = (paths.iter())
            .filter(|p| !name(&dir, p).is_some_and(|n| listed.contains(n)))
            .flat_map(|p| p.bytes().chain([0]))
            .collect();
        if let Some(&first) = found.first() {
            // When the search hides one of them, none is selected, and the answer names every path,
            // as at closing.
            if self.select_for_action(ctx, found).is_none() {
                return paths.iter().flat_map(|p| p.bytes().chain([0])).collect();
            }
            self.show_file(ctx, first);
            self.list.set_anchor(None);
        }
        missing
    }
}

fn not_done_answer(why: &str) -> Vec<u8> {
    format!("{NOT_DONE_ANSWER}{why}\n").into_bytes()
}

/// A select is answered so too, never with its paths, which would tell the script that they are not
/// in the list.
fn answer_not_done(commands: Vec<Sent>, why: &str) {
    for (_, reply, _) in commands {
        if let Some(reply) = reply {
            let _ = reply.send(not_done_answer(why));
        }
    }
}

/// `None` when the answer says that the command was done, or is a query's.
fn not_done_reason(answer: &[u8]) -> Option<String> {
    let why = answer.strip_prefix(NOT_DONE_ANSWER.as_bytes())?;
    Some(String::from_utf8_lossy(why).trim_end().to_owned())
}

/// Why a command sent with `--wait` was not done, from `answer`, which is no `NOT_DONE_ANSWER`, of
/// the window at the socket `path`. `None` for `OUTCOME_DONE`. An empty answer from a window that
/// has gone, which crashed or was killed while its work ran, tells that it closed before the
/// outcome. Any other answer, also an empty one from a window that still runs, is that of a window
/// older than `--wait`, which did nothing.
fn waited_outcome_reason(answer: &[u8], path: &Path) -> Option<String> {
    if answer == OUTCOME_DONE.as_bytes() {
        return None;
    }
    let has_gone = || !answers(path);
    Some(match answer.is_empty() && has_gone() {
        true => "the window closed before it told whether its work was done".to_owned(),
        false => "this Glimt does not know --wait".to_owned(),
    })
}

/// A query answers with what it asks for. None of them changes a file: `select` only selects.
fn is_query(command: &str) -> bool {
    matches!(command.trim(), "current" | "selection")
        || is_info(command)
        || command.starts_with("select ")
        || is_where(command)
}

/// Only the release tests' build knows `where`.
fn is_where(command: &str) -> bool {
    cfg!(feature = "test-hooks") && command.starts_with("where ")
}

/// `quit`, or `run` of Quit or CloseWindow.
fn closes_the_window(command: &str) -> bool {
    let run = command.trim().strip_prefix("run ").map(str::trim);
    let action = run.and_then(Action::for_script);
    command.trim() == "quit" || matches!(action, Some(Action::Quit | Action::CloseWindow))
}

/// Alone or with files.
fn is_info(command: &str) -> bool {
    command.trim_end() == "info" || command.starts_with("info ")
}

/// `marks` is (mark bits, stars), or `None` when marks are not built in. The form is frozen, as
/// scripts read it: one `key<TAB>value` line for each of `info_keys`, always all of them in this
/// order, and an empty value where the file has none. Each value is `escaped`. The path is the
/// file's bytes, also when they are not UTF-8. A path that is not a regular file has every value
/// but its path empty.
fn info_record(path: &Path, marks: Option<(u8, u8)>) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let is_file = crate::files::file_io::is_surely_file(path);
    let file = is_file
        .then(|| crate::files::file_io::look_through(path).metadata().ok())
        .flatten();
    let (values, exif_rows) = match file {
        Some(file) => info_values(path, &file, marks),
        None => Default::default(),
    };
    let exif_value = |label: &str| exif_rows.iter().find(|r| r.0 == label).map(|r| r.1.clone());
    let exif_values = (crate::metadata::exif::FIELDS.iter())
        .map(|(_, label)| escaped(exif_value(label).unwrap_or_default().as_bytes(), b""));
    let path = escaped(path.as_os_str().as_bytes(), b"");
    let lines = (info_keys().into_iter()).zip([path].into_iter().chain(values).chain(exif_values));
    let mut record = Vec::new();
    for (key, value) in lines {
        record.extend_from_slice(key.as_bytes());
        record.push(b'\t');
        record.extend_from_slice(&value);
        record.push(b'\n');
    }
    record
}

/// The values of `INFO_KEYS` after the path, and the EXIF rows the info panel shows. The width and
/// height are as stored, before the orientation turns the image. The format is the one the file's
/// first bytes tell, or else its extension in lower case. Keywords are joined by "; ", and a ";"
/// inside a keyword is written as "\;", so a script splits them at a "; " that has no backslash
/// before it.
fn info_values(
    path: &Path,
    file: &std::fs::Metadata,
    marks: Option<(u8, u8)>,
) -> ([Vec<u8>; 12], Vec<(&'static str, String)>) {
    use crate::metadata::{exif, xmp};
    use crate::support::threads::catch_panic;
    let since_1970 = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).ok();
    let modified = file.modified().ok().and_then(since_1970);
    let modified = modified.map(|d| crate::support::format::utc_time(d.as_secs() as i64));
    let size = catch_panic(|| crate::images::decode::dimensions(path)).flatten();
    let format = (crate::images::decode::image_format(path).ok().flatten())
        .and_then(|f| f.extensions_str().first().map(|e| e.to_string()))
        .or_else(|| path.extension().map(|e| e.to_string_lossy().to_lowercase()));
    let (exif_rows, orientation) =
        catch_panic(|| exif::read_with_orientation(path)).unwrap_or_default();
    let (meta, _, alt_text) = catch_panic(|| xmp::read_all(path)).unwrap_or_default();
    let mark_numbers = marks.map(|(bits, _)| (1..=6).filter(move |n| bits & (1 << (n - 1)) != 0));
    let mark_numbers: Vec<String> = (mark_numbers.into_iter().flatten())
        .map(|n| n.to_string())
        .collect();
    let keywords: Vec<Vec<u8>> = (meta.keywords.iter())
        .map(|k| escaped(k.as_bytes(), b";"))
        .collect();
    let value = |text: String| escaped(text.as_bytes(), b"");
    let text = |value: Option<String>| value.unwrap_or_default();
    let values = [
        value(file.len().to_string()),
        value(text(modified)),
        value(text(size.map(|s| s.0.to_string()))),
        value(text(size.map(|s| s.1.to_string()))),
        value(text(format)),
        value(text(orientation.map(|o| o.to_string()))),
        value(text(marks.map(|m| m.1.to_string()))),
        value(mark_numbers.join(",")),
        keywords.join(&b"; "[..]),
        value(meta.comment),
        value(alt_text.text),
        value(alt_text.extended_description),
    ];
    (values, exif_rows)
}

/// In their order: each of `INFO_KEYS`, and then for each EXIF row "exif." and its field, such as
/// "exif.focal_length". src/frozen-1.0.txt pins them (`info_key` lines).
pub(crate) fn info_keys() -> Vec<String> {
    let exif = (crate::metadata::exif::FIELDS.iter()).map(|f| format!("exif.{}", f.0));
    (INFO_KEYS.iter().map(|k| k.to_string()))
        .chain(exif)
        .collect()
}

/// So that the value stays on one line and a script can undo it: a backslash as `\\`, a tab as
/// `\t`, a line feed as `\n`, a carriage return as `\r`, and each byte of `also` with a backslash
/// before it.
fn escaped(value: &[u8], also: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    for &byte in value {
        match byte {
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            _ if also.contains(&byte) => out.extend_from_slice(&[b'\\', byte]),
            _ => out.push(byte),
        }
    }
    out
}

/// The records of `--remote info` that the window had still to send when its answer ended, as when
/// it closed meanwhile. A blank line ends each record, and no value holds a line break. 0 for any
/// other command.
fn info_records_missing(command: &str, answer: &[u8]) -> usize {
    if !is_info(command) {
        return 0;
    }
    let asked = match command.strip_prefix("info ") {
        Some(paths) => paths.split('\0').filter(|p| !p.is_empty()).count(),
        None => 1,
    };
    let records = answer.windows(2).filter(|pair| pair == b"\n\n").count();
    asked.saturating_sub(records)
}

/// The answers of `current`, `selection` and `select` are paths that each end in a NUL byte, so an
/// answer that ends inside one was cut short, as when the window closed meanwhile.
fn is_cut_in_a_path(command: &str, answer: &[u8]) -> bool {
    let has_paths = matches!(command.trim(), "current" | "selection");
    let has_paths = has_paths || command.starts_with("select ");
    has_paths && answer.last().is_some_and(|&byte| byte != 0)
}

/// Only the user can reach it. It holds the sockets, and the sidecar locks outside a Flatpak.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    // Tests have a runtime folder of their own under their home, as they have for Glimt's other
    // folders (`config::xdg_dir`).
    #[cfg(test)]
    let runtime = crate::files::config::test_home().join("runtime");
    #[cfg(not(test))]
    let runtime = runtime_dir_from(std::env::var_os("XDG_RUNTIME_DIR"))?;
    let flatpak_id = std::env::var_os("FLATPAK_ID");
    own_glimt_folder(glimt_folder_for(&runtime, flatpak_id.as_deref(), |_| false))
}

/// Shared by native windows and Flatpak windows, so that neither writes over the other's edit of a
/// sidecar. The Flatpak is given the host's folder, `$XDG_RUNTIME_DIR/glimt`, by its manifest
/// (`--filesystem=xdg-run/glimt:create`), and takes its locks there where the sandbox shows it.
/// Elsewhere it takes them in its own runtime folder, which only its own windows share (#170).
pub(crate) fn sidecar_locks_runtime_dir() -> Option<PathBuf> {
    let own = runtime_dir()?;
    let Some(flatpak_id) = std::env::var_os("FLATPAK_ID") else {
        return Some(own);
    };
    // The Flatpak's own folder is in app/ID of the runtime folder (`glimt_folder_for`), which
    // `runtime_dir` alone reads.
    let runtime = own.ancestors().nth(3)?;
    // The sandbox's mounts do not change while Glimt runs, so the mount table is read once.
    static IS_SHOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let is_shown_from_host = |folder: &std::path::Path| {
        *IS_SHOWN.get_or_init(|| {
            crate::files::file_io::mount_point_of(folder).is_some_and(|at| at == folder)
        })
    };
    let folder = glimt_folder_for(runtime, Some(&flatpak_id), is_shown_from_host);
    own_glimt_folder(folder)
}

/// The app's own one in a Flatpak of id `flatpak_id`, where its instances share it, unless
/// `is_shown_from_host` says that the sandbox shows the host's Glimt folder.
fn glimt_folder_for(
    runtime: &std::path::Path,
    flatpak_id: Option<&std::ffi::OsStr>,
    is_shown_from_host: impl Fn(&std::path::Path) -> bool,
) -> PathBuf {
    let hosts = glimt_folder_in(runtime);
    match flatpak_id {
        Some(id) if !is_shown_from_host(&hosts) => glimt_folder_in(&runtime.join("app").join(id)),
        _ => hosts,
    }
}

/// `None` when it is not this user's own.
fn own_glimt_folder(dir: PathBuf) -> Option<PathBuf> {
    // A folder of this name may be another user's, where $XDG_RUNTIME_DIR is not private as it
    // should be (/tmp). Its sockets would be theirs to answer, and its locks theirs to hold.
    let uid = crate::files::file_io::look_through(Path::new("/proc/self"))
        .metadata()
        .ok()?
        .uid();
    is_own_or_missing(&dir, uid).then_some(dir)
}

/// Windows of every version must find each other's sockets and take the same sidecar locks there,
/// so its name is pinned in src/frozen-1.0.txt.
pub(crate) fn glimt_folder_in(dir: &std::path::Path) -> PathBuf {
    dir.join("glimt")
}

/// `None` when `$XDG_RUNTIME_DIR` is unset, empty or relative. A relative one would put the sockets
/// and locks in the current folder, and the XDG spec says to ignore it.
fn runtime_dir_from(set: Option<std::ffi::OsString>) -> Option<PathBuf> {
    set.map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Not a link. `listen` makes a missing one.
fn is_own_or_missing(dir: &std::path::Path, uid: u32) -> bool {
    match crate::files::file_io::look_at(dir).metadata() {
        Ok(m) => m.is_dir() && m.uid() == uid,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Once. In a Flatpak that reads /.flatpak-info, so `main` calls it first, before any thread starts
/// and before the window opens.
pub fn find_instance_id() {
    INSTANCE_ID.get_or_init(|| {
        let info = (crate::files::external::in_flatpak())
            .then(|| crate::images::decode::read_text("/.flatpak-info").ok())
            .flatten();
        instance_id_from(info.as_deref(), std::process::id())
    });
}

/// `info` is the text of a Flatpak's /.flatpak-info. The name goes into the names of files and
/// sockets, so the Flatpak's instance ID keeps only letters, digits, `-` and `_`, and at most 64 of
/// them, so that a crafted file cannot put a log in another folder or give it a hidden name.
fn instance_id_from(info: Option<&str>, pid: u32) -> String {
    let instance = info.and_then(|i| i.lines().find_map(|l| l.strip_prefix("instance-id=")));
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let name_part = |i: &str| -> String {
        (i.chars().take(64))
            .map(|c| if is_plain(c) { c } else { '_' })
            .collect()
    };
    instance.map_or_else(|| pid.to_string(), |i| format!("{}-{pid}", name_part(i)))
}

/// Its process ID, and in a Flatpak, where every instance can have the same process ID, the Flatpak
/// instance ID too (a new window from Ctrl+N shares the instance).
pub fn instance_id() -> &'static str {
    INSTANCE_ID.get_or_init(|| std::process::id().to_string())
}

/// Instead of the process ID.
pub fn set_name(name: String) {
    keep_given_name(Some(name));
}

pub(crate) fn keep_given_name(name: Option<String>) {
    let mut given = lock_even_if_poisoned(&GIVEN_NAME);
    #[cfg(test)]
    crate::support::test_support::shared_setting_set(*given != name);
    *given = name;
}

/// None while this Glimt does not listen.
pub(crate) fn keep_listening_as(id: Option<String>) {
    let mut listening = lock_even_if_poisoned(&LISTENING_AS);
    #[cfg(test)]
    crate::support::test_support::shared_setting_set(*listening != id);
    *listening = id;
}

pub fn given_name() -> Option<String> {
    lock_even_if_poisoned(&GIVEN_NAME).clone()
}

/// Only digits. With `--name` it reaches the Glimt of that process ID with `--remote`, but a window
/// never takes it as its own name, because it could be another Glimt's.
pub fn is_process_id(name: &str) -> bool {
    !name.is_empty() && name.len() <= 10 && name.chars().all(|c| c.is_ascii_digit())
}

/// Whether `name` cannot be taken for a process ID or a path. It holds letters, digits, - and _,
/// and is short enough for the socket's path (at most 108 bytes).
pub fn valid_name(name: &str) -> bool {
    let ok = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    name.chars().all(ok) && !name.chars().all(|c| c.is_ascii_digit()) && name.len() <= 64
}

/// A `valid_name` whose socket fits.
pub fn can_be_window_name(name: &str) -> bool {
    !name.is_empty() && valid_name(name) && name_fits(name)
}

/// In the bytes a socket's path may have. In a Flatpak its folder alone takes some 60.
pub fn name_fits(name: &str) -> bool {
    socket(name).is_none_or(|p| socket_path_fits(&p))
}

/// A longer path can be made, by a link, but no client reaches the socket by it, because a socket's
/// address holds at most 107 bytes.
fn socket_path_fits(path: &Path) -> bool {
    path.as_os_str().len() <= 107
}

/// Whether `command` may read the folder again or open another, so that behind a waiting select it
/// waits its turn, and the select is answered for the list it was sent to. `run` may, by
/// ParentFolder, HomeFolder, Back or Refresh.
fn may_relist(command: &str) -> bool {
    ["open ", "subfolders", "slideshow", "run "]
        .iter()
        .any(|c| command.trim_start().starts_with(c))
}

/// It replaces a look-up that has not answered.
fn is_open(command: &str) -> bool {
    command.trim_start().starts_with("open ")
}

/// With a path where the command takes one and none where it does not. `open` takes one path, and
/// `select` any number of files. A choice in brackets ([on|off]) may be left out, as may `title`'s
/// words.
pub fn is_known_command(words: &[String]) -> bool {
    (COMMANDS.iter()).any(|(c, _)| {
        let mut parts = c.split(' ');
        if parts.next() != words.first().map(String::as_str) {
            return false;
        }
        match parts.next() {
            // A choice of words ("on|off") takes one of them, alone. In brackets, it may take none.
            Some(choices) if choices.contains('|') => {
                let optional = choices.starts_with('[');
                let choices = choices.trim_matches(|c| c == '[' || c == ']');
                (optional && words.len() == 1)
                    || (words.len() == 2 && choices.split('|').any(|w| w == words[1]))
            }
            Some(many) if many.trim_end_matches(']').ends_with('…') => {
                words.len() >= 2 || many.starts_with('[')
            }
            // One word in brackets may be left out.
            Some(one) if one.starts_with('[') => words.len() <= 2,
            Some(_) => words.len() == 2,
            None => words.len() == 1,
        }
    })
}

/// A window took a command but gave no answer within `WAIT`.
pub fn timed_out() -> bool {
    TIMED_OUT.load(std::sync::atomic::Ordering::Relaxed)
}

fn was_not_done() -> bool {
    WAS_NOT_DONE.load(std::sync::atomic::Ordering::Relaxed)
}

/// From what the windows that took the command did. A window that did not answer while another one
/// did has not done the command, as far as the client knows, so that is `NOT_DONE`, and a script
/// that retries on `NOT_TAKEN` does not do it twice in the windows that did. `None` when the
/// command was done or no Glimt took it.
fn exit_code(answered: bool, timed_out: bool, not_done: bool) -> Option<i32> {
    match (not_done || (answered && timed_out), timed_out) {
        (true, _) => Some(NOT_DONE),
        (false, true) => Some(NOT_TAKEN),
        (false, false) => None,
    }
}

/// The --name, or else the process ID.
fn socket_id() -> String {
    given_name().unwrap_or_else(|| instance_id().to_owned())
}

/// `--remote` reaches this window alone by it. It is `socket_id()` until the socket is bound.
fn own_socket_id() -> String {
    lock_even_if_poisoned(&LISTENING_AS)
        .clone()
        .unwrap_or_else(socket_id)
}

/// As the %id% of the window title and `--remote identify` show them: the name or process ID, and
/// for a window that shares its name with another, the name and its own ID, as `left (4242)`.
pub fn window_id() -> String {
    shown_id(&own_socket_id())
}

/// `NAME.ID` as `NAME (ID)`, and any other as it is.
fn shown_id(id: &str) -> String {
    match id.split_once('.') {
        Some((name, own)) => format!("{name} ({own})"),
        None => id.to_owned(),
    }
}

/// Whether `--name name` reaches the socket at `path`: the first window's `glimt-NAME.sock`, or
/// `glimt-NAME.ID.sock` of a window that shares the name, which its own ID after the dot reaches
/// too. A name holds no dot.
fn is_named(path: &std::path::Path, name: &str) -> bool {
    let stem = path.file_stem().and_then(|s| s.to_str());
    let Some(id) = stem.and_then(|s| s.strip_prefix("glimt-")) else {
        return false;
    };
    match id.split_once('.') {
        Some((first, own)) => first == name || own == name,
        None => id == name,
    }
}

fn socket(id: &str) -> Option<PathBuf> {
    runtime_dir().map(|d| d.join(socket_name(id)))
}

/// `id` is a --name or process ID.
pub fn socket_name(id: &str) -> String {
    format!("glimt-{id}.sock")
}

/// `glimt-ID.lock`, which a window holds while it replaces a socket left there or links its own to
/// it. Windows of every version must take the same one, so its name is pinned in
/// src/frozen-1.0.txt.
pub(crate) fn socket_lock(path: &std::path::Path) -> std::path::PathBuf {
    path.with_extension("lock")
}

fn send_and_print_answer(path: &std::path::Path, command: &str) -> bool {
    send_command(path, command).is_some_and(|stream| {
        print_answer(path, read_answer(stream, command), command);
        true
    })
}

/// Returns the connection, which the answer comes on, or `None` when no Glimt takes the command
/// there.
fn send_command(path: &std::path::Path, command: &str) -> Option<UnixStream> {
    let mut stream = UnixStream::connect(path).ok()?;
    writeln!(stream, "{command}").ok()?;
    // Sending is done, so the window answers and then closes.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Some(stream)
}

/// To each first, and then prints what each answers, in the same order, so a command sent with
/// `--wait` does not wait for one window's work before the next window gets it. Returns how many
/// took it.
fn send_to_each(sockets: impl IntoIterator<Item = PathBuf>, command: &str) -> usize {
    let sent: Vec<_> = (sockets.into_iter())
        .filter_map(|path| Some((send_command(&path, command)?, path)))
        .collect();
    let taken = sent.len();
    read_each_answer(sent, command, |path, answer| {
        print_answer(&path, answer, command)
    });
    taken
}

/// All at once, each in a thread of its own, as a window whose answer is not read stops when its
/// socket is full, and its time limit for a write then cuts its answer short. Each answer goes to
/// `each` with its socket's path, in the order of `sent`.
fn read_each_answer(
    sent: Vec<(UnixStream, PathBuf)>,
    command: &str,
    mut each: impl FnMut(PathBuf, (Vec<u8>, std::io::Result<usize>)),
) {
    // Reading an answer does not panic, and a panic there is passed on.
    let reading =
        (sent.into_iter()).map(|(stream, path)| move || (read_answer(stream, command), path));
    crate::support::threads::at_once(reading, |(answer, path)| each(path, answer));
}

fn client_limit(command: &str) -> std::time::Duration {
    match command.starts_with(WAIT_WORD) {
        // The window's listener says "no answer" a second after `OUTCOME_WAIT`.
        true => OUTCOME_WAIT + std::time::Duration::from_secs(2),
        false => WAIT,
    }
}

/// Until the window closes the connection. Returns the bytes that came, with the error when the
/// answer did not end within the time limit or the connection failed.
fn read_answer(s: UnixStream, command: &str) -> (Vec<u8>, std::io::Result<usize>) {
    let _ = s.set_read_timeout(Some(client_limit(command)));
    read_answer_up_to(s, MOST_ANSWER)
}

/// With an error when there were more than `most` bytes or the reading failed.
fn read_answer_up_to(mut s: UnixStream, most: u64) -> (Vec<u8>, std::io::Result<usize>) {
    let mut answer = Vec::new();
    let read = copy_limited(&mut s, &mut answer, most + 1).and_then(|n| match n > most {
        true => Err(std::io::Error::other(format!(
            "an answer longer than {most} bytes"
        ))),
        false => Ok(n as usize),
    });
    answer.truncate(most as usize);
    (answer, read)
}

/// To standard output, or the reason on standard error for a command that the window did not do.
/// `read` tells how the reading ended. A window of 0.75 or older closes without an answer to a
/// command, which reads as done. An answer that was cut short is printed as far as it came and told
/// as not done.
fn print_answer(
    path: &std::path::Path,
    (answer, read): (Vec<u8>, std::io::Result<usize>),
    command: &str,
) {
    let waits = command.starts_with(WAIT_WORD);
    let timed_out = read.is_err();
    match read {
        Ok(_) => ANSWERED.store(true, std::sync::atomic::Ordering::Relaxed),
        Err(e) => {
            eprintln!("glimt: no answer from {}: {e}", escaped_name(path));
            TIMED_OUT.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    // An `info` that ends before its last record, because the window closed, is not done.
    let missing = info_records_missing(command, &answer);
    let why = match not_done_reason(&answer) {
        Some(why) => Some(why),
        None if waits && !timed_out => waited_outcome_reason(&answer, path),
        None => {
            let _ = std::io::stdout().write_all(&answer);
            let closed = match missing {
                0 => (is_cut_in_a_path(command, &answer))
                    .then(|| "the window closed before its answer ended".to_owned()),
                _ => Some(format!(
                    "the window closed before it told about {missing} of the files"
                )),
            };
            closed.filter(|_| !timed_out)
        }
    };
    if let Some(why) = why {
        eprintln!("glimt: not done: {why}");
        WAS_NOT_DONE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether or not a Glimt answers on them. A test of each socket first would be a connection of its
/// own, without a command, to every window.
fn socket_files(dir: Option<PathBuf>) -> Vec<PathBuf> {
    let entries = dir.and_then(|d| std::fs::read_dir(d).ok());
    entries
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sock"))
        .collect()
}

/// One that `--name name` reaches when `name` is given: only those sockets are connected to, so the
/// windows of other names see no connection. A socket that does not answer is left alone, because a
/// Glimt that is starting refuses connections between binding its socket and listening on it.
/// shortcut: the socket of a Glimt that crashed stays until the runtime folder is cleared at
/// logout, and costs one refused connection each time; remove such sockets at start, under
/// `bind_socket`'s lock, if they ever pile up.
fn is_running(dir: Option<PathBuf>, name: Option<&str>) -> bool {
    let mut sockets = socket_files(dir).into_iter();
    sockets.any(|p| name.is_none_or(|name| is_named(&p, name)) && UnixStream::connect(p).is_ok())
}

/// Or else to another one. False if none runs.
pub fn send(command: &str) -> bool {
    let last = runtime_dir()
        .and_then(|d| crate::images::decode::read_text(d.join(FOCUSED_FILE)).ok())
        .and_then(|id| socket(id.trim()));
    if last.is_some_and(|p| send_and_print_answer(&p, command)) {
        return true;
    }
    socket_files(runtime_dir())
        .iter()
        .any(|p| send_and_print_answer(p, command))
}

/// To every Glimt started with `--name name`, as several windows may share a name. False if none
/// runs. Only their sockets are connected to, so the windows of other names see no connection.
pub fn send_to(dir: Option<PathBuf>, name: &str, command: &str) -> bool {
    let named = socket_files(dir).into_iter().filter(|p| is_named(p, name));
    send_to_each(named, command) > 0
}

/// Returns how many got it.
pub fn send_all(command: &str) -> usize {
    send_to_each(socket_files(runtime_dir()), command)
}

/// `glimt --remote` and `--remote-all`. `words` are the command and its arguments, and `paths`
/// `select`'s files, whole. Returns `None` once the command is done and its answer printed, or the
/// path to open when `open` finds no Glimt running. It exits with `NOT_SENT` for a command that
/// cannot be sent, and with what `exit_code` chooses from the windows' answers.
pub fn client(
    words: &[String],
    paths: &[std::ffi::OsString],
    start: &crate::cli::Start,
    to_all: bool,
) -> Option<PathBuf> {
    let (name, wait) = (start.name.as_deref(), start.wait);
    let now = words;
    if !is_known_command(now) {
        eprintln!("glimt: no such command, or not with these arguments; glimt --help lists them");
        std::process::exit(NOT_SENT);
    }
    if now[0] == "run" && Action::for_script(&now[1]).is_none() {
        eprintln!(
            "glimt: {} is not an action a script may run; glimt --action-list lists them",
            escaped_name(&words[1])
        );
        std::process::exit(NOT_SENT);
    }
    let mut command = words.join(" ");
    // select and info send whole paths after a NUL each, because names may hold spaces. A line ends
    // the command.
    if now[0] == "select" || (now[0] == "info" && !paths.is_empty()) {
        if paths.len() > MAX_SELECT {
            eprintln!("glimt: {} takes at most {} files", now[0], MAX_SELECT);
            std::process::exit(NOT_SENT);
        }
        let mut sent = Vec::new();
        for p in paths {
            // The path is made as the window has its folder, with links followed, because
            // ~/Pictures may be one.
            let p = crate::model::listing::real_path(std::path::Path::new(p));
            match p.to_str().filter(|t| can_be_sent(t)) {
                Some(text) => sent.push(text.to_owned()),
                None => {
                    eprintln!(
                        "glimt: cannot send {p:?}: not UTF-8, or a line break or carriage return in it"
                    );
                    std::process::exit(NOT_SENT);
                }
            }
        }
        command = format!("{} {}", words[0], sent.join("\0"));
    }
    // A name that is not UTF-8 cannot go in the text sent, and made lossy it would name no file.
    // With no Glimt to send it to, this one opens it, by its own name.
    if now[0] == "open"
        && let Some(path) = paths.iter().find(|p| p.to_str().is_none())
    {
        if !is_running(runtime_dir(), name) {
            return Some(path.into());
        }
        eprintln!("glimt: cannot send {path:?}: not UTF-8");
        std::process::exit(NOT_SENT);
    }
    // The running Glimt has another working folder, so the full path is sent.
    let open_path = |command: &str| {
        let path = command.strip_prefix(words[0].as_str())?.strip_prefix(' ');
        path.filter(|_| now[0] == "open").map(str::to_owned)
    };
    if let Some(path) = open_path(&command) {
        command = format!("{} {}", words[0], open_path_sent(&path));
    }
    // A line ends a command at the window, so a line break in a file name would be read as a
    // command of its own, such as quit. A window older than 0.86 takes a "\r" off the end of a
    // path, so `open` would open another folder.
    if command.contains('\n') || open_path(&command).is_some_and(|p| !can_be_sent(&p)) {
        eprintln!(
            "glimt: cannot send a line break in a command, or a line break or carriage return in a file name"
        );
        std::process::exit(NOT_SENT);
    }
    let line = match wait && !is_query(&command) {
        true => format!("{WAIT_WORD}{command}"),
        false => command.clone(),
    };
    let sent = match (name, to_all) {
        (_, true) => send_all(&line) > 0,
        (Some(name), false) => send_to(runtime_dir(), name, &line),
        (None, false) => send(&line),
    };
    let answered = ANSWERED.load(std::sync::atomic::Ordering::Relaxed);
    if let Some(code) = exit_code(answered, timed_out(), was_not_done()) {
        std::process::exit(code);
    }
    if sent {
        return None;
    }
    match open_path(&command) {
        Some(path) => Some(path.into()),
        None => {
            match name {
                Some(name) => eprintln!("No Glimt named {name} is running"),
                None => eprintln!("Glimt is not running"),
            }
            std::process::exit(NOT_TAKEN);
        }
    }
}

/// The line break ends a command at the window, and a window older than 0.86 takes a "\r" off the
/// end of a line, also off a path's last byte.
fn can_be_sent(path: &str) -> bool {
    !path.contains(['\n', '\r'])
}

/// A network location as it is, to be mounted at the window, and a path in full, because the window
/// has another working folder.
fn open_path_sent(path: &str) -> String {
    if let Some(uri) = crate::files::external::network_location(path) {
        return uri.to_owned();
    }
    let full = std::path::absolute(path).unwrap_or_else(|_| path.into());
    full.to_string_lossy().into_owned()
}

/// In the background: each line goes to `tx`, with where to answer. Returns the reason when the
/// window cannot listen.
pub fn listen(tx: mpsc::Sender<Sent>, ctx: eframe::egui::Context) -> Result<(), ShownText> {
    let Some(path) = socket(&socket_id()) else {
        return Err(ShownText::untranslated(
            match runtime_dir_from(std::env::var_os("XDG_RUNTIME_DIR")) {
                None => "No remote control: $XDG_RUNTIME_DIR is not set to a full path",
                Some(_) => "No remote control: its folder there is not this user's own",
            },
        ));
    };
    // Only the user may connect, even where $XDG_RUNTIME_DIR is not private as it should be.
    {
        use std::os::unix::fs::DirBuilderExt;
        let dir = path.parent().unwrap_or(&path);
        // Not told: `make_own_folder_private` below fails on a folder that is not there.
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir);
        make_own_folder_private(dir)?;
    }
    let (id, bound) = bind_or_share(socket_id(), given_name(), socket);
    let listener = match bound {
        Ok(listener) => listener,
        Err(None) => {
            return Err(crate::untranslated!(
                "A Glimt of ID {id} is running already: --remote goes to that one",
                id = escaped_name(&id)
            ));
        }
        Err(Some(e)) => {
            return Err(crate::untranslated!(
                "No remote control as {id}: {e}",
                id = escaped_name(&id),
                e
            ));
        }
    };
    keep_listening_as(Some(id));
    LISTENING.store(true, std::sync::atomic::Ordering::Relaxed);
    // The accept thread below keeps the listener, so its number stays valid for
    // `has_waiting_client`.
    LISTENER.store(
        std::os::fd::AsRawFd::as_raw_fd(&listener),
        std::sync::atomic::Ordering::Relaxed,
    );
    mark_this_window_focused();
    // A command counts as work once the window takes it.
    threads::spawn(Busy::NoPointer(Unwaited::LastsWithTheWindow), move || {
        serve_clients(listener, MOST_CLIENTS, move |stream, place| {
            serve(stream, place, &tx, &ctx, WAIT, &WAITING_PLACES)
        });
    });
    Ok(())
}

/// The name that `command` gives the window, empty to take its name away, or `None` for another
/// command.
fn name_asked(command: &str) -> Option<&str> {
    match command.trim() {
        "name" => Some(""),
        other => other.strip_prefix("name ").map(str::trim),
    }
}

/// Listens by the rule the window started with (`listens`): one that did not, with remote control
/// off, starts to with a name, and stops again when the name is taken away. `Err(None)` is a name
/// that a window cannot take, and otherwise the reason; the window then keeps the name it had. It
/// renames the socket, so it is called in a thread of its own.
fn name_this_window(
    name: Option<&str>,
    listens_without_name: bool,
    commands: mpsc::Sender<Sent>,
    ctx: &egui::Context,
) -> Result<(), Option<ShownText>> {
    if name.is_some_and(|n| !can_be_window_name(n)) {
        return Err(None);
    }
    let should_listen = listens(listens_without_name, name.is_some());
    if listening() && !should_listen {
        stop_listening();
        return Ok(());
    }
    let name_before = given_name();
    remote::rename(name).map_err(Some)?;
    if !listening()
        && should_listen
        && let Err(why) = listen(commands, ctx.clone())
    {
        // The window does not listen, so this only puts the name back.
        remote::rename(name_before.as_deref()).map_err(Some)?;
        return Err(Some(why));
    }
    Ok(())
}

/// Without a name when remote control was on in Preferences at start, or in a kiosk
/// (`listens_without_name`), and always with a name, as a name is only of use with remote control.
fn listens(listens_without_name: bool, has_name: bool) -> bool {
    listens_without_name || has_name
}

/// And forgets the name, for a window that listened only because it had one. A client that is being
/// answered still gets its answer.
// shortcut: the accept thread keeps waiting on the listener, which no client reaches once its
// socket is removed, so one thread and socket stay for each name taken away; end the thread if
// names are taken away often.
fn stop_listening() {
    close();
    LISTENING.store(false, std::sync::atomic::Ordering::Relaxed);
    keep_listening_as(None);
    keep_given_name(None);
}

/// Each client is served by `serve` in a thread of its own, at most `most` at once, so a client
/// waiting for the window (a folder of 500,000 files still being read, a dialog open) holds up no
/// other. A client whose time runs out is told "no answer", never given an empty answer taken for
/// "all found". `serve` may give the client's place back before it ends, as a command sent with
/// `--wait` does.
fn serve_clients(
    listener: UnixListener,
    most: usize,
    serve: impl Fn(UnixStream, ClientPlace) + Clone + Send + 'static,
) {
    // Each client is accepted as soon as it connects, so that its time is counted from then
    // (`ClientPlace::accepted`), also while it waits for a place, and its command is never done
    // after the client has been told "no answer".
    let (accepted, waiting) = mpsc::sync_channel(MOST_ACCEPTED_WAITING);
    // A command counts as work once the window takes it.
    threads::spawn(Busy::NoPointer(Unwaited::LastsWithTheWindow), move || {
        loop {
            let Ok((stream, _)) = listener.accept() else {
                // A lasting error, such as too many open files, would otherwise be a busy loop.
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            };
            // The client is counted from here, before its query is read, so a client that came just
            // before the socket went is waited for at closing too.
            let client = UnfinishedAnswer::new();
            if accepted
                .send((stream, std::time::Instant::now(), client))
                .is_err()
            {
                return;
            }
        }
    });
    // A free place is a message in this channel: taken before a client is served, and given back
    // when its thread is done, or earlier by a command sent with `--wait`, which takes a place of
    // `waiting_places` instead.
    let (free, places) = mpsc::channel();
    for _ in 0..most {
        let _ = free.send(());
    }
    while let Ok((stream, accepted, client)) = waiting.recv() {
        if places.recv().is_err() {
            return;
        }
        let (serve, free) = (serve.clone(), free.clone());
        // Its command counts as work once the window takes it.
        threads::spawn(Busy::NoPointer(Unwaited::AClient), move || {
            serve(stream, ClientPlace { free, accepted });
            drop(client);
        });
    }
}

/// As the window counts it, where a client waits `wait` for a command sent without `--wait`. A
/// command sent with `--wait` is answered when its work has ended, so it has longer.
fn client_waits(line: &str, wait: std::time::Duration) -> std::time::Duration {
    match line.starts_with(WAIT_WORD) {
        true => OUTCOME_WAIT,
        false => wait,
    }
}

/// The time by which the window does a command, or else answers it "not done", `TIME_TO_ANSWER`
/// before the client stops waiting. The client waits from when it has sent the line, which is after
/// `read_started`.
fn time_to_do(
    read_started: std::time::Instant,
    client_waits: std::time::Duration,
) -> std::time::Instant {
    read_started + client_waits.saturating_sub(TIME_TO_ANSWER)
}

/// One client's commands, each passed to the window, and its answers sent back. The client has
/// `wait` to send each command, and the window a second more to answer it. A command sent with
/// `--wait` gives the client's `place` back and takes one of `waiting_places` instead.
fn serve(
    stream: UnixStream,
    place: ClientPlace,
    tx: &mpsc::Sender<Sent>,
    ctx: &eframe::egui::Context,
    wait: std::time::Duration,
    waiting_places: &WaitingPlaces,
) {
    let accepted_at = place.accepted;
    let served = std::time::Instant::now();
    let mut place = Some(place);
    let mut waiting_place = None;
    // A client that does not read its answer holds its thread no longer than this either.
    let _ = stream.set_write_timeout(Some(wait));
    let mut out = stream.try_clone().ok();
    // One byte more than a line may have, so that a line over it is told "too long" and not taken
    // for one that the client ended by closing its side.
    let most = MOST_FILES_LINE + 1;
    // The client's time starts when it has sent its command. A command that was here whole when the
    // client got its place may have been sent at any time since it was accepted, so its time is
    // counted from then. A client still sending (a long select, blocked while it waited) starts its
    // time after now.
    let (came, came_whole) = read_what_came(&stream, most);
    let mut client_started = Some(if came_whole { accepted_at } else { served });
    let until = served + wait;
    let stream = std::io::Read::chain(std::io::Cursor::new(came), ReadBefore { stream, until });
    let mut reader = std::io::BufReader::new(std::io::Read::take(stream, most));
    loop {
        // Each command has `wait` from when its reading starts to its end.
        let read_started = std::time::Instant::now();
        let client_started = client_started.take().unwrap_or(read_started);
        reader.get_mut().get_mut().get_mut().1.until = read_started + wait;
        reader.get_mut().set_limit(most);
        let Some(line) = read_command(&mut reader) else {
            return;
        };
        let line = match line {
            Ok(line) => line.trim_start().to_owned(),
            // Told, as an end without an answer would read as done. The rest of what the client
            // sends is read first, up to `most`, because closing with bytes unread resets the
            // connection, and the client then reads no answer.
            Err(why) => {
                reader.get_mut().set_limit(most);
                let _ = copy_limited(&mut reader, &mut std::io::sink(), most);
                if let Some(out) = out.as_mut() {
                    let _ = out.write_all(&not_done_answer(why));
                }
                return;
            }
        };
        // The waiting place is kept until the client ends, as it is a place among the clients.
        if line.starts_with(WAIT_WORD) && waiting_place.is_none() {
            waiting_place = waiting_places.take();
            if waiting_place.is_none() {
                if let Some(out) = out.as_mut() {
                    let _ = out.write_all(&not_done_answer(TOO_MANY_WAITING));
                }
                continue;
            }
            drop(place.take());
        }
        // Every command is answered, so a script knows when its `run` was refused.
        let (reply, answer) = mpsc::channel();
        // The client is counted until its answer is written, because `stop` waits for that at
        // closing.
        let answering = UnfinishedAnswer::new();
        let comes_in_parts = is_info(&line);
        let client_waits = client_waits(&line, wait);
        let limit = client_waits + std::time::Duration::from_secs(1);
        let kept_open = kept_open_when_dropped(&line, wait);
        let time_to_do = time_to_do(client_started, client_waits);
        if tx.send((line, Some(reply), time_to_do)).is_err() {
            return;
        }
        ctx.request_repaint();
        // The client gives up after `wait`, so a command that waits longer for a look-up that does
        // not answer lets its thread and its place go. The window has answered "not done" before
        // then, and never does the command after `time_to_do`.
        match answer.recv_timeout(limit) {
            Ok(bytes) => {
                // `info` sends each file's record as it is read. Each part is written at once, so
                // the client's time limit holds for each part. A part that does not come in time
                // ends the answer, and the client tells that records are missing.
                let next_part = || comes_in_parts.then(|| answer.recv_timeout(limit).ok());
                let rest = std::iter::from_fn(|| next_part().flatten());
                for bytes in std::iter::once(bytes).chain(rest) {
                    if out
                        .as_mut()
                        .is_none_or(|out| out.write_all(&bytes).is_err())
                    {
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(out) = out.as_mut() {
                    let _ = out.write_all(&not_done_answer("no answer"));
                }
                return;
            }
            // When the window dropped the answer (too many waiting, or closing), closing the
            // connection now would make the client read nothing, "all found" or "done". Kept open
            // until after the client stops waiting, its time limit says "no answer".
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(answering);
                return std::thread::sleep(kept_open);
            }
        }
        drop(answering);
    }
}

/// Without waiting, up to `most` bytes. Returns what came, and whether it holds the first command
/// whole: its line break, or the client's end.
fn read_what_came(stream: &UnixStream, most: u64) -> (Vec<u8>, bool) {
    let mut came = Vec::new();
    if stream.set_nonblocking(true).is_err() {
        return (came, false);
    }
    let mut part = [0; 64 * 1024];
    let mut is_whole = false;
    while !is_whole && (came.len() as u64) < most {
        match std::io::Read::read(&mut &*stream, &mut part) {
            Ok(0) => is_whole = true,
            Ok(n) => {
                came.extend_from_slice(&part[..n]);
                is_whole = part[..n].contains(&b'\n');
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // Nothing more has come yet.
            Err(_) => break,
        }
    }
    // A stream left non-blocking makes the reads that follow fail at once, which ends the command
    // as one cut off by its time, and is told.
    let _ = stream.set_nonblocking(false);
    came.truncate(most as usize);
    (came, is_whole)
}

/// How long `serve` keeps the connection of the command `line` open when the window dropped its
/// answer: until after the client stops waiting (`client_limit`), which is up to 2 s later than
/// `client_waits` counts. Closed before, it would read as "this Glimt does not know --wait".
fn kept_open_when_dropped(line: &str, wait: std::time::Duration) -> std::time::Duration {
    client_waits(line, wait) + std::time::Duration::from_secs(3)
}

/// One line. A `select` or `info` may be as long as its files take, up to `MOST_FILES_LINE` bytes,
/// and any other command at most `MOST_LINE` bytes. A line that the client ended by closing its
/// side is whole. Returns the reason, which the client is told, for a line too long, not UTF-8 or
/// cut off by the time limit before its line break, and `None` when the client sent nothing more.
fn read_command(reader: &mut impl BufRead) -> Option<Result<String, &'static str>> {
    let mut line = Vec::new();
    let mut read = read_line_limited(&mut *reader, MOST_LINE, &mut line);
    let ended = |line: &[u8]| line.ends_with(b"\n");
    let takes_files = |line: &[u8]| line.starts_with(b"select ") || line.starts_with(b"info ");
    if takes_files(line.trim_ascii_start()) {
        // The rest is read in parts, and the files counted, so that a select of more files than
        // `MAX_SELECT` is refused here, and not split into a list on the window thread.
        let mut files = line.iter().filter(|&&b| b == 0).count();
        while matches!(read, Ok(n) if n > 0) && !ended(&line) {
            let start = line.len();
            read = read_line_limited(&mut *reader, MOST_LINE, &mut line);
            files += line[start..].iter().filter(|&&b| b == 0).count();
            if files > MAX_SELECT {
                return Some(Err(TOO_MANY_FILES));
            }
            if line.len() as u64 > MOST_FILES_LINE {
                return Some(Err("too long"));
            }
        }
    } else if read.is_ok() && !ended(&line) && line.len() as u64 >= MOST_LINE {
        return Some(Err("too long"));
    }
    if line.is_empty() {
        return None;
    }
    // A line cut off by the time limit is never run, as what came of it may be cut in a path.
    if !ended(&line) && read.is_err() {
        return Some(Err(CUT_OFF));
    }
    if ended(&line) {
        line.pop();
    }
    // A "\r" before the line break is taken off, for a client that ends its lines with "\r\n", but
    // not from the end of a path, where it is part of the file's name.
    if line.ends_with(b"\r") && !ends_in_a_path(&line[..line.len() - 1]) {
        line.pop();
    }
    // Told, as an end without an answer would read as done.
    Some(String::from_utf8(line).map_err(|_| "not UTF-8"))
}

/// It is an `open`, `select` or `info` with files, and its last byte is not the NUL after a file.
fn ends_in_a_path(line: &[u8]) -> bool {
    let line = line.trim_ascii_start();
    let line = line.strip_prefix(WAIT_WORD.as_bytes()).unwrap_or(line);
    let line = line.trim_ascii_start();
    let mut takes_paths = ["open ", "select ", "info "].iter();
    takes_paths.any(|w| line.starts_with(w.as_bytes())) && !line.ends_with(b"\0")
}

/// When it is the user's own. The folder is opened without following a link, and checked and
/// changed through what was opened, so another user who swaps the name for a link meanwhile (where
/// $XDG_RUNTIME_DIR is a shared folder such as /tmp) changes nothing of the user's. Returns the
/// reason when it is not done.
fn make_own_folder_private(dir: &Path) -> Result<(), ShownText> {
    use std::os::unix::fs::PermissionsExt;
    let not_own =
        || ShownText::untranslated("No remote control: its folder there is not this user's own");
    let cannot = |e: std::io::Error| {
        crate::untranslated!(
            "No remote control: its folder there cannot be made private: {e}",
            e
        )
    };
    let folder = match crate::files::file_io::open_folder_not_through_link(dir) {
        Ok(folder) => folder,
        Err(_) if is_another_users_dir(dir) => return Err(not_own()),
        Err(e) => return Err(cannot(e)),
    };
    let uid = crate::files::file_io::look_through(Path::new("/proc/self"))
        .metadata()
        .map(|m| m.uid());
    let owner = crate::files::file_io::look_at_open(&folder)
        .metadata()
        .map_err(cannot)?
        .uid();
    if uid.is_ok_and(|uid| uid != owner) {
        return Err(not_own());
    }
    folder
        .set_permissions(std::fs::Permissions::from_mode(0o700))
        .map_err(cannot)
}

/// It is there, and not the user's own folder.
fn is_another_users_dir(dir: &std::path::Path) -> bool {
    let uid = crate::files::file_io::look_through(Path::new("/proc/self"))
        .metadata()
        .map(|m| m.uid());
    uid.is_ok_and(|uid| !is_own_or_missing(dir, uid))
}

pub fn listening() -> bool {
    LISTENING.load(std::sync::atomic::Ordering::Relaxed)
}

/// A socket left by a Glimt that did not close is replaced. `Err(None)` when a running Glimt
/// answers on it, and `Err(Some(why))` when it cannot be made.
fn bind_socket(path: &std::path::Path) -> Result<UnixListener, Option<std::io::Error>> {
    // The socket is bound first, which fails if it is there, so two Glimts of one name started at
    // once cannot both find it free and then remove each other's.
    let first = match UnixListener::bind(path) {
        Ok(listener) => return Ok(listener),
        Err(e) => e,
    };
    if first.kind() != std::io::ErrorKind::AddrInUse {
        return Err(Some(first));
    }
    // From here only one at a time, because another Glimt of this name could take the left socket
    // over between our check and our remove, and lose its new one to us.
    let _lock = crate::files::file_io::open_and_lock(&socket_lock(path)).map_err(Some)?;
    if answers(path) {
        return Err(None);
    }
    #[allow(clippy::disallowed_methods)] // Glimt's own: a socket left by a Glimt gone
    let removed = std::fs::remove_file(path);
    bind_where_removed(path, removed)
}

/// At the path `socket` gives for an ID. A window whose `name` is taken already shares it, on a
/// socket of its own: the name and its process ID. So does one whose socket of that name cannot be
/// made, as when a socket left there cannot be removed, and why is printed. Returns the ID and what
/// `bind_socket` gave for it.
fn bind_or_share(
    id: String,
    name: Option<String>,
    socket: impl Fn(&str) -> Option<PathBuf>,
) -> (String, Result<UnixListener, Option<std::io::Error>>) {
    let bound = socket(&id).map_or(Err(None), |p| bind_socket(&p));
    let (Err(why), Some(name)) = (&bound, name) else {
        return (id, bound);
    };
    let shared = format!("{name}.{}", instance_id());
    if let Some(e) = why {
        eprintln!("Could not listen as {id}: {e}. Listening as {shared} instead.");
    }
    let bound = socket(&shared).map_or(Err(None), |p| bind_socket(&p));
    (shared, bound)
}

/// `removed` is how the remove of the left socket went. Its own error is returned when that socket
/// stays, because the bind would then fail as if a running Glimt had the name. `Err(None)` when
/// another window took the name after the remove.
fn bind_where_removed(
    path: &std::path::Path,
    removed: std::io::Result<()>,
) -> Result<UnixListener, Option<std::io::Error>> {
    if let Err(e) = removed
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(Some(e));
    }
    // Another window can take the name between the remove and this bind, as a starting window binds
    // its socket there without this lock. Its socket then answers, so it counts as taken.
    UnixListener::bind(path).map_err(|e| (e.kind() != std::io::ErrorKind::AddrInUse).then_some(e))
}

/// `None` for no name: `--remote` then reaches the window by its process ID. A Glimt that listens
/// keeps its socket and links it to the new ID before the old ID is removed, so it is never without
/// remote control. The new name is shared, as at start, when another window has it already. Returns
/// the reason when the name cannot be taken.
pub fn rename(name: Option<&str>) -> Result<(), ShownText> {
    if name.is_some_and(|n| !can_be_window_name(n)) {
        return Err(ShownText::untranslated(NOT_A_NAME));
    }
    if !listening() {
        keep_given_name(name.map(str::to_owned));
        return Ok(());
    }
    let dir = runtime_dir().ok_or(ShownText::untranslated("there is no runtime folder"))?;
    let ids = match name {
        Some(n) => vec![n.to_owned(), format!("{n}.{}", instance_id())],
        None => vec![instance_id().to_owned()],
    };
    let id = move_socket(&dir, &own_socket_id(), &ids)?;
    keep_given_name(name.map(str::to_owned));
    keep_listening_as(Some(id));
    Ok(())
}

/// From the ID `old` to the first of `ids` that is free and that a client can connect to. The
/// window used last keeps that place under its new ID. Returns the ID taken, or the reason when
/// none of them can be taken.
fn move_socket(dir: &Path, old: &str, ids: &[String]) -> Result<String, ShownText> {
    let from = dir.join(socket_name(old));
    let mut why = ShownText::untranslated("a Glimt of that name and process ID runs already");
    for id in ids {
        let to = dir.join(socket_name(id));
        if !socket_path_fits(&to) {
            why = ShownText::untranslated("the name is too long for the socket's path here");
            continue;
        }
        if id != old {
            match link_socket(&from, &to) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                // A socket left at the name that cannot be removed is told, and the next ID, the
                // name and the process ID, is tried, as when a window has the name.
                Err(e) => {
                    eprintln!("Could not listen as {id}: {e}");
                    why = ShownText::of_error(&e);
                    continue;
                }
            }
            #[allow(clippy::disallowed_methods)] // Glimt's own: its socket, linked anew
            // Not told: the window has its new name either way, and the old one reaches it too
            // until it closes.
            let _ = std::fs::remove_file(&from);
        }
        let focused = crate::images::decode::read_text(dir.join(FOCUSED_FILE)).ok();
        if focused.is_some_and(|f| f.trim() == old) {
            mark_focused(dir, id);
        }
        return Ok(id.clone());
    }
    Err(why)
}

/// Never over a socket that a running Glimt answers on. One left by a Glimt gone is replaced. All
/// of it is done under the lock that `bind_socket` takes too, also the first link, which could
/// otherwise land between a starting window's look at a left socket and its remove, and be removed.
fn link_socket(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let _lock = crate::files::file_io::open_and_lock(&socket_lock(to))?;
    #[allow(clippy::disallowed_methods)] // a link to Glimt's own socket, never over a file
    let first = std::fs::hard_link(from, to);
    match first {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if answers(to) {
                return Err(e);
            }
            #[allow(clippy::disallowed_methods)] // Glimt's own: a socket left by a Glimt gone
            let removed = std::fs::remove_file(to);
            // A left socket that stays would make the link fail as if a Glimt had the name.
            if let Err(e) = removed
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e);
            }
            #[allow(clippy::disallowed_methods)] // a link to Glimt's own socket, never over a file
            std::fs::hard_link(from, to)
        }
        other => other,
    }
}

/// The connection is tried in a thread of its own, because a connection to a Glimt that hangs with
/// a full queue of clients waits until that Glimt takes it. One that has not come after
/// `PROBE_TRIES` waits of `PROBE_WAIT` counts as answered, as only a running Glimt holds one back
/// that long.
// shortcut: each try's thread waits as long as the hung Glimt does; give the connection a deadline
// of its own if hung windows are probed often.
fn answers(path: &Path) -> bool {
    let path = path.to_path_buf();
    connected_in_time(move || is_answered(UnixStream::connect(&path)), PROBE_WAIT)
}

/// Only a refused connection, or a socket that is gone, says that no Glimt answers. Any other error
/// may come from a Glimt that runs, whose socket must not be taken from it.
fn is_answered(connected: std::io::Result<UnixStream>) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, NotFound};
    match connected {
        Ok(_) => true,
        Err(e) => !matches!(e.kind(), ConnectionRefused | NotFound),
    }
}

/// Runs `connect` in a thread of its own. When it has not returned after `limit`, it is run again
/// in another thread, and the first answer of either counts. True when none has come after
/// `PROBE_TRIES` times `limit`.
fn connected_in_time(
    connect: impl Fn() -> bool + Clone + Send + 'static,
    limit: std::time::Duration,
) -> bool {
    let (tx, rx) = mpsc::channel();
    for _ in 0..PROBE_TRIES {
        let (tx, connect) = (tx.clone(), connect.clone());
        // Its caller waits for it, at most `limit` each time.
        threads::spawn(Busy::NoPointer(Unwaited::CallerWaits), move || {
            let _ = tx.send(connect());
        });
        if let Ok(answered) = rx.recv_timeout(limit) {
            return answered;
        }
    }
    true
}

/// `--remote` goes to this window from now on. A window that does not listen is never marked, as
/// `--remote` could not reach it.
pub fn mark_this_window_focused() {
    if !listening() {
        return;
    }
    if let Some(dir) = runtime_dir() {
        mark_focused(&dir, &own_socket_id());
    }
}

fn mark_focused(dir: &Path, id: &str) {
    // The file is written whole and never truncated first, because a `--remote` reading it
    // meanwhile would get an empty name.
    let path = dir.join(FOCUSED_FILE);
    if let Err(e) = crate::files::file_io::replace_file(&path, id) {
        eprintln!("glimt: {}: {e}", escaped_name(path));
    }
}

/// Waits, as Glimt closes, for the clients still connected, while `answer` answers the queries they
/// send meanwhile. The socket, which `close` removed, is not removed again here, because a new
/// Glimt of the same name may have it by now.
pub fn stop(answer: impl FnMut()) {
    if LISTENING.load(std::sync::atomic::Ordering::Relaxed) {
        wait_answered(answer, std::time::Duration::from_secs(1));
    }
}

/// Until no client is left or `limit` has passed, so that a query that came after the window last
/// looked is answered too, and an answer is written whole before the process ends: a client left
/// without one would read an empty answer, "all found". It must be quiet twice, 10 ms apart, so a
/// client the accept thread has just taken from the queue is counted.
fn wait_answered(mut answer: impl FnMut(), limit: std::time::Duration) {
    let until = std::time::Instant::now() + limit;
    let busy = || {
        UNFINISHED_ANSWERS.load(std::sync::atomic::Ordering::Relaxed) > 0
            || has_waiting_client(LISTENER.load(std::sync::atomic::Ordering::Relaxed))
    };
    let mut quiet = 0;
    while quiet < 2 && std::time::Instant::now() < until {
        quiet = if busy() { 0 } else { quiet + 1 };
        answer();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// To be accepted on the listening socket `fd` (-1 for none).
fn has_waiting_client(fd: i32) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    if fd < 0 {
        return false;
    }
    #[allow(unsafe_code)]
    // SAFETY: There is one pollfd and no wait, and a closed fd is only reported, not used.
    let ready = unsafe { libc::poll(&mut p, 1, 0) } == 1;
    ready && p.revents & libc::POLLIN != 0
}

/// By removing this Glimt's socket as it closes.
pub fn close() {
    if LISTENING.load(std::sync::atomic::Ordering::Relaxed)
        && let Some(path) = socket(&own_socket_id())
    {
        #[allow(clippy::disallowed_methods)] // Glimt's own: its socket
        // Not told: the window is closing, and the next Glimt of this name replaces a socket that
        // nobody answers on, or tells why it cannot (`bind_socket`).
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::app_on;
    use eframe::egui;

    /// Risk: one window that did not answer makes the exit 1 ("none answered") though another did
    /// the command, and a script that retries does it twice there.
    #[test]
    fn the_exit_code_tells_what_the_windows_did() {
        use super::{NOT_DONE, NOT_TAKEN, exit_code};
        // (answered, timed out, not done)
        assert_eq!(exit_code(true, false, false), None, "done");
        assert_eq!(exit_code(false, false, false), None, "none took it");
        assert_eq!(
            exit_code(false, true, false),
            Some(NOT_TAKEN),
            "none answered"
        );
        assert_eq!(exit_code(true, false, true), Some(NOT_DONE), "one said no");
        assert_eq!(
            exit_code(true, true, false),
            Some(NOT_DONE),
            "one done, one silent"
        );
        assert_eq!(
            exit_code(true, true, true),
            Some(NOT_DONE),
            "one said no, one silent"
        );
    }

    /// To be mounted, as `glimt URI` mounts it. Risk: it is made a path in the working folder.
    #[test]
    fn an_open_uri_is_sent_as_it_is() {
        assert_eq!(
            super::open_path_sent("smb://nas/photos"),
            "smb://nas/photos"
        );
        assert_eq!(super::open_path_sent("/a/b.jpg"), "/a/b.jpg");
        let here = std::env::current_dir().unwrap().join("b.jpg");
        assert_eq!(super::open_path_sent("b.jpg"), here.display().to_string());
    }

    /// It does not look for a file of that name.
    #[test]
    fn an_open_uri_is_mounted() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        // An address that starts with "-" is refused before gio runs, so no program starts.
        app.remote_command(&ctx, "open -glimt-test://nas/photos")
            .unwrap();
        assert!(app.folder.is_mounting());
        // The commands sent after it wait for the mount, as for a look-up.
        assert!(app.must_wait("select /a.jpg", true));
        assert!(app.must_wait("next", false));
        assert!(!app.must_wait("open /a.jpg", false));
    }

    /// In the host's Glimt folder where the sandbox shows it, and in its app's own folder only
    /// where it does not (#170). Risk: a Flatpak and a native window write one sidecar at once, and
    /// one loses its edit.
    #[test]
    fn a_flatpak_takes_the_sidecar_locks_where_a_native_window_does() {
        let runtime = std::path::Path::new("/run/user/1000");
        let id = Some(std::ffi::OsStr::new("io.github.thornbux.Glimt"));
        let native = super::glimt_folder_for(runtime, None, |_| false);
        assert_eq!(native, runtime.join("glimt"));
        let shown = |folder: &std::path::Path| folder == runtime.join("glimt");
        assert_eq!(super::glimt_folder_for(runtime, id, shown), native);
        let apps = runtime.join("app/io.github.thornbux.Glimt/glimt");
        assert_eq!(super::glimt_folder_for(runtime, id, |_| false), apps);
    }

    /// Nothing goes into ./glimt.
    #[test]
    fn a_relative_runtime_dir_is_ignored() {
        let dir = |s: &str| super::runtime_dir_from(Some(s.into()));
        assert_eq!(dir(""), None);
        assert_eq!(dir("run"), None);
        assert_eq!(dir("/run/user/1000"), Some("/run/user/1000".into()));
        assert_eq!(super::runtime_dir_from(None), None);
    }

    /// Under the tests' own home, whatever $XDG_RUNTIME_DIR says. Risk: a test uses the user's own,
    /// beside the sockets of a Glimt that runs there.
    #[test]
    fn a_tests_runtime_folder_is_its_own() {
        let home = crate::files::config::test_home();
        let dir = super::runtime_dir();
        assert!(
            dir.as_ref().is_some_and(|d| d.starts_with(&home)),
            "{dir:?}"
        );
        // Outside a Flatpak, the sidecar locks are in the same folder.
        assert_eq!(super::sidecar_locks_runtime_dir(), dir);
    }

    /// The first one's and the others' with their process IDs, but not those of a longer name or of
    /// a process ID.
    #[test]
    fn a_shared_name_finds_each_window() {
        let named = |file: &str, name: &str| super::is_named(std::path::Path::new(file), name);
        assert!(named("/run/glimt/glimt-left.sock", "left"));
        assert!(named("/run/glimt/glimt-left.4242.sock", "left"));
        assert!(named("/run/glimt/glimt-left.app-1-4242.sock", "left"));
        assert!(!named("/run/glimt/glimt-left-2.sock", "left"));
        assert!(!named("/run/glimt/glimt-leftover.sock", "left"));
        assert!(!named("/run/glimt/glimt-4242.sock", "left"));
        assert!(named("/run/glimt/glimt-4242.sock", "4242"));
        assert!(!named("/run/glimt/focused", "focused"));
        // A window that shares a name is reached alone by its own ID, and shows both.
        assert!(named("/run/glimt/glimt-left.4242.sock", "4242"));
        assert!(named("/run/glimt/glimt-left.app-1-4242.sock", "app-1-4242"));
        assert!(!named("/run/glimt/glimt-left.4242.sock", "424"));
        assert!(!named("/run/glimt/glimt-left.sock", "4242"));
        assert_eq!(super::shown_id("left.4242"), "left (4242)");
        assert_eq!(super::shown_id("left"), "left");
    }

    /// So that the title shows the ID the window listens as. The listening counts as work while the
    /// socket is made. Risk: `--remote … --wait` answers before the title shows the ID (#333).
    #[test]
    fn the_listening_at_start_is_answered_to_the_window() {
        let busy = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ctx = eframe::egui::Context::default();
        let (socket_made, wait_for_socket) = std::sync::mpsc::channel::<()>();
        let mut listener = super::Listener::start(
            &ctx,
            &busy,
            false,
            Some(move |_, _| {
                let _ = wait_for_socket.recv();
                Ok(())
            }),
        );
        assert_eq!(busy.load(std::sync::atomic::Ordering::Acquire), 1);
        socket_made.send(()).unwrap();
        let answered = (0..250).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            matches!(
                listener.name_answers.next(),
                crate::support::threads::Took::Answer((
                    super::NameAnswer {
                        asked: super::NameAskedBy::Start,
                        done: Ok(Ok(()))
                    },
                    _
                ))
            )
        });
        assert!(answered);
    }

    /// Risk: a naming that panics told nowhere: the start's never answered, and the client of
    /// `--remote name` given the end of its stream rather than a refusal (#395).
    #[test]
    fn a_naming_that_panics_is_refused() {
        let busy = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ctx = eframe::egui::Context::default();
        let mut listener = super::Listener::start(
            &ctx,
            &busy,
            false,
            Some(|_, _| -> Result<(), crate::support::format::ShownText> {
                panic!("a broken socket")
            }),
        );
        let answer = listener
            .name_answers
            .wait(std::time::Duration::from_secs(20));
        let crate::support::threads::Took::Answer((answer, pointer)) = answer else {
            panic!("the start's naming was not answered");
        };
        assert!(matches!(answer.asked, super::NameAskedBy::Start));
        assert_eq!(answer.done.err(), Some(super::Broke));
        drop(pointer);
        assert_eq!(busy.load(std::sync::atomic::Ordering::Acquire), 0);
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let (reply, answer) = std::sync::mpsc::channel();
        let broke = super::NameAnswer {
            asked: super::NameAskedBy::Remote(Some(reply)),
            done: Err(super::Broke),
        };
        assert!(app.remote.name_sender.send(broke).is_ok());
        app.receive_remote(&ctx);
        let refused = super::not_done_answer(super::NAMING_BROKE);
        assert_eq!(answer.try_recv().unwrap(), refused);
        // Window → Set Window Name… tells it in a notice.
        let broke = super::NameAnswer {
            asked: super::NameAskedBy::Dialog,
            done: Err(super::Broke),
        };
        assert!(app.remote.name_sender.send(broke).is_ok());
        app.receive_remote(&ctx);
        let shown = app.notice.text().unwrap_or_default();
        assert!(shown.contains(super::NAMING_BROKE), "{shown}");
    }

    /// Never over the socket of a Glimt that answers. One left by a Glimt gone is replaced.
    #[test]
    fn a_new_name_links_the_socket() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b, c) = (dir.join("a.sock"), dir.join("b.sock"), dir.join("c.sock"));
        let _listener = std::os::unix::net::UnixListener::bind(&a).unwrap();
        super::link_socket(&a, &b).unwrap();
        assert!(std::os::unix::net::UnixStream::connect(&b).is_ok());
        let taken = super::link_socket(&a, &b).unwrap_err();
        assert_eq!(taken.kind(), std::io::ErrorKind::AlreadyExists);
        drop(std::os::unix::net::UnixListener::bind(&c).unwrap());
        // A process another test starts holds a copy of the closed socket until it runs its
        // program, so it can answer a moment longer, as in `claims_only_a_left_socket`.
        let replaced = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            super::link_socket(&a, &c).is_ok()
        });
        assert!(replaced);
        assert!(std::os::unix::net::UnixStream::connect(&c).is_ok());
    }

    /// A starting window holds it while it looks at a socket left there and removes it. Risk: it
    /// removes the new link and takes the name, and the renamed window has none.
    #[test]
    fn a_new_names_first_link_waits_for_the_lock() {
        let dir = crate::support::test_support::temp_dir();
        let (a, b) = (dir.join("a.sock"), dir.join("b.sock"));
        let _listener = std::os::unix::net::UnixListener::bind(&a).unwrap();
        let starting_windows_lock =
            crate::files::file_io::open_and_lock(&b.with_extension("lock")).unwrap();
        let (a_too, b_too) = (a.clone(), b.clone());
        let linking =
            crate::support::threads::spawn_in_a_test(move || super::link_socket(&a_too, &b_too));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let linked_while_held = b.exists();
        drop(starting_windows_lock);
        linking.join().unwrap().unwrap();
        assert!(
            !linked_while_held,
            "linked while a starting window held the lock"
        );
        assert!(std::os::unix::net::UnixStream::connect(&b).is_ok());
    }

    /// A Glimt that hangs with a full queue of clients holds it back. A connection that takes ten
    /// seconds stands in for one. Risk: a rename to the name of such a Glimt hangs the renamed
    /// window too.
    #[test]
    fn a_connection_held_back_counts_as_answered_without_waiting() {
        let slow = || {
            std::thread::sleep(std::time::Duration::from_secs(10));
            false
        };
        let started = std::time::Instant::now();
        assert!(super::connected_in_time(
            slow,
            std::time::Duration::from_millis(100)
        ));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(!super::connected_in_time(
            || false,
            std::time::Duration::from_secs(5)
        ));
    }

    /// As when its thread does not run in time under heavy load, so a socket that refuses it counts
    /// as left by a Glimt gone. Only a refused connection or a missing socket counts as no Glimt,
    /// never another error.
    #[test]
    fn a_look_at_a_socket_that_comes_late_is_waited_for_again() {
        // The first look answers only once the second has started, so after its own time ran out,
        // however slowly the first thread starts. The second never answers in time. The one margin
        // left is the second wait: the second thread must start, and the first answer, within
        // `limit`, 300 ms, or the look counts as answered and the test fails.
        use std::sync::{Arc, Mutex, mpsc};
        let (release, released) = mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let late = move || {
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                let _ = crate::support::threads::lock_even_if_poisoned(&released).recv();
                return false;
            }
            let _ = release.send(());
            std::thread::sleep(std::time::Duration::from_secs(10));
            true
        };
        let limit = std::time::Duration::from_millis(300);
        assert!(!super::connected_in_time(late, limit));
        let failed = |kind| Err(std::io::Error::from(kind));
        assert!(!super::is_answered(failed(
            std::io::ErrorKind::ConnectionRefused
        )));
        assert!(!super::is_answered(failed(std::io::ErrorKind::NotFound)));
        assert!(super::is_answered(failed(
            std::io::ErrorKind::PermissionDenied
        )));
        assert!(super::is_answered(failed(std::io::ErrorKind::WouldBlock)));
    }

    /// Too long for a client to connect to. Risk: the window loses its remote control.
    #[test]
    fn a_name_too_long_for_the_socket_keeps_the_old_one() {
        let base = crate::support::test_support::temp_dir();
        // The path of `glimt-left.sock` takes the 107 bytes exactly, and `left.123456` more.
        let padding = 107 - "//glimt-left.sock".len() - base.as_os_str().len();
        let dir = base.join("x".repeat(padding));
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join(super::socket_name("old"));
        let _own = std::os::unix::net::UnixListener::bind(&old).unwrap();
        let _taken = std::os::unix::net::UnixListener::bind(dir.join("glimt-left.sock")).unwrap();
        let ids = ["left".to_owned(), "left.123456".to_owned()];
        assert!(super::move_socket(&dir, "old", &ids).is_err());
        assert!(std::os::unix::net::UnixStream::connect(&old).is_ok());
    }

    /// Its socket no longer answers under the old name, and the window used last keeps that place.
    /// When the name is taken, the window shares it under the name and its own ID.
    #[test]
    fn a_rename_moves_the_listening_socket() {
        use std::os::unix::net::{UnixListener, UnixStream};
        let dir = crate::support::test_support::temp_dir();
        let socket = |id: &str| dir.join(super::socket_name(id));
        let _own = UnixListener::bind(socket("old")).unwrap();
        let focused = dir.join(super::FOCUSED_FILE);
        std::fs::write(&focused, "old").unwrap();
        let ids = ["right".to_owned(), "right.42".to_owned()];
        assert_eq!(
            super::move_socket(&dir, "old", &ids),
            Ok("right".to_owned())
        );
        assert!(UnixStream::connect(socket("right")).is_ok());
        assert!(!socket("old").exists());
        assert_eq!(std::fs::read_to_string(&focused).unwrap(), "right");
        // Another window has `left`, so this one is `left.42`; the focused file is another's.
        let _other = UnixListener::bind(socket("left")).unwrap();
        std::fs::write(&focused, "7").unwrap();
        let ids = ["left".to_owned(), "left.42".to_owned()];
        assert_eq!(
            super::move_socket(&dir, "right", &ids),
            Ok("left.42".to_owned())
        );
        assert!(UnixStream::connect(socket("left.42")).is_ok());
        assert!(!socket("right").exists());
        assert_eq!(std::fs::read_to_string(&focused).unwrap(), "7");
    }

    /// Risk: a window of another name sees a connection that sends nothing.
    #[test]
    fn a_command_to_a_name_connects_only_to_its_windows() {
        let dir = crate::support::test_support::temp_dir();
        let other = std::os::unix::net::UnixListener::bind(dir.join("glimt-right.sock")).unwrap();
        other.set_nonblocking(true).unwrap();
        assert!(!super::send_to(Some(dir.clone()), "left", "next"));
        // Every connection waiting on the other window is counted, also one closed at once.
        let connections = std::iter::from_fn(|| other.accept().ok()).count();
        assert_eq!(connections, 0, "the window named right was connected to");
    }

    /// One name or none.
    #[test]
    fn name_takes_only_a_valid_name() {
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(super::is_known_command(&words("name")));
        assert!(super::is_known_command(&words("name left")));
        assert!(!super::is_known_command(&words("name left right")));
        for name in ["123", "a/b", "a.b"] {
            assert!(super::rename(Some(name)).is_err(), "{name}");
        }
        // The limit counts bytes, as the answer says: 33 letters of two bytes each are too many.
        assert!(super::valid_name(&"æ".repeat(32)));
        let told = super::rename(Some(&"æ".repeat(33))).unwrap_err();
        assert!(told.contains("at most 64 bytes"), "{told}");
    }

    /// It is told as done, and the client takes the word alone.
    #[test]
    fn identify_shows_the_id_for_a_while() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        assert_eq!(app.remote.identify_until, None);
        app.remote_command(&ctx, "identify").unwrap();
        let left = app.remote.identify_until.unwrap() - std::time::Instant::now();
        assert!(left > std::time::Duration::ZERO && left <= super::IDENTIFY_TIME);
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(super::is_known_command(&words("identify")));
        assert!(!super::is_known_command(&words("identify left")));
    }

    /// As its key would. Risk: a script deletes files, or opens the question for it.
    #[test]
    fn run_does_only_the_actions_for_scripts() {
        let dir = crate::support::test_support::temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        app.remote_command(&ctx, "run Next").unwrap();
        assert_eq!(app.list.shown(), 1);
        app.remote_command(&ctx, "run Last").unwrap();
        assert_eq!(app.list.shown(), 2);
        app.remote_command(&ctx, "previous").unwrap();
        assert_eq!(app.list.shown(), 1);
        app.remote_command(&ctx, "previous").unwrap();
        assert_eq!(app.list.shown(), 0);
        app.remote_command(&ctx, "run Next").unwrap();
        app.remote_command(&ctx, "run Previous").unwrap();
        assert_eq!(app.list.shown(), 0);
        app.remote_command(&ctx, "run Last").unwrap();
        app.config.confirm_trash = false;
        // Each is told as not done, so the script does not take it as done.
        app.remote_command(&ctx, "run Delete").unwrap_err();
        app.remote_command(&ctx, "run DeletePermanently")
            .unwrap_err();
        app.remote_command(&ctx, "run NoSuchAction").unwrap_err();
        assert!(!app.asking_about_selection());
        // Nor a script's action while a dialog asks the user: the Rename prompt stays.
        app.remote_command(&ctx, "run First").unwrap();
        assert_eq!(app.list.shown(), 0);
        let none = crate::files::file_io::PickedFiles::new(Vec::new());
        let a = crate::model::list::FileId::in_a_test("a.png", None);
        let asked = crate::ui::dialogs::Asked::new(0, vec![a], None, none);
        let rename = crate::ui::dialogs::Prompt::Rename;
        app.dialogs.ask_about(asked, rename, "a.png".into());
        app.remote_command(&ctx, "run WindowTitle").unwrap_err();
        app.remote_command(&ctx, "run Last").unwrap_err();
        assert_eq!(app.list.shown(), 0);
        assert!(app.dialogs.asks_about_files());
        assert_eq!(app.list.files().len(), 3);
        assert!(dir.join("c.png").exists());
    }

    /// As the keys do nothing then. Risk: `run FocusSearch` takes the focus from the field the user
    /// types in. The named commands still act, as a remote control's buttons.
    #[test]
    fn run_does_nothing_while_a_text_field_has_the_focus() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        let mut text = String::new();
        let mut field = None;
        for _ in 0..2 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                let response = egui::TextEdit::singleline(&mut text).show(ui).response;
                response.request_focus();
                field = Some(response.id);
            });
        }
        assert!(ctx.text_edit_focused());
        app.remote_command(&ctx, "run FocusSearch").unwrap_err();
        app.remote_command(&ctx, "run Next").unwrap_err();
        assert_eq!(app.list.shown(), 0);
        assert_eq!(ctx.memory(|m| m.focused()), field);
        app.remote_command(&ctx, "next").unwrap();
        assert_eq!(app.list.shown(), 1);
        ctx.memory_mut(|m| m.surrender_focus(field.unwrap()));
        app.remote_command(&ctx, "run Next").unwrap();
        assert_eq!(app.list.shown(), 2);
    }

    /// Pins which commands a kiosk does and which it refuses. The commands that move through the
    /// list, the slideshow and the random order are actions that a kiosk allows, and open,
    /// subfolders, title, identify and quit are done without asking `why_refused`. Name and the
    /// queries are answered before `remote_command`. Turning full screen on or off, and a `run` of
    /// an action that a kiosk does not allow, are refused. Each command of `COMMANDS` is decided
    /// here, so a new one must be too.
    #[test]
    fn a_kiosk_takes_the_operators_commands() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list.set_files(vec!["a.png".into(), "b.png".into()]);
        app.window = crate::ui::window::Window::new(true);
        let open = format!("open {}", dir.display());
        // (command, done in a kiosk). The test's window is not in full screen.
        let through_remote_command = [
            ("next", true),
            ("previous", true),
            ("first", true),
            ("last", true),
            ("slideshow", true),
            ("slideshow off", true),
            ("random", true),
            ("random on", true),
            ("random off", true),
            ("fullscreen", false),
            ("fullscreen on", false),
            ("fullscreen off", true),
            ("subfolders on", true),
            ("subfolders off", true),
            (open.as_str(), true),
            ("title Gallery", true),
            ("title", true),
            ("identify", true),
            ("run Next", true),
            ("run Toolbar", false),
            ("run FullScreen", false),
            ("quit", true),
        ];
        for (command, done) in through_remote_command {
            let result = app.remote_command(&ctx, command);
            assert_eq!(result.is_ok(), done, "{command}: {result:?}");
            if let Err(why) = result {
                assert!(why.contains("kiosk"), "{command}: {why}");
            }
        }
        let answered_before = ["name x", "current", "selection", "select a.png", "info"];
        for command in answered_before {
            let named = super::name_asked(command).is_some();
            assert!(named || super::is_query(command), "{command}");
        }
        for (usage, _) in super::COMMANDS {
            let word = usage.split(' ').next().unwrap();
            let decided = (through_remote_command.iter().map(|c| c.0))
                .chain(answered_before)
                .any(|c| c.split(' ').next() == Some(word));
            assert!(
                decided || word == "where",
                "{word}: not decided for a kiosk here"
            );
        }
    }

    /// With the window's reason: a kiosk's, or an action on a file in an empty list. Risk: the
    /// script exits 0.
    #[test]
    fn a_run_refused_is_not_done() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let why = app.remote_command(&ctx, "run CopyPath").unwrap_err();
        assert_eq!(why, "there is no image to act on");
        app.list.set_files(vec!["a.png".into(), "b.png".into()]);
        app.window = crate::ui::window::Window::new(true);
        let why = app.remote_command(&ctx, "run Toolbar").unwrap_err();
        assert!(why.contains("kiosk"), "{why}");
        // What a kiosk does is done as before.
        app.remote_command(&ctx, "run Next").unwrap();
        assert_eq!(app.list.shown(), 1);
    }

    /// `run` among them. The other commands do not.
    #[test]
    fn what_may_change_the_list_waits_behind_a_select() {
        for command in [
            "open /a",
            "subfolders on",
            "slideshow",
            "run ParentFolder",
            "run Refresh",
        ] {
            assert!(super::may_relist(command), "{command}");
        }
        for command in ["next", "current", "selection", "title x", "quit"] {
            assert!(!super::may_relist(command), "{command}");
        }
    }

    /// With a path only where one is taken.
    #[test]
    fn knows_its_commands() {
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(super::is_known_command(&words("next")));
        assert!(super::is_known_command(&words("previous")));
        assert!(!super::is_known_command(&words("prev")));
        assert!(super::is_known_command(&["open".into(), "/a b.jpg".into()]));
        // Two words are two paths, not one with a space, because the shell joins no words.
        assert!(!super::is_known_command(&words("open /a.jpg /b.jpg")));
        assert!(super::is_known_command(&words("select /a.jpg /b.jpg")));
        assert!(!super::is_known_command(&words("nxet")));
        assert!(!super::is_known_command(&words("open")));
        assert!(super::is_known_command(&words("run ZoomIn")));
        assert!(!super::is_known_command(&words("run")));
        assert!(!super::is_known_command(&words("run ZoomIn ZoomOut")));
        assert!(!super::is_known_command(&words("next 2")));
        assert!(super::is_known_command(&words("subfolders on")));
        assert!(super::is_known_command(&words("title")));
        assert!(super::is_known_command(&words("title Left: %name%")));
        assert!(!super::is_known_command(&words("subfolders")));
        assert!(super::is_known_command(&words("subfolders off")));
        assert!(
            super::is_known_command(&words("slideshow"))
                && super::is_known_command(&words("slideshow off"))
        );
        assert!(
            !super::is_known_command(&words("slideshow yes"))
                && !super::is_known_command(&words("random on off"))
        );
        assert!(
            !super::is_known_command(&words("subfolders yes"))
                && !super::is_known_command(&words("subfolders on off"))
        );
        assert!(!super::is_known_command(&[]));
    }

    /// Or one not there yet. Not another user's, a link, or a file.
    #[test]
    fn uses_only_its_own_runtime_folder() {
        use std::os::unix::fs::MetadataExt;
        let dir = crate::support::test_support::temp_dir();
        let uid = std::fs::metadata(&dir).unwrap().uid();
        assert!(super::is_own_or_missing(&dir, uid));
        assert!(!super::is_own_or_missing(&dir, uid + 1));
        assert!(super::is_own_or_missing(&dir.join("none"), uid));
        let link = dir.join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(!super::is_own_or_missing(&link, uid));
        std::fs::write(dir.join("file"), "").unwrap();
        assert!(!super::is_own_or_missing(&dir.join("file"), uid));
    }

    /// The window is asked again until no client is left, not only waited for.
    #[test]
    fn answers_a_query_that_comes_while_closing() {
        let mut client = Some(super::UnfinishedAnswer::new());
        let (query, queries) = std::sync::mpsc::channel();
        crate::support::threads::spawn_in_a_test(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let _ = query.send(());
        });
        let mut answered = 0;
        let answer = || {
            for () in queries.try_iter() {
                answered += 1;
                client = None;
            }
        };
        super::wait_answered(answer, std::time::Duration::from_secs(30));
        assert_eq!(answered, 1);
        assert!(client.is_none());
    }

    /// It connected before the socket went, but the accept thread has not taken it yet. Closing
    /// waits for it too.
    #[test]
    fn sees_a_client_queued_for_accept() {
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("path.sock");
        let listener = super::bind_socket(&path).unwrap();
        let fd = std::os::fd::AsRawFd::as_raw_fd(&listener);
        assert!(!super::has_waiting_client(fd));
        let _client = std::os::unix::net::UnixStream::connect(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(super::has_waiting_client(fd));
        let _served = listener.accept().unwrap();
        assert!(!super::has_waiting_client(fd));
        assert!(!super::has_waiting_client(-1));
        let _ = std::fs::remove_file(path.with_extension("lock"));
    }

    /// With nothing when the window did it, and with "not done:" and the reason when it did not.
    /// Risk: a script goes on after a refused `run`.
    #[test]
    fn a_command_not_done_is_told() {
        use std::io::{Read, Write};
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png"].map(Into::into).to_vec());
        let answer = |app: &mut crate::App, command: &str| {
            let (reply, answer) = std::sync::mpsc::channel();
            app.handle_remote(&ctx, command, Some(reply));
            answer.try_recv().unwrap()
        };
        assert_eq!(answer(&mut app, "next"), b"");
        assert_eq!(app.list.shown(), 1);
        for command in ["nxet", "slideshow maybe", "run Delete", "run NoSuchAction"] {
            let why = super::not_done_reason(&answer(&mut app, command));
            assert!(why.is_some_and(|w| !w.is_empty()), "{command}");
        }
        let none = crate::files::file_io::PickedFiles::new(Vec::new());
        let a = crate::model::list::FileId::in_a_test("a.png", None);
        let asked = crate::ui::dialogs::Asked::new(0, vec![a], None, none);
        app.dialogs
            .ask_about(asked, crate::ui::dialogs::Prompt::Rename, "a.png".into());
        let refused = answer(&mut app, "run First");
        assert_eq!(
            super::not_done_reason(&refused).as_deref(),
            Some("a dialog is open or a text field has the focus")
        );
        assert_eq!(app.list.shown(), 1);
        // A query's answer of paths is never read as "not done".
        assert_eq!(super::not_done_reason(b"/a/not done: x\0"), None);
        // The listener writes the window's answer back to the client.
        let (mut client, window) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        crate::support::threads::spawn_in_a_test(move || {
            serve_alone(window, &tx, &eframe::egui::Context::default())
        });
        writeln!(client, "nxet").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let (line, reply, _) = rx.recv().unwrap();
        app.handle_remote(&ctx, &line, reply);
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert!(super::not_done_reason(&got).is_some(), "{got:?}");
    }

    /// Not done when a write failed meanwhile. A command the window did not do is answered at once,
    /// and a query as without `--wait`. A command that closes the window is answered as it closes,
    /// after its last writes, or at once when a write failed.
    #[test]
    fn a_command_sent_with_wait_tells_the_outcome_of_its_work() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        let send = |app: &mut crate::App, command: &str| {
            let (reply, answer) = std::sync::mpsc::channel();
            app.remote
                .tx
                .send((command.to_owned(), Some(reply), later()))
                .unwrap();
            answer
        };
        // Other tests write Glimt's own files beside this one, so the window may wait for them.
        let outcome = |app: &mut crate::App, answer: &std::sync::mpsc::Receiver<Vec<u8>>| {
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_secs(20) {
                app.receive_remote(&ctx);
                if let Ok(got) = answer.try_recv() {
                    return Some(got);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            None
        };
        // Done, with nothing left to wait for.
        let answer = send(&mut app, "wait next");
        assert_eq!(
            outcome(&mut app, &answer).unwrap(),
            super::OUTCOME_DONE.as_bytes()
        );
        assert_eq!(app.list.shown(), 1);
        // Work in the background holds the answer, and a write that fails meanwhile is told.
        let work = crate::support::threads::Working::new(&app.busy);
        let answer = send(&mut app, "wait next");
        app.receive_remote(&ctx);
        assert_eq!(app.list.shown(), 2);
        assert!(answer.try_recv().is_err());
        app.tell_failed_write("Could not save the settings");
        drop(work);
        let got = outcome(&mut app, &answer).unwrap();
        let why = super::not_done_reason(&got);
        assert_eq!(why.as_deref(), Some("Could not save the settings"));
        // Not done by the window, at once and with its reason.
        let answer = send(&mut app, "wait nxet");
        let why = super::not_done_reason(&outcome(&mut app, &answer).unwrap());
        assert!(why.is_some_and(|w| w.contains("nxet")));
        // A query is answered as without --wait.
        let answer = send(&mut app, "wait current");
        let got = outcome(&mut app, &answer).unwrap();
        assert!(got.ends_with(b"c.png\0"), "{got:?}");
        // A quit waits for the close, and a write that failed keeps the window open.
        let answer = send(&mut app, "wait quit");
        for _ in 0..10 {
            app.receive_remote(&ctx);
        }
        assert!(answer.try_recv().is_err());
        // As `on_exit` does it, after the writes, which here are other tests'.
        let start = std::time::Instant::now();
        while app.take_saves_and_check_writing(&ctx)
            && start.elapsed() < std::time::Duration::from_secs(20)
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.answer_awaited_outcomes(&ctx, true);
        assert_eq!(answer.try_recv().unwrap(), super::OUTCOME_DONE.as_bytes());
        let answer = send(&mut app, "wait run Quit");
        app.receive_remote(&ctx);
        app.tell_failed_write("Could not save the state");
        let why = super::not_done_reason(&outcome(&mut app, &answer).unwrap());
        assert_eq!(why.as_deref(), Some("Could not save the state"));
    }

    /// They are put off when the command comes, and go on once it is answered (#438).
    #[test]
    fn wait_is_not_held_by_new_sidecars() {
        let dir = crate::support::test_support::temp_dir();
        let keywords = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        for name in ["a.jpg", "b.jpg"] {
            crate::metadata::xmp::jpeg_holding(&dir.join(name), keywords);
        }
        let (mut app, ctx) = app_on(&dir);
        // The folder was open when the setting was turned on, so it is not looked in.
        app.make_new_sidecars(&ctx);
        app.config.new_sidecars = true;
        let lock = crate::metadata::xmp::lock_sidecar(&dir.join("a.jpg"));
        let files = [0, 1].map(|i| app.listed_file(i)).into();
        app.write_new_sidecars(&ctx, files);
        let (reply, answer) = std::sync::mpsc::channel();
        let next = ("wait next".to_owned(), Some(reply), later());
        app.remote.tx.send(next).unwrap();
        app.receive_remote(&ctx);
        assert!(app.file_operations.jobs()[0].was_stopped());
        drop(lock);
        let start = std::time::Instant::now();
        while answer.try_recv().is_err() {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            assert!(!dir.join("b.jpg.xmp").exists(), "made before the answer");
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.receive_remote(&ctx);
        }
        let is_made = |_: &crate::App| dir.join("b.jpg.xmp").exists();
        let made = crate::support::test_support::run_background_until(&mut app, &ctx, is_made);
        assert!(made, "not gone on with");
    }

    /// As on NFS without lockd, or with a lock planted beside a collection. The warning is shown as
    /// a notice. Risk: the command is answered "not done" although the edit was made.
    #[test]
    fn wait_answers_done_after_an_edit_without_its_lock() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::create_dir_all(dir.join(".marks.lock")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png"].map(Into::into).to_vec());
        crate::files::file_io::take_saves_failed();
        let work = crate::support::threads::Working::new(&app.busy);
        let (reply, answer) = std::sync::mpsc::channel();
        app.remote
            .tx
            .send(("wait next".to_owned(), Some(reply), later()))
            .unwrap();
        app.receive_remote(&ctx);
        let marks = dir.join("marks");
        let edited = crate::files::file_io::edit_shared(&marks, |_| (b"1".to_vec(), ()));
        assert!(edited.is_ok());
        drop(work);
        let start = std::time::Instant::now();
        let got = loop {
            app.receive_remote(&ctx);
            if let Ok(got) = answer.try_recv() {
                break got;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(got, super::OUTCOME_DONE.as_bytes(), "{got:?}");
        assert_eq!(app.window.failed_writes_told(), 0);
        let failed = crate::files::file_io::take_saves_failed();
        assert!(failed.is_empty(), "told as a failed write: {failed:?}");
        let shown = app.notice.text().unwrap_or_default();
        assert!(shown.starts_with("Could not lock"), "{shown:?}");
    }

    /// It runs `logic`, which calls `receive_remote`, but no `ui`. Risk: the client of a minimized
    /// window is told "no answer".
    #[test]
    fn a_hidden_window_answers_what_waits_for_its_work() {
        let dir = crate::support::test_support::temp_dir();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        image::RgbImage::new(4, 4)
            .save(other.join("b.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        let (reply, answer) = std::sync::mpsc::channel();
        let open = format!("wait open {}", other.display());
        app.remote.tx.send((open, Some(reply), later())).unwrap();
        let start = std::time::Instant::now();
        let got = loop {
            app.receive_remote(&ctx);
            if let Ok(got) = answer.try_recv() {
                break got;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(20),
                "no answer"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(got, super::OUTCOME_DONE.as_bytes());
        assert_eq!(app.list.files(), [std::ffi::OsString::from("b.png")]);
        let (reply, answer) = std::sync::mpsc::channel();
        let asked_by = super::NameAskedBy::Remote(Some(reply));
        let done = Ok(Ok(()));
        let sent = (app.remote.name_sender).send(super::NameAnswer {
            asked: asked_by,
            done,
        });
        assert!(sent.is_ok());
        app.receive_remote(&ctx);
        assert_eq!(answer.try_recv().unwrap(), Vec::<u8>::new());
    }

    /// The window closes for another reason. Risk: it answers "done" for a folder that was never
    /// shown.
    #[test]
    fn a_close_before_the_folder_is_read_is_not_done() {
        let dir = crate::support::test_support::temp_dir();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let (mut app, ctx) = app_on(&dir);
        // The first listing queued a write (`keep_window_list_of`) in the writer thread that every
        // test shares. Under load it could still be queued at the close, which is then rightly told
        // that its writes were not done. So the test waits for its writes, as a window rests before
        // a script runs.
        let start = std::time::Instant::now();
        while app.take_saves_and_check_writing(&ctx) {
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            app.poll_background(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (reply, answer) = std::sync::mpsc::channel();
        let open = format!("wait open {}", other.display());
        app.remote.tx.send((open, Some(reply), later())).unwrap();
        app.receive_remote(&ctx);
        // As on a share that stopped answering, the place is never found.
        let _held = app.folder.hold_look_up();
        app.answer_awaited_outcomes(&ctx, true);
        let why = super::not_done_reason(&answer.try_recv().unwrap());
        assert!(
            why.as_ref().is_some_and(|w| w.contains("folder was read")),
            "{why:?}"
        );
    }

    /// `threads::told_work` breaks: the failure is in the window before the work stops counting as
    /// writing.
    #[test]
    fn wait_sees_a_failure_told_by_a_writing_thread() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png"].map(Into::into).to_vec());
        // The work runs when the command comes, so the command waits for it.
        let kept = crate::files::file_ops::Names::Kept;
        assert!(app.run_in_background(&ctx, Vec::new(), kept, || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            panic!("a broken file")
        }));
        let (reply, answer) = std::sync::mpsc::channel();
        app.remote
            .tx
            .send(("wait next".to_owned(), Some(reply), later()))
            .unwrap();
        let start = std::time::Instant::now();
        let got = loop {
            app.receive_remote(&ctx);
            if let Ok(got) = answer.try_recv() {
                break got;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let why = super::not_done_reason(&got);
        assert!(
            why.is_some_and(|w| w.contains("could not be saved")),
            "{got:?}"
        );
    }

    /// It is that of a window older than `--wait`. A window of 0.75 or older answers nothing, which
    /// without `--wait` counts as done.
    #[test]
    fn an_answer_without_the_outcome_is_not_done() {
        let dir = crate::support::test_support::temp_dir();
        let (running, gone) = (dir.join("glimt-old.sock"), dir.join("glimt-gone.sock"));
        let _old_window = std::os::unix::net::UnixListener::bind(&running).unwrap();
        let reason = |answer: &[u8], path| super::waited_outcome_reason(answer, path);
        assert_eq!(reason(super::OUTCOME_DONE.as_bytes(), &running), None);
        let old = reason(b"", &running).unwrap();
        assert!(old.contains("does not know --wait"), "{old}");
        // A window that crashed while its work ran is told apart from an old one.
        let crashed = reason(b"", &gone).unwrap();
        assert!(crashed.contains("closed before"), "{crashed}");
        std::fs::remove_dir_all(dir).unwrap();
        assert!(super::closes_the_window("quit") && super::closes_the_window("run CloseWindow"));
        assert!(!super::closes_the_window("run Next"));
    }

    /// A command line other than a select is read up to `MOST_LINE` bytes, and a longer one ends
    /// the client, which is told that it is too long. Any program that can reach the socket may
    /// send what is here. Risk: a few clients sending without a line break fill the memory.
    #[test]
    fn survives_broken_commands() {
        let seed = b"select /x/a.png\0/x/b.png\nnext\r\nrun Next\nslideshow on\n";
        for bytes in crate::support::test_support::broken(seed) {
            let mut reader = std::io::Cursor::new(bytes);
            while let Some(Ok(_)) = super::read_command(&mut reader) {}
        }
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        // The window acts on each command it takes, so the weekly run's millions are spent on the
        // socket's reader above, and the window takes the first 20,000 of each.
        for seed in ["select a.png\0b.png", "run Next", "slideshow on"] {
            for bytes in crate::support::test_support::broken(seed.as_bytes()).take(20_000) {
                drop(app.remote_command(&ctx, &String::from_utf8_lossy(&bytes)));
            }
        }
        drop(app);
    }

    #[test]
    fn a_command_line_is_cut_short_unless_it_is_a_select() {
        let long = "x".repeat(super::MOST_LINE as usize + 10);
        // The lines read, up to the first that is refused, as `serve` reads them.
        let read = |text: String| {
            let mut reader = std::io::Cursor::new(text.into_bytes());
            let mut lines = Vec::new();
            while let Some(line) = super::read_command(&mut reader) {
                let refused = line.is_err();
                lines.push(line);
                if refused {
                    break;
                }
            }
            lines
        };
        // The client is told "too long", rather than an end that reads as done.
        assert_eq!(read(format!("title {long}\nnext\n")), [Err("too long")]);
        let select = format!("select /{long}\0");
        assert_eq!(
            read(format!("{select}\r\nnext\n")),
            [Ok(select.clone()), Ok("next".into())]
        );
        // A line that the client ended by closing its side is whole, and runs.
        assert_eq!(read("next".into()), [Ok("next".into())]);
        assert!(read(String::new()).is_empty());
        // A select longer than `MOST_FILES_LINE`, also of few files, is refused when it is read.
        let one_long_path = format!(
            "select /{}\0\n",
            "x".repeat(super::MOST_FILES_LINE as usize)
        );
        assert_eq!(read(one_long_path), [Err("too long")]);
        // A select or info of more files than `MAX_SELECT` is refused when it is read, from any
        // program on the socket.
        let files = |n: usize| "/x\0".repeat(n);
        let most = format!("select {}", files(super::MAX_SELECT));
        assert_eq!(read(format!("{most}\n")), [Ok(most)]);
        for command in ["select", "info"] {
            let more = format!("{command} {}\nnext\n", files(super::MAX_SELECT + 1));
            assert_eq!(read(more), [Err(super::TOO_MANY_FILES)]);
        }
    }

    /// It is never run. Risk: the connection closes without an answer, which the client reads as
    /// done.
    #[test]
    fn a_command_that_does_not_come_in_time_is_told_not_done() {
        use std::io::{Read, Write};
        let (mut client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, commands) = std::sync::mpsc::channel();
        crate::support::threads::spawn_in_a_test(move || {
            let place = super::ClientPlace {
                free: std::sync::mpsc::channel().0,
                accepted: std::time::Instant::now(),
            };
            let ctx = eframe::egui::Context::default();
            let wait = std::time::Duration::from_millis(300);
            super::serve(server, place, &tx, &ctx, wait, &super::WAITING_PLACES);
        });
        client.write_all(b"open /tmp/a.p").unwrap();
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert_eq!(
            super::not_done_reason(&got).as_deref(),
            Some(super::CUT_OFF)
        );
        assert!(commands.try_recv().is_err(), "a command cut off was run");
    }

    /// It is never run, though the most read for a command ends it where a closed side would. Risk:
    /// a path cut short among its files.
    #[test]
    fn a_select_cut_by_the_most_read_is_told_too_long() {
        use std::io::{Read, Write};
        let (mut client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, commands) = std::sync::mpsc::channel();
        crate::support::threads::spawn_in_a_test(move || {
            let place = super::ClientPlace {
                free: std::sync::mpsc::channel().0,
                accepted: std::time::Instant::now(),
            };
            let ctx = eframe::egui::Context::default();
            super::serve(
                server,
                place,
                &tx,
                &ctx,
                super::WAIT,
                &super::WAITING_PLACES,
            );
        });
        let mut line = b"select /".to_vec();
        line.resize(super::MOST_FILES_LINE as usize + 100, b'x');
        line.push(b'\n');
        let mut writer = client.try_clone().unwrap();
        crate::support::threads::spawn_in_a_test(move || {
            let _ = writer.write_all(&line);
            let _ = writer.shutdown(std::net::Shutdown::Write);
        });
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert_eq!(super::not_done_reason(&got).as_deref(), Some("too long"));
        assert!(commands.try_recv().is_err(), "a select cut short was run");
    }

    /// And tells that the answer was too long.
    #[test]
    fn the_client_reads_an_answer_up_to_its_most() {
        use std::io::Write;
        let (mut window, client) = std::os::unix::net::UnixStream::pair().unwrap();
        crate::support::threads::spawn_in_a_test(
            move || while window.write_all(&[b'x'; 4096]).is_ok() {},
        );
        let (answer, read) = super::read_answer_up_to(client, 10_000);
        assert_eq!(answer.len(), 10_000);
        assert!(read.is_err());
    }

    /// So that the client says "no answer". Risk: it says that the window does not know `--wait`.
    #[test]
    fn a_dropped_answer_is_kept_open_past_the_clients_limit() {
        for line in ["next", "wait next", "current"] {
            let kept_open = super::kept_open_when_dropped(line, super::WAIT);
            assert!(kept_open > super::client_limit(line), "{line}");
        }
    }

    /// Its time is counted from when it connected, so the window answers it "not done" (#214).
    /// Risk: its command is done after it gave up, or it is closed without an answer, which it
    /// reads as done.
    #[test]
    fn a_client_that_waited_for_a_place_is_not_served_past_its_time() {
        use std::io::Write;
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("path.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let wait = std::time::Duration::from_millis(1500);
        static WAITING_PLACES: super::WaitingPlaces = super::WaitingPlaces::new(1);
        let serve = move |stream, place| {
            let ctx = eframe::egui::Context::default();
            super::serve(stream, place, &tx, &ctx, wait, &WAITING_PLACES);
        };
        crate::support::threads::spawn_in_a_test(move || super::serve_clients(listener, 1, serve));
        let connect = || std::os::unix::net::UnixStream::connect(&path).unwrap();
        let mut first = connect();
        writeln!(first, "current").unwrap();
        let five_seconds = std::time::Duration::from_secs(5);
        // The first is never answered, so it holds the one place for `wait` and a second more.
        let first_reply = rx.recv_timeout(five_seconds).unwrap();
        let connected = std::time::Instant::now();
        let mut second = connect();
        writeln!(second, "current").unwrap();
        let (_, reply, time_to_do) = rx
            .recv_timeout(five_seconds)
            .expect("the second client was closed without its command");
        assert!(
            time_to_do <= connected + wait,
            "the second client's time was counted from when it was served"
        );
        // As the window answers a command whose time has run out.
        let not_done = super::not_done_answer(super::TIME_RAN_OUT);
        reply.unwrap().send(not_done).unwrap();
        second.shutdown(std::net::Shutdown::Write).unwrap();
        let mut got = Vec::new();
        std::io::Read::read_to_end(&mut second, &mut got).unwrap();
        let why = super::not_done_reason(&got);
        assert_eq!(why.as_deref(), Some(super::TIME_RAN_OUT));
        drop(first_reply);
    }

    /// The client is told so.
    #[test]
    fn a_command_line_that_is_not_utf8_is_refused() {
        let mut reader = std::io::Cursor::new(b"open /tmp/\xff\nnext\n".to_vec());
        assert_eq!(super::read_command(&mut reader), Some(Err("not UTF-8")));
    }

    /// The folder is made private only through what was opened. Risk: another user swaps in a link,
    /// and the mode of what it points to is changed.
    #[test]
    fn a_link_at_the_socket_folder_changes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let base = crate::support::test_support::temp_dir();
        let target = base.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = base.join("glimt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(super::make_own_folder_private(&link).is_err());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert!(super::make_own_folder_private(&target).is_ok());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    /// Longer too than the socket's buffer. Risk: the window closes with the rest unread, and the
    /// client exits with "no answer".
    #[test]
    fn a_line_too_long_is_answered_over_the_socket() {
        use std::io::{Read, Write};
        let (tx, _rx) = std::sync::mpsc::channel();
        let (mut client, window) = super::UnixStream::pair().unwrap();
        let ctx = eframe::egui::Context::default();
        let server =
            crate::support::threads::spawn_in_a_test(move || serve_alone(window, &tx, &ctx));
        let long = "x".repeat(4 * super::MOST_LINE as usize);
        client
            .write_all(format!("title {long}\n").as_bytes())
            .unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert_eq!(super::not_done_reason(&got).as_deref(), Some("too long"));
        server.join().unwrap();
    }

    /// Each by a thread; the next waits until one is done.
    #[test]
    fn serves_at_most_so_many_clients_at_once() {
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("path.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (started, starts) = std::sync::mpsc::channel();
        // Each client is served until it closes.
        let serve = move |mut stream: std::os::unix::net::UnixStream, _place| {
            let _ = started.send(());
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
        };
        crate::support::threads::spawn_in_a_test(move || super::serve_clients(listener, 2, serve));
        let connect = || std::os::unix::net::UnixStream::connect(&path).unwrap();
        let (first, _second, _third) = (connect(), connect(), connect());
        let wait = |ms| starts.recv_timeout(std::time::Duration::from_millis(ms));
        assert!(wait(5000).is_ok() && wait(5000).is_ok());
        assert!(wait(300).is_err(), "a third client was served beside two");
        drop(first);
        assert!(
            wait(5000).is_ok(),
            "the third client was not served when one was done"
        );
    }

    /// It waits for a look-up that never answers. Risk: 16 such clients keep every other one out.
    #[test]
    fn a_command_not_answered_in_time_frees_its_place() {
        use std::io::{Read, Write};
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("path.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let wait = std::time::Duration::from_millis(200);
        static WAITING_PLACES: super::WaitingPlaces = super::WaitingPlaces::new(1);
        let serve = move |stream, place| {
            let ctx = eframe::egui::Context::default();
            super::serve(stream, place, &tx, &ctx, wait, &WAITING_PLACES);
        };
        crate::support::threads::spawn_in_a_test(move || super::serve_clients(listener, 1, serve));
        let connect = || std::os::unix::net::UnixStream::connect(&path).unwrap();
        let (mut first, mut second) = (connect(), connect());
        writeln!(first, "current").unwrap();
        writeln!(second, "current").unwrap();
        let five_seconds = std::time::Duration::from_secs(5);
        // Both replies are kept, as the window keeps a waiting command's, and never answered.
        let first_reply = rx.recv_timeout(five_seconds).unwrap();
        let second_reply = rx.recv_timeout(five_seconds);
        assert!(second_reply.is_ok(), "the second client was not served");
        let mut got = Vec::new();
        first.read_to_end(&mut got).unwrap();
        assert_eq!(super::not_done_reason(&got).as_deref(), Some("no answer"));
        drop((first_reply, second_reply));
    }

    /// One more than the places for such commands is told at once that it is not done.
    #[test]
    fn commands_that_wait_for_their_work_keep_no_query_out() {
        use std::io::{Read, Write};
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("path.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        static WAITING_PLACES: super::WaitingPlaces = super::WaitingPlaces::new(1);
        let serve = move |stream, place| {
            let ctx = eframe::egui::Context::default();
            super::serve(stream, place, &tx, &ctx, super::WAIT, &WAITING_PLACES);
        };
        crate::support::threads::spawn_in_a_test(move || super::serve_clients(listener, 1, serve));
        let connect = || std::os::unix::net::UnixStream::connect(&path).unwrap();
        let five_seconds = std::time::Duration::from_secs(5);
        let mut waits = connect();
        writeln!(waits, "wait next").unwrap();
        // The window holds the answer, as while the command's work runs.
        let (_, waiting_reply, _) = rx.recv_timeout(five_seconds).unwrap();
        let mut query = connect();
        writeln!(query, "current").unwrap();
        query.shutdown(std::net::Shutdown::Write).unwrap();
        let query_taken = rx.recv_timeout(five_seconds);
        assert!(
            query_taken.is_ok(),
            "a query was kept out by a command that waits"
        );
        let (_, query_reply, _) = query_taken.unwrap();
        query_reply.unwrap().send(b"/a.jpg\0".to_vec()).unwrap();
        let mut got = Vec::new();
        query.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"/a.jpg\0");
        let mut one_more = connect();
        writeln!(one_more, "wait next").unwrap();
        one_more.shutdown(std::net::Shutdown::Write).unwrap();
        one_more.set_read_timeout(Some(five_seconds)).unwrap();
        got.clear();
        one_more.read_to_end(&mut got).unwrap();
        let why = super::not_done_reason(&got);
        assert_eq!(why.as_deref(), Some(super::TOO_MANY_WAITING));
        drop(waiting_reply);
    }

    /// A byte at a time, each within the time limit of one read. Risk: sixteen such clients hold
    /// every thread.
    #[test]
    fn a_client_that_sends_slowly_is_let_go_in_time() {
        use std::io::Write;
        let (mut client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, _commands) = std::sync::mpsc::channel();
        let (ended_tx, ended) = std::sync::mpsc::channel();
        let wait = std::time::Duration::from_millis(300);
        crate::support::threads::spawn_in_a_test(move || {
            let place = super::ClientPlace {
                free: std::sync::mpsc::channel().0,
                accepted: std::time::Instant::now(),
            };
            let ctx = eframe::egui::Context::default();
            super::serve(server, place, &tx, &ctx, wait, &super::WAITING_PLACES);
            ended_tx.send(()).unwrap();
        });
        // A byte every 100 ms for two seconds, with no line break: no one read waits `wait`.
        for byte in b"current".iter().cycle().take(20) {
            let _ = client.write_all(&[*byte]);
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(
            ended.try_recv().is_ok(),
            "the slow client still holds its thread"
        );
    }

    /// As for a file on a share that stopped answering. The client then tells that records are
    /// missing.
    #[test]
    fn an_info_record_that_does_not_come_lets_its_thread_go() {
        use std::io::{Read, Write};
        let (mut client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, commands) = std::sync::mpsc::channel();
        let (ended_tx, ended) = std::sync::mpsc::channel();
        let wait = std::time::Duration::from_millis(300);
        crate::support::threads::spawn_in_a_test(move || {
            let place = super::ClientPlace {
                free: std::sync::mpsc::channel().0,
                accepted: std::time::Instant::now(),
            };
            let ctx = eframe::egui::Context::default();
            super::serve(server, place, &tx, &ctx, wait, &super::WAITING_PLACES);
            ended_tx.send(()).unwrap();
        });
        writeln!(client, "info /a.png\0/b.png").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let (command, reply, _) = commands.recv().unwrap();
        // The second record never comes, while the window keeps the reply.
        let reply = reply.unwrap();
        reply.send(b"path\t/a.png\n\n".to_vec()).unwrap();
        let five_seconds = std::time::Duration::from_secs(5);
        assert!(
            ended.recv_timeout(five_seconds).is_ok(),
            "the thread waits for the record"
        );
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert_eq!(super::info_records_missing(&command, &got), 1);
        drop(reply);
    }

    /// It is left to time out. Risk: the client reads an empty answer, "all found".
    #[test]
    fn a_dropped_answer_is_no_answer() {
        use std::io::{Read, Write};
        let (mut client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        crate::support::threads::spawn_in_a_test(move || {
            serve_alone(server, &tx, &eframe::egui::Context::default())
        });
        writeln!(client, "select /a.jpg\0").unwrap();
        let (_, reply, _) = rx.recv().unwrap();
        drop(reply);
        client
            .set_read_timeout(Some(std::time::Duration::from_millis(300)))
            .unwrap();
        let mut got = Vec::new();
        let read = client.read_to_end(&mut got);
        assert!(read.is_err() && got.is_empty(), "{read:?} {got:?}");
    }

    /// To two windows of one name, or with `--remote-all`. Each window here answers once the other
    /// has the command too, or after three seconds, and tells which it was.
    #[test]
    fn a_command_that_waits_reaches_every_window_before_it_waits() {
        use std::io::{BufRead, Write};
        let dir = crate::support::test_support::temp_dir();
        let window = |id: &str,
                      has_it: std::sync::mpsc::Sender<()>,
                      other_has_it: std::sync::mpsc::Receiver<()>| {
            let socket = dir.join(super::socket_name(id));
            let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
            crate::support::threads::spawn_in_a_test(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                std::io::BufReader::new(&stream)
                    .read_line(&mut line)
                    .unwrap();
                let _ = has_it.send(());
                let three_seconds = std::time::Duration::from_secs(3);
                let other_had_it = other_has_it.recv_timeout(three_seconds).is_ok();
                (&stream).write_all(super::OUTCOME_DONE.as_bytes()).unwrap();
                (line, other_had_it)
            })
        };
        let (left_has_it, left_had_it) = std::sync::mpsc::channel();
        let (right_has_it, right_had_it) = std::sync::mpsc::channel();
        let left = window("pair", left_has_it, right_had_it);
        let right = window("pair.4242", right_has_it, left_had_it);
        assert!(super::send_to(Some(dir.clone()), "pair", "wait next"));
        for window in [left, right] {
            let (line, other_had_it) = window.join().unwrap();
            assert_eq!(line, "wait next\n");
            assert!(
                other_had_it,
                "a window got the command only after the other's work"
            );
        }
    }

    /// As `--remote-all selection` does. The second window's answer is larger than a socket holds,
    /// and the first answers only once the second has written all of its. Risk: neither comes, when
    /// the client reads the second only after the first. The time limit is long, so a slow runner
    /// does not cut the answer.
    #[test]
    fn a_long_answer_is_read_whole_while_another_window_answers() {
        let dir = crate::support::test_support::temp_dir();
        let wait = std::time::Duration::from_secs(5);
        let long_answer = b"/a/long/path/to/a/file.jpg\0".repeat(40_000);
        let window = |id: &str,
                      answer: Vec<u8>,
                      before: std::sync::mpsc::Receiver<()>,
                      after: std::sync::mpsc::Sender<()>| {
            let path = dir.join(super::socket_name(id));
            let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
            let (tx, commands) = std::sync::mpsc::channel();
            let serve = move |stream, place| {
                let ctx = eframe::egui::Context::default();
                super::serve(stream, place, &tx, &ctx, wait, &super::WAITING_PLACES);
                let _ = after.send(());
            };
            crate::support::threads::spawn_in_a_test(move || {
                super::serve_clients(listener, 1, serve)
            });
            crate::support::threads::spawn_in_a_test(move || {
                let (_, reply, _): super::Sent = commands.recv().unwrap();
                let _ = before.recv();
                let _ = reply.unwrap().send(answer);
            });
            path
        };
        // The fast window answers at once, and the slow one when the fast one has written its whole
        // answer.
        let (now, at_once) = std::sync::mpsc::channel();
        drop(now);
        let (fast_done, after_fast) = std::sync::mpsc::channel();
        let slow = window(
            "slow",
            b"/b.jpg\0".to_vec(),
            after_fast,
            std::sync::mpsc::channel().0,
        );
        let fast = window("fast", long_answer.clone(), at_once, fast_done);
        let sent =
            [slow, fast].map(|path| (super::send_command(&path, "selection").unwrap(), path));
        let mut answers = Vec::new();
        super::read_each_answer(sent.into(), "selection", |_, (answer, read)| {
            answers.push((answer, read.is_ok()));
        });
        assert_eq!(
            answers[0],
            (b"/b.jpg\0".to_vec(), true),
            "the first window's answer did not come, as the second's was not read"
        );
        assert!(answers[1].1, "the second answer was not read in time");
        assert_eq!(
            answers[1].0.len(),
            long_answer.len(),
            "the second answer was cut short"
        );
    }

    /// Not when it is empty or ends in the NUL byte that ends each path.
    #[test]
    fn an_answer_that_ends_inside_a_path_is_cut_short() {
        assert!(super::is_cut_in_a_path("selection", b"/a.jpg\0/b.j"));
        assert!(super::is_cut_in_a_path("current", b"/a.j"));
        assert!(super::is_cut_in_a_path(
            "select /a.jpg\0/b.jpg",
            b"/a.jpg\0/b"
        ));
        assert!(!super::is_cut_in_a_path("selection", b"/a.jpg\0/b.jpg\0"));
        assert!(!super::is_cut_in_a_path("selection", b""));
        assert!(!super::is_cut_in_a_path("next", b"x"));
    }

    /// A Glimt between binding it and listening refuses connections just as a crashed one's socket
    /// does. Risk: removing it leaves that Glimt unreachable.
    #[test]
    fn a_socket_not_answering_is_left_alone() {
        let dir = crate::support::test_support::temp_dir();
        let (quiet, answering) = (dir.join("glimt-1.sock"), dir.join("glimt-2.sock"));
        drop(std::os::unix::net::UnixListener::bind(&quiet).unwrap());
        let _listening = std::os::unix::net::UnixListener::bind(&answering).unwrap();
        // A process another test starts holds a copy of the closed socket until it runs its
        // program, so it can answer a moment longer, as in `claims_only_a_left_socket`.
        let passed_over = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            !super::is_running(Some(dir.clone()), Some("1"))
        });
        assert!(passed_over);
        assert!(super::is_running(Some(dir.clone()), Some("2")));
        assert!(quiet.exists());
    }

    /// For `open` with a path that cannot be sent: also a window that shares the name, and by its
    /// own ID. Risk: a new Glimt starts and takes the name.
    #[test]
    fn a_window_of_a_name_is_found_running_by_each_of_its_sockets() {
        let dir = crate::support::test_support::temp_dir();
        let _listening =
            std::os::unix::net::UnixListener::bind(dir.join("glimt-left.4242.sock")).unwrap();
        assert!(super::is_running(Some(dir.clone()), Some("left")));
        assert!(super::is_running(Some(dir.clone()), Some("4242")));
        assert!(super::is_running(Some(dir.clone()), None));
        assert!(!super::is_running(Some(dir.clone()), Some("right")));
    }

    /// One that a Glimt answers on is kept.
    #[test]
    fn claims_only_a_left_socket() {
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("path.sock");
        let first = super::bind_socket(&path).unwrap();
        assert!(super::bind_socket(&path).is_err_and(|e| e.is_none()));
        drop(first);
        // A process another test starts holds a copy of the socket until it runs its program, so it
        // can answer a moment longer.
        let taken = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            super::bind_socket(&path).is_ok()
        });
        assert!(taken);
        std::fs::remove_file(path.with_extension("lock")).unwrap();
    }

    /// Risk: the file the link points to is emptied or locked.
    #[test]
    fn the_socket_lock_leaves_a_planted_link_alone() {
        let dir = crate::support::test_support::temp_dir();
        let (path, target) = (dir.join("glimt.sock"), dir.join("notes.txt"));
        // A socket left by a Glimt gone, which answers no one.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        std::fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, path.with_extension("lock")).unwrap();
        assert!(super::bind_socket(&path).is_err_and(|e| e.is_some()));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    }

    /// Between the remove and this window's own bind. The window then shares the name under its own
    /// ID. A folder stands in for the other window's socket.
    #[test]
    fn a_socket_taken_while_a_left_one_is_replaced_counts_as_taken() {
        let dir = crate::support::test_support::temp_dir();
        let path = dir.join("path.sock");
        std::fs::create_dir_all(&path).unwrap();
        assert!(super::bind_where_removed(&path, Ok(())).is_err_and(|e| e.is_none()));
        std::fs::remove_dir(path).unwrap();
    }

    /// It goes into the names of logs and sockets. Risk: a crafted one with a `/`, a dot or a
    /// control character.
    #[test]
    fn an_instance_id_is_a_plain_name_part() {
        let info = "[Instance]\ninstance-id=../a/b\u{1}.c\n";
        assert_eq!(super::instance_id_from(Some(info), 7), "___a_b__c-7");
        let info = "instance-id=1234\n";
        assert_eq!(super::instance_id_from(Some(info), 7), "1234-7");
        assert_eq!(super::instance_id_from(None, 7), "7");
        let long = format!("instance-id={}", "x".repeat(300));
        assert_eq!(super::instance_id_from(Some(&long), 7).len(), 66);
    }

    /// With the remove's own error, both when the window starts and when it is renamed, and the
    /// name is shared under the process ID. A folder stands in for such a socket, as no user, root
    /// neither, can remove it as a file.
    #[test]
    fn a_left_socket_that_stays_is_told_and_the_name_is_shared() {
        let dir = crate::support::test_support::temp_dir();
        let socket = |id: &str| dir.join(super::socket_name(id));
        std::fs::create_dir_all(socket("left")).unwrap();
        assert!(super::bind_socket(&socket("left")).is_err_and(|e| e.is_some()));
        let shared = format!("left.{}", super::instance_id());
        let (id, bound) =
            super::bind_or_share("left".into(), Some("left".into()), |id| Some(socket(id)));
        assert_eq!(id, shared);
        assert!(bound.is_ok());
        drop(bound);
        std::fs::remove_file(socket(&shared)).unwrap();
        let _own = std::os::unix::net::UnixListener::bind(socket("old")).unwrap();
        let ids = ["left".to_owned(), "left.42".to_owned()];
        assert_eq!(super::move_socket(&dir, "old", &ids), Ok("left.42".into()));
        assert!(std::os::unix::net::UnixStream::connect(socket("left.42")).is_ok());
        // With no ID left to try, the remove's own error is the reason.
        let ids = ["left".to_owned()];
        let moved = super::move_socket(&dir, "left.42", &ids);
        assert!(moved.is_err_and(|why| !why.contains("runs already")));
    }

    /// As `App::path` makes it, also for a name in a subfolder and a whole path (a collection),
    /// with the path made in one buffer.
    #[test]
    fn the_selection_is_answered_with_each_path() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, _ctx) = app_on(&dir);
        let names = ["a.png", "sub/b.png", "/elsewhere/c.png"];
        app.list.set_files(names.map(Into::into).to_vec());
        app.list.select((0..3).collect());
        let (a, b) = (dir.join("a.png"), dir.join("sub/b.png"));
        let answer = format!("{}\0{}\0/elsewhere/c.png\0", a.display(), b.display());
        assert_eq!(app.remote_query("selection"), answer.into_bytes());
    }

    /// It answers every path, so the script does not take the files as selected. The selection
    /// stays as it was.
    #[test]
    fn a_select_of_a_file_the_search_hides_selects_nothing() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        app.list.select([2].into());
        app.list.set_matches(Some(vec![1, 2]));
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        let command = format!("select {}\0{}\0", a.display(), b.display());
        let answer = app.remote_select(&ctx, &command);
        assert_eq!(
            answer,
            format!("{}\0{}\0", a.display(), b.display()).into_bytes()
        );
        assert_eq!(app.list.selected(), &[2].into());
        assert!(app.notice.text().is_some());
    }

    /// Risk: the second takes the first one's place, and the first script reads no answer as every
    /// file found.
    #[test]
    fn waiting_selects_each_get_their_answer() {
        let dir = crate::support::test_support::temp_dir();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        app.remote.rx = rx;
        // A folder still being read.
        let (_reading, listing) = std::sync::mpsc::channel();
        app.folder.hold_listing(listing);
        let mut answers = Vec::new();
        for name in ["a.png", "none.png"] {
            let (reply, answer) = std::sync::mpsc::channel();
            let command = format!("select {}\0", dir.join(name).display());
            tx.send((command, Some(reply), later())).unwrap();
            answers.push(answer);
        }
        app.receive_remote(&ctx);
        app.folder.drop_listing();
        app.receive_remote(&ctx);
        let got: Vec<Vec<u8>> = answers.iter().map(|a| a.try_recv().unwrap()).collect();
        assert!(got[0].is_empty(), "a.png is there");
        assert!(String::from_utf8_lossy(&got[1]).contains("none.png"));
    }

    /// Risk: another script's `open` runs first, and the select is answered for the other folder.
    /// When more than 64 are waiting, the client is told to try again.
    #[test]
    fn commands_behind_a_waiting_select_wait_their_turn() {
        let dir = crate::support::test_support::temp_dir();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        image::RgbImage::new(4, 4)
            .save(other.join("b.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        app.remote.rx = rx;
        let (_reading, listing) = std::sync::mpsc::channel();
        app.folder.hold_listing(listing);
        let (reply, answer) = std::sync::mpsc::channel();
        let select = format!("select {}\0", dir.join("a.png").display());
        tx.send((select.clone(), Some(reply), later())).unwrap();
        // A query is answered at once, also behind a waiting select.
        let (reply, current) = std::sync::mpsc::channel();
        tx.send(("current".to_owned(), Some(reply), later()))
            .unwrap();
        tx.send((format!("open {}", other.display()), None, later()))
            .unwrap();
        // Behind a waiting open, it waits its turn, so it answers about the place opened.
        let (reply, current_after_open) = std::sync::mpsc::channel();
        tx.send(("current".to_owned(), Some(reply), later()))
            .unwrap();
        // At most 64 wait, so the last of these are dropped.
        let mut more = Vec::new();
        for _ in 0..63 {
            let (reply, answer) = std::sync::mpsc::channel();
            tx.send((select.clone(), Some(reply), later())).unwrap();
            more.push(answer);
        }
        app.receive_remote(&ctx);
        assert!(current.try_recv().is_ok(), "current answered at once");
        assert!(current_after_open.try_recv().is_err());
        assert_eq!(app.folder.dir(), *dir, "open waits behind the select");
        assert!(matches!(
            more[62].try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
        app.folder.drop_listing();
        app.receive_remote(&ctx);
        assert!(
            answer.try_recv().unwrap().is_empty(),
            "a.png found in its own folder"
        );
        // The open runs once the select is answered, and its folder is looked up in the background.
        app.receive_looked_up(&ctx, std::time::Duration::from_secs(5));
        assert_eq!(app.folder.dir(), other);
        app.receive_remote(&ctx);
        assert!(current_after_open.try_recv().is_ok());
        // Closing with selects still waiting, and one sent just before, tells each that it was not
        // done, not its paths, which read as "not in the list".
        let (reply, closing) = std::sync::mpsc::channel();
        app.remote
            .waiting_commands
            .push((select.clone(), Some(reply), later()));
        let (reply, late) = std::sync::mpsc::channel();
        tx.send((select.clone(), Some(reply), later())).unwrap();
        app.answer_waiting_selects();
        for answer in [closing, late] {
            let why = super::not_done_reason(&answer.try_recv().unwrap());
            assert_eq!(why.as_deref(), Some("this Glimt is closing"));
        }
    }

    /// With `--wait`: once the marks file read again has come back and its files are selected.
    #[cfg(feature = "marks")]
    #[test]
    fn select_mark_with_wait_answers_after_the_marks_read_again() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("marks");
        crate::metadata::marks::TEST_FILE.with(|f| *f.borrow_mut() = Some(file.clone()));
        let (mut app, ctx) = app_on(&dir);
        // Another window marks b.jpg after this one read the marks.
        std::fs::write(&file, format!("1\t0\t{}\n", dir.join("b.jpg").display())).unwrap();
        app.list
            .set_files(["a.jpg", "b.jpg"].iter().map(Into::into).collect());
        let (reply, answer) = std::sync::mpsc::channel();
        let command = "wait run SelectMark1".to_owned();
        app.remote.tx.send((command, Some(reply), later())).unwrap();
        app.receive_remote(&ctx);
        // The read has sent its answer and no longer counts as writing, but the window has not
        // taken it yet.
        crate::files::file_io::wait_for_queued_writes();
        app.answer_awaited_outcomes(&ctx, false);
        assert!(
            answer.try_recv().is_err(),
            "answered before the marks were read again"
        );
        app.receive_remote(&ctx);
        assert_eq!(app.list.selected(), &[1].into());
        let start = std::time::Instant::now();
        let got = loop {
            if let Ok(got) = answer.try_recv() {
                break got;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.receive_remote(&ctx);
        };
        assert_eq!(got, super::OUTCOME_DONE.as_bytes());
        crate::metadata::marks::TEST_FILE.with(|f| *f.borrow_mut() = None);
    }

    fn later() -> std::time::Instant {
        std::time::Instant::now() + super::OUTCOME_WAIT
    }

    /// It waits here behind a look-up that has not answered. It is answered "not done", so a script
    /// that tries again does it once. A command that the window takes only after its time is not
    /// done either. A select is answered so too, not with its paths.
    #[test]
    fn a_command_is_not_done_after_its_clients_time_runs_out() {
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.png", "b.png", "c.png"].map(Into::into).to_vec());
        let unanswered_look_up = app.folder.hold_look_up();
        let soon = std::time::Instant::now() + std::time::Duration::from_millis(50);
        let (reply, answer) = std::sync::mpsc::channel();
        app.remote
            .tx
            .send(("next".to_owned(), Some(reply), soon))
            .unwrap();
        let (reply, selected) = std::sync::mpsc::channel();
        let select = format!("select {}\0", dir.join("b.png").display());
        app.remote.tx.send((select, Some(reply), soon)).unwrap();
        app.receive_remote(&ctx);
        assert!(answer.try_recv().is_err(), "next waits for the look-up");
        assert!(selected.try_recv().is_err(), "select waits for the look-up");
        std::thread::sleep(std::time::Duration::from_millis(100));
        app.receive_remote(&ctx);
        for answer in [answer, selected] {
            let why = super::not_done_reason(&answer.try_recv().unwrap());
            assert_eq!(why.as_deref(), Some(super::TIME_RAN_OUT));
        }
        let (reply, late) = std::sync::mpsc::channel();
        let now = std::time::Instant::now();
        app.remote
            .tx
            .send(("next".to_owned(), Some(reply), now))
            .unwrap();
        drop(unanswered_look_up);
        for _ in 0..3 {
            app.receive_remote(&ctx);
        }
        let why = super::not_done_reason(&late.try_recv().unwrap());
        assert_eq!(why.as_deref(), Some(super::TIME_RAN_OUT));
        assert_eq!(app.list.shown(), 0, "a next was done after its time");
    }

    /// At least a second before, so that the answer "not done" reaches the client.
    #[test]
    fn the_window_gives_up_a_command_before_its_client_does() {
        let read_started = std::time::Instant::now();
        for line in ["next", "select /a.png\0", "wait run Delete"] {
            let deadline = super::time_to_do(read_started, super::client_waits(line, super::WAIT));
            let client_gives_up = read_started + super::client_limit(line);
            assert!(
                deadline + std::time::Duration::from_secs(1) <= client_gives_up,
                "{line}"
            );
        }
    }

    /// It is part of the file's name. A "\r" before the line break of any other command, or after
    /// the NUL of a select's last file, is taken off, and the client refuses to send a path with
    /// one, as an older window takes it off.
    #[test]
    fn a_carriage_return_at_the_end_of_a_path_is_kept() {
        let read = |text: &str| {
            let mut reader = std::io::Cursor::new(text.as_bytes().to_vec());
            super::read_command(&mut reader).unwrap().unwrap()
        };
        assert_eq!(read("open /pics/Trip\r\n"), "open /pics/Trip\r");
        assert_eq!(read("wait open /pics/Trip\r\n"), "wait open /pics/Trip\r");
        assert_eq!(read("select /a.jpg\0/b.jpg\r\n"), "select /a.jpg\0/b.jpg\r");
        assert_eq!(read("info /b.jpg\r\n"), "info /b.jpg\r");
        assert_eq!(read("select /a.jpg\0\r\n"), "select /a.jpg\0");
        assert_eq!(read("next\r\n"), "next");
        assert_eq!(read("info\r\n"), "info");
        assert!(super::can_be_sent("/pics/Trip"));
        assert!(!super::can_be_sent("/pics/Trip\r"));
        assert!(!super::can_be_sent("/pics/a\nquit"));
    }

    /// Any other build answers it as a command it does not know.
    #[test]
    fn only_the_release_tests_build_knows_where() {
        assert_eq!(super::is_query("where Next"), cfg!(feature = "test-hooks"));
        #[cfg(not(feature = "test-hooks"))]
        {
            let dir = crate::support::test_support::temp_dir();
            let (mut app, ctx) = app_on(&dir);
            app.list.set_files(["a.png"].map(Into::into).to_vec());
            let (reply, answer) = std::sync::mpsc::channel();
            app.handle_remote(&ctx, "where Next", Some(reply));
            let why = super::not_done_reason(&answer.try_recv().unwrap());
            assert!(why.is_some_and(|w| w.contains("where Next")));
        }
    }

    /// With a place of its own.
    fn serve_alone(
        stream: super::UnixStream,
        tx: &std::sync::mpsc::Sender<super::Sent>,
        ctx: &eframe::egui::Context,
    ) {
        let place = super::ClientPlace {
            free: std::sync::mpsc::channel().0,
            accepted: std::time::Instant::now(),
        };
        super::serve(stream, place, tx, ctx, super::WAIT, &super::WAITING_PLACES);
    }

    /// Without `ui`, as a hidden window's `logic` does, until `done` holds, for at most five
    /// seconds. Returns whether it held.
    fn receive_remote_until(
        app: &mut crate::App,
        ctx: &eframe::egui::Context,
        mut done: impl FnMut(&mut crate::App) -> bool,
    ) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(5) {
            app.receive_remote(ctx);
            if done(app) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    /// Also in a window that runs no `ui`. `current` names the file opened, and `run ParentFolder`
    /// goes up from its folder.
    #[test]
    fn commands_after_an_open_act_on_the_place_it_opens() {
        let dir = crate::support::test_support::temp_dir();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        image::RgbImage::new(4, 4)
            .save(other.join("b.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        app.remote.rx = rx;
        let b = other.join("b.png");
        let (reply, current) = std::sync::mpsc::channel();
        tx.send((format!("open {}", b.display()), None, later()))
            .unwrap();
        tx.send(("current".to_owned(), Some(reply), later()))
            .unwrap();
        tx.send(("run ParentFolder".to_owned(), None, later()))
            .unwrap();
        let mut answer = None;
        assert!(receive_remote_until(&mut app, &ctx, |_| {
            answer = current.try_recv().ok();
            answer.is_some()
        }));
        assert_eq!(answer.unwrap(), format!("{}\0", b.display()).into_bytes());
        assert!(
            receive_remote_until(&mut app, &ctx, |app| app.folder.dir() == *dir),
            "Up from {}, not from {}",
            other.display(),
            dir.display()
        );
    }

    /// With subfolders, in random order.
    #[test]
    fn a_slideshow_after_an_open_runs_on_the_folder_opened() {
        let dir = crate::support::test_support::temp_dir();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("a.png")).unwrap();
        image::RgbImage::new(4, 4)
            .save(other.join("b.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.config.slideshow_subfolders = true;
        app.config.slideshow_random = true;
        let (tx, rx) = std::sync::mpsc::channel();
        app.remote.rx = rx;
        tx.send((format!("open {}", other.display()), None, later()))
            .unwrap();
        tx.send(("slideshow on".to_owned(), None, later())).unwrap();
        let shown = receive_remote_until(&mut app, &ctx, |app| app.slideshow.is_running());
        assert!(shown && app.folder.dir() == other);
        assert!(app.config.slideshow_random);
    }

    /// Also while a command waits for the look-up.
    #[test]
    fn quit_does_not_wait_for_a_look_up() {
        use eframe::egui::{RawInput, ViewportCommand, ViewportId};
        let dir = crate::support::test_support::temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        app.remote.rx = rx;
        let _held = app.folder.hold_look_up();
        tx.send(("next".to_owned(), None, later())).unwrap();
        tx.send(("quit".to_owned(), None, later())).unwrap();
        let out = ctx.run_logic(&RawInput::default(), |ctx| app.receive_remote(ctx));
        let commands = out.viewport_commands.get(&ViewportId::ROOT);
        assert!(commands.is_some_and(|c| c.contains(&ViewportCommand::Close)));
        assert_eq!(app.remote.waiting_commands.len(), 1, "next still waits");
    }

    /// So a script can leave a share that stopped answering. The waiting command is told it was not
    /// done, and a later one acts on the place opened.
    #[test]
    fn an_open_replaces_a_look_up_that_never_answers() {
        let dir = crate::support::test_support::temp_dir();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        image::RgbImage::new(4, 4)
            .save(other.join("b.png"))
            .unwrap();
        let (mut app, ctx) = app_on(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        app.remote.rx = rx;
        let _held = app.folder.hold_look_up();
        let (reply, parked) = std::sync::mpsc::channel();
        tx.send(("current".to_owned(), Some(reply), later()))
            .unwrap();
        app.receive_remote(&ctx);
        assert_eq!(app.remote.waiting_commands.len(), 1, "current waits");
        let b = other.join("b.png");
        let (reply, opened) = std::sync::mpsc::channel();
        tx.send((format!("open {}", b.display()), Some(reply), later()))
            .unwrap();
        let (reply, current) = std::sync::mpsc::channel();
        tx.send(("current".to_owned(), Some(reply), later()))
            .unwrap();
        let mut answer = None;
        assert!(receive_remote_until(&mut app, &ctx, |_| {
            answer = current.try_recv().ok();
            answer.is_some()
        }));
        assert_eq!(answer.unwrap(), format!("{}\0", b.display()).into_bytes());
        let not_done = super::not_done_reason(&parked.try_recv().unwrap());
        assert_eq!(
            not_done.as_deref(),
            Some("the place is no longer being opened")
        );
        assert_eq!(opened.try_recv().unwrap(), b"");
    }

    /// One pair to a line.
    fn info_lines(answer: &str) -> Vec<(String, String)> {
        (answer.lines().filter(|line| !line.is_empty()))
            .map(|line| line.split_once('\t').unwrap())
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    }

    /// Every key in its order, a ";" in a keyword as "\;", and a backslash, line break or tab in a
    /// value as "\\", "\n" or "\t". The values that change with each run (the path, the size and
    /// the time) are read from the file.
    #[test]
    fn info_prints_a_known_file_in_its_frozen_form() {
        use crate::metadata::xmp;
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("a.png");
        let exif = crate::support::test_support::CANON_EXIF;
        crate::support::test_support::png_with_raw_profile(
            &file,
            "zTXt",
            "Raw profile type exif",
            exif,
        );
        let added = vec!["beach".to_owned(), "a;b".to_owned()];
        let keywords = xmp::KeywordChange {
            added,
            removed: Vec::new(),
        };
        let comment = "line one\nline\ttwo".to_owned();
        xmp::write_changed(&file, Some(keywords), Some(comment)).unwrap();
        let alt_text = xmp::AltTextChange {
            text: Some("A red \\ square".into()),
            extended_description: None,
        };
        xmp::write_alt_text(&file, &alt_text).unwrap();
        let meta = std::fs::metadata(&file).unwrap();
        let modified = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH);
        let modified = crate::support::format::utc_time(modified.unwrap().as_secs() as i64);
        let expected = format!(
            "path\t{}\nfile_size\t{}\nmodified\t{modified}\nwidth\t8\nheight\t4\nformat\tpng\n\
             orientation\t6\nstars\t3\nmarks\t1,4\nkeywords\tbeach; a\\;b\n\
             comment\tline one\\nline\\ttwo\nalt_text\tA red \\\\ square\nextended_description\t\n\
             exif.camera\tCanon\nexif.lens\t\nexif.taken\t2020:01:02 03:04:05\n\
             exif.exposure\t\nexif.aperture\t\nexif.iso\t\nexif.focal_length\t\n\
             exif.exposure_bias\t\nexif.flash\t\nexif.gps\t\n",
            file.display(),
            meta.len()
        );
        let record = super::info_record(&file, Some((0b1001, 3)));
        assert_eq!(String::from_utf8(record).unwrap(), expected);
        // Without marks built in, the stars and marks are empty, and the keys stay.
        let without_marks = String::from_utf8(super::info_record(&file, None)).unwrap();
        assert!(
            without_marks.contains("\nstars\t\nmarks\t\n"),
            "{without_marks}"
        );
    }

    /// And a path that is no file.
    #[test]
    fn info_of_a_file_without_metadata_has_every_key_empty() {
        let dir = crate::support::test_support::temp_dir();
        let file = dir.join("bare.png");
        let mut png = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut png);
        image::RgbImage::new(4, 2)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&file, &png).unwrap();
        let record = super::info_record(&file, Some((0, 0)));
        let lines = info_lines(&String::from_utf8(record).unwrap());
        let keys = super::info_keys();
        assert_eq!(lines.iter().map(|l| l.0.clone()).collect::<Vec<_>>(), keys);
        let filled: Vec<(&str, &str)> = (lines.iter())
            .filter(|l| !l.1.is_empty() && !["path", "file_size", "modified"].contains(&&*l.0))
            .map(|l| (l.0.as_str(), l.1.as_str()))
            .collect();
        let expected = [
            ("width", "4"),
            ("height", "2"),
            ("format", "png"),
            ("stars", "0"),
        ];
        assert_eq!(filled, expected);
        let record = super::info_record(&dir.join("no.png"), Some((1, 2)));
        let missing = info_lines(&String::from_utf8(record).unwrap());
        assert_eq!(
            missing.iter().map(|l| l.0.clone()).collect::<Vec<_>>(),
            keys
        );
        assert!(
            missing.iter().skip(1).all(|l| l.1.is_empty()),
            "{missing:?}"
        );
    }

    /// A backslash, tab and line breaks, and a ";" in a keyword. A path that is not UTF-8 keeps its
    /// bytes.
    #[test]
    fn info_escapes_what_a_script_can_undo() {
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(
            super::escaped(b"a\\b\tc\nd\re;f", b""),
            b"a\\\\b\\tc\\nd\\re;f"
        );
        assert_eq!(super::escaped(b"a;b\\", b";"), b"a\\;b\\\\");
        let path = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/no/\xff\tx\\.png"));
        let record = super::info_record(path, None);
        assert!(record.starts_with(b"path\t/no/\xff\\tx\\\\.png\nfile_size\t\n"));
    }

    /// So the client's time limit holds for each file. The client counts the records it got, and an
    /// answer cut short is not done.
    #[test]
    fn info_is_sent_a_record_at_a_time() {
        use std::io::{Read, Write};
        let (mut client, window) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = eframe::egui::Context::default();
        crate::support::threads::spawn_in_a_test(move || serve_alone(window, &tx, &ctx));
        writeln!(client, "info /a.png\0/b.png").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let (command, reply, _) = rx.recv().unwrap();
        let reply = reply.unwrap();
        reply.send(b"path\t/a.png\n\n".to_vec()).unwrap();
        let mut first = [0; 13];
        client.read_exact(&mut first).unwrap();
        assert_eq!(super::info_records_missing(&command, &first), 1);
        reply.send(b"path\t/b.png\n\n".to_vec()).unwrap();
        drop(reply);
        let mut rest = Vec::new();
        client.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"path\t/b.png\n\n");
        assert_eq!(
            super::info_records_missing(&command, &[&first[..], &rest].concat()),
            0
        );
        assert_eq!(super::info_records_missing("info", b""), 1);
        assert_eq!(super::info_records_missing("next", b""), 0);
    }

    /// About the image shown, about files named (listed or not) with a blank line between them, and
    /// "not done" when no image is shown.
    #[test]
    fn info_is_answered_through_the_socket() {
        use std::io::{Read, Write};
        let dir = crate::support::test_support::temp_dir();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let mut png = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut png);
        image::RgbImage::new(4, 2)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(dir.join("a.png"), &png).unwrap();
        std::fs::write(other.join("b.png"), &png).unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.list.set_files(vec!["a.png".into()]);
        let shown = app.path(0);
        #[cfg(feature = "marks")]
        app.marks.rate(
            &crate::support::test_support::unlisted(std::slice::from_ref(&shown)),
            2,
        );
        let (mut client, window) = std::os::unix::net::UnixStream::pair().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let window_ctx = ctx.clone();
        crate::support::threads::spawn_in_a_test(move || serve_alone(window, &tx, &window_ctx));
        let named = format!("{}\0{}", shown.display(), other.join("b.png").display());
        writeln!(client, "info").unwrap();
        writeln!(client, "info {named}").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        for _ in 0..2 {
            let (line, reply, _) = rx.recv().unwrap();
            app.handle_remote(&ctx, &line, reply);
        }
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        let got = String::from_utf8(got).unwrap();
        let records: Vec<&str> = got.split_terminator("\n\n").collect();
        assert_eq!(records.len(), 3, "{got}");
        let value = |record: &str, key: &str| {
            let lines = info_lines(record);
            lines.into_iter().find(|l| l.0 == key).map(|l| l.1)
        };
        let stars = if cfg!(feature = "marks") { "2" } else { "" };
        for record in &records[..2] {
            assert_eq!(value(record, "path"), Some(shown.display().to_string()));
            assert_eq!(value(record, "stars").as_deref(), Some(stars));
            assert_eq!(value(record, "width").as_deref(), Some("4"));
        }
        let unlisted = other.join("b.png").display().to_string();
        assert_eq!(value(records[2], "path"), Some(unlisted));
        assert_eq!(super::not_done_reason(got.as_bytes()), None);
        // With no image shown, `info` alone is not done, and is told so.
        app.list.set_files(Vec::new());
        let (reply, answer) = std::sync::mpsc::channel();
        app.handle_remote(&ctx, "info", Some(reply));
        let answer = answer
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(super::not_done_reason(&answer).is_some(), "{answer:?}");
        let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(super::is_known_command(&words("info")));
        assert!(super::is_known_command(&words("info /a.jpg /b.jpg")));
    }

    /// In an entry of its own (the line after .TP) before its KEYS, whose EXAMPLES have entries
    /// too. `where` is left out, as only the release tests' build has it.
    #[test]
    fn man_page_names_every_option_and_command() {
        let page = include_str!("../../docs/glimt.1").replace("\\-", "-");
        let lines: Vec<&str> = page.split(".SH KEYS").next().unwrap().lines().collect();
        let entries: std::collections::HashSet<&str> = (lines.windows(2))
            .filter(|w| w[0] == ".TP")
            .flat_map(|w| w[1].split([' ', '"', ',']))
            .collect();
        let options = (crate::cli::START_OPTIONS.iter())
            .flat_map(|(o, _)| o.split([' ', ',']))
            .filter(|w| w.starts_with('-'));
        let commands = (super::COMMANDS.iter())
            .filter_map(|(c, _)| c.split(' ').next())
            .filter(|&c| c != "where");
        let missing: Vec<&str> = options
            .chain(commands)
            .filter(|w| !entries.contains(w))
            .collect();
        assert!(missing.is_empty(), "docs/glimt.1 lacks {missing:?}");
    }

    /// With each of its choices and with and without an optional argument. `name` is sent only
    /// without one, as a name would start to listen on a socket. Where a command's effect is cheap
    /// to see, the test checks it too.
    #[test]
    fn the_window_takes_every_listed_command() {
        let dir = crate::support::test_support::temp_dir();
        std::fs::write(dir.join("a.png"), b"").unwrap();
        std::fs::write(dir.join("b.png"), b"").unwrap();
        let (mut app, ctx) = app_on(&dir);
        let file = dir.join("a.png").display().to_string();
        for (usage, _) in super::COMMANDS {
            let mut parts = usage.split(' ');
            let word = parts.next().unwrap();
            let sent: Vec<String> = match parts.next() {
                None => vec![word.to_owned()],
                Some(argument) if argument.starts_with('[') && !argument.contains('|') => {
                    let given = match argument {
                        "[NAME]" => None,
                        "[TEXT…]" => Some("Holiday".to_owned()),
                        _ => Some(file.clone()),
                    };
                    let with = given.map(|given| format!("{word} {given}"));
                    std::iter::once(word.to_owned()).chain(with).collect()
                }
                Some(choices) if choices.contains('|') => {
                    let each = choices.trim_matches(['[', ']']).split('|');
                    let alone = choices.starts_with('[').then(|| word.to_owned());
                    alone
                        .into_iter()
                        .chain(each.map(|c| format!("{word} {c}")))
                        .collect()
                }
                Some("ACTION") => vec![format!("{word} Next")],
                Some(_) => vec![format!("{word} {file}")],
            };
            for command in sent {
                let shown_before = app.list.shown();
                let (reply, answer) = std::sync::mpsc::channel();
                app.handle_remote(&ctx, &command, Some(reply));
                // A name is taken in the background, and answered when the window takes it.
                let answer = (0..1000)
                    .find_map(|_| {
                        app.poll_background(&ctx);
                        let wait = std::time::Duration::from_millis(10);
                        answer.recv_timeout(wait).ok()
                    })
                    .unwrap();
                let answer = String::from_utf8_lossy(&answer);
                assert!(!answer.contains("does not know"), "{command}: {answer}");
                match command.as_str() {
                    "current" | "selection" | "info" => assert!(!answer.is_empty(), "{command}"),
                    "next" => assert_ne!(app.list.shown(), shown_before, "{command}"),
                    "run Next" => assert!(answer.is_empty(), "{command}: {answer}"),
                    "title Holiday" => assert_eq!(app.title_text(), "Holiday"),
                    _ => {}
                }
            }
        }
    }
}
