//! New XMP sidecars made by themselves when a folder is opened (the setting `new_sidecars`), from
//! the stars, keywords, comments and alt texts inside its images. Edit → Check Sidecars does the
//! same on request, and also adds to the sidecars that are there.

use crate::features::check_sidecars::{is_on, type_of};
use crate::files::file_io::{ListedFile, is_on_a_removable_disk, is_surely_gone, may_write};
use crate::files::jobs::JobWrites;
use crate::metadata::xmp::{self, SidecarFields};
use crate::model::listing::ReadsFirst;
use crate::support::format::{count, thousands};
use crate::support::lang::tr;
use crate::support::threads::{self, Busy, Receiving, Took, Unwaited};
use crate::tf;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

/// The images that one job makes sidecars for. Each job goes through its images in the window's
/// thread as it starts, which took 0.4 s with 500,000 of them, and again after each delete.
const IMAGES_IN_A_JOB: usize = if cfg!(test) { 2 } else { 10_000 };

/// The folder opened last, and the images in it that get a new sidecar.
pub(crate) struct NewSidecars {
    /// The folder, once it is looked in, so that a refresh does not look again.
    looked_in: Option<PathBuf>,
    found_rx: Receiving<Vec<ListedFile>>,
    /// The images found, or put off for other work, until no job runs.
    found: Vec<ListedFile>,
    /// The images whose sidecars are being made, and whether that job was put off for other work.
    in_work: (Vec<ListedFile>, Arc<AtomicBool>),
    /// Whether the user stopped the job, which leaves the images still found without sidecars.
    was_stopped: Arc<AtomicBool>,
    /// The sidecars made in the folder by all its jobs.
    made: Arc<AtomicUsize>,
}

impl Default for NewSidecars {
    fn default() -> Self {
        NewSidecars {
            looked_in: None,
            found_rx: Receiving::none(),
            found: Vec::new(),
            in_work: Default::default(),
            was_stopped: Arc::default(),
            made: Arc::default(),
        }
    }
}

impl NewSidecars {
    /// Nothing of the folder looked in, which is left. The job in it goes on, and says nothing
    /// when it is put off. The images after it wait until the folder is opened again.
    fn left(&mut self) -> Self {
        NewSidecars {
            in_work: (Vec::new(), std::mem::take(&mut self.in_work.1)),
            ..NewSidecars::default()
        }
    }
}

impl crate::App {
    /// Looks in a folder just opened for images that hold what no sidecar has, once the folder,
    /// the images and the thumbnails on screen are read, and makes a sidecar for each. The images
    /// of the open folder itself are looked in, not those of its subfolders, and none of a
    /// collection or of several folders shown together. It is called with every look at the
    /// background work, and does something once for each folder opened. The folder open when the
    /// setting is turned on is not looked in.
    pub(crate) fn make_new_sidecars(&mut self, ctx: &egui::Context) {
        let is_one_folder = self.folder.collection().is_none() && self.folder.folders().is_empty();
        // A `--remote … --wait` is answered once nothing is written, so it would wait for these.
        let is_working = self.working_besides_image() || self.remote.awaits_an_outcome();
        let new = self.dialogs.new_sidecars();
        if !self.config.new_sidecars || !is_one_folder {
            let open = is_one_folder.then(|| self.folder.dir());
            if new.looked_in.as_deref() != open || new.found_rx.is_some() || !new.found.is_empty() {
                *new = new.left();
                new.looked_in = open.map(Path::to_path_buf);
            }
            return;
        }
        if new.looked_in.as_deref() != Some(self.folder.dir()) {
            // A look in the folder left ends, as nobody waits for its answer.
            *new = new.left();
            let is_read = !self.folder.is_listing()
                && !self.folder.could_not_be_read()
                && !self.list.has_unchecked_entries();
            if is_read && !self.working() && !self.thumbs.is_making_any() {
                self.look_for_new_sidecars(ctx);
            }
            return;
        }
        // A look that broke is not told, as Check Sidecars tells which file breaks it.
        if let Took::Answer(found) = new.found_rx.take() {
            new.found = found;
        }
        if !self.file_operations.jobs().is_empty() {
            return;
        }
        new.in_work.0.clear();
        if new.was_stopped.swap(false, Ordering::Relaxed) {
            new.found.clear();
        }
        if !new.found.is_empty()
            && !self.list.has_unchecked_entries()
            && !self.window.is_closing()
            && !is_working
        {
            let rest = new.found.len().saturating_sub(IMAGES_IN_A_JOB);
            let files = new.found.split_off(rest);
            self.write_new_sidecars(ctx, files);
        }
    }

