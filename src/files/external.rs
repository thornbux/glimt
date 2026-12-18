//! External programs: ffmpeg for HEIC, AVIF and video frames, gio for mounting and for the
//! programs that open a file, and xdg-open. Inside a Flatpak they run on the host (`command`).
//! `output_of` reads a program's output with a limit of time and size, also for added
//! formats, and `stoppable_command` starts a program that can be stopped with everything it
//! started.

#[cfg(any(feature = "video", feature = "heic", feature = "avif"))]
use crate::images::decode::{DecodeError, DecodeFailure};
use crate::model::listing::{AVIF_EXTS, HEIC_EXTS, has_ext};
use crate::support::format::ShownText;
use crate::support::format::escaped_name;
use crate::support::threads::lock_even_if_poisoned;
use crate::support::threads::{self, Busy, Unwaited};
use std::path::{Path, PathBuf};

/// ffmpeg's input options for files that come from anywhere. They allow only local files (no
/// network), and only the formats of photos and videos that Glimt lists. ffmpeg tells the
/// format by the content, so a "video.mp4" that is a playlist (HLS, concat) would otherwise
/// open the files or URLs it names, for a preview made without the file even being opened.
#[cfg(any(feature = "video", feature = "heic", feature = "avif"))]
const FILES_ONLY: [&str; 4] = [
    "-protocol_whitelist",
    "file",
    "-format_whitelist",
    // HEIC, AVIF, MP4, MOV and 3GP, then MKV and WebM, AVI, MPEG, TS, MTS and M2TS, WMV, FLV.
    "mov,matroska,avi,mpeg,mpegts,asf,flv",
];

/// How long a program may take over one file. A crafted file, or a share that stops answering,
/// can keep it busy for good, and the decoder thread with it.
pub const PROGRAM_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The line `output_of` adds to a program's errors when the time limit ended it, and the cause
/// of a decode whose program did not end in time.
pub(crate) const TIMED_OUT: &str = "did not end in time";

/// Ends the process group of `pid` once it has gone `limit` without progress, unless it is
/// dropped first because the program ended. It is for a program fed on its input or read line
/// by line (gio mount, lp), which `output_of` cannot run. `feed` tells it of progress (a page
/// taken), so a long print is not ended while the printer takes it. After the wait, `gave_up`
/// tells whether it was the watchdog that ended the program.
pub struct Watchdog {
    state: std::sync::Arc<WatchdogState>,
}

/// Whether the work a program does is still wanted, asked by its `Watchdog` every 100 ms, which
/// stops the program as soon as it is not, also before it writes anything (a part of a JPEG the
/// view left, #388).
pub type StillWanted = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

impl Watchdog {
    pub fn new(pid: u32, limit: std::time::Duration) -> Watchdog {
        Watchdog::stopping_when_unwanted(pid, limit, None)
    }

    /// The watchdog of `new`, which also ends the process group of `pid` as soon as `wanted`
    /// says its work is no longer wanted. That is no giving up (`gave_up`): the program failed.
    pub fn stopping_when_unwanted(
        pid: u32,
        limit: std::time::Duration,
        wanted: Option<StillWanted>,
    ) -> Watchdog {
        use std::sync::atomic::Ordering::Relaxed;
        let state = std::sync::Arc::new(WatchdogState {
            ended: false.into(),
            gave_up: false.into(),
            is_paused: false.into(),
            fed: std::time::Instant::now().into(),
        });
        let watchdog_state = state.clone();
        threads::spawn(Busy::NoPointer(Unwaited::CallerWaits), move || {
            let step = limit.min(std::time::Duration::from_millis(100));
            loop {
                std::thread::sleep(step);
                if watchdog_state.ended.load(Relaxed) {
                    return;
                }
                if wanted.as_ref().is_some_and(|wanted| !wanted()) {
                    stop_group(-(pid as i32), || watchdog_state.ended.load(Relaxed));
                    return;
                }
                // The pause is read under the lock that `paused_while` sets it under, so the
                // watchdog never gives up just as a pause begins.
                let fed = lock_even_if_poisoned(&watchdog_state.fed);
                let is_due = !watchdog_state.is_paused.load(Relaxed) && fed.elapsed() >= limit;
                drop(fed);
                if is_due {
                    watchdog_state.gave_up.store(true, Relaxed);
                    stop_group(-(pid as i32), || watchdog_state.ended.load(Relaxed));
                    return;
                }
            }
        });
        Watchdog { state }
    }

    /// Tells the watchdog that the program made progress, so its `limit` starts again.
    pub fn feed(&self) {
        *lock_even_if_poisoned(&self.state.fed) = std::time::Instant::now();
    }

    /// Runs `work` with the watchdog held, and gives the program the time `work` took on top
    /// of its `limit`, because the program waits for Glimt meanwhile, not Glimt for it: its
    /// output waits to be read while a decode waits for room in the budget.
    pub fn paused_while<T>(&self, work: impl FnOnce() -> T) -> T {
        use std::sync::atomic::Ordering::Relaxed;
        let fed = lock_even_if_poisoned(&self.state.fed);
        self.state.is_paused.store(true, Relaxed);
        drop(fed);
        let started = std::time::Instant::now();
        let result = work();
        let mut fed = lock_even_if_poisoned(&self.state.fed);
        *fed += started.elapsed();
        self.state.is_paused.store(false, Relaxed);
        drop(fed);
        result
    }

