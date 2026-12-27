//! Stars set outside Glimt, in an XMP sidecar or inside the image (the setting `read_xmp_stars`).

use crate::metadata::marks;
use crate::model::listing::{ImagesAwaited, ReadsFirst};
use crate::support::threads::{self, Busy, Receiving, Took, Unwaited, catch_panic};
use crate::ui::file_list::answer_newest_first;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// The most files whose stars are kept, as only the rows on screen are asked about.
const MOST_KEPT: usize = 20_000;

/// The stars that the files on screen hold themselves, each read once, in the background.
#[derive(Default)]
pub(crate) struct FileStars {
    /// The stars by path, `None` while they are read.
    known: HashMap<PathBuf, Option<u8>>,
    asked: Option<mpsc::Sender<((), PathBuf)>>,
    found: Receiving<((), PathBuf, Option<u8>)>,
}

impl FileStars {
    /// Returns the stars that the file at `path` holds, 0 until they are read, which the first
    /// call asks for. On a share the read waits for the images `awaited`.
    fn get(&mut self, (ctx, awaited): (&eframe::egui::Context, &ImagesAwaited), path: &Path) -> u8 {
        if let Some(stars) = self.known.get(path) {
            return stars.unwrap_or(0);
        }
        if self.known.len() >= MOST_KEPT {
            self.forget_all();
        }
        let asked = self.asked.get_or_insert_with(|| {
            let (asked, questions) = mpsc::channel();
            let (found, answers) = mpsc::channel();
            let (ctx, gate) = (ctx.clone(), ReadsFirst::for_files_anywhere(awaited));
            threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
                answer_newest_first(&questions, &found, &ctx, gate, stars_held)
            });
            self.found = Receiving::of(answers);
            asked
        });
        let _ = asked.send(((), path.to_path_buf()));
        self.known.insert(path.to_path_buf(), None);
        0
    }

    /// Takes the stars read in the background, and returns them by path. A file whose question
    /// was dropped is asked about again when it is drawn again.
    fn receive(&mut self) -> Vec<(PathBuf, u8)> {
        let mut read = Vec::new();
        loop {
            match self.found.next() {
                Took::Answer(((), path, Some(stars))) => {
                    self.known.insert(path.clone(), Some(stars));
                    read.push((path, stars));
                }
                Took::Answer(((), path, None)) => drop(self.known.remove(&path)),
                // The thread broke. What it had not answered is asked again.
                Took::Gone => {
                    self.forget(&[]);
                    return read;
                }
                Took::Nothing => return read,
            }
        }
    }

    /// Forgets the stars of `paths`, which changed, and what is still being read, as it may have
    /// been read before the change.
    pub(crate) fn forget(&mut self, paths: &[PathBuf]) {
        self.asked = None;
        self.found = Receiving::none();
        self.known.retain(|_, stars| stars.is_some());
        for path in paths {
            self.known.remove(path);
        }
    }

    /// Forgets every file's stars, so that the rows on screen are read again.
    pub(crate) fn forget_all(&mut self) {
        *self = FileStars::default();
    }
}

impl crate::App {
    /// Returns the (mark bits, stars) shown for the file at `path`: its marks and stars in Glimt,
    /// and with `read_xmp_stars` the stars the file holds itself when Glimt has none for it.
    pub(crate) fn marks_shown(&mut self, path: &Path) -> (u8, u8) {
        let own = self.marks.get(path);
        if !self.config.read_xmp_stars || marks::decides_the_stars(own) {
            return own;
        }
        let awaited = self.decoding.images_awaited().clone();
        (
            own.0,
            self.marks.held_by_files().get((&self.ctx, &awaited), path),
        )
    }

    /// Takes the stars that the files on screen hold. A `stars:` search is run again when it held
    /// other stars of one of them, so that it never finds a file by other stars than its row shows.
    pub(crate) fn receive_file_stars(&mut self, ctx: &eframe::egui::Context) {
        let mut changed = false;
        for (path, stars) in self.marks.held_by_files().receive() {
            if let Ok(name) = path.strip_prefix(self.folder.dir()) {
                changed |= self.search.correct_stars_of(name.as_os_str(), stars);
            }
        }
        if changed && self.search.is_about_marks() {
            self.update_search(ctx);
        }
    }

    /// Gives the search's index the stars that the rows show, after a reading that may have read a
    /// file before its row did. So the search never finds a file by other stars than its row shows.
    pub(crate) fn give_index_the_stars_of_rows(&mut self) {
        for (path, stars) in &self.marks.held_by_files().known {
            if let (Some(stars), Ok(name)) = (stars, path.strip_prefix(self.folder.dir())) {
                self.search.correct_stars_of(name.as_os_str(), *stars);
            }
        }
    }

    /// Turns `read_xmp_stars` on or off. What was read of the files without it goes, as the
    /// index then holds no stars.
    pub(crate) fn set_read_xmp_stars(&mut self, ctx: &eframe::egui::Context, on: bool) {
        self.config.read_xmp_stars = on;
        self.config.save();
        self.marks.held_by_files().forget_all();
        self.search.forget_exif_index();
        self.update_search(ctx);
    }
}

