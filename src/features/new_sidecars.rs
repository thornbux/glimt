//! New XMP sidecars made by themselves when a folder is opened (the setting `new_sidecars`), from
//! the stars, keywords, comments and alt texts inside its images. Edit → Check Sidecars does the
//! same on request, and also adds to the sidecars that are there.

use crate::features::check_sidecars::{is_on, type_of};
use crate::files::file_io::{ListedFile, is_on_a_removable_disk, is_surely_gone, may_write};
use crate::metadata::xmp::{self, SidecarFields};
use crate::model::listing::ReadsFirst;
use crate::support::format::{count, thousands};
use crate::support::lang::tr;
use crate::support::threads::{self, Busy, Receiving, Took, Unwaited};
use crate::tf;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

/// The folder opened last, and the images in it that get a new sidecar.
pub(crate) struct NewSidecars {
    /// The folder, once it is looked in, so that a refresh does not look again.
    looked_in: Option<PathBuf>,
    found_rx: Receiving<Vec<ListedFile>>,
    /// The images found, until no other file operation runs.
    found: Vec<ListedFile>,
}

impl Default for NewSidecars {
    fn default() -> Self {
        NewSidecars {
            looked_in: None,
            found_rx: Receiving::none(),
            found: Vec::new(),
        }
    }
}

impl crate::App {
    /// Looks in a folder just opened for images that hold what no sidecar has, once the folder,
    /// the images and the thumbnails on screen are read, and makes a sidecar for each. The images
    /// of the open folder itself are looked in, not those of its subfolders, and none of a
    /// collection or of several folders shown together. It is called with every look at the
    /// background work, and does something once for each folder opened.
    pub(crate) fn make_new_sidecars(&mut self, ctx: &egui::Context) {
        let is_one_folder = self.folder.collection().is_none() && self.folder.folders().is_empty();
        let new = self.dialogs.new_sidecars();
        if !self.config.new_sidecars || !is_one_folder {
            if new.looked_in.is_some() {
                *new = NewSidecars::default();
            }
            return;
        }
        if new.looked_in.as_deref() != Some(self.folder.dir()) {
            // A look in the folder left ends, as nobody waits for its answer.
            *new = NewSidecars::default();
            let is_read = !self.folder.is_listing() && !self.list.has_unchecked_entries();
            if is_read && !self.working() && !self.thumbs.is_making_any() {
                self.look_for_new_sidecars(ctx);
            }
            return;
        }
        // A look that broke is not told, as Check Sidecars tells which file breaks it.
        if let Took::Answer(found) = new.found_rx.take() {
            new.found = found;
        }
        if !new.found.is_empty() && !self.file_operations.is_any_job_running() {
            let found = std::mem::take(&mut new.found);
            self.write_new_sidecars(ctx, found);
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

    /// Makes a sidecar for each of `files`, as a job in the status bar that can be stopped.
    fn write_new_sidecars(&mut self, ctx: &egui::Context, files: Vec<ListedFile>) {
        let files = (files.into_iter())
            .map(|file| {
                let own_stars = self.own_stars(file.path());
                (file, own_stars)
            })
            .collect();
        let made = Arc::new(AtomicUsize::new(0));
        let made_now = made.clone();
        self.write_sidecars(
            ctx,
            tr("Writing sidecars"),
            files,
            move |path, &own_stars| {
                let is_made = xmp::make_sidecar(path, own_stars)?;
                made_now.fetch_add(usize::from(is_made), Ordering::Relaxed);
                Ok(())
            },
            move |failed, job| match made.load(Ordering::Relaxed) {
                _ if failed > 0 => Some(tf!(
                    "The sidecar could not be written for {count}",
                    count = count(failed, "file")
                )),
                _ if job.was_stopped() => Some(job.stopped_text()),
                0 => None,
                n => Some(tf!("Sidecars written: {n}", n = thousands(n))),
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
                    && !a.file_operations.is_any_job_running()
            }));
        };
        looks(&mut app);
        let made = dir.join("a.jpg.xmp");
        assert!(!made.exists(), "the setting is off");

        app.config.new_sidecars = true;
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
        assert!(!crate::metadata::xmp::make_sidecar(&image, None).unwrap());
        assert_eq!(found(true), 0);
        std::fs::remove_file(dir.join("a.jpg.xmp")).unwrap();
        crate::files::new_names::test_mount(&dir, Some("cifs"));
        assert_eq!(found(true), 0, "on a share");
    }
}