    pub fn gave_up(&self) -> bool {
        self.state
            .gave_up
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        (self.state.ended).store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

struct WatchdogState {
    ended: std::sync::atomic::AtomicBool,
    gave_up: std::sync::atomic::AtomicBool,
    /// Whether the program waits for Glimt (`Watchdog::paused_while`), when its time is not
    /// counted.
    is_paused: std::sync::atomic::AtomicBool,
    fed: std::sync::Mutex<std::time::Instant>,
}

/// How a program that `counted_output_of` ran ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ended {
    /// It ended well.
    Well,
    /// It failed, or it was stopped for its output (too much, or refused by the count).
    Failed,
    /// Its time limit ended it (`Watchdog::gave_up`). A busy computer or a share that woke
    /// slowly can cause that too, not only the file it read.
    TimedOut,
}

/// A mounted share's local path. `Err(None)` means a login is needed, and `Err(Some)` says why
/// the mount failed.
pub type Mounted = Result<PathBuf, Option<ShownText>>;

/// User name, domain and password for a network share.
#[derive(Clone, Default)]
pub struct Login {
    pub uri: String,
    pub user: String,
    pub domain: String,
    pub password: String,
}

/// Whether `path` is HEIC or AVIF. Both are HEIF files and are decoded the same way.
pub fn is_heif(path: &Path) -> bool {
    has_ext(path, HEIC_EXTS) || has_ext(path, AVIF_EXTS)
}

/// A frame `at` seconds in, decoded by the `ffmpeg` program, no larger than `max` if it is
/// given.
#[cfg(any(feature = "video", feature = "heic", feature = "avif"))]
pub fn ffmpeg_frame(
    path: &Path,
    at: &str,
    max: Option<[u32; 2]>,
) -> Result<image::DynamicImage, DecodeError> {
    match ffmpeg_scale_filter(max) {
        Some(scale) => ffmpeg_ppm(path, &["-ss", at], &["-vf", &scale], max),
        None => ffmpeg_ppm(path, &["-ss", at], &[], max),
    }
}

/// Returns an ffmpeg filter that shrinks to fit `max`, keeping the shape, and never enlarges. A
/// thumbnail of a 48 MP phone photo or an 8K video frame needs no 150 MB picture first. Both
/// sides are worked out here, each cut down to whole pixels and never below 1, so that no frame
/// asks swscale for a side of 0, which it refuses. A side of 0 in the box, such as that of an
/// image area with no width yet, is taken as 1. ffmpeg's own `force_original_aspect_ratio`
/// rounded the short side of a frame more than twice as wide as a box of 1 to 0, and the decode
/// failed and stayed failed in the list. It did so too for a 10000×10 strip in any box below
/// 500, where ffmpeg 7.1 then went on with the frame's own height, so the strip's thumbnail was
/// 128×10 and not 128×1.
#[cfg(any(feature = "video", feature = "heic", feature = "avif", test))]
fn ffmpeg_scale_filter(max: Option<[u32; 2]>) -> Option<String> {
    let [w, h] = max?.map(|side| side.max(1));
    let fit = format!("min(1,min({w}/iw,{h}/ih))");
    Some(format!(
        "scale='max(1,trunc(iw*{fit}))':'max(1,trunc(ih*{fit}))'"
    ))
}

/// A HEIC or AVIF photo, no larger than `max` if it is given, and then its real size, upright,
/// from the probe. Phones store it as a grid of tiles, which ffmpeg reads as separate streams
/// with their places in a "Tile Grid" group. The tiles are put together with xstack, cut to the
/// image size and turned by the stored rotation.
#[cfg(any(feature = "heic", feature = "avif"))]
pub fn decode_heif(
    path: &Path,
    max: Option<[u32; 2]>,
) -> Result<(image::DynamicImage, Option<[usize; 2]>), DecodeError> {
    let mut child = stoppable_command("ffprobe")
        .args(["-v", "error", "-show_stream_groups", "-of", "compact"])
        .args(FILES_ONLY)
        .arg(path)
        .spawn()
        .map_err(|e| {
            let cause = crate::tf!("HEIC and AVIF need ffprobe (ffmpeg): {e}", e);
            DecodeError::with_reason_of(&e, cause)
        })?;
    let (probe, _, _) = output_of(&mut child, 1 << 20, PROGRAM_TIME_LIMIT);
    let probe = probe.unwrap_or_default();
    let probe = String::from_utf8_lossy(&probe);
    match heif_filter(&probe) {
        Some(filter) => {
            let filter = match ffmpeg_scale_filter(max) {
                Some(scale) => filter.replace("[out]", &format!(",{scale}[out]")),
                None => filter,
            };
            let args = ["-filter_complex", &filter, "-map", "[out]"];
            let img = ffmpeg_ppm(path, &[], &args, max)?;
            Ok((img, max.and_then(|_| heif_size(&probe))))
        }
        None => Ok((
            ffmpeg_frame(path, "0", max)?,
            max.and_then(|_| probe_size(path)),
        )),
    }
}

/// The size of a tiled HEIF, upright, from its "Tile Grid" line's width, height and rotation.
#[cfg(any(feature = "heic", feature = "avif", test))]
fn heif_size(probe: &str) -> Option<[usize; 2]> {
    let grid = probe.lines().find(|l| l.contains("type=Tile Grid"))?;
    let value = |key: &str| {
        (grid.split('|').filter_map(|f| f.split_once('=')))
            .find(|f| f.0.ends_with(key))
            .and_then(|f| f.1.parse::<i64>().ok())
    };
    upright_size(
        value("tile_grid:width")?,
        value("tile_grid:height")?,
        value("rotation"),
    )
}

/// The size of the picture in `path`, upright, asked of ffprobe. It is for a frame decoded no
/// larger than the view, which still shows and zooms it at its real size.
#[cfg(any(feature = "video", feature = "heic", feature = "avif"))]
pub fn probe_size(path: &Path) -> Option<[usize; 2]> {
    let mut child = stoppable_command("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .arg("stream=width,height:stream_side_data=rotation")
        .args(["-of", "default=nw=1"])
        .args(FILES_ONLY)
        .arg(path)
        .spawn()
        .ok()?;
    let (out, _, _) = output_of(&mut child, 1 << 16, PROGRAM_TIME_LIMIT);
    size_in(&String::from_utf8_lossy(&out?))
}

/// The size, upright, from the width=, height= and rotation= lines of ffprobe's default output.
#[cfg(any(feature = "video", feature = "heic", feature = "avif", test))]
fn size_in(text: &str) -> Option<[usize; 2]> {
    let value = |key: &str| {
        (text
            .lines()
            .find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('=')))
        .and_then(|v| v.trim().parse::<i64>().ok())
    };
    upright_size(value("width")?, value("height")?, value("rotation"))
}

/// `w` × `h` as shown. They are swapped for a quarter turn, and there is none for a size that
/// is no size.
#[cfg(any(feature = "video", feature = "heic", feature = "avif", test))]
fn upright_size(w: i64, h: i64, rotation: Option<i64>) -> Option<[usize; 2]> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    match rotation.unwrap_or(0).rem_euclid(360) {
        90 | 270 => Some([h, w]),
        _ => Some([w, h]),
    }
}

/// Whether ffmpeg decodes `path` (HEIC, AVIF, a video), to the box and with its size probed.
pub fn ffmpeg_decodes(path: &Path) -> bool {
    is_video(path) || is_heif(path)
}

/// The ffmpeg filter that puts together the tiles of the "Tile Grid" in ffprobe's compact
/// output. Returns `None` for an image that is not split into tiles.
#[cfg(any(feature = "heic", feature = "avif", test))]
pub fn heif_filter(probe: &str) -> Option<String> {
    let grid = probe.lines().find(|l| l.contains("type=Tile Grid"))?;
    // Only numbers are taken, because the values go into ffmpeg's filter text, where other
    // text could add filters.
    let fields: Vec<(&str, &str)> = (grid.split('|'))
        .filter_map(|f| f.split_once('='))
        .filter(|f| f.1.parse::<i64>().is_ok())
        .collect();
    let get = |key: &str| {
        fields
            .iter()
            .find(|f| f.0.ends_with(key))
            .map_or("0", |f| f.1)
    };
    let (mut inputs, mut layout) = (String::new(), Vec::<String>::new());
    for (key, value) in &fields {
        if key.ends_with(":stream_index") {
            inputs += &format!("[0:{value}]");
        } else if key.ends_with(":tile_horizontal_offset") {
            layout.push(value.to_string());
        } else if key.ends_with(":tile_vertical_offset")
            && let Some(x) = layout.last_mut()
        {
            *x += &format!("_{value}");
        }
    }
    if layout.len() < 2 {
        return None;
    }
    let turn = match get("rotation") {
        "-90" | "270" => ",transpose=clock",
        "90" | "-270" => ",transpose=cclock",
        "180" | "-180" => ",hflip,vflip",
        _ => "",
    };
    Some(format!(
        "{inputs}xstack=inputs={}:layout={},crop={}:{}:{}:{}{turn}[out]",
        layout.len(),
        layout.join("|"),
        get("tile_grid:width"),
        get("tile_grid:height"),
        get("tile_grid:horizontal_offset"),
        get("tile_grid:vertical_offset"),
    ))
}