/// Returns the stars that the file at `path` holds itself (`xmp::stars`). A file that cannot be
/// read, or breaks its reader, has none until it is listed again, as in the search's index: asked
/// about at each frame, it would be read at each frame.
pub(crate) fn stars_held(path: &Path) -> Option<u8> {
    let stars = catch_panic(|| crate::metadata::xmp::stars(path)).flatten();
    Some(stars.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::{app_on, run_background_until};
    use crate::ui::actions::Action;

    /// With `read_xmp_stars` the stars in a sidecar show in the list and are found by `stars:`,
    /// also under a "not" and beside stars set in Glimt, which come first. Stars taken off with
    /// Alt+0 stay off. Without the setting, which is the default, nothing is read.
    /// Risk: a search that finds other files than those the list shows stars on, which Select All
    /// and Delete then act on.
    #[test]
    fn stars_in_sidecars_show_and_are_found_with_the_setting() {
        let dir = crate::support::test_support::temp_dir();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbImage::new(2, 2).save(dir.join(name)).unwrap();
        }
        let (mut app, ctx) = app_on(&dir);
        let paths: Vec<_> = (0..3).map(|i| app.path(i)).collect();
        for (path, stars) in paths.iter().zip([4, 5]) {
            crate::metadata::marks::write_xmp(path, stars).unwrap();
        }
        let own = crate::support::test_support::unlisted(&paths[1..2]);
        app.marks.rate(&own, 1);
        let shown = |app: &mut crate::App| -> Vec<String> {
            for i in 0..3 {
                app.mark_text(i);
            }
            let read = |a: &crate::App| a.marks.seen_in_files().known.values().all(Option::is_some);
            assert!(run_background_until(app, &ctx, read));
            (0..3).map(|i| app.mark_text(i).to_string()).collect()
        };
        let found = |app: &mut crate::App, query: &str| {
            app.search.set_query(query);
            app.update_search(&ctx);
            assert!(run_background_until(app, &ctx, |a| !a.search.reads_index()));
            app.list.matches().unwrap().to_vec()
        };
        assert_eq!(shown(&mut app), ["", "★", ""]);
        assert!(
            app.marks.seen_in_files().known.is_empty(),
            "read without the setting"
        );
        assert_eq!(found(&mut app, "stars:1"), [1]);
        assert!(!app.search.has_exif_index(), "read without the setting");

        app.set_read_xmp_stars(&ctx, true);
        assert_eq!(shown(&mut app), ["★★★★", "★", ""]);
        assert_eq!(found(&mut app, "stars:1"), [0, 1]);
        assert_eq!(found(&mut app, "stars:3"), [0]);
        let others: Vec<usize> = (1..app.list.files().len()).collect();
        assert_eq!(found(&mut app, "-stars:3"), others);

        found(&mut app, "stars:1");
        app.list.select([0].into());
        app.run(&ctx, Action::Rate0);
        app.receive_answers(&ctx);
        assert_eq!(app.list.matches().unwrap(), [1], "after Alt+0");
        assert_eq!(shown(&mut app), ["", "★", ""]);

        // Another program gives other stars while a file comes, so the list changes too.
        crate::metadata::marks::write_xmp(&paths[2], 2).unwrap();
        std::fs::copy(&paths[2], dir.join("d.png")).unwrap();
        app.start_listing(&ctx);
        let is_there = |a: &crate::App| a.list.files().len() == 4 && !a.folder.is_listing();
        assert!(run_background_until(&mut app, &ctx, is_there));
        assert_eq!(shown(&mut app), ["", "★", "★★"]);
        // The file that came is unknown to the search until it is read.
        let follows = |a: &crate::App| a.list.matches().is_some_and(|m| *m == [1, 2]);
        assert!(run_background_until(&mut app, &ctx, follows));
        // So does a search on when a sidecar comes and the list stays, for a row not on screen.
        found(&mut app, "-stars:1");
        crate::metadata::marks::write_xmp(&dir.join("d.png"), 5).unwrap();
        app.start_listing(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| {
            !a.folder.is_listing() && !a.search.reads_index()
        }));
        assert_eq!(
            app.list.matches().unwrap(),
            [0],
            "a photo just rated is still found"
        );
        // A reading that read a file before its row did gives the search no older stars.
        assert_eq!(shown(&mut app), ["", "★", "★★"]);
        let name = app.list.files()[2].clone();
        app.search.correct_stars_of(&name, 0);
        app.give_index_the_stars_of_rows();
        assert_eq!(found(&mut app, "-stars:2"), [0, 1]);
        // A file that comes is found while the others are still being read again.
        found(&mut app, "stars:2");
        let _never_ends = app.search.hold_stars_reading();
        std::fs::copy(&paths[2], dir.join("e.png")).unwrap();
        crate::metadata::marks::write_xmp(&dir.join("e.png"), 3).unwrap();
        app.start_listing(&ctx);
        let is_found = |a: &crate::App| a.list.matches().is_some_and(|m| *m == [2, 3, 4]);
        assert!(run_background_until(&mut app, &ctx, is_found));

        app.set_read_xmp_stars(&ctx, false);
        assert_eq!(found(&mut app, "stars:1"), [1]);
    }
}
