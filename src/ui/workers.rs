//! The background workers: decoding thumbnails, and what the window collects from every background
//! job each frame.

use crate::images::colour::srgb_to_display;
use crate::images::decode::color_image;
use crate::model::listing;
use crate::support::format::ShownText;
use crate::support::lang::tr;
use crate::support::threads::lock_even_if_poisoned;
use crate::support::threads::{
    CPU_CHANGED, STUCK_AFTER, Told, Took, cores, spawn_worker_pool, thumb_threads,
};
use crate::ui::file_list::LARGE_THUMBS;
use crate::ui::file_list::OnScreenFiles;
use crate::{features::remote, images::thumbs, tf};
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, mpsc};

impl crate::App {
    /// What the frame does with the background work and the rest of the desktop: it takes the
    /// answers (`receive_answers`), and then what needs a frame: dropped files, the focus, the
    /// clipboard, the busy pointer, the sizes and listings to start, the slideshow's step and the
    /// failed writes to show. The remote commands are taken in `logic` (main.rs) instead.
    pub(crate) fn poll_background(&mut self, ctx: &egui::Context) {
        self.decoding
            .set_max_side(ctx.input(|i| i.max_texture_side) as u32);
        self.receive_answers(ctx);
        // A write found a name that another file has taken since the folder was read, and left
        // that file alone. The folder is read again, and the marks, which showed the change
        // before it was written.
        if self.folder.take_list_is_old() {
            #[cfg(feature = "marks")]
            self.marks.read_again();
            match self.a_job_works_in_the_places_shown() {
                true => self.folder.read_whole_after_rest(),
                false => self.start_listing(ctx),
            }
        }
        self.sum_selection_size(ctx);
        self.sum_match_size(ctx);
        // --slideshow: once the folder is read, so that random order picks from all of it, or
        // while its tree is read in parts, which the slideshow plays as they come.
        let listed = !self.folder.is_listing() || self.folder.reads_tree_in_parts();
        if self.slideshow.starts_now(listed) {
            self.start_slideshow(ctx);
        }
        self.follow_focus(ctx);
        if let Some((img, _pointer)) = self.file_operations.take_image() {
            ctx.copy_image(img);
        }
        self.open_dropped_file(ctx);
        if self.working() {
            ctx.set_cursor_icon(egui::CursorIcon::Progress);
        }
        let changed = self.folder.changed_on_disk() && self.config.auto_refresh;
        // While a delete, a move or a rename takes files out of the folders shown, each file that
        // goes is a change, and the list already follows the job. So the changes wait for its
        // end, which draws a frame. F5, and what an operation asks for (`Folder::read_again`),
        // read at once. Before, a long delete on a share had its tree read again and again, and
        // each read made the delete slower (#418).
        match self.folder.rest_of_the_change(changed) {
            Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
            Some(_) if !self.a_job_works_in_the_places_shown() => self.folder.read_the_changes(),
            _ => {}
        }
        if self.folder.wants_relist() && !self.folder.is_listing() {
            self.relist_changes(ctx);
        }
        self.sum_folder_when_owed(ctx);
        self.slideshow_tick(ctx);
        self.look_for_updates(ctx);
        if let Some(all) = self.folder.take_together() {
            self.open_folders(ctx, all);
        }
        // The failed writes go last, under the notice of this frame, so that no other notice
        // hides them. They stay under the later notices until they have been on the screen
        // long enough.
        // A failure that forgot a close that waited makes the close's notice untrue, as the
        // window stays open, so that notice goes, also when it came in this frame.
        if self.window.is_close_notice_untrue() {
            self.notice.clear_if_it_tells_of_a_close();
        }
        let failed = self.window.take_failed_writes_to_show();
        self.notice.show_failed_writes(failed);
    }