    /// Reads, in the background, the images of the open folder that are of the file types chosen in
    /// Check Sidecars and have no sidecar.
    // shortcut: the names of all the images are gone through in the window's thread, once for each
    // folder opened; do it over several frames if a folder of 500,000 RAW files is felt.
    fn look_for_new_sidecars(&mut self, ctx: &egui::Context) {
        let dir = self.folder.dir().to_path_buf();
        let changed = &self.config.check_sidecars_types;
        let mut types = std::collections::HashMap::new();
        let mut files = Vec::new();
        for (i, name) in self.list.files().iter().enumerate() {
            let name = Path::new(name);
            let extension = name.extension().unwrap_or_default();
            let is_chosen = *types.entry(extension).or_insert_with(|| {
                let kind = type_of(extension);
                kind.is_read && is_on(&kind, changed)
            });
            if is_chosen && name.parent() == Some(Path::new("")) {
                files.push(self.listed_file(i));
            }
        }
        let (tx, found) = mpsc::channel();
        let new = self.dialogs.new_sidecars();
        new.found_rx = Receiving::of(found);
        new.looked_in = Some(dir.clone());
        let (is_wanted, ctx) = (new.found_rx.is_waited_for(), ctx.clone());
        let gate = ReadsFirst::for_files_anywhere(self.decoding.images_awaited());
        threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
            let _ = tx.send(images_for_new_sidecars(&dir, files, gate, is_wanted));
            ctx.request_repaint();
        });
    }

    /// Stops the making of new sidecars, which nobody asked for, for work that somebody did. It
    /// goes on once no job runs, unless the user has stopped it already. The images done by then
    /// have their sidecars and are passed over.
    pub(crate) fn put_off_new_sidecars(&mut self) {
        let is_stopped = self.file_operations.is_making_of_new_sidecars_stopped();
        let new = self.dialogs.new_sidecars();
        let (files, is_put_off) = std::mem::take(&mut new.in_work);
        // Noted before the job is asked to stop, or it could take that for the user's Stop.
        is_put_off.store(true, Ordering::Relaxed);
        match is_stopped && !files.is_empty() {
            true => new.found.clear(),
            false => new.found.extend(files),
        }
        self.file_operations.stop_making_new_sidecars();
    }

    /// Makes a sidecar for each of `files`, as a job in the status bar that can be stopped. The
    /// stars given in Glimt go into it when the setting writes them to sidecars. When it does not,
    /// an image with stars in Glimt gets no stars, as those inside it are not the user's. The last
    /// job of the folder tells how many were made in all.
    pub(super) fn write_new_sidecars(&mut self, ctx: &egui::Context, files: Vec<ListedFile>) {
        let stars: Vec<Option<u8>> = (files.iter())
            .map(|file| {
                let own = self.own_stars(file.path())?;
                Some(if self.config.xmp_stars { own } else { 0 })
            })
            .collect();
        let is_put_off = Arc::new(AtomicBool::new(false));
        let new = self.dialogs.new_sidecars();
        new.in_work = (files.clone(), is_put_off.clone());
        let is_last = new.found.is_empty();
        let (made, was_stopped) = (new.made.clone(), new.was_stopped.clone());
        let (images, is_put_off_now) = (files.clone(), is_put_off.clone());
        let made_now = made.clone();
        self.send_sidecar_write(
            ctx,
            (tr("Writing sidecars"), JobWrites::NewSidecars),
            files,
            move |k, _| {
                let is_made = xmp::make_sidecar(&images[k], stars[k], &is_put_off_now)?;
                made_now.fetch_add(usize::from(is_made), Ordering::Relaxed);
                Ok(())
            },
            move |failed, job| {
                let is_stopped = job.was_stopped();
                let is_put_off = is_put_off.load(Ordering::Relaxed);
                was_stopped.store(is_stopped && !is_put_off, Ordering::Relaxed);
                match made.load(Ordering::Relaxed) {
                    _ if failed > 0 => Some(tf!(
                        "The sidecar could not be written for {count}",
                        count = count(failed, "file")
                    )),
                    _ if is_put_off => None,
                    _ if is_stopped => Some(job.stopped_text()),
                    n if n == 0 || !is_last => None,
                    n => {
                        made.store(0, Ordering::Relaxed);
                        Some(tf!("Sidecars written: {n}", n = thousands(n)))
                    }
                }
            },
        );
    }
}