/// Returns `program`'s output on `args`, at most `max` bytes, within `PROGRAM_TIME_LIMIT`. Returns
/// `None` when it could not run, failed, gave too much or did not end in time. It is for a question
/// whose answer is all there is (gio info, lpstat, gdbus).
pub fn short_output_of<S: AsRef<std::ffi::OsStr>>(
    program: &str,
    args: &[S],
    max: u64,
) -> Option<String> {
    let mut command = stoppable_command(program);
    command.args(args);
    let out = run_limited(command, max, PROGRAM_TIME_LIMIT).ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Runs `command` (from `stoppable_command`) to its end within `limit`, with at most `max`
/// bytes of output. Returns its output, or why not (its last error line, or what stopped it).
/// This is the one way Glimt runs a program for what it says or does and waits for it. Clippy
/// refuses `.output()` and `.status()`, because they wait for good.
pub fn run_limited(
    mut command: std::process::Command,
    max: u64,
    limit: std::time::Duration,
) -> Result<Vec<u8>, ShownText> {
    let program = escaped_name(command.get_program());
    let mut child = command
        .spawn()
        .map_err(|e| crate::untranslated!("{program}: {e}", program, e))?;
    let (out, err, ok) = output_of(&mut child, max, limit);
    let out = out.ok_or_else(|| crate::tf!("{program}: too much output", program))?;
    match ok {
        true => Ok(out),
        false => Err(last_line(
            &err,
            crate::tf!("{program} failed or did not end in time", program),
        )),
    }
}

/// Ends the process group `group` (a negative process ID). It sends TERM first, because in a
/// Flatpak flatpak-spawn passes it on to the program on the host, which a KILL of the group
/// cannot reach. Then, unless `ended` says within a second that the group is over, it sends
/// KILL to what is left. This is the one way Glimt stops a program, used by the `Watchdog`
/// (which `output_of` runs too) and for a program that gave too much.
fn stop_group(group: i32, mut ended: impl FnMut() -> bool) {
    #[allow(unsafe_code)]
    // SAFETY: kill has no preconditions, and the group is ours and not yet waited for.
    unsafe {
        libc::kill(group, 15)
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while !ended() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if !ended() {
        #[allow(unsafe_code)]
        // SAFETY: The same holds as above.
        unsafe {
            libc::kill(group, 9)
        };
    }
}

/// Returns whether Glimt runs in a Flatpak. There, programs run on the host through
/// flatpak-spawn, portals stand in for some of them, and the XDG folders point into the
/// sandbox. This is the one way it is asked, also in a build without the portals.
pub(crate) fn in_flatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some()
}

/// Ends the program `pid`, started in a process group of its own and not yet waited for, with
/// what it started. It is Stop for a tool. Once its group is gone (waited for by its own
/// thread), no KILL follows, because it could reach a group that took the number since. In a
/// Flatpak the group is flatpak-spawn's, which passes INT on to the program's group on the
/// host, but not a KILL.
/// shortcut: there a child the tool started in the background (`cmd &` in a script) ignores
/// INT and goes on; if that matters, send TERM to the tool's group on the host through
/// `flatpak-spawn --host kill`. Starting tools with --watch-bus is no way out, because it would
/// end an editor with unsaved work when Glimt closes (see `tools::run`).
pub fn stop_process_group(pid: u32) {
    let group = -(pid as i32);
    // In a Flatpak, flatpak-spawn passes INT on to the program's whole group on the host, but
    // TERM only to the program, so what it started (an ffmpeg, a speech) would go on.
    if in_flatpak() {
        #[allow(unsafe_code)]
        // SAFETY: This is a signal to a group of ours, as in stop_group.
        unsafe {
            libc::kill(group, 2)
        };
    }
    stop_group(group, || group_is_gone(group));
}

/// Returns whether no process of the group `group` (a negative process ID) is left.
fn group_is_gone(group: i32) -> bool {
    #[allow(unsafe_code)]
    // SAFETY: The same holds as in stop_group, and signal 0 only asks whether the group is
    // there.
    let answer = unsafe { libc::kill(group, 0) };
    answer != 0
}

/// What `child` writes, at most `max` bytes, its errors, and whether it ended well. When it
/// writes more, it is stopped and the output is `None`. Its errors are read beside its output,
/// so neither pipe can fill and stop both. `child` was started with `stoppable_command`, and a
/// `Watchdog` stops its group after `limit`. Then its errors end with the line `TIMED_OUT`,
/// which is told as its last line.
pub fn output_of(
    child: &mut std::process::Child,
    max: u64,
    limit: std::time::Duration,
) -> (Option<Vec<u8>>, String, bool) {
    let (out, mut err, ended) = counted_output_of(child, max, limit, |_| true, None);
    if ended == Ended::TimedOut {
        err = format!("{err}\n{TIMED_OUT}");
    }
    (out, err, ended == Ended::Well)
}

/// What `child` writes, as `output_of` gives it, with `count` told the length of the output
/// each time it grows, and how it ended. When `count` refuses it, the program is stopped and
/// the output is `None`, as when it writes too much. A decode counts the output in its budget
/// this way while the program still writes. A decode with nothing to count passes a `count`
/// that takes every length, for the time limit told apart from a failure. The program is also
/// stopped as soon as `wanted` says its work is no longer wanted
/// (`Watchdog::stopping_when_unwanted`).
pub fn counted_output_of(
    child: &mut std::process::Child,
    max: u64,
    limit: std::time::Duration,
    mut count: impl FnMut(u64) -> bool,
    wanted: Option<StillWanted>,
) -> (Option<Vec<u8>>, String, Ended) {
    use std::io::Read;
    let group = -(child.id() as i32);
    let watchdog = Watchdog::stopping_when_unwanted(child.id(), limit, wanted);
    let errors = child.stderr.take().map(|e| {
        let (tx, rx) = std::sync::mpsc::channel();
        threads::spawn(Busy::NoPointer(Unwaited::CallerWaits), move || {
            tx.send(last_text(e, 64 << 10))
        });
        rx
    });
    let (mut out, mut refused) = (Vec::new(), false);
    if let Some(mut stdout) = child.stdout.take() {
        let mut chunk = vec![0u8; 64 << 10];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
            if out.len() as u64 > max || !watchdog.paused_while(|| count(out.len() as u64)) {
                refused = true;
                break;
            }
        }
    }
    let large = refused;
    // Once the program is waited for and nothing of its group is left, the KILL is not sent
    // and nothing waits the second for it. Before, every stop for its output took that second.
    // A helper that outlives TERM (a plugin's child) still gets the KILL.
    if large {
        stop_group(group, || {
            matches!(child.try_wait(), Ok(Some(_))) && group_is_gone(group)
        });
    }
    #[allow(clippy::disallowed_methods)] // under the Watchdog above
    let ok = child.wait().is_ok_and(|s| s.success());
    // The watchdog ends as soon as the program is waited for. Its process group may then go,
    // and its number be taken by another, which a signal from the watchdog would reach.
    let gave_up = watchdog.gave_up();
    drop(watchdog);
    // A helper the program left behind may hold its errors open, so they are waited for only
    // a moment, as `wait_telling` does.
    let wait = std::time::Duration::from_millis(500);
    let err = (errors.and_then(|rx| rx.recv_timeout(wait).ok())).unwrap_or_default();
    let ended = match (ok, gave_up) {
        (true, _) => Ended::Well,
        (false, true) => Ended::TimedOut,
        (false, false) => Ended::Failed,
    };
    ((!large).then_some(out), err, ended)
}

/// The last `keep` bytes or so that `from` writes, as text even where it is not UTF-8 (a file
/// name in another encoding). It is read to its end so the program never waits on a full pipe.
/// A damaged video can make ffmpeg write an error for every packet, and the last line is what
/// is told.
pub(crate) fn last_text(mut from: impl std::io::Read, keep: usize) -> String {
    let (mut text, mut chunk) = (Vec::new(), [0u8; 8192]);
    while let Ok(n @ 1..) = from.read(&mut chunk) {
        text.extend_from_slice(&chunk[..n]);
        if text.len() > 2 * keep {
            text.drain(..text.len() - keep);
        }
    }
    String::from_utf8_lossy(&text).into_owned()
}

/// Returns the last line of a program's errors that is not empty, trimmed, or `fallback` when
/// there is none. A damaged video makes ffmpeg write an error for every packet, and only the
/// last one is told.
pub(crate) fn last_line(err: &str, fallback: ShownText) -> ShownText {
    match (err.lines().map(str::trim)).rfind(|l| !l.is_empty()) {
        Some(line) => ShownText::of_message(line),
        None => fallback,
    }
}

/// One frame of `path` as decoded by ffmpeg, with options before and after the input. `max` is
/// the box that the options scale the frame to fit, if they do.
#[cfg(any(feature = "video", feature = "heic", feature = "avif"))]
pub fn ffmpeg_ppm(
    path: &Path,
    before: &[&str],
    after: &[&str],
    max: Option<[u32; 2]>,
) -> Result<image::DynamicImage, DecodeError> {
    use crate::images::decode::{DecodeInput, MAX_DECODE_BYTES};
    // The frame is no larger than Glimt decodes and comes within `PROGRAM_TIME_LIMIT`, because a
    // crafted file could otherwise keep ffmpeg busy for good, or hand over gigabytes. A frame
    // scaled to a box is a PPM of at most 6 bytes a pixel of the box (16 bits a channel), and
    // its header. That much is taken from the decodes' budget before ffmpeg starts, because the
    // frame stays in memory while its pixels are decoded.
    // The 1 added to each side also covers a side of 0, which the filter takes as 1.
    let in_box = |[w, h]: [u32; 2]| (u64::from(w) + 1) * (u64::from(h) + 1) * 6;
    let limit = max.map_or(MAX_DECODE_BYTES, in_box).min(MAX_DECODE_BYTES) + 64;
    let input = DecodeInput::reserve(limit)?;
    let mut child = stoppable_command("ffmpeg")
        .args(["-v", "error"])
        .args(before)
        .args(FILES_ONLY)
        .arg("-i")
        .arg(path)
        .args(after)
        .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "ppm", "-"])
        .spawn()
        .map_err(|e| {
            let cause = crate::tf!("video, HEIC and AVIF need ffmpeg: {e}", e);
            DecodeError::with_reason_of(&e, cause)
        })?;
    let (frame, err, ended) =
        counted_output_of(&mut child, limit, PROGRAM_TIME_LIMIT, |_| true, None);
    let frame = frame.ok_or(DecodeError::new(
        DecodeFailure::TooLarge,
        ShownText::untranslated("image too large"),
    ))?;
    if ended != Ended::Well || frame.is_empty() {
        return Err(match ended {
            Ended::TimedOut => {
                DecodeError::new(DecodeFailure::TimedOut, ShownText::untranslated(TIMED_OUT))
            }
            Ended::Well | Ended::Failed => DecodeError::new(
                crate::images::decode::told_by_program(&err),
                last_line(&err, ShownText::untranslated("no frame")),
            ),
        });
    }
    crate::images::decode::from_memory(&input.holding(frame)?)
}