    /// Takes every answer that background threads and the desktop sent: decoded images and
    /// thumbnails, the place looked up, the folder listing, the mount, saves, reports, the
    /// window's name and the file dialog's answer. `receive_remote` calls this first, and
    /// `logic` calls that also while the window is minimized or hidden and runs no `ui`. So a
    /// busy pointer that an answer holds goes then too, and a `--remote` command that waits
    /// for the work (`--wait`, a select, `name`) is answered. Before, these were taken only in
    /// `ui`, and such a command to a hidden window got no answer until it was shown again.
    pub(crate) fn receive_answers(&mut self, ctx: &egui::Context) {
        if let Some(note) = crate::files::file_io::take_other_names_note() {
            self.notice.give(note);
        }
        self.receive_desktop(ctx);
        self.receive_window_name(ctx);
        #[cfg(feature = "marks")]
        self.receive_marks(ctx);
        self.folder.receive_sort_folders();
        self.folder.receive_changes();
        self.info_panel.receive_keyword_tree();
        self.receive_decoded(ctx);
        self.receive_thumbs(ctx);
        self.receive_listing(ctx, std::time::Duration::ZERO);
        self.receive_sizes();
        self.receive_sizes_and_dates();
        self.receive_real_folders(ctx);
        self.receive_exif_index(ctx);
        self.receive_operation_report(ctx);
        self.receive_file_work(ctx);
        self.receive_mount(ctx);
        self.receive_lightroom();
        self.receive_renames(ctx);
        self.receive_picked(ctx);
        self.receive_saved_theme(ctx);
        self.receive_update_check();
        // After the listing and the renames, which may have checked the list or failed.
        self.settle_sidecar_writes_waiting_for_the_list(ctx);
    }

    /// Takes the marks file read again, and runs a search by marks or stars again when the
    /// marks changed, by this window or another. This is the one place a search follows them,
    /// so a term anywhere in the query (`sunset stars:3`, `-mark:1`) and every way of changing
    /// marks (a key, a Lightroom import, another window) show the new matches.
    #[cfg(feature = "marks")]
    fn receive_marks(&mut self, ctx: &egui::Context) {
        self.marks.receive();
        let changed = self.marks.take_changed();
        // Select Mark selected by the marks held before the read, which came back with others.
        // It selects again only when the user has not changed the selection meanwhile.
        let select_again = match self.marks.is_reading() {
            true => None,
            false => self.list.take_selected_by_mark().filter(|_| changed),
        };
        if changed && self.search.is_about_marks() {
            self.update_search(ctx);
        }
        if let Some(n) = select_again {
            self.select_marked(ctx, n);
        }
    }

    /// The desktop's look and screen profile, once read, and the colour profiles set.
    fn receive_desktop(&mut self, ctx: &egui::Context) {
        let (look, screen) = self.desktop_settings.receive();
        if look {
            self.apply_theme(ctx);
        }
        if screen {
            self.choose_screen_profile(ctx);
        }
        self.receive_profile_changes(ctx);
    }