/// Returns those of `files`, all in `dir`, that hold what a sidecar takes and have none, while
/// `is_wanted`. In a folder on a share, on a memory card or a USB disk, or that cannot be written
/// to, it returns none and reads none. An image that cannot be read is left out.
fn images_for_new_sidecars(
    dir: &Path,
    mut files: Vec<ListedFile>,
    mut gate: ReadsFirst,
    is_wanted: impl Fn() -> bool,
) -> Vec<ListedFile> {
    let turn = gate.before_work_nobody_waits_for(dir, &is_wanted);
    if turn.is_none()
        || files.is_empty()
        || crate::model::listing::is_on_a_share(dir, false)
        || is_on_a_removable_disk(dir)
        || !may_write(dir).unwrap_or(false)
    {
        return Vec::new();
    }
    files.retain(|file| {
        let lacking = || xmp::lacking(file.path(), None);
        is_wanted()
            && is_surely_gone(&xmp::sidecar(file.path()))
            && crate::images::decode::catch_panic_as_error(lacking)
                .is_ok_and(|lacking| lacking.has_any_of(SidecarFields::ALL))
    });
    files
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::{app_on, run_background_until, temp_dir};

    /// With the setting on, a folder opened gets new sidecars for the images of the chosen types
    /// that hold something, and those only: not for one that has a sidecar, one in a subfolder
    /// or one that holds nothing. A refresh makes none, and with the setting off none are made.
    #[test]
    fn a_folder_opened_gets_new_sidecars() {
        let dir = temp_dir();
        let keywords = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        std::fs::create_dir(dir.join("sub")).unwrap();
        for name in ["a.jpg", "b.jpg", "sub/c.jpg"] {
            crate::metadata::xmp::jpeg_holding(&dir.join(name), keywords);
        }
        image::RgbImage::new(4, 4).save(dir.join("d.jpg")).unwrap();
        std::fs::write(dir.join("b.jpg.xmp"), "another program's").unwrap();
        let before = std::fs::read(dir.join("a.jpg")).unwrap();
        let (mut app, ctx) = app_on(&dir);
        app.config.auto_refresh = false;
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        let looks = |app: &mut crate::App| {
            assert!(run_background_until(app, &ctx, |a| !a.working() && !a.thumbs.is_making_any()));
            // The look, and then the writes, begin and end within these.
            assert!(run_background_until(app, &ctx, |a| {
                let new = a.dialogs.new_sidecars_seen();
                let is_done = new.looked_in.is_some() && new.found_rx.is_none();
                (!a.config.new_sidecars || (is_done && new.found.is_empty()))
                    && a.file_operations.jobs().is_empty()
            }));
        };
        looks(&mut app);
        let made = dir.join("a.jpg.xmp");
        assert!(!made.exists(), "the setting is off");

        app.config.check_sidecars_types = "JPEG".into();
        app.config.new_sidecars = true;
        looks(&mut app);
        assert!(!made.exists(), "the folder was open already");
        app.config.check_sidecars_types.clear();
        app.dialogs.new_sidecars().looked_in = None;
        looks(&mut app);
        assert!(!made.exists(), "JPEG files are not chosen");
        app.config.check_sidecars_types = "JPEG".into();
        app.dialogs.new_sidecars().looked_in = None;
        looks(&mut app);
        let text = std::fs::read_to_string(&made).unwrap();
        assert!(text.contains("Oslo"), "{text}");
        let of_b = std::fs::read(dir.join("b.jpg.xmp")).unwrap();
        assert_eq!(of_b, b"another program's");
        for name in ["d.jpg.xmp", "sub/c.jpg.xmp"] {
            assert!(!dir.join(name).exists(), "{name}");
        }
        assert_eq!(std::fs::read(dir.join("a.jpg")).unwrap(), before);

        std::fs::remove_file(&made).unwrap();
        app.start_listing(&ctx);
        assert!(run_background_until(&mut app, &ctx, |a| !a
            .folder
            .is_listing()));
        looks(&mut app);
        assert!(!made.exists(), "a refresh made it again");
    }

    /// Making the sidecars nobody asked for refuses no other work, and none is held back by it. It
    /// stops for that work and goes on afterwards, says nothing of an image that is gone by then,
    /// and leaves out the stars given in Glimt when they are not to be written to sidecars.
    #[test]
    fn new_sidecars_give_way_to_other_work() {
        let dir = temp_dir();
        let keywords = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            crate::metadata::xmp::jpeg_holding(&dir.join(name), keywords);
        }
        let (mut app, ctx) = app_on(&dir);
        app.config.new_sidecars = true;
        app.dialogs.new_sidecars().looked_in = Some(app.folder.dir().to_path_buf());
        assert!(run_background_until(&mut app, &ctx, |a| !a.working()));
        #[cfg(feature = "marks")]
        {
            let c = app.listed_file(2);
            app.marks.rate(&[c], 5);
        }
        let files: Vec<_> = (0..3).map(|i| app.listed_file(i)).collect();
        // The first sidecar waits for its lock, so the job runs while other work asks to start.
        let lock = crate::metadata::xmp::lock_sidecar(&dir.join("a.jpg"));
        app.write_new_sidecars(&ctx, files);
        assert_eq!(app.file_operations.jobs().len(), 1);
        assert!(!app.file_operations.is_any_job_running());
        assert!(app.are_free_to_change(&[dir.join("b.jpg")]));
        assert!(app.file_operations.jobs()[0].was_stopped());
        assert_eq!(app.dialogs.new_sidecars_seen().found.len(), 3);
        std::fs::remove_file(dir.join("b.jpg")).unwrap();
        drop(lock);
        let failed = app.window.failed_writes_told();
        assert!(run_background_until(&mut app, &ctx, |a| {
            let new = a.dialogs.new_sidecars_seen();
            new.found.is_empty() && new.in_work.0.is_empty() && a.file_operations.jobs().is_empty()
        }));
        let there = |name: &str| dir.join(name).exists();
        assert!(there("a.jpg.xmp") && !there("b.jpg.xmp") && there("c.jpg.xmp"));
        assert_eq!(app.window.failed_writes_told(), failed);
        let text = std::fs::read_to_string(dir.join("c.jpg.xmp")).unwrap();
        assert!(!text.contains("Rating"), "{text}");

        // A job of a folder left since says nothing when it is put off.
        let lock = crate::metadata::xmp::lock_sidecar(&dir.join("a.jpg"));
        let files: Vec<_> = [0, 2].map(|i| app.listed_file(i)).into();
        app.write_new_sidecars(&ctx, files);
        let new = app.dialogs.new_sidecars();
        *new = new.left();
        let is_put_off = new.in_work.1.clone();
        app.put_off_new_sidecars();
        assert!(is_put_off.load(super::Ordering::Relaxed));
        assert!(app.dialogs.new_sidecars_seen().found.is_empty());
        drop(lock);
    }

    /// Many images are taken in jobs of a few. The last of these tells how many sidecars all of
    /// them made, and a Stop in one of them ends them all.
    #[test]
    fn many_images_are_taken_a_few_at_a_time() {
        let dir = temp_dir();
        let keywords = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        let names = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"];
        for name in names {
            crate::metadata::xmp::jpeg_holding(&dir.join(name), keywords);
        }
        let made = || {
            let is_made = |name: &&str| dir.join(format!("{name}.xmp")).exists();
            names.iter().filter(|name| is_made(name)).count()
        };
        let (mut app, ctx) = app_on(&dir);
        app.config.new_sidecars = true;
        app.dialogs.new_sidecars().looked_in = Some(app.folder.dir().to_path_buf());
        let files: Vec<_> = (0..5).map(|i| app.listed_file(i)).collect();
        let is_done = |a: &crate::App| {
            a.dialogs.new_sidecars_seen().found.is_empty() && a.file_operations.jobs().is_empty()
        };

        // The last two are taken first, and "d.jpg" waits for its lock. Other work that comes right
        // after the Stop does not have it go on.
        for is_other_work_next in [true, false] {
            let _ = std::fs::remove_file(dir.join("d.jpg.xmp"));
            let lock = crate::metadata::xmp::lock_sidecar(&dir.join("d.jpg"));
            app.dialogs.new_sidecars().found = files.clone();
            let has_begun = |a: &crate::App| !a.file_operations.jobs().is_empty();
            assert!(run_background_until(&mut app, &ctx, has_begun));
            assert_eq!(app.dialogs.new_sidecars_seen().found.len(), 3);
            app.file_operations.stop_jobs();
            if is_other_work_next {
                app.put_off_new_sidecars();
            }
            drop(lock);
            assert!(run_background_until(&mut app, &ctx, is_done));
            assert!(made() <= 1, "{} made after the Stop", made());
        }

        app.dialogs.new_sidecars().found = files;
        assert!(run_background_until(&mut app, &ctx, is_done));
        assert_eq!(made(), 5);
        let told = app.notice.text().unwrap_or_default();
        assert!(told.contains('5'), "{told}");
    }

    /// Nothing is made on a share or in a folder that cannot be written to, nor for an image that
    /// got a sidecar from another program after the look.
    #[test]
    fn no_sidecar_is_made_where_none_belongs() {
        use super::images_for_new_sidecars;
        let dir = temp_dir();
        let keywords = "><dc:subject><rdf:Bag><rdf:li>Oslo</rdf:li></rdf:Bag></dc:subject>";
        let image = dir.join("a.jpg");
        crate::metadata::xmp::jpeg_holding(&image, keywords);
        let (app, _) = app_on(&dir);
        let found = |is_wanted: bool| {
            let gate = super::ReadsFirst::for_files_anywhere(app.decoding.images_awaited());
            images_for_new_sidecars(&dir, vec![app.listed_file(0)], gate, || is_wanted).len()
        };
        assert_eq!((found(true), found(false)), (1, 0));
        std::fs::write(dir.join("a.jpg.xmp"), "another program's").unwrap();
        let is_made = |is_put_off: bool| {
            let file = app.listed_file(0);
            crate::metadata::xmp::make_sidecar(&file, None, &is_put_off.into()).unwrap()
        };
        assert!(!is_made(false));
        assert_eq!(found(true), 0);
        std::fs::remove_file(dir.join("a.jpg.xmp")).unwrap();
        assert!(!is_made(true), "put off");
        let set_mode = |mode| {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
            std::fs::set_permissions(&dir, mode).unwrap();
        };
        set_mode(0o555);
        // Root writes there all the same.
        let is_refused = std::fs::File::create(dir.join("x")).is_err();
        let found_there = found(true);
        set_mode(0o755);
        assert_eq!(found_there == 0, is_refused, "in a folder not writable");
        crate::files::new_names::test_mount(&dir, Some("cifs"));
        assert_eq!(found(true), 0, "on a share");
    }
}