/// A part of the JPEG `path` decoded by djpeg with the options `args` (`-scale`, `-crop`), from a
/// PPM or PGM of at most `max` bytes, which the decodes' budget holds before djpeg starts. The
/// file is opened here and given on djpeg's input, so no name is read as an option. A djpeg
/// that is not there, fails, gives more or takes longer than `PROGRAM_TIME_LIMIT` is an error,
/// and the view then decodes the JPEG whole at a fraction of its size. djpeg is stopped as soon
/// as `is_wanted` says the part is no longer wanted, asked each time it writes (#388).
pub fn djpeg_part(
    path: &Path,
    args: &[String],
    max: u64,
    is_wanted: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<image::DynamicImage, crate::images::decode::DecodeError> {
    use crate::images::decode::{DecodeError, DecodeInput, told_by_program};
    let input = DecodeInput::reserve(max)?;
    let file = crate::images::decode::open_regular(path)?;
    // djpeg holds a JPEG's whole image in memory only for a JPEG it cannot decode row by row,
    // such as a baseline JPEG stored in separate scans for each colour, where #369's scan would
    // take 1.75 GB and a crafted header 25 GB. It may hold no more than the part it gives,
    // which the budget holds, and refuses such a JPEG with "Backing store not supported". A
    // JPEG decoded row by row holds no whole image, and the bound does not reach it.
    let mut child = stoppable_command("djpeg")
        .arg("-maxmemory")
        .arg(max.div_ceil(1024).to_string())
        .args(args)
        .arg("-pnm")
        .stdin(file)
        .spawn()
        .map_err(|e| DecodeError::with_reason_of(&e, crate::untranslated!("djpeg: {e}", e)))?;
    let is_wanted: StillWanted = std::sync::Arc::new(is_wanted);
    let (out, err, ended) = counted_output_of(
        &mut child,
        max,
        PROGRAM_TIME_LIMIT,
        |_| is_wanted(),
        Some(is_wanted.clone()),
    );
    let failed = |cause| DecodeError::new(told_by_program(&err), cause);
    if !is_wanted() {
        return Err(failed(ShownText::untranslated(
            "djpeg: the part is no longer wanted",
        )));
    }
    match (out, ended) {
        (Some(out), Ended::Well) if !out.is_empty() => {
            crate::images::decode::from_memory(&input.holding(out)?)
        }
        (None, _) => Err(failed(ShownText::untranslated("djpeg: too much output"))),
        (_, Ended::TimedOut) => {
            let e = ShownText::untranslated(TIMED_OUT);
            Err(failed(crate::untranslated!("djpeg: {e}", e)))
        }
        _ => Err(failed(last_line(
            &err,
            ShownText::untranslated("djpeg failed"),
        ))),
    }
}

#[cfg(feature = "video")]
pub fn is_video(path: &Path) -> bool {
    has_ext(path, crate::images::video::EXTS)
}

#[cfg(not(feature = "video"))]
pub fn is_video(_: &Path) -> bool {
    false
}

/// The local path of a URI (smb://, sftp:// …), mounting it with gio first if needed. GVfs
/// puts mounted shares under /run/user/<uid>/gvfs. gio asks for what the share needs (user,
/// domain, password) one prompt at a time, and the answers come from `login`. Without a login,
/// `Err(None)` says that one is needed. A password saved in the keyring (from Files) is used
/// without asking.
pub fn gio_mount(uri: &str, login: Option<&Login>) -> Mounted {
    use std::io::{Read, Write};
    // An option is not a place, and -u or -e would unmount or eject. It is not given to gio at
    // all, because `gio mount` takes no -- before its places. `gio info` does, and gets one.
    if uri.starts_with('-') {
        return Err(Some(crate::tf!(
            "Could not mount {uri}: not an address",
            uri = escaped_name(uri)
        )));
    }
    // This has the usual limit, because asked before the mount, it would otherwise wait on a
    // server that never answers, with no watchdog yet.
    let local = || {
        let mut info = stoppable_host_command("gio");
        info.args(["info", "-a", "standard::name", "--", uri]);
        let out = String::from_utf8(run_limited(info, 1 << 16, PROGRAM_TIME_LIMIT).ok()?).ok()?;
        out.lines()
            .find_map(|l| l.strip_prefix("local path: "))
            .map(PathBuf::from)
    };
    if let Some(path) = local() {
        return Ok(path);
    }
    let mut child = stoppable_host_command("gio")
        .args(["mount", uri])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| Some(crate::tf!("Could not run gio: {e}", e)))?;
    // When a server never answers (a NAS asleep, a VPN down), gio is ended after a minute and
    // the mount is told as failed, instead of "Connecting…" and the busy pointer for ever.
    let watchdog = Watchdog::new(child.id(), PROGRAM_TIME_LIMIT * 2);
    #[allow(clippy::unwrap_used)] // stoppable pipes stdout and the spawn above pipes stdin
    let (mut out, mut input) = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    // Prompts end in ": " without a newline, and the next one is printed after the answer.
    let (mut text, mut answered, mut buf) = (String::new(), 0, [0; 512]);
    // gio asks again after a wrong password, and answering again and again could lock the
    // account.
    let mut passwords = 0;
    while let Ok(n @ 1..) = out.read(&mut buf) {
        text.push_str(&String::from_utf8_lossy(&buf[..n]));
        let prompt = &text[answered..];
        if !prompt.ends_with(": ") {
            continue;
        }
        let Some(login) = login else {
            let _ = child.kill();
            #[allow(clippy::disallowed_methods)] // gio killed just now, reaped here
            let _ = child.wait();
            return Err(None);
        };
        let prompt = prompt.rsplit('\n').next().unwrap_or(prompt).to_lowercase();
        let answer = if prompt.contains("password") {
            passwords += 1;
            if passwords > 1 {
                let _ = child.kill();
                #[allow(clippy::disallowed_methods)] // gio killed just now, reaped here
                let _ = child.wait();
                return Err(Some(crate::tf!(
                    "Could not mount {uri}: wrong user name or password",
                    uri = escaped_name(uri)
                )));
            }
            &login.password
        } else if prompt.contains("domain") {
            &login.domain
        } else if prompt.contains("user") {
            &login.user
        } else {
            // "Login anonymously?" and anything else get the default.
            ""
        };
        let _ = writeln!(input, "{answer}");
        answered = text.len();
    }
    #[allow(clippy::disallowed_methods)] // under the Watchdog above
    let out = child
        .wait_with_output()
        .map_err(|e| Some(ShownText::of_error(&e)))?;
    if watchdog.gave_up() {
        return Err(Some(crate::support::lang::tr(
            "No answer from the server in a minute",
        )));
    }
    local().ok_or_else(|| {
        let err = String::from_utf8_lossy(&out.stderr);
        // Of "gio: smb://server/share/: Failed to mount …", only the reason is kept.
        let err = err.lines().last().map_or("", str::trim);
        let err = err
            .strip_prefix("gio: ")
            .and_then(|e| e.split_once(": "))
            .map_or(err, |e| e.1);
        Some(crate::tf!(
            "Could not mount {uri}: {err}{hint}",
            uri = escaped_name(uri),
            err = ShownText::of_message(err),
            hint = unknown_host(uri)
        ))
    })
}

/// A hint for when the system's name lookup does not find the server's name in `uri`. A NAS is
/// often known only as name.local (mDNS) or by its address, and Samba then fails with "Invalid
/// argument" after the login rather than saying so.
fn unknown_host(uri: &str) -> crate::support::format::ShownText {
    use std::net::ToSocketAddrs;
    let host = uri_host(uri);
    let shown_host = escaped_name(host);
    if host.is_empty()
        || (host, 445)
            .to_socket_addrs()
            .is_ok_and(|mut a| a.next().is_some())
    {
        return crate::support::format::ShownText::default();
    }
    match host.contains('.') {
        true => crate::tf!(" (the name {host} is not found)", host = shown_host),
        false => crate::tf!(
            " (the name {host} is not found; try {host}.local or its IP address)",
            host = shown_host
        ),
    }
}

/// Returns `text` when it is a network location to mount, such as smb://nas/photos, and not a
/// path. Glimt's command line, `--remote open` and the path field all go by this one rule.
pub fn network_location(text: &str) -> Option<&str> {
    text.contains("://").then_some(text)
}

/// `uri` without a password written into it (smb://user:secret@nas/share), and that password,
/// percent-decoded. Given to gio as a URI, the password would be on gio's command line, which
/// every user of the computer can read in the process list, and on the screen in "Connecting
/// to …".
pub fn without_password(uri: &str) -> (String, Option<String>) {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return (uri.to_owned(), None);
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let Some((info, host)) = authority.rsplit_once('@') else {
        return (uri.to_owned(), None);
    };
    let Some((user, password)) = info.split_once(':') else {
        return (uri.to_owned(), None);
    };
    let password = crate::model::collections::percent_decoded(password.as_bytes());
    let password = String::from_utf8_lossy(&password).into_owned();
    let user = match user.is_empty() {
        true => String::new(),
        false => format!("{user}@"),
    };
    // An empty password (smb://me:@nas) counts as none, so the login dialog asks for it, as
    // without it.
    let password = (!password.is_empty()).then_some(password);
    (format!("{scheme}://{user}{host}{path}"), password)
}