    /// Takes what file operations finished: their jobs and the files they touch are let go (an
    /// `exif:` or `date:` search then reads the files it waited for), and the saves that worked
    /// or failed are taken. `guard_close` decides a close that waits for the files.
    pub(crate) fn receive_file_work(&mut self, ctx: &egui::Context) {
        // The keywords are written, so a search in the index reads the files it waited for.
        if self.file_operations.drop_ended_jobs() && self.search.indexed_search_waits_for_writes() {
            self.update_search(ctx);
        }
        if self.take_saves_and_check_writing(ctx) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Takes every answer that can tell of a failed write: the error that
    /// `file_io::save_failed` told from any thread, the notices and failures that background
    /// threads sent, and the turns saved. This is the one place they are taken, and
    /// `guard_close` calls it, so each failure is seen before the window closes. It also takes
    /// the warnings of edits made without their lock, which are shown but are not failures.
    pub(crate) fn take_saves(&mut self, ctx: &egui::Context) {
        // `save_failed` and `send_failed_write` printed theirs already.
        if let Some(error) = crate::files::file_io::take_save_error() {
            self.window.keep_failed_write(error);
        }
        // An edit that went on without its lock was made, so its warning is not a failed write:
        // a `--wait` answers done, and a close that waited for the edit goes on. It stays under
        // every notice until a frame has drawn it, so that the notice of the same work ("Saved")
        // or a failed write of the same frame does not hide it.
        for warning in crate::files::file_io::take_lock_warnings() {
            self.notice.keep_until_drawn(warning);
            ctx.request_repaint();
        }
        while let Ok(told) = self.notices.try_recv() {
            // The texts and errors of a `Told::Several` are shown together, as one notice.
            // Given one after the other, each took the place of the one before.
            let (mut texts, mut errors, mut each) = (Vec::new(), Vec::new(), vec![told]);
            while let Some(told) = each.pop() {
                match told {
                    Told::Notice(text) => texts.push(text),
                    Told::Error(failure) => errors.push(failure),
                    Told::FailedWrite(failure) => self.window.keep_failed_write(failure),
                    Told::Several(all) => each.extend(all.into_iter().rev()),
                }
            }
            if !texts.is_empty() || !errors.is_empty() {
                self.notice.give_all(texts, errors);
            }
            ctx.request_repaint();
        }
        while let Some((path, result, _pointer)) = self.file_operations.take_saved() {
            match result {
                Ok(()) => {
                    self.window.forget_turn_tried_at_close();
                    self.written_anew(std::slice::from_ref(&path));
                    self.files_changed(ctx, &[path]);
                }
                Err(failure) => self.tell_failed_write(failure),
            }
        }
    }

    /// The window's focus: this Glimt becomes the one `--remote` talks to, and marks another
    /// window made meanwhile are read.
    fn follow_focus(&mut self, ctx: &egui::Context) {
        let focus = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        let gained = self.window.set_focused(focus);
        // The file that says so is Glimt's own, written in the writer's thread.
        if gained {
            crate::files::file_io::write_later(remote::mark_this_window_focused);
        }
        // Back from another window, which may have marked files meanwhile.
        #[cfg(feature = "marks")]
        if gained {
            self.marks.refresh();
        }
    }

    /// A file or folder dropped on the window opens there, as File → Open would.
    fn open_dropped_file(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| {
            let mut paths = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf());
            paths.find(|p| !p.as_os_str().is_empty())
        });
        if let Some(path) = dropped.filter(|_| !self.window.is_kiosk()) {
            self.visit(ctx, path);
        }
    }

    /// A Lightroom catalog read: the import dialog opens.
    fn receive_lightroom(&mut self) {
        match self.lightroom_catalog_answer.take() {
            Took::Nothing => {}
            Took::Gone => self.tell_background_stopped(tr("Reading the Lightroom catalog")),
            Took::Answer((Ok(import), _pointer)) => self.lightroom = Some(import),
            Took::Answer((Err(e), _pointer)) => self.notice.give_error(e),
        }
    }

    /// Rename Many done, and the renames a crash cut short, found at start.
    pub(crate) fn receive_renames(&mut self, ctx: &egui::Context) {
        match self.file_operations.take_rename_outcome() {
            Took::Answer((Some(job), result, _pointer)) => {
                self.finish_rename_many(ctx, job, result)
            }
            Took::Answer((None, ..)) | Took::Nothing => {}
            // The thread broke, which `run_in_background` told as a failed write, because the
            // names may be half done.
            Took::Gone => {
                if let Some(dropped) = self.send_waiting_sidecar_writes(ctx, None) {
                    self.tell_failed_write(dropped);
                }
                // A listing held while the rename ran may have been read in the middle of it,
                // so the folder is read again, as the rename's report would have had it read.
                self.start_listing(ctx);
            }
        }
        if !self.file_operations.receive_cut_short() {
            self.tell_background_stopped(tr("Looking for renames cut short"));
        }
    }

    /// A background thread ended without its answer (it panicked on something): told, so the
    /// user knows why `what` did not come, instead of a pointer or a dialog waiting for ever.
    pub(crate) fn tell_background_stopped(&mut self, what: ShownText) {
        self.notice
            .give_error(tf!("{what} stopped unexpectedly", what));
    }

    /// Busy pointer while the folder is read (also sorted anew), a share mounted, work done in
    /// the background, or the shown image still decoded.
    pub(crate) fn working(&self) -> bool {
        let decoding = !self.list.files().is_empty()
            && !self.list.loaded_images().contains_key(&self.list.shown())
            && !self.list.decode_errors().contains_key(&self.list.shown());
        decoding || self.working_besides_image()
    }

    /// `working` but for the shown image's decode, which a full-screen slideshow waits on at
    /// every image not preloaded.
    pub(crate) fn working_besides_image(&self) -> bool {
        self.folder.is_listing()
            || self.folder.is_mounting()
            || self.busy.load(Ordering::Relaxed) > 0
    }
}

/// The thumbnail workers, one for each core of which CPU use lets `thumb_threads(workers)`
/// take jobs: so scrolling the list never delays the shown image. They are a pool that replaces
/// a worker stuck on a share that stopped answering (`spawn_worker_pool`). On a share each
/// thumbnail waits first for the images `awaited`
/// (`ReadsFirst::before_work_nobody_waits_for`), because a thumbnail reads its file whole, as
/// much as the image awaited.
#[allow(clippy::type_complexity)] // the two channels' types, each used once, read best whole
pub(crate) fn spawn_thumbnailers(
    ctx: &egui::Context,
    workers: usize,
    (rotate, awaited): (&Arc<AtomicBool>, &listing::ImagesAwaited),
    on_screen: &OnScreenFiles,
    save: &Arc<AtomicBool>,
) -> (
    mpsc::Sender<(PathBuf, PathBuf, u64)>,
    mpsc::Receiver<(PathBuf, u64, Option<Option<egui::ColorImage>>)>,
) {
    let (thumb_jobs, thumb_rx) = mpsc::channel::<(PathBuf, PathBuf, u64)>();
    let (tx, thumbs_done) = mpsc::channel();
    let (on_screen, rotate, save, ctx, awaited) = (
        on_screen.clone(),
        rotate.clone(),
        save.clone(),
        ctx.clone(),
        awaited.clone(),
    );
    spawn_worker_pool(
        cores(),
        STUCK_AFTER,
        thumb_rx,
        // As many as there are cores; CPU use (thumb_threads) says how many take jobs, so it
        // changes without a restart.
        move |place| {
            let mut idle = lock_even_if_poisoned(&CPU_CHANGED.0);
            while place >= thumb_threads(workers) {
                idle = (CPU_CHANGED.1.wait(idle)).unwrap_or_else(PoisonError::into_inner);
            }
        },
        |(path, listed, _): &(PathBuf, PathBuf, u64)| {
            Some((thumbnail_set_aside_by(path, listed)?, path.clone()))
        },
        // A job goes by its file, as the decoders' do, because a listing (a tree's next part)
        // moves the files while the jobs wait.
        move |(path, _, n): (PathBuf, PathBuf, u64)| {
            // A thumbnail scrolled away is not made, also when it scrolled away while the
            // thumbnail waited at the gate.
            let is_wanted = || {
                (lock_even_if_poisoned(&on_screen).iter()).any(|v| v.binary_search(&path).is_ok())
            };
            let turn = listing::ReadsFirst::for_files_anywhere(&awaited)
                .before_work_nobody_waits_for(&path, is_wanted);
            let result = turn.map(|_turn| {
                let (rotate, save) = (rotate.load(Ordering::Relaxed), save.load(Ordering::Relaxed));
                let large = LARGE_THUMBS.load(Ordering::Relaxed);
                thumbs::thumbnail(&path, rotate, save, large)
                    .ok()
                    // sRGB in the shared cache; to the screen only to be shown.
                    .map(|img| color_image(srgb_to_display(img.into())))
            });
            let _ = tx.send((path, n, result));
            #[allow(unsafe_code)]
            // SAFETY: as for the image workers above.
            unsafe {
                libc::malloc_trim(0)
            };
            ctx.request_repaint();
        },
    );
    (thumb_jobs, thumbs_done)
}