/// The server's name in `uri`, after the user and password (which may hold a colon) and before
/// the port. It is empty for an IPv6 address in brackets, which is no name to look up.
fn uri_host(uri: &str) -> &str {
    let rest = uri.split_once("://").map_or("", |r| r.1);
    let authority = rest.split('/').next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or(authority);
    match host.starts_with('[') {
        true => "",
        false => host.split(':').next().unwrap_or_default(),
    }
}

/// Applications registered for the type of `path` (gio mime), as (name, desktop file), Glimt
/// itself left out.
pub fn apps_for(path: &Path) -> Vec<(String, PathBuf)> {
    // This has the usual limit, because a file on a share that went away would otherwise hold
    // the menu at "…". It runs on the host, which has the applications.
    let gio = |args: &[&std::ffi::OsStr]| {
        let mut gio = stoppable_host_command("gio");
        gio.args(args);
        let out = run_limited(gio, 1 << 16, PROGRAM_TIME_LIMIT).unwrap_or_default();
        String::from_utf8_lossy(&out).into_owned()
    };
    let info = gio(&[
        "info".as_ref(),
        "-a".as_ref(),
        "standard::content-type".as_ref(),
        path.as_os_str(),
    ]);
    let Some(mime) = info
        .lines()
        .find_map(|l| l.trim().strip_prefix("standard::content-type: "))
    else {
        return Vec::new();
    };
    let apps = gio(&["mime".as_ref(), mime.as_ref()]);
    let ids = apps
        .lines()
        .skip_while(|l| !l.starts_with("Registered applications"))
        .skip(1)
        .take_while(|l| l.starts_with('\t'))
        .map(str::trim)
        // Glimt itself, as a package or as the Flatpak.
        .filter(|id| !matches!(*id, "glimt.desktop" | "io.github.thornbux.Glimt.desktop"));
    desktop_apps_named(stoppable_host_command("sh"), &ids.collect::<Vec<_>>())
}

/// Returns the names and desktop files of the applications `ids`, found by `sh`. In a Flatpak, `sh`
/// runs on the host, where the desktop files are and where `gio launch` runs, not in the
/// sandbox.
fn desktop_apps_named(mut sh: std::process::Command, ids: &[&str]) -> Vec<(String, PathBuf)> {
    // This looks in the "applications" folder of each XDG data folder, and takes the first one
    // with the file. The value is split at the colons as a variable's value, because dash does
    // not split at a colon written between two.
    const FIND: &str = r#"dirs="${XDG_DATA_HOME:-$HOME/.local/share}:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
    for id in "$@"; do
        IFS=:
        for d in $dirs; do
            f="$d/applications/$id"
            if [ -f "$f" ]; then
                n=$(grep -m1 '^Name=' "$f")
                printf '%s\t%s\n' "${n#Name=}" "$f"
                break
            fi
        done
    done"#;
    sh.arg("-c").arg(FIND).arg("sh").args(ids);
    let text = run_limited(sh, 1 << 20, PROGRAM_TIME_LIMIT)
        .map(|o| String::from_utf8_lossy(&o).into_owned());
    (text.unwrap_or_default().lines())
        .filter_map(|l| l.split_once('\t'))
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, file)| (name.to_owned(), PathBuf::from(file)))
        .collect()
}

/// Returns how the program `name` that failed with `errors` and `status` is told: by the last
/// line it printed on its errors, or by its exit status when it printed nothing, so the notice
/// is never empty.
fn failure_text(name: &str, errors: &str, status: std::process::ExitStatus) -> ShownText {
    let name = escaped_name(name);
    let status = ShownText::of_message(&status.to_string());
    last_line(
        errors,
        crate::untranslated!("{name}: {status}", name, status),
    )
}

/// Waits for `child`, the user's program `name`, started with its errors piped, to end. Its
/// errors are read in a thread of their own, and only their last part is kept. A program it
/// started in the background (an editor, the application `gio launch` opened) may hold them
/// open for hours, so `child` is waited for, not the end of its errors. Returns how it failed,
/// when it did (`failure_text`).
pub(crate) fn wait_telling(mut child: std::process::Child, name: &str) -> Result<(), ShownText> {
    let errors = child.stderr.take().map(|e| {
        let (tx, rx) = std::sync::mpsc::channel();
        threads::spawn(Busy::NoPointer(Unwaited::CallerWaits), move || {
            tx.send(last_text(e, 64 << 10))
        });
        rx
    });
    #[allow(clippy::disallowed_methods)] // the user's own program, which may take long
    let status = (child.wait())
        .map_err(|e| crate::untranslated!("{name}: {e}", name = escaped_name(name), e))?;
    if status.success() {
        return Ok(());
    }
    let wait = std::time::Duration::from_millis(500);
    let err = errors.and_then(|rx| rx.recv_timeout(wait).ok());
    Err(failure_text(name, &err.unwrap_or_default(), status))
}

/// Runs `cmd`, the user's program `name`, and waits for it in this thread, which the caller
/// starts for it, as it may stay open for hours. Its output is not read, so a program that
/// prints for hours is not kept. Returns how it failed, when it did.
pub(crate) fn run_telling(name: &str, mut cmd: std::process::Command) -> Result<(), ShownText> {
    let child = start_users_program(
        (cmd.stdout(std::process::Stdio::null())).stderr(std::process::Stdio::piped()),
    )
    .map_err(|e| crate::untranslated!("{name}: {e}", name = escaped_name(name), e))?;
    wait_telling(child, name)
}

/// Starts `cmd`, a program of the user's on the user's files: an application of Open With, the
/// video player or a tool. It notes the start (`listing::program_started`), so that Glimt's own
/// reading of a share gives way while the program reads the start of its file.
pub(crate) fn start_users_program(
    cmd: &mut std::process::Command,
) -> std::io::Result<std::process::Child> {
    crate::model::listing::program_started();
    cmd.spawn()
}

/// Opens Glimt's own folder `dir` in the file manager, and makes it first when it is not there
/// yet. It waits for the disk, so it is called in a thread of its own: a home on a share that
/// stopped answering then holds only that thread, not the window. A folder that cannot be
/// made is told through `notices`, and nothing is opened.
pub fn open_own_folder(dir: &Path, notices: &crate::support::threads::NoticeSender) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        let folder = crate::untranslated!("{name}: {e}", name = escaped_name(dir), e);
        // A window that is gone has nothing to show it in.
        let _ = notices.send_error(crate::tf!("Could not make {folder}", folder));
        return;
    }
    open_url(&dir.to_string_lossy());
}

/// Open `url` in the default browser, in the background.
pub fn open_url(url: &str) {
    let url = url.to_owned();
    threads::spawn(Busy::NoPointer(Unwaited::ProgramLeftOpen), move || {
        #[allow(clippy::disallowed_methods)]
        // The browser may stay open, so it is waited for in its own thread.
        let run = |cmd: &str, args: &[&str]| command(cmd).args(args).arg(&url).status();
        if !run("gio", &["open"]).is_ok_and(|s| s.success()) {
            let _ = run("xdg-open", &[]);
        }
    });
}

/// File → Set as Wallpaper. It sets `path` as the desktop's background, through the desktop
/// portal, which GNOME and KDE have, also for a Flatpak. GNOME shows it and asks first. Both
/// keep a copy of their own, so the photo may be moved or deleted later. gdbus comes with gio.
pub fn set_wallpaper(path: &Path) -> Result<(), ShownText> {
    // This is a GVariant string, and uri_path leaves no " or \ in it.
    let uri = format!("\"file://{}\"", crate::images::thumbs::uri_path(path));
    let mut gdbus = stoppable_command("gdbus");
    gdbus
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.portal.Desktop",
        ])
        .args([
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
        ])
        .arg("org.freedesktop.portal.Wallpaper.SetWallpaperURI")
        .args([
            "",
            &uri,
            "{'show-preview': <true>, 'set-on': <'background'>}",
        ]);
    run_limited(gdbus, 1 << 16, PROGRAM_TIME_LIMIT).map(drop)
}

/// A program for Glimt's own work, such as ffmpeg, gio, zenity, gdbus or sqlite3. In a Flatpak it
/// runs in the sandbox, whose runtime has them, and GTK and gio go through the desktop portals
/// there.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(clippy::disallowed_methods)] // one of the two places a program is named to run
    std::process::Command::new(program)
}