/// Returns the folder a thumbnail of `path` is set aside by while a worker is stuck there
/// (`spawn_worker_pool`): in a tree (Include Subfolders), `listed`, the folder opened, or the
/// mount of a share mounted inside the tree that holds the file (`listing::mount_point`), and
/// in a collection or several folders, listed under "/", the file's own folder. Returns `None`
/// when the file's folder holds a link, which may lead elsewhere than the share that stopped
/// answering. Before, a local file beside a link into a stalled share waited for that share,
/// and a tree's local files waited for a stalled share mounted inside it (#264). Before, too, a
/// tree was set aside by each subfolder, so thumbnails from more than `MOST_STUCK` subfolders
/// of a stalled share gave up every worker (#154).
fn thumbnail_set_aside_by(path: &std::path::Path, listed: &std::path::Path) -> Option<PathBuf> {
    let folder = path.parent()?;
    if listing::holds_links(folder) {
        return None;
    }
    if listed.parent().is_none() || !folder.starts_with(listed) {
        return Some(folder.to_owned());
    }
    let mount = listing::mount_point(path);
    Some(match mount.starts_with(listed) {
        true => mount,
        false => listed.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::{app_on, contract_folder};

    /// The thumbnails of a folder of plain files are set aside by that folder, and those of a
    /// folder that holds a link to a file are never set aside, as the listing found the link.
    #[test]
    fn thumbnails_beside_a_link_are_never_set_aside() {
        use crate::model::listing::{Types, list_folder};
        let plain = contract_folder("set-aside-plain");
        let linked = contract_folder("set-aside-linked");
        std::os::unix::fs::symlink(plain.join("a.png"), linked.join("link.png")).unwrap();
        let types = Types {
            images: true,
            raw: false,
            videos: false,
            hidden: false,
        };
        list_folder(&plain, types).unwrap();
        list_folder(&linked, types).unwrap();
        assert_eq!(
            super::thumbnail_set_aside_by(&plain.join("a.png"), &plain),
            Some(plain.clone())
        );
        assert_eq!(
            super::thumbnail_set_aside_by(&linked.join("a.png"), &linked),
            None
        );
        std::fs::remove_dir_all(plain).unwrap();
        std::fs::remove_dir_all(linked).unwrap();
    }

    /// The thumbnails of a tree (Include Subfolders) are set aside by the folder opened, so a
    /// stalled share gives up one worker however many subfolders the thumbnails come from. Those
    /// of a collection, listed under "/", go by their own folders. Before, each subfolder gave
    /// up a worker of its own, until `MOST_STUCK` were stuck (#154).
    #[test]
    fn a_trees_thumbnails_are_set_aside_by_the_folder_opened() {
        use std::path::{Path, PathBuf};
        let share = Path::new("/set-aside-share-not-listed");
        for n in 0..40 {
            let path = share.join(format!("d{n}/x.jpg"));
            assert_eq!(
                super::thumbnail_set_aside_by(&path, share),
                Some(share.to_owned())
            );
        }
        assert_eq!(
            super::thumbnail_set_aside_by(&share.join("d1/x.jpg"), Path::new("/")),
            Some(PathBuf::from("/set-aside-share-not-listed/d1"))
        );
    }

    /// In a tree with a share mounted inside it, the share's thumbnails are set aside by its
    /// mount and the others by the folder opened, so a stalled share holds back only its own.
    /// Before, the whole tree's thumbnails were set aside by the folder opened, and its local
    /// files waited for the share (#264).
    #[test]
    fn a_share_inside_a_tree_sets_aside_only_its_own_thumbnails() {
        use crate::files::file_ops::test_mount;
        let tree =
            std::env::temp_dir().join(format!("glimt-test-set-aside-tree-{}", std::process::id()));
        let nas = tree.join("nas");
        test_mount(&nas, Some("cifs"));
        let set_aside_by = |path: &str| super::thumbnail_set_aside_by(&tree.join(path), &tree);
        assert_eq!(set_aside_by("nas/d/x.jpg"), Some(nas.clone()));
        assert_eq!(set_aside_by("nas/x.jpg"), Some(nas.clone()));
        assert_eq!(set_aside_by("local/x.jpg"), Some(tree.clone()));
        test_mount(&nas, None);
    }

    /// A minimized window runs `logic` but no `ui`, and takes there every answer of the
    /// background work, such as the bytes a delete freed, so their busy pointer goes. Before,
    /// only `ui` took most of them, and the pointer stayed until the window was shown again.
    /// `poll_background` takes no answer of its own beside `receive_answers`, so a new one is
    /// taken in `logic` too.
    #[test]
    fn answers_that_need_no_frame_are_taken_without_one() {
        let dir = contract_folder("answers-without-a-frame");
        let (mut app, ctx) = app_on(&dir);
        app.status_bar.freed_sender().send(1).unwrap();
        assert!(app.working_besides_image());
        app.receive_remote(&ctx);
        assert!(!app.working_besides_image());
        let body_of = |text: &'static str, name: &str| {
            let body = &text[text.find(&format!("fn {name}(")).unwrap()..];
            body[..body.find("\n    }\n").unwrap()].to_owned()
        };
        let logic = body_of(include_str!("../main.rs"), "logic");
        assert!(logic.contains("self.receive_remote(ctx);"));
        let remote = body_of(include_str!("../features/remote.rs"), "receive_remote");
        assert!(remote.contains("self.receive_answers(ctx);"));
        let sources = crate::support::source_rules::rust_sources();
        assert_eq!(answers_taken_in(&sources), Vec::<String>::new());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The check above finds an answer taken by type, not by the name of the call: through a
    /// part's method of any name that takes from a `Receiving`, from a `Receiver` with
    /// `try_iter`, or from a slot behind a mutex, however deep, but not through a method that
    /// takes nothing or a take that needs the frame. Before, a take was found by a few names on
    /// `poll_background`'s own lines, so `self.x.answer()` or `.try_iter()` passed (#188). Those
    /// names are still found there, as a take of a flag or a slot (`self.x.take_done()`), and a
    /// function that `receive_answers` reaches is passed over only in its own file.
    #[test]
    fn finds_every_spelling_of_an_answer_taken() {
        let text = "pub(crate) struct Receiving {\n    x: u8,\n}\n\
            impl Receiving {\n    fn take(&mut self) {}\n}\n\
            struct Part {\n    rx: Receiving,\n    slot: Arc<Mutex<Option<u8>>>,\n    \
            flag: Cell<bool>,\n}\n\
            impl Part {\n    fn poll(&mut self) {\n        self.deeper();\n    }\n    \
            fn deeper(&mut self) {\n        self.rx.take();\n    }\n    \
            fn answer(&mut self) {\n        let x = self.other.try_iter();\n    }\n    \
            fn other(&mut self) {}\n    fn take_image(&mut self) {\n        self.rx.take();\n    }\n    \
            fn settle(&mut self) {\n        self.done();\n    }\n    \
            fn done(&self) -> Option<u8> {\n        lock_even_if_poisoned(&self.slot).take()\n    }\n    \
            fn take_flag(&self) -> bool {\n        self.flag.take()\n    }\n}\n\
            struct App {\n    part: Part,\n}\n\
            impl App {\n    fn poll_background(&mut self) {\n        self.receive_answers();\n        \
            self.part.poll();\n        self.part.answer();\n        self.part.other();\n        \
            self.part.take_image();\n        self.part.settle();\n        \
            self.part.take_flag();\n        y::helper();\n    }\n    \
            fn receive_answers(&mut self) {\n        self.part.poll();\n        helper();\n    }\n}\n\
            fn helper() {\n    rx.try_recv();\n}\n";
        let other = "fn helper() {\n    rx.try_recv();\n}\n";
        let sources = [
            ("x.rs".to_owned(), text.to_owned()),
            ("y.rs".to_owned(), other.to_owned()),
        ];
        let found = ["answer(", "settle(", "helper(", "take_flag("];
        assert_eq!(answers_taken_in(&sources), found);
        // The same take reached from another call than `receive_answers` is found.
        let text = text.replace(
            "self.part.poll();\n        helper();",
            "self.part.other();\n        helper();",
        );
        let sources = [
            ("x.rs".to_owned(), text),
            ("y.rs".to_owned(), other.to_owned()),
        ];
        let found = ["poll(", "answer(", "settle(", "helper(", "take_flag("];
        assert_eq!(answers_taken_in(&sources), found);
    }

    /// Returns the calls of `App::poll_background` in `sources` that take an answer of
    /// background work, however deep: a call that reaches a take of a `Receiving`, of a
    /// standard `Receiver`, or a `take` whose receiver's type is not known (a slot behind a
    /// mutex); and, on its own lines, a call whose
    /// name says it takes (`.take_…(`, `.take()`, `.receive…(`, `.wait(`, `.next()`), as an
    /// answer left in a flag or a static is taken so. The takes that need the frame are left
    /// out: the clipboard's image, a listing started for a list gone old, the folders opened
    /// together, and the failed writes shown last.
    fn answers_taken_in(sources: &[(String, String)]) -> Vec<String> {
        const RECEIVERS_TAKES: [&str; 4] = [".recv(", "try_recv(", ".recv_timeout(", ".try_iter("];
        const TAKES_BY_NAME: [&str; 6] = [
            ".receive", "try_recv", ".take()", ".wait(", ".next()", ".take_",
        ];
        const THE_FRAMES_OWN: [&str; 4] = [
            "take_image(",
            "take_list_is_old(",
            "take_together(",
            "take_failed_writes_to_show(",
        ];
        let takes = |owner: &str, name: &str, code: &str| {
            (owner == "Receiving" && ["take", "next", "wait", "wait_next"].contains(&name))
                || RECEIVERS_TAKES.iter().any(|t| code.contains(t))
        };
        // What `receive_answers` reaches takes its answers in `logic` too, so it is not
        // followed into from another call.
        use crate::support::source_rules::{calls_reaching, code_lines, functions_reached_from};
        let mut in_receive_answers = functions_reached_from(sources, "App", "receive_answers");
        in_receive_answers.retain(|(_, owner, name)| {
            !takes(owner, name, "") && (owner.as_str(), name.as_str()) != ("App", "receive_answers")
        });
        let mut taken = calls_reaching(
            sources,
            "App",
            "poll_background",
            takes,
            &in_receive_answers,
        );
        // The takes by their names on `poll_background`'s own lines.
        for (_, text) in sources {
            let code = code_lines(text);
            let Some(start) = (code.iter()).position(|l| l.contains("fn poll_background(")) else {
                continue;
            };
            let end = (code[start..].iter()).position(|l| l == "    }");
            for line in &code[start + 1..start + end.unwrap_or(1)] {
                for take in TAKES_BY_NAME {
                    for (at, _) in line.match_indices(take) {
                        let rest = line[at..].trim_start_matches('.');
                        let mut name = rest.split(|c: char| !(c.is_alphanumeric() || c == '_'));
                        let name = name.next().unwrap_or_default();
                        let call = format!("{name}(");
                        if call != "receive_answers(" && !taken.contains(&call) {
                            taken.push(call);
                        }
                    }
                }
            }
        }
        taken.retain(|call| !THE_FRAMES_OWN.contains(&call.as_str()));
        taken.dedup();
        taken
    }

    /// A failed write stays on screen when another notice comes in the same frame, and that
    /// notice is shown above it, but not a notice of a frame before. Before, the failure was
    /// given first, and the notice took its place at once. Later the notice was taken away for
    /// the failure, so Add to Collection's "added" was never shown when the collection's write
    /// failed (#301).
    #[test]
    fn a_failed_write_is_not_hidden_by_a_later_notice() {
        let dir = contract_folder("failure-not-hidden");
        let (mut app, ctx) = app_on(&dir);
        let failed = "Could not save the keywords: test";
        app.tell_failed_write(failed);
        app.notice_sender.send("3 files moved".into()).unwrap();
        app.poll_background(&ctx);
        let shown = format!("3 files moved\n{failed}");
        assert_eq!(app.notice.text(), Some(shown.as_str()));
        assert_eq!(app.notice.error_texts(), [failed]);
        // A notice of a frame before, which was shown already, is taken away for the failure,
        // which would otherwise read as part of it.
        app.notice.give("Saved a.png".into());
        app.poll_background(&ctx);
        app.tell_failed_write("Could not save the marks: test");
        app.poll_background(&ctx);
        let shown = app.notice.text().unwrap_or_default();
        assert!(!shown.contains("Saved a.png"), "{shown:?}");
        assert!(
            shown.ends_with("Could not save the marks: test"),
            "{shown:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two failed writes of one frame are two messages, each with its own heading. Before, they
    /// were joined into one text, and the second was drawn as the first one's detail.
    #[test]
    fn failed_writes_of_one_frame_are_messages_of_their_own() {
        let dir = contract_folder("failures-apart");
        let (mut app, ctx) = app_on(&dir);
        app.tell_failed_write("Could not save the keywords: test");
        app.tell_failed_write("Could not save the marks: test");
        app.poll_background(&ctx);
        assert_eq!(app.notice.messages().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The warning of an edit without its lock stays under every notice of the frame that takes
    /// it, the "Saved" of the same work, a failed write and a key's notice after them among
    /// them, and under a notice soon after that frame is drawn. Before, it was given as a plain
    /// notice, and the notice that came with it in the same frame took its place before it was
    /// ever shown. Later it was kept for one drawn frame, and a notice some milliseconds after
    /// hid it, as it did a failed write.
    #[test]
    fn a_lock_warning_is_not_hidden_by_a_notice_of_the_same_frame() {
        let dir = contract_folder("lock-warning-not-hidden");
        let (mut app, ctx) = app_on(&dir);
        // A folder where the lock file goes cannot be opened as one, as on a share without locks.
        let lock = dir.join(".marks.lock");
        std::fs::create_dir_all(&lock).unwrap();
        assert!(crate::files::file_io::lock_or_tell(&lock).is_none());
        app.notice_sender
            .send("Saved a-cropped.png".into())
            .unwrap();
        app.poll_background(&ctx);
        let shown = app.notice.text().unwrap_or_default().to_owned();
        assert!(shown.contains("Saved a-cropped.png"), "{shown:?}");
        assert!(
            shown.contains("Could not lock"),
            "hidden by the notice: {shown:?}"
        );
        assert_eq!(app.window.failed_writes_told(), 0, "told as a failed write");
        app.tell_failed_write("Could not save the keywords: test");
        app.poll_background(&ctx);
        app.notice.give("A key's notice".into());
        let shown = app.notice.text().unwrap_or_default().to_owned();
        assert!(shown.contains("Could not lock"), "hidden later: {shown:?}");
        // A frame drew them, and a notice soon after still shows them. Only one that comes
        // when they have been on the screen long enough to read takes their place.
        let drawn = std::time::Instant::now();
        app.notice.frame_drawn(drawn);
        app.notice.give("A notice soon after".into());
        let shown = app.notice.text().unwrap_or_default().to_owned();
        assert!(
            shown.contains("Could not lock"),
            "hidden soon after: {shown:?}"
        );
        assert!(shown.contains("Could not save the keywords"), "{shown:?}");
        app.notice
            .frame_drawn(drawn + std::time::Duration::from_secs(6));
        app.notice.give("The next frame's notice".into());
        assert_eq!(app.notice.text(), Some("The next frame's notice"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