/// The user's own program, or one only the host has: a tool, an added format, a player, an
/// application of Open With, gio mount, an idle inhibitor. In a Flatpak it runs on the host
/// through `flatpak-spawn --host`, which needs a permission the Flatpak does not ask for (Flathub
/// allows none). Without the permission, it is a command that fails saying how to give it, so
/// each caller's error tells the user.
pub fn host_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    host(program.as_ref(), &[])
}

/// As `command`, for a program Glimt may have to stop, with what every such program needs. It
/// gets a process group of its own, so its children are stopped with it. It gets no terminal
/// for its input, because a program started from a shell would stop itself (SIGTTOU) when it
/// touched the terminal from the background. Its output and errors are piped, for `output_of`.
/// A program fed on its input sets `.stdin(Stdio::piped())` after.
pub fn stoppable_command(program: &str) -> std::process::Command {
    stoppable(command(program))
}

/// As `host_command`, stoppable as `stoppable_command`. In a Flatpak it runs on the host, out of
/// reach of a signal to its process group, and `--watch-bus` ends it when its flatpak-spawn is
/// killed.
pub fn stoppable_host_command(program: &str) -> std::process::Command {
    stoppable(host(program.as_ref(), &["--watch-bus"]))
}

fn stoppable(mut command: std::process::Command) -> std::process::Command {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Returns whether `program` is there for `command`. The shell is asked, and the answer is
/// remembered once the program is there. A program that is not there is asked for again, so a
/// program installed while Glimt runs is found without a restart. This is the one way every
/// fallback decides: zenity or kdialog, gio or xdg-open, sqlite3.
pub fn has_program(program: &str) -> bool {
    is_program_found(false, program)
}

/// Returns whether `program` is there for `host_command`. In a Flatpak that means on the host,
/// where flatpak-spawn starts even for a program the host lacks and fails only afterwards. It
/// decides which idle inhibitor is used.
pub fn host_has_program(program: &str) -> bool {
    is_program_found(true, program)
}

fn is_program_found(on_host: bool, program: &str) -> bool {
    type Known = std::sync::Mutex<std::collections::HashMap<(bool, String), bool>>;
    static KNOWN: std::sync::OnceLock<Known> = std::sync::OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    let key = (on_host, program.to_owned());
    if let Some(&has) = lock_even_if_poisoned(known).get(&key) {
        return has;
    }
    let mut sh = match on_host {
        true => stoppable_host_command("sh"),
        false => stoppable_command("sh"),
    };
    sh.args(["-c", "command -v -- \"$1\" >/dev/null 2>&1", "sh", program]);
    let has = run_limited(sh, 1 << 10, PROGRAM_TIME_LIMIT).is_ok();
    if has {
        lock_even_if_poisoned(known).insert(key, true);
    }
    has
}

/// Whether the Flatpak may run programs on the host. The permission is given with `flatpak
/// override --user --talk-name=org.freedesktop.Flatpak io.github.thornbux.Glimt`, and it counts
/// from the next start. It is asked once.
fn host_allowed() -> bool {
    static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALLOWED.get_or_init(|| {
        let mut spawn = stoppable(command("flatpak-spawn"));
        spawn.args(["--host", "true"]);
        run_limited(spawn, 1 << 10, PROGRAM_TIME_LIMIT).is_ok()
    })
}

fn host(program: &std::ffi::OsStr, flags: &[&str]) -> std::process::Command {
    host_for(std::env::var_os("FLATPAK_ID"), host_allowed, program, flags)
}

/// `host` for the Flatpak `id` (none when not in one), with `allowed` asked only in a Flatpak.
fn host_for(
    id: Option<std::ffi::OsString>,
    allowed: impl FnOnce() -> bool,
    program: &std::ffi::OsStr,
    flags: &[&str],
) -> std::process::Command {
    let Some(id) = id else {
        return command(program);
    };
    if !allowed() {
        let why = crate::tf!(
            "{program} runs outside the Flatpak, which needs: {how}",
            program = escaped_name(program),
            how = crate::untranslated!(
                "flatpak override --user --talk-name=org.freedesktop.Flatpak {id}",
                id = escaped_name(id)
            )
        );
        let mut sh = command("sh");
        sh.args(["-c", "echo \"$1\" >&2; exit 1", "sh", &why]);
        return sh;
    }
    let mut cmd = command("flatpak-spawn");
    let home = std::env::var("HOME").unwrap_or_default();
    (cmd.arg("--host").args(flags))
        .args(host_data_dirs(&home))
        .arg(program);
    cmd
}

/// The host's own data folders, with those that Flatpak exports installed programs to, so that
/// gio lists them for Open With and `desktop_apps_named` finds their desktop files. flatpak-spawn
/// would pass the sandbox's variables on to the host instead, with its data folder, /app/share.
fn host_data_dirs(home: &str) -> [String; 2] {
    [
        format!("--env=XDG_DATA_HOME={home}/.local/share"),
        format!(
            "--env=XDG_DATA_DIRS=/usr/local/share:/usr/share:/var/lib/flatpak/exports/share:{home}/.local/share/flatpak/exports/share"
        ),
    ]
}

#[cfg(test)]
mod tests {
    /// A program that failed is told by its last error line, or by its exit status when it
    /// printed nothing, and as soon as it ends, also when a program it left behind (an
    /// application `gio launch` started) holds its errors open.
    #[test]
    fn tells_a_failure_without_waiting_for_what_it_started() {
        let run = |script: &str| {
            let mut sh = super::command("sh");
            sh.args(["-c", script]);
            super::run_telling("sh", sh)
        };
        assert_eq!(run("echo one >&2; echo two >&2; exit 1"), Err("two".into()));
        assert_eq!(run("exit 0"), Ok(()));
        assert_eq!(run("exit 3"), Err("sh: exit status: 3".into()));
        let start = std::time::Instant::now();
        assert_eq!(run("sleep 8 & exit 3"), Err("sh: exit status: 3".into()));
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    /// In a Flatpak, a host program goes through flatpak-spawn, and without the permission it
    /// fails saying how to give it. Outside a Flatpak it is just the program, by its own path.
    #[test]
    fn host_programs_need_the_permission_in_a_flatpak() {
        let args = |c: &std::process::Command| {
            let mut all = vec![c.get_program().to_string_lossy().into_owned()];
            all.extend(c.get_args().map(|a| a.to_string_lossy().into_owned()));
            all
        };
        let id = || Some("io.github.thornbux.Glimt".into());
        let plain = super::host_for(None, || unreachable!(), "mpv".as_ref(), &[]);
        assert_eq!(args(&plain), ["mpv"]);
        // A tool's program whose path is not UTF-8 is run by that path, not by its lossy text.
        let odd = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"/opt/t\xff/run");
        assert_eq!(
            super::host_for(None, || unreachable!(), odd, &[]).get_program(),
            odd
        );
        let spawn = super::host_for(id(), || true, "mpv".as_ref(), &["--watch-bus"]);
        let spawn = args(&spawn);
        assert_eq!(spawn[..3], ["flatpak-spawn", "--host", "--watch-bus"]);
        assert_eq!(spawn.last().unwrap(), "mpv");
        let mut refused = super::stoppable(super::host_for(id(), || false, "mpv".as_ref(), &[]));
        refused.arg("x");
        let why = super::run_limited(refused, 1 << 10, super::PROGRAM_TIME_LIMIT).unwrap_err();
        assert!(why.starts_with("mpv runs outside the Flatpak"), "{why}");
        assert!(why.ends_with("--talk-name=org.freedesktop.Flatpak io.github.thornbux.Glimt"));
        // The program's name in that message is escaped, so a line break in it adds no line.
        let named = super::host_for(id(), || false, "m\nv".as_ref(), &[]);
        assert!(
            named
                .get_args()
                .all(|a| !a.to_string_lossy().contains('\n'))
        );
    }

    /// A program that is there is remembered. One that is not is asked for again, so it is
    /// found once it is installed.
    #[test]
    fn host_has_remembers_only_what_is_there() {
        assert!(super::host_has_program("sh") && super::host_has_program("sh"));
        assert!(!super::host_has_program("glimt-no-such-program-xyz"));
        assert!(!super::host_has_program("glimt-no-such-program-xyz"));
    }

    /// The watchdog ends a program that does not end, so sleep 30 is over in a tenth of a second.
    #[test]
    fn the_watchdog_ends_a_program_in_time() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let watchdog = super::Watchdog::new(child.id(), std::time::Duration::from_millis(100));
        let start = std::time::Instant::now();
        assert!(!child.wait().unwrap().success());
        assert!(watchdog.gave_up() && start.elapsed() < std::time::Duration::from_secs(5));
        // One that ends in time is left alone, and the watchdog says so.
        let mut quick = std::process::Command::new("true")
            .process_group(0)
            .spawn()
            .unwrap();
        let watchdog = super::Watchdog::new(quick.id(), std::time::Duration::from_secs(10));
        assert!(quick.wait().unwrap().success() && !watchdog.gave_up());
    }

    /// A program that keeps making progress is not ended at the limit. A print to lp longer
    /// than two minutes, with the PDF made while lp takes it, was ended halfway. Unfed, the
    /// program is ended.
    #[test]
    fn the_watchdog_waits_while_fed() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let watchdog = super::Watchdog::new(child.id(), std::time::Duration::from_millis(300));
        // A second, three times the limit, fed every tenth.
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            watchdog.feed();
        }
        assert!(!watchdog.gave_up());
        let start = std::time::Instant::now();
        assert!(!child.wait().unwrap().success());
        assert!(watchdog.gave_up() && start.elapsed() < std::time::Duration::from_secs(5));
    }

    /// Risk: a program whose work is no longer wanted runs on until it writes, or to its end
    /// (#388: a djpeg part skips the rows above it before it writes anything).
    #[test]
    fn a_program_no_longer_wanted_is_stopped_before_it_writes() {
        let mut child = super::stoppable_command("sleep").arg("10").spawn().unwrap();
        let start = std::time::Instant::now();
        let wanted: super::StillWanted = std::sync::Arc::new(|| false);
        let (_, _, ended) = super::counted_output_of(
            &mut child,
            1024,
            super::PROGRAM_TIME_LIMIT,
            |_| true,
            Some(wanted),
        );
        assert_eq!(ended, super::Ended::Failed);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    /// Risk: a helper of a program stopped for its output that outlives TERM (a plugin's
    /// child) is left running, once the program itself is waited for.
    #[test]
    fn a_helper_that_outlives_term_is_killed() {
        let pid_file =
            std::env::temp_dir().join(format!("glimt-test-term-helper-{}", std::process::id()));
        let script = format!(
            "(trap '' TERM; exec sleep 30) & echo $! > '{}'; while :; do echo y; done",
            pid_file.display()
        );
        let mut child = super::stoppable_command("sh")
            .args(["-c", &script])
            .spawn()
            .unwrap();
        let (out, _, _) = super::counted_output_of(
            &mut child,
            1 << 30,
            super::PROGRAM_TIME_LIMIT,
            |_| false,
            None,
        );
        assert!(out.is_none());
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        std::fs::remove_file(&pid_file).unwrap();
        let proc = std::path::Path::new("/proc").join(pid.trim());
        // Reaped by init once killed; a zombie for a moment before that.
        let gone = (0..100).any(|_| {
            let state = std::fs::read_to_string(proc.join("stat")).unwrap_or_default();
            state.is_empty() || state.contains(") Z ") || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                false
            }
        });
        assert!(gone, "the helper that ignores TERM was left running");
    }

    /// Risk: a program stopped for its output keeps its caller a whole second, waiting for a
    /// KILL it does not need, and a decoder with it.
    #[test]
    fn a_program_stopped_for_its_output_is_not_waited_for_a_second() {
        let mut child = super::stoppable_command("yes").spawn().unwrap();
        let start = std::time::Instant::now();
        let (out, _, _) = super::counted_output_of(
            &mut child,
            1 << 30,
            super::PROGRAM_TIME_LIMIT,
            |_| false,
            None,
        );
        assert!(out.is_none());
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_millis(800), "{took:?}");
    }

    /// Every program Glimt may stop has a process group of its own and no terminal for its
    /// input. Handed the terminal Glimt was started from, ffmpeg stopped itself (SIGTTOU), and
    /// every HEIC, AVIF and video frame waited 30 seconds for nothing.
    #[test]
    fn a_stoppable_program_has_its_own_group_and_no_terminal() {
        let script = "readlink /proc/self/fd/0; set -- $(cat /proc/$$/stat); [ \"$1\" = \"$5\" ] && echo own";
        let mut child = super::stoppable_command("sh")
            .args(["-c", script])
            .spawn()
            .unwrap();
        let (out, _, ok) = super::output_of(&mut child, 1024, super::PROGRAM_TIME_LIMIT);
        assert!(ok);
        assert_eq!(String::from_utf8_lossy(&out.unwrap()), "/dev/null\nown\n");
    }

    /// A program whose output waits to be read while Glimt waits, as a decode does for room in
    /// the budget, is not stopped by its watchdog meanwhile. Before, the time Glimt waited
    /// counted as the program's, and a good image of an added format was told as failed.
    #[test]
    fn a_program_is_not_stopped_while_its_output_waits_for_glimt() {
        let mut child = super::stoppable_command("head")
            .args(["-c", "200000", "/dev/zero"])
            .spawn()
            .unwrap();
        let mut has_waited = false;
        let limit = std::time::Duration::from_millis(500);
        let (out, err, ended) = super::counted_output_of(
            &mut child,
            1 << 20,
            limit,
            |_| {
                if !has_waited {
                    has_waited = true;
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                }
                true
            },
            None,
        );
        assert_eq!(ended, super::Ended::Well, "{err}");
        assert_eq!(out.map(|out| out.len()), Some(200_000));
    }

    /// A helper that a program left behind holding its errors open is not signalled once the
    /// program has been waited for, because its process group number may be taken by then. The
    /// answer comes without waiting for the helper.
    #[test]
    fn output_of_signals_nothing_after_the_wait() {
        let pid_file =
            std::env::temp_dir().join(format!("glimt-test-helper-{}", std::process::id()));
        let script = format!("sleep 5 >/dev/null & echo $! > '{}'", pid_file.display());
        let mut child = super::stoppable_command("sh")
            .args(["-c", &script])
            .spawn()
            .unwrap();
        let limit = std::time::Duration::from_millis(300);
        let start = std::time::Instant::now();
        let (_, _, ok) = super::output_of(&mut child, 1024, limit);
        assert!(ok && start.elapsed() < std::time::Duration::from_secs(3));
        std::thread::sleep(std::time::Duration::from_millis(800));
        let helper: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // A helper that was ended may stay a zombie where nothing reaps it (a container), so
        // its state is read rather than asked with signal 0.
        let stat = std::fs::read_to_string(format!("/proc/{helper}/stat")).unwrap_or_default();
        let alive = (stat.rsplit(')').next()).is_some_and(|s| s.trim_start().starts_with('S'));
        #[allow(unsafe_code)]
        // SAFETY: This ends the test's own helper.
        unsafe {
            libc::kill(helper, 9)
        };
        std::fs::remove_file(pid_file).unwrap();
        assert!(alive, "the watchdog signalled the group after the wait");
    }

    /// A program run for its answer is ended at its limit and says why. `gio trash` on a share
    /// that stopped answering held a delete for good, and gdbus and the shell's lookups did as
    /// well.
    #[test]
    fn run_limited_ends_at_its_limit() {
        let mut sleep = super::stoppable_command("sleep");
        sleep.arg("30");
        let start = std::time::Instant::now();
        let ended = super::run_limited(sleep, 1024, std::time::Duration::from_millis(200));
        assert!(ended.is_err() && start.elapsed() < std::time::Duration::from_secs(5));
        let mut echo = super::stoppable_command("sh");
        echo.args(["-c", "echo yes; echo why >&2"]);
        assert_eq!(
            super::run_limited(echo, 1024, super::PROGRAM_TIME_LIMIT).unwrap(),
            b"yes\n"
        );
        let mut fails = super::stoppable_command("sh");
        fails.args(["-c", "echo first >&2; echo the reason >&2; exit 1"]);
        assert_eq!(
            super::run_limited(fails, 1024, super::PROGRAM_TIME_LIMIT).unwrap_err(),
            "the reason"
        );
        // A program that cannot start is named escaped, so a line break in its name adds no
        // line of its own to the failure told.
        let missing = super::stoppable_command("no-such\nprogram-glimt");
        let why = super::run_limited(missing, 1024, super::PROGRAM_TIME_LIMIT).unwrap_err();
        assert!(why.starts_with("no-such") && !why.contains('\n'), "{why}");
    }

    /// A program is there or not, and the shell is asked once.
    #[test]
    fn knows_what_the_host_has() {
        assert!(super::host_has_program("sh"));
        assert!(!super::host_has_program("no-such-program-glimt"));
        assert!(!super::host_has_program("no-such-program-glimt"));
    }

    /// Desktop files found in the first data folder that has them, with their names.
    #[test]
    fn names_applications() {
        let dir = std::env::temp_dir().join(format!("glimt-test-apps-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/applications")).unwrap();
        std::fs::create_dir_all(dir.join("b/applications")).unwrap();
        std::fs::write(
            dir.join("a/applications/x.desktop"),
            "[Desktop Entry]\nName=Ex\n",
        )
        .unwrap();
        std::fs::write(dir.join("b/applications/x.desktop"), "Name=Other\n").unwrap();
        std::fs::write(dir.join("b/applications/y.desktop"), "Name=Why\n").unwrap();
        let mut sh = super::stoppable_command("sh");
        sh.env("XDG_DATA_HOME", dir.join("a"))
            .env("XDG_DATA_DIRS", dir.join("b"));
        let found = super::desktop_apps_named(sh, &["x.desktop", "y.desktop", "none.desktop"]);
        assert_eq!(
            found,
            [
                ("Ex".to_owned(), dir.join("a/applications/x.desktop")),
                ("Why".to_owned(), dir.join("b/applications/y.desktop"))
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// In a Flatpak the host's programs get the host's data folders, not the sandbox's.
    #[test]
    fn host_gets_its_own_data_dirs() {
        let [home, dirs] = super::host_data_dirs("/home/me");
        assert_eq!(home, "--env=XDG_DATA_HOME=/home/me/.local/share");
        assert!(dirs.starts_with("--env=XDG_DATA_DIRS=/usr/local/share:/usr/share:"));
        assert!(dirs.ends_with(":/home/me/.local/share/flatpak/exports/share"));
    }

    /// A program's errors are kept to their last part, however much it writes, and told even in
    /// another encoding.
    #[test]
    fn keeps_the_last_errors() {
        let mut out = vec![b'x'; 1 << 20];
        out.extend(b"\nferie_\xe6.mp4: no frame");
        let text = super::last_text(&out[..], 1000);
        assert!(text.len() <= 2000);
        assert!(text.ends_with(".mp4: no frame"));
        let told = super::last_line(&(text + "\n  \n"), "failed".into());
        assert!(told.starts_with("ferie_") && told.ends_with(".mp4: no frame"));
        assert_eq!(super::last_line(" \n", "failed".into()), "failed");
    }

    /// A server name the system finds needs no hint, and one it does not gets name.local or the
    /// IP. The name is the one after a user and password and before a port.
    #[test]
    fn hints_at_an_unknown_host() {
        assert_eq!(super::unknown_host("smb://localhost/share"), "");
        assert_eq!(super::uri_host("smb://user:pw@nas:445/share"), "nas");
        assert_eq!(super::uri_host("sftp://[fe80::1]/home"), "");
        assert_eq!(super::uri_host("smb://nas.local"), "nas.local");
        assert_eq!(super::unknown_host("smb://user@127.0.0.1/share"), "");
        let hint = super::unknown_host("smb://no-such-glimt-host/share");
        assert!(hint.contains("no-such-glimt-host.local"), "{hint}");
    }

    /// An address that begins with - is no address. It is refused before gio sees it, also where
    /// no gio is installed (issue #7).
    #[test]
    fn refuses_an_address_that_is_an_option() {
        let refused = super::gio_mount("-u", None).unwrap_err().unwrap();
        assert!(refused.ends_with("not an address"), "{refused}");
    }

    /// A password in a URI is taken out of it and decoded, and the user name is kept. A URI
    /// without one stays as it was.
    #[test]
    fn takes_the_password_out_of_a_uri() {
        let (uri, password) = super::without_password("smb://me:p%40ss:w@nas:445/share/a@b");
        assert_eq!(uri, "smb://me@nas:445/share/a@b");
        assert_eq!(password.as_deref(), Some("p@ss:w"));
        // An empty password counts as none, so the login dialog asks for it, as without it.
        assert_eq!(super::without_password("smb://me:@nas/share").1, None);
        let (uri, password) = super::without_password("sftp://:secret@host/home");
        assert_eq!(
            (uri.as_str(), password.as_deref()),
            ("sftp://host/home", Some("secret"))
        );
        for plain in [
            "smb://me@nas/share",
            "smb://nas/a:b@c",
            "/home/me",
            "smb://nas",
        ] {
            assert_eq!(super::without_password(plain), (plain.to_owned(), None));
        }
    }

    /// A thumbnail's size as ffmpeg's filter is shrunk to fit and never enlarged. The view gets
    /// none. Each side is at least 1, as swscale refuses a side of 0, which ffmpeg's own
    /// `force_original_aspect_ratio` gave the short side of a strip 8,000 wide in a box of 256.
    /// The release tests show such a strip's thumbnail 1 high, made by a real ffmpeg.
    #[test]
    fn fits_ffmpeg_frames() {
        let fit = "min(1,min(256/iw,256/ih))";
        assert_eq!(
            super::ffmpeg_scale_filter(Some([256, 256])).unwrap(),
            format!("scale='max(1,trunc(iw*{fit}))':'max(1,trunc(ih*{fit}))'")
        );
        assert_eq!(super::ffmpeg_scale_filter(None), None);
        let fit = "min(1,min(1/iw,1/ih))";
        assert_eq!(
            super::ffmpeg_scale_filter(Some([0, 0])).unwrap(),
            format!("scale='max(1,trunc(iw*{fit}))':'max(1,trunc(ih*{fit}))'")
        );
        assert!(
            !super::ffmpeg_scale_filter(Some([1, 1]))
                .unwrap()
                .contains("force_")
        );
    }

    /// Two tiles side by side, cut to 1000×500 and turned a quarter, with the keys as the parser
    /// reads them from ffprobe's compact output.
    #[test]
    fn heif_grid_filter() {
        let probe = "stream_group|index=0|type=Tile Grid|c:tile_grid:width=1000|\
            c:tile_grid:height=500|c:tile_grid:horizontal_offset=0|\
            c:tile_grid:vertical_offset=0|c:rotation=-90|\
            t:stream_index=0|t:tile_horizontal_offset=0|t:tile_vertical_offset=0|\
            t:stream_index=1|t:tile_horizontal_offset=512|t:tile_vertical_offset=0\n";
        assert_eq!(
            super::heif_filter(probe).as_deref(),
            Some(
                "[0:0][0:1]xstack=inputs=2:layout=0_0|512_0,crop=1000:500:0:0,\
                 transpose=clock[out]"
            )
        );
        assert_eq!(super::heif_filter("stream|index=0\n"), None);
        // A value that is not a number is left out, and adds no filter of its own.
        let hostile = probe.replace("t:stream_index=1", "t:stream_index=1];movie=x[a");
        assert!(!super::heif_filter(&hostile).unwrap().contains("movie"));
    }

    /// The real size of a frame decoded to the box comes from a tiled HEIF's grid line or from a
    /// video's stream, and both are turned upright by the stored rotation.
    #[test]
    fn sizes_from_the_probe() {
        let grid = "stream_group|index=0|type=Tile Grid|c:tile_grid:width=1000|\
            c:tile_grid:height=500|c:rotation=-90|t:stream_index=0\n";
        assert_eq!(super::heif_size(grid), Some([500, 1000]));
        assert_eq!(super::heif_size("stream|index=0\n"), None);
        assert_eq!(
            super::size_in("width=1920\nheight=1080\n"),
            Some([1920, 1080])
        );
        assert_eq!(
            super::size_in("width=1920\nheight=1080\nrotation=-90\n"),
            Some([1080, 1920])
        );
        assert_eq!(super::size_in("width=0\nheight=1080\n"), None);
        assert_eq!(super::size_in("height=1080\n"), None);
    }

    /// ffprobe output broken in thousands of ways gives no panic, and only numbers go into the
    /// filter.
    #[test]
    fn survives_broken_probes() {
        let probe = "stream_group|index=0|type=Tile Grid|c:tile_grid:width=1000|\
            c:tile_grid:height=500|c:rotation=-90|t:stream_index=0|t:tile_horizontal_offset=0|\
            t:tile_vertical_offset=0|t:stream_index=1|t:tile_horizontal_offset=512|\
            t:tile_vertical_offset=0\n";
        for bytes in crate::support::test_support::broken(probe.as_bytes()) {
            let text = String::from_utf8_lossy(&bytes);
            if let Some(filter) = super::heif_filter(&text) {
                assert!(!filter.contains(';'), "{filter}");
            }
            super::heif_size(&text);
        }
        for bytes in
            crate::support::test_support::broken(b"width=1920\nheight=1080\nrotation=-90\n")
        {
            super::size_in(&String::from_utf8_lossy(&bytes));
        }
    }
}
