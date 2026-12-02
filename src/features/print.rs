//! Printing, as Geeqie's File → Print does it. The images go into a PDF, one or more per page,
//! which CUPS prints (`lp`) or which is saved as a file. The PDF is written here, with the JPEG
//! of each image and the file name under it in Helvetica, which every PDF reader has. Several
//! images on a page make a contact sheet, as in Geeqie.

use crate::files::config::Config;
use crate::files::file_ops::Names;
use crate::images::decode::catch_panic_as_error;
use crate::model::listing::ReadsFirst;
use crate::model::selection::Targets;
use crate::support::format::{ShownText, count, escaped_file_name, escaped_name};
use crate::support::lang::tr;
use crate::support::threads::{self, Busy};
use crate::support::threads::{Receiving, Told, Took};
use crate::ui::dialogs::Pick;
use crate::ui::menus::{DrawShown, PaintShown, ShownChoice, ShownHint, ShownTip};
use crate::{features::print, images::decode, tf};
use eframe::egui;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Paper sizes as (the print_paper setting's value, the label the dialog shows, the size in
/// points of 1/72 inch, portrait). There are office papers, and photo papers in cm. A photo
/// paper's value has no space and no "×", so that it can be typed in the settings file.
pub const PAPERS: [(&str, &str, [f32; 2]); 7] = [
    ("A4", "A4", [595.28, 841.89]),
    ("Letter", "Letter", [612.0, 792.0]),
    ("A3", "A3", [841.89, 1190.55]),
    ("A5", "A5", [419.53, 595.28]),
    ("Legal", "Legal", [612.0, 1008.0]),
    ("10x15cm", "10 × 15 cm", [283.46, 425.2]),
    ("13x18cm", "13 × 18 cm", [368.5, 510.24]),
];

/// The values of print_orientation, which the print dialog writes. Another value turns the
/// paper by the image, as "auto" does.
pub const ORIENTATIONS: [(&str, Orientation); 3] = [
    ("auto", Orientation::Auto),
    ("portrait", Orientation::Portrait),
    ("landscape", Orientation::Landscape),
];

/// Room for the caption below the image, at 9 points.
const CAPTION_HEIGHT: f32 = 18.0;

/// Room for a line of page text at the top or bottom.
const PAGE_TEXT_HEIGHT: f32 = 16.0;

/// The pixels per inch printed. More would only make the PDF larger.
const PPI: f32 = 300.0;

/// Points in a millimetre.
pub const POINTS_PER_MM: f32 = 72.0 / 25.4;

/// Images per page, and their grid on a portrait page as [columns, rows].
pub const PER_PAGE: [(usize, [usize; 2]); 7] = [
    (1, [1, 1]),
    (2, [1, 2]),
    (4, [2, 2]),
    (6, [2, 3]),
    (9, [3, 3]),
    (12, [3, 4]),
    (20, [4, 5]),
];

/// The printer choice that hands the PDF to the desktop's print dialog (the print portal). It
/// is the one in the Flatpak, which has no lpstat or lp. It is the English label, kept as the
/// print_printer setting's value, so it never changes.
pub const SYSTEM_DIALOG: &str = "System print dialog";

/// The printer choice that saves a PDF file instead, kept as the print_printer setting's value.
/// It has a space, which no CUPS printer's name has, as `SYSTEM_DIALOG` does. An empty value
/// means that nothing has been chosen yet, and the dialog then chooses CUPS's default printer.
pub const PDF_FILE: &str = "PDF file";

/// The most images the preview shows, which is the most on one page.
const MAX_PREVIEWS: usize = 20;

/// The long side of an image in the preview, in pixels.
const PREVIEW_PX: u32 = 256;

/// Which way the paper is turned. It goes by the image (one wide image on a page goes
/// landscape, and a sheet stays portrait), or always one way.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Orientation {
    Auto,
    Portrait,
    Landscape,
}

impl Orientation {
    /// Returns the orientation that the print_orientation setting names. An unknown value
    /// gives `Auto`.
    pub fn from(setting: &str) -> Self {
        (ORIENTATIONS.iter().find(|o| o.0 == setting)).map_or(Self::Auto, |o| o.1)
    }
}

/// How the images go on the pages.
#[derive(Clone, Debug)]
pub struct Layout {
    /// The paper in points, portrait.
    pub paper: [f32; 2],
    /// Images on each page (`PER_PAGE`).
    pub per_page: usize,
    pub orientation: Orientation,
    /// Around the page, in points.
    pub margin: f32,
    /// The share of the room it has, for one image on a page. 1 fills it, and 0.5 is half as
    /// wide and high.
    pub scale: f32,
    /// Each image fills its box, cut to it, instead of fitting in it.
    pub fills_cell: bool,
    /// The text at the top and bottom of every page. %page% and %pages% are its numbers.
    pub header: String,
    pub footer: String,
}

impl Layout {
    /// One image a page on `paper`, as large as fits within 10 mm.
    pub fn new(paper: [f32; 2], per_page: usize) -> Self {
        Layout {
            paper,
            per_page,
            orientation: Orientation::Auto,
            margin: 10.0 * POINTS_PER_MM,
            scale: 1.0,
            fills_cell: false,
            header: String::new(),
            footer: String::new(),
        }
    }
}

impl Layout {
    /// The margin on paper of `size`. It is at most a third of the paper's short side, so there
    /// is room left.
    fn margin_on(&self, [w, h]: [f32; 2]) -> f32 {
        self.margin.clamp(0.0, w.min(h) / 3.0)
    }
}

/// One page as laid out, in PDF's points from the bottom left. It holds the page's size, the
/// size of its captions' type, and where each image goes.
#[derive(Debug)]
pub struct Page {
    pub size: [f32; 2],
    pub type_size: f32,
    pub cells: Vec<Cell>,
    /// The lines of the page text at the top and the bottom ([x, baseline, width]), in the
    /// room left for them.
    pub header: [f32; 3],
    pub footer: [f32; 3],
}

/// Where one image goes. It is drawn at `image` ([x, y, w, h]) and cut to `clip`, and its
/// caption is on the line at `caption` ([x, baseline, width]).
#[derive(Debug)]
pub struct Cell {
    pub image: [f32; 4],
    pub clip: [f32; 4],
    pub caption: [f32; 3],
}

/// A PDF being written. It holds where the writing is, and where each object starts, for the
/// table at the end.
struct Pdf<W> {
    out: W,
    at: usize,
    offsets: Vec<usize>,
}

impl<W: Write> Pdf<W> {
    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.out.write_all(bytes)?;
        self.at += bytes.len();
        Ok(())
    }

    fn object(&mut self, num: usize, body: &[u8]) -> std::io::Result<()> {
        self.offsets.resize(self.offsets.len().max(num), 0);
        self.offsets[num - 1] = self.at;
        self.put(format!("{num} 0 obj\n").as_bytes())?;
        self.put(body)?;
        self.put(b"\nendobj\n")
    }
}

/// A writer that tells `watchdog` of each write taken. A full pipe holds the write until lp reads.
struct WatchdogWriter<'a, W: Write> {
    out: W,
    watchdog: &'a crate::files::external::Watchdog,
}

impl<W: Write> Write for WatchdogWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.out.write(bytes)?;
        self.watchdog.feed();
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()?;
        self.watchdog.feed();
        Ok(())
    }
}

/// Images to print, and how.
pub(crate) struct PrintJob {
    pub(crate) paths: Vec<PathBuf>,
    layout: Layout,
    /// The template of the text under each image, if there is one.
    caption: Option<String>,
    /// On both sides of the paper (a printer, not a PDF).
    two_sided: bool,
    rotate: bool,
    copies: u32,
}

/// Where a print job goes: a printer, or a file with the fingerprint of the file at its name
/// when it was picked, or `None` when nothing was there.
pub(crate) enum PrintTo {
    Printer(String),
    File(PathBuf, Option<crate::files::file_io::FileFingerprint>),
}

impl PrintTo {
    /// Whether this is a file whose name Glimt lists as an image, a RAW file or a video. A PDF
    /// written there would replace the image, and the image's sidecar and stars would stay on
    /// the PDF, so such a name is refused before anything is written.
    fn is_an_image(&self) -> bool {
        let every = crate::model::listing::Types {
            images: true,
            raw: true,
            videos: true,
            hidden: true,
        };
        self.is_listed_by(|file| crate::model::listing::is_listed(file, every))
    }

    /// Whether this is a file that `listed` lists, and whose name does not end in ".pdf". An
    /// added format for PDFs makes every PDF listed, but a PDF written over a PDF is what the
    /// user chose, so such a name is never refused.
    fn is_listed_by(&self, listed: impl Fn(&Path) -> bool) -> bool {
        let pdf = |file: &Path| {
            file.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        };
        matches!(self, PrintTo::File(file, _) if !pdf(file) && listed(file))
    }
}

/// The Print dialog (Ctrl+P).
pub(crate) struct PrintDialog {
    paths: Vec<PathBuf>,
    /// The printers and the default, from lpstat in the background. It is `None` until they are
    /// known.
    printers: Option<Vec<String>>,
    printers_rx: Receiving<(Vec<String>, Option<String>)>,
    copies: u32,
    /// The first page's images, small, for the preview, as they come from the background, with
    /// their sizes upright as printed (for %dimensions%). `decoded` is set once all have come.
    previews: Vec<Option<egui::TextureHandle>>,
    sizes: Vec<Option<[usize; 2]>>,
    preview_rx: Receiving<(usize, [usize; 2], egui::ColorImage)>,
    decoded: bool,
    /// Their texts, from the template they were made of. They are made again after it changed.
    captions: Option<(String, Vec<ShownText>)>,
    captions_rx: Receiving<(String, Vec<ShownText>)>,
}

impl crate::App {
    /// File → Print. The dialog chooses the printer or a PDF, the paper, and images or contact
    /// sheets.
    pub(crate) fn print_dialog(&mut self, ctx: &egui::Context) {
        if let Some(mut dialog) = self.print_dialog.take() {
            self.receive_print_answers(ctx, &mut dialog);
            self.ask_captions(ctx, &mut dialog);
            let mut go = false;
            // Enter in a text field (the page text, the template) ends the typing, not the
            // dialog, because it would send the job to the printer with every copy.
            let enter = self.answers(ctx, egui::Key::Enter);
            let modal = egui::Modal::new(egui::Id::unique("print dialog")).show(ctx, |ui| {
                let n = dialog.paths.len();
                ui.show_strong(match n {
                    1 => tr("Print the image").to_owned(),
                    n => tf!("Print {count}", count = count(n, "image")),
                });
                let c = &mut self.config;
                // The first page beside the settings that shape it.
                ui.horizontal_top(|ui| {
                    preview(ui, &dialog, c);
                    print_fields(ui, &mut dialog, c);
                });
                print_texts(ui, c);
                ui.horizontal(|ui| {
                    let label = if saves_pdf(&c.print_printer) {
                        tr("Save PDF… (Enter)")
                    } else {
                        tr("Print (Enter)")
                    };
                    go = crate::ui::menus::button(ui, label).clicked() || enter;
                    if crate::ui::menus::button(ui, tr("Cancel (Esc)")).clicked() {
                        ui.close();
                    }
                });
            });
            if go {
                self.start_print_job(ctx, dialog);
            } else if !modal.should_close() {
                self.print_dialog = Some(dialog);
            }
        }
    }

    /// Takes what the print dialog's threads sent: the printers, the previews and the captions.
    fn receive_print_answers(&mut self, ctx: &egui::Context, dialog: &mut PrintDialog) {
        if let Took::Answer((names, default)) = dialog.printers_rx.take() {
            let c = &mut self.config;
            c.print_printer = chosen_printer(&c.print_printer, &names, default);
            dialog.printers = Some(names);
        }
        loop {
            match dialog.preview_rx.next() {
                Took::Answer((k, size, pixels)) => {
                    let texture =
                        ctx.load_texture(format!("print preview {k}"), pixels, Default::default());
                    (dialog.previews[k], dialog.sizes[k]) = (Some(texture), Some(size));
                }
                // The previews' thread ends after the last one.
                Took::Gone => break dialog.decoded = true,
                Took::Nothing => break,
            }
        }
        match dialog.captions_rx.take() {
            Took::Answer(made) => dialog.captions = Some(made),
            // The names stand in for captions that could not be made. Before, a thread gone was
            // asked again at every frame.
            Took::Gone => {
                dialog.captions = Some((self.config.print_caption_template.clone(), Vec::new()))
            }
            Took::Nothing => {}
        }
    }

    /// Print or Save PDF. It starts the job from the dialog's settings, to the printer or a PDF
    /// file.
    fn start_print_job(&mut self, ctx: &egui::Context, dialog: PrintDialog) {
        self.config.save();
        let c = &self.config;
        let job = PrintJob {
            paths: dialog.paths,
            layout: layout_from_settings(c),
            caption: c.print_caption.then(|| c.print_caption_template.clone()),
            two_sided: c.print_two_sided,
            rotate: c.auto_rotate,
            copies: dialog.copies,
        };
        match c.print_printer.clone() {
            p if saves_pdf(&p) => self.pick(ctx, Pick::SavePdf(job)),
            p => self.print(ctx, job, PrintTo::Printer(p)),
        }
    }

    /// File → Print. It opens the dialog for the selected images, or the shown one. CUPS is
    /// asked for the printers, and the first page's images are decoded small for the preview,
    /// in the background.
    pub(crate) fn open_print(&mut self, ctx: &egui::Context, targets: Targets) {
        let (tx, rx) = mpsc::channel();
        let paths: Vec<PathBuf> = targets.iter().map(|&i| self.path(i)).collect();
        let first: Vec<PathBuf> = paths.iter().take(MAX_PREVIEWS).cloned().collect();
        let (shown_tx, shown_rx) = mpsc::channel();
        // The dialog closed drops the receiver, which stops the previews.
        let preview_rx = Receiving::of(shown_rx);
        let is_wanted = preview_rx.is_waited_for();
        let (rotate, ctx2) = (self.config.auto_rotate, ctx.clone());
        let mut gate = ReadsFirst::for_files_anywhere(self.decoding.images_awaited());
        let ctx = ctx.clone();
        threads::spawn(
            Busy::NoPointer(
                "the list of printers, a look-up nobody waits for, shown when it comes",
            ),
            move || {
                let _ = tx.send(printers());
                ctx.request_repaint();
            },
        );
        threads::spawn(
            Busy::NoPointer(
                "the preview's images, a look-up nobody waits for, shown when it comes",
            ),
            move || {
                for (k, path) in first.iter().enumerate() {
                    // On a share the images that the window waits for are read first.
                    let Some(_turn) = gate.before_work_nobody_waits_for(path, &is_wanted) else {
                        break;
                    };
                    // The preview is in the colours of the print, so a photo with its own profile
                    // looks as on paper.
                    let small = catch_panic_as_error(|| {
                        let (img, icc, size) =
                            decode::decode_shrunk(path, [PREVIEW_PX; 2], rotate)?;
                        Ok((crate::images::colour::to_srgb(img, icc.as_deref()), size))
                    });
                    // When the dialog is gone, the rest are not decoded.
                    if let Ok((img, size)) = small
                        && shown_tx.send((k, size, decode::color_image(img))).is_err()
                    {
                        break;
                    }
                    ctx2.request_repaint();
                }
            },
        );
        self.print_dialog = Some(PrintDialog {
            previews: vec![None; paths.len().min(MAX_PREVIEWS)],
            sizes: vec![None; paths.len().min(MAX_PREVIEWS)],
            decoded: false,
            paths,
            printers: None,
            printers_rx: Receiving::of(rx),
            copies: 1,
            preview_rx,
            captions: None,
            captions_rx: Receiving::none(),
        });
    }

    /// Asks for the text under the first page's images for the preview. It is made again in
    /// the background when the template changed, because each reads EXIF and sidecars from
    /// its file.
    fn ask_captions(&self, ctx: &egui::Context, dialog: &mut PrintDialog) {
        let template = &self.config.print_caption_template;
        let current = dialog.captions.as_ref().is_some_and(|c| &c.0 == template);
        // %dimensions% comes from the decoded sizes, so the captions are made once the previews
        // have them.
        let waiting = template.contains("%dimensions%") && !dialog.decoded;
        if !self.config.print_caption || current || waiting || dialog.captions_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (template, ctx, sizes) = (template.clone(), ctx.clone(), dialog.sizes.clone());
        let mut gate = ReadsFirst::for_files_anywhere(self.decoding.images_awaited());
        let (first, n): (Vec<PathBuf>, usize) = (
            dialog.paths.iter().take(MAX_PREVIEWS).cloned().collect(),
            dialog.paths.len(),
        );
        // The dialog closed drops the receiver, which stops the captions.
        let captions_rx = Receiving::of(rx);
        let is_wanted = captions_rx.is_waited_for();
        threads::spawn(
            Busy::NoPointer(
                "the preview's captions, a look-up nobody waits for, shown when it comes",
            ),
            move || {
                // On a share the images that the window waits for are read first.
                let mut texts = Vec::new();
                for (k, p) in first.iter().enumerate() {
                    let Some(_turn) = gate.before_work_nobody_waits_for(p, &is_wanted) else {
                        return;
                    };
                    texts.push(caption(&template, p, k, n, sizes[k]));
                }
                let _ = tx.send((template, texts));
                ctx.request_repaint();
            },
        );
        dialog.captions_rx = captions_rx;
    }

    /// Print `job` in the background.
    pub(crate) fn print(&mut self, ctx: &egui::Context, job: PrintJob, to: PrintTo) {
        // It counts as writing, as a PDF half made would be lost, its temporary file left beside
        // the one chosen.
        self.run_in_background(ctx, Vec::new(), Names::Kept, move || {
            // Looked up here, as an added format's folder is read for it, and a home folder on
            // a share that stopped answering would hold the window.
            if to.is_an_image() {
                let text = tr("Not saved over an image: choose a name ending in .pdf");
                return Some(Told::Error(text.into()));
            }
            let max = print::max_pixels(&job.layout);
            let failed = std::cell::Cell::new(0);
            let pages = job.paths.iter().enumerate().filter_map(|(k, path)| {
                // As in the viewer, a broken file that makes a decoder panic is a page short,
                // not a PDF half written and the thread gone.
                // The image is shrunk before it goes to sRGB, because a 45 MP photo with its own
                // profile would otherwise need two full-size buffers. A JPEG is decoded at a
                // fraction when that is enough.
                let img = catch_panic_as_error(|| {
                    let (img, icc, size) = decode::decode_shrunk(path, [max, max], job.rotate)?;
                    Ok((crate::images::colour::to_srgb(img, icc.as_deref()), size))
                });
                failed.set(failed.get() + img.is_err() as usize);
                let (img, size) = img.ok()?;
                let text = job
                    .caption
                    .as_deref()
                    .map(|t| print::caption(t, path, k, job.paths.len(), Some(size)));
                Some((img, text))
            });
            // When not one image could be read (HEIC without ffmpeg, say), nothing is sent to
            // the printer, and the file chosen is not replaced by an empty PDF.
            let mut pages = pages.peekable();
            if pages.peek().is_none() {
                let text = tr("No image could be read: nothing printed");
                return Some(Told::Error(text.into()));
            }
            // The PDF is written as it is made, so only one page is in memory, not the whole
            // PDF.
            // shortcut: %pages% is counted from the files picked, so the files that cannot be
            // read can make it too high; read them all first if the count must be exact.
            let total = job.paths.len().div_ceil(job.layout.per_page.max(1));
            let title = format!("Glimt: {}", count(job.paths.len(), "image"));
            let first = pages.peek().map(|(img, _)| [img.width(), img.height()]);
            let (layout, sides) = print::layout_and_sides(&job.layout, job.two_sided, first);
            // The printer chosen in the desktop's print dialog, for the message.
            #[cfg_attr(not(feature = "portals"), allow(unused_mut))] // set by the portal only
            let mut chosen: Option<String> = None;
            let done = match &to {
                #[cfg(feature = "portals")]
                PrintTo::Printer(printer) if printer == print::SYSTEM_DIALOG => {
                    let sent = crate::files::portal::print(job.copies, sides, &title, |w| {
                        print::pdf(pages, &layout, total, w)
                    });
                    match sent {
                        Ok(Some(printer)) => {
                            chosen = Some(printer);
                            Ok(())
                        }
                        Ok(None) => return Some(Told::Notice(tr("Printing cancelled"))),
                        Err(e) => Err(e),
                    }
                }
                PrintTo::Printer(printer) => print::send(printer, job.copies, sides, &title, |w| {
                    print::pdf(pages, &layout, total, w)
                }),
                // The PDF is written beside the file first. The file chosen is replaced only by
                // a whole PDF, after every image was read, because one of them may be the file
                // chosen.
                PrintTo::File(file, at_pick) => {
                    // A link at the name is replaced, not the file it points to, because a
                    // downloaded folder may hold IMG_0001.pdf pointing at any file of the user's.
                    let write = |f: &mut std::fs::File| {
                        let mut out = std::io::BufWriter::new(f);
                        print::pdf(pages, &layout, total, &mut out)?;
                        out.flush()
                    };
                    crate::files::file_io::write_picked_name(file, *at_pick, write)
                        .map_err(|e| ShownText::of_error(&e))
                }
            };
            let to = chosen.map_or(to, PrintTo::Printer);
            // The images, and the pages they fill, because a contact sheet holds several on
            // each.
            let n = job.paths.len() - failed.get();
            let what = match job.layout.per_page {
                1 => count(n, "page"),
                per => tf!(
                    "{images} on {pages}",
                    images = count(n, "image"),
                    pages = count(n.div_ceil(per), "page")
                ),
            };
            let done = done.map(|()| match &to {
                PrintTo::Printer(printer) => {
                    tf!(
                        "{what} sent to {printer}",
                        what,
                        printer = escaped_name(printer)
                    )
                }
                PrintTo::File(file, _) => {
                    tf!("{what} saved in {file}", what, file = escaped_name(file))
                }
            });
            // A PDF file not written is a failed write, which keeps a close that waited for it
            // open, so the user does not take the PDF for saved. A printer's failure leaves no
            // file behind.
            Some(match (done, failed.get(), &to) {
                (Ok(msg), 0, _) => Told::Notice(msg),
                (Ok(msg), f, _) => Told::Error(tf!("{msg}; {f} could not be read", msg, f).into()),
                (Err(e), _, PrintTo::File(..)) => {
                    Told::FailedWrite(tf!("Printing failed: {e}", e).into())
                }
                (Err(e), _, PrintTo::Printer(_)) => {
                    Told::Error(tf!("Printing failed: {e}", e).into())
                }
            })
        });
    }
}

fn grid(per_page: usize) -> [usize; 2] {
    PER_PAGE
        .iter()
        .find(|p| p.0 == per_page)
        .map_or([1, 1], |p| p.1)
}

/// Whether the page for images of `sizes` (pixels) is turned to landscape: always or never by
/// the orientation chosen, and with Automatic when it holds one wide image.
fn is_landscape(layout: &Layout, sizes: &[[u32; 2]]) -> bool {
    let wide = sizes.first().is_some_and(|s| s[0] > s[1]);
    match layout.orientation {
        Orientation::Portrait => false,
        Orientation::Landscape => true,
        Orientation::Auto => layout.per_page == 1 && wide,
    }
}

/// The page for images of `sizes` (pixels), with room for captions if `captions`.
pub fn lay_out_page(layout: &Layout, sizes: &[[u32; 2]], captions: bool) -> Page {
    let one = layout.per_page == 1;
    let landscape = is_landscape(layout, sizes);
    let [pw, ph] = match landscape {
        true => [layout.paper[1], layout.paper[0]],
        false => layout.paper,
    };
    let [cols, rows] = match (landscape, grid(layout.per_page)) {
        (true, [c, r]) => [r, c],
        (false, g) => g,
    };
    // Smaller type, and a gap between the images, on a sheet of several.
    let (size, gap) = if one { (9.0, 0.0) } else { (7.0, 8.0) };
    let m = layout.margin_on([pw, ph]);
    let room = |text: &str| {
        if text.is_empty() {
            0.0
        } else {
            PAGE_TEXT_HEIGHT
        }
    };
    let (top, bottom) = (ph - m - room(&layout.header), m + room(&layout.footer));
    let (cw, ch) = ((pw - 2.0 * m) / cols as f32, (top - bottom) / rows as f32);
    let below = if captions {
        CAPTION_HEIGHT * size / 9.0
    } else {
        0.0
    };
    let scale = if one {
        layout.scale.clamp(0.1, 1.0)
    } else {
        1.0
    };
    let cells = (sizes.iter().enumerate())
        .map(|(k, &[w, h])| {
            let (cx, cy) = (m + (k % cols) as f32 * cw, top - (k / cols + 1) as f32 * ch);
            let (bw, bh) = ((cw - gap) * scale, ((ch - gap - below) * scale).max(1.0));
            let (bx, by) = (
                cx + (cw - bw) / 2.0,
                cy + gap / 2.0 + below + (ch - gap - below - bh) / 2.0,
            );
            let (w, h) = (w.max(1) as f32, h.max(1) as f32);
            let s = match layout.fills_cell {
                true => (bw / w).max(bh / h),
                false => (bw / w).min(bh / h),
            };
            let (dw, dh) = (w * s, h * s);
            let (x, y) = (bx + (bw - dw) / 2.0, by + (bh - dh) / 2.0);
            Cell {
                image: [x, y, dw, dh],
                clip: [bx, by, bw, bh],
                caption: [cx, y.max(by) - size - 4.0, cw - gap],
            }
        })
        .collect();
    Page {
        size: [pw, ph],
        type_size: size,
        cells,
        header: [m, ph - m - 11.0, pw - 2.0 * m],
        footer: [m, m + 3.0, pw - 2.0 * m],
    }
}

/// The longest side in pixels an image needs on a page of `layout`.
pub fn max_pixels(layout: &Layout) -> u32 {
    let [pw, ph] = layout.paper;
    let [cols, rows] = grid(layout.per_page);
    // This is the margin `lay_out_page` uses, because on small photo paper a wide margin is less
    // than asked.
    let m = layout.margin_on([pw, ph]);
    let long = match layout.per_page {
        // Turned to landscape, or cut to fill, its long side may span the paper's.
        1 => pw.max(ph) - 2.0 * m,
        _ => ((pw - 2.0 * m) / cols as f32).max((ph - 2.0 * m) / rows as f32),
    };
    // An image cut to fill its box is drawn larger than the box.
    let fill = if layout.fills_cell { 2.0 } else { 1.0 };
    (long / 72.0 * PPI * fill) as u32
}

/// The text under the image at `path`, `k`th of `n`, from `template`. It has the full screen
/// info's fields, read from the file here as the print job runs, in one line. `size` is the
/// decoded size, upright, where it is known. The file's header says how the image is stored
/// (and for a RAW, its thumbnail). A file that breaks a reader gets no caption, and the print
/// and the other captions go on.
pub fn caption(
    template: &str,
    path: &Path,
    k: usize,
    n: usize,
    size: Option<[usize; 2]>,
) -> ShownText {
    crate::support::threads::catch_panic(|| caption_of_file(template, path, k, n, size))
        .unwrap_or_default()
}

/// `caption`, outside the catch of a panic.
fn caption_of_file(
    template: &str,
    path: &Path,
    k: usize,
    n: usize,
    size: Option<[usize; 2]>,
) -> ShownText {
    #[cfg(test)]
    crate::support::threads::panic_in_a_test_at(path);
    let name = escaped_file_name(path);
    let (exif, meta) = (std::cell::OnceCell::new(), std::cell::OnceCell::new());
    // What the file says is shown on the caption's one line, its line breaks as escapes.
    let said = ShownText::from_file_text_on_one_line;
    let text = crate::support::format::fill_template(template, |field| match field {
        "name" => name.clone(),
        "path" => escaped_name(path),
        "position" => ShownText::join(
            [&ShownText::number(k + 1), &ShownText::number(n)],
            &ShownText::untranslated("/"),
        ),
        "dimensions" => (size.map(|[w, h]| (w as u32, h as u32)))
            .or_else(|| crate::images::decode::dimensions(path))
            .map(|(w, h)| tf!("{w} × {h}", w, h))
            .unwrap_or_default(),
        "file_size" => crate::files::file_io::look_through(path)
            .metadata()
            .map(|m| crate::support::format::human_size(m.len()))
            .unwrap_or_default(),
        "keywords" => said(
            &meta
                .get_or_init(|| crate::metadata::xmp::read(path))
                .keywords
                .join(", "),
        ),
        "comment" => said(
            &meta
                .get_or_init(|| crate::metadata::xmp::read(path))
                .comment,
        ),
        field => (crate::metadata::exif::label_of_field(field))
            .and_then(|label| {
                let rows = exif.get_or_init(|| crate::metadata::exif::read_and_all(path).0);
                rows.iter().find(|r| r.0 == label)
            })
            .map(|r| said(&r.1))
            .unwrap_or_default(),
    });
    text.with_line_breaks_as(&ShownText::untranslated(" · "))
}

/// A caption cut to `width` points of `size` type, with ... at the end. Helvetica is about half
/// as wide as high.
fn fitted(text: &str, width: f32, size: f32) -> String {
    let fits = (width / (size * 0.5)) as usize;
    match text.chars().count() > fits {
        true => {
            text.chars()
                .take(fits.saturating_sub(3))
                .collect::<String>()
                + "..."
        }
        false => text.to_owned(),
    }
}

/// `text` centred on the line at `x`, `y` and `width`, as PDF text drawing.
fn centred(text: &str, size: f32, [x, y, width]: [f32; 3]) -> String {
    let text = fitted(text, width, size);
    let tw = text.chars().count() as f32 * size * 0.5;
    let tx = (x + (width - tw) / 2.0).max(x);
    format!(
        "BT /F {size} Tf {tx:.2} {y:.2} Td ({}) Tj ET",
        pdf_text(&text)
    )
}

/// A page text with its numbers filled in, for %page% and %pages%. A `%%` is a `%`, and the
/// codes are read as in the other templates (`format::pieces`). Any other text between two `%`
/// stays as it is, so "100% · %page%" still gets its page number. The text is the user's own,
/// from the settings, and is shown on one line as a file's text is, the same in the preview and
/// on paper.
pub(crate) fn page_text(text: &str, page: usize, pages: usize) -> ShownText {
    use crate::support::format::{Piece, pieces};
    let filled: String = (pieces(text, Some(|name| name == "page" || name == "pages")))
        .map(|piece| match piece {
            Piece::Code("page") => page.to_string(),
            Piece::Code("pages") => pages.to_string(),
            Piece::Code(other) => format!("%{other}%"),
            Piece::Text(text) => text.to_owned(),
        })
        .collect();
    ShownText::from_file_text_on_one_line(&filled)
}

/// Writes a PDF of `pages` pages to `out`, with the images laid out by `layout`, each with its
/// caption below it if there is one. It is written as it is made, so only one page of images
/// is ever in memory.
pub fn pdf(
    images: impl Iterator<Item = (image::DynamicImage, Option<ShownText>)>,
    layout: &Layout,
    pages: usize,
    out: impl Write,
) -> std::io::Result<()> {
    let mut pdf = Pdf {
        out,
        at: 0,
        offsets: Vec::new(),
    };
    pdf.put(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")?;
    // The objects by number are 1 for the catalog, 2 for the page tree (written last, when the
    // pages are counted), and 3 for the font, and then for each page the page, its contents
    // and its images.
    pdf.object(1, b"<< /Type /Catalog /Pages 2 0 R >>")?;
    pdf.object(
        3,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    )?;
    let ([cols, rows], mut images) = (grid(layout.per_page), images.into_iter());
    let (mut kids, mut next) = (Vec::new(), 4);
    loop {
        let (page, contents) = (next, next + 1);
        // Each image is written as soon as it is decoded, after the page's two numbers: a
        // printer's watchdog then sees progress while a sheet of videos or RAWs decodes, and
        // only one decoded image is held at a time. Only the page needs all their sizes.
        let mut on_page: Vec<([u32; 2], Option<ShownText>)> = Vec::new();
        for (img, caption) in images.by_ref().take(cols * rows) {
            on_page.push(([img.width(), img.height()], caption));
            pdf.object(contents + on_page.len(), &image_object(img)?)?;
        }
        if on_page.is_empty() {
            break;
        }
        let sizes: Vec<[u32; 2]> = on_page.iter().map(|i| i.0).collect();
        let captions = on_page.iter().any(|i| i.1.is_some());
        let placed = lay_out_page(layout, &sizes, captions);
        let [pw, ph] = placed.size;
        next += 2;
        let (mut draw, mut names) = (Vec::new(), Vec::new());
        for (k, (cell, (_, caption))) in placed.cells.iter().zip(&on_page).enumerate() {
            let [x, y, dw, dh] = cell.image;
            let [cx, cy, cw, ch] = cell.clip;
            // The image is cut to its box when it fills it. Otherwise a box is as large as the
            // image.
            draw.push(format!(
                "q {cx:.2} {cy:.2} {cw:.2} {ch:.2} re W n {dw:.2} 0 0 {dh:.2} {x:.2} {y:.2} cm /Im{k} Do Q"
            ));
            if let Some(text) = caption {
                draw.push(centred(text, placed.type_size, cell.caption));
            }
            names.push(format!("/Im{k} {} 0 R", next + k));
        }
        let number = kids.len() + 1;
        for (text, line) in [
            (&layout.header, placed.header),
            (&layout.footer, placed.footer),
        ] {
            if !text.is_empty() {
                draw.push(centred(&page_text(text, number, pages), 9.0, line));
            }
        }
        kids.push(format!("{page} 0 R"));
        pdf.object(
            page,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Contents \
                 {contents} 0 R /Resources << /XObject << {} >> /Font << /F 3 0 R >> >> >>",
                names.join(" ")
            )
            .as_bytes(),
        )?;
        let draw = draw.join(" ");
        let mut stream = format!("<< /Length {} >>\nstream\n", draw.len()).into_bytes();
        stream.extend(draw.as_bytes());
        stream.extend(b"\nendstream");
        pdf.object(contents, &stream)?;
        next += on_page.len();
    }
    let tree = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        kids.len()
    );
    pdf.object(2, tree.as_bytes())?;
    let (xref, count) = (pdf.at, pdf.offsets.len() + 1);
    let mut table = format!("xref\n0 {count}\n0000000000 65535 f \n");
    for o in &pdf.offsets {
        table += &format!("{o:010} 00000 n \n");
    }
    table += &format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
    pdf.put(table.as_bytes())?;
    pdf.out.flush()
}

/// An image as a PDF XObject, a JPEG, with transparent parts on white, as they show on paper.
/// Returns the encoder's error when the JPEG could not be made, so that a page is never printed
/// blank without a word.
fn image_object(img: image::DynamicImage) -> std::io::Result<Vec<u8>> {
    let rgba = img.into_rgba8();
    let flat = image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let q = rgba.get_pixel(x, y);
        let a = q[3] as u32;
        image::Rgb([0, 1, 2].map(|c| ((q[c] as u32 * a + 255 * (255 - a)) / 255) as u8))
    });
    let mut jpeg = Vec::new();
    (image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&flat))
        .map_err(std::io::Error::other)?;
    let mut stream = format!(
        "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB \
         /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
        flat.width(),
        flat.height(),
        jpeg.len()
    )
    .into_bytes();
    stream.extend(jpeg);
    stream.extend(b"\nendstream");
    Ok(stream)
}

/// `text` as a PDF string in WinAnsi (Latin-1 for the letters most names have). Other letters
/// become ?.
fn pdf_text(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '(' | ')' | '\\' => format!("\\{c}"),
            ' '..='~' => c.to_string(),
            '\u{a0}'..='\u{ff}' => format!("\\{:03o}", c as u32),
            _ => "?".into(),
        })
        .collect()
}

/// The printers CUPS knows, and its default, from `lpstat`. In the Flatpak it is the desktop's
/// print dialog.
pub fn printers() -> (Vec<String>, Option<String>) {
    #[cfg(feature = "portals")]
    if crate::files::external::in_flatpak() {
        return (vec![SYSTEM_DIALOG.into()], Some(SYSTEM_DIALOG.into()));
    }
    // This has the usual limit, because a CUPS server that does not answer would otherwise hold
    // the dialog.
    let run = |arg: &str| {
        crate::files::external::short_output_of("lpstat", &[arg], 1 << 16).unwrap_or_default()
    };
    printers_from(&run("-e"), &run("-d"))
}

/// Reads the printers from `lpstat -e`'s output `names`, one to a line, and the default one
/// from `lpstat -d`'s `default`, which reads "system default destination: name". Returns the
/// printers, and the default, or `None` when CUPS has none.
fn printers_from(names: &str, default: &str) -> (Vec<String>, Option<String>) {
    let names = names.lines().map(str::to_owned).collect();
    let default = default.rsplit_once(": ").map(|d| d.1.trim().to_owned());
    (names, default)
}

/// Returns the printer the dialog chooses once CUPS's printers `names` and its default
/// `default` are known, with `remembered`, the print_printer setting, chosen last. The one
/// chosen last is kept while it is there, a PDF file among them, and otherwise CUPS's default
/// is chosen, or a PDF file when there is none.
fn chosen_printer(remembered: &str, names: &[String], default: Option<String>) -> String {
    if remembered == PDF_FILE || names.iter().any(|n| n == remembered) {
        return remembered.to_owned();
    }
    (default.filter(|d| names.contains(d))).unwrap_or_else(|| PDF_FILE.to_owned())
}

/// Returns whether the printer choice `printer` saves a PDF file. Nothing chosen yet saves one
/// too, until CUPS's printers are known and `chosen_printer` chooses.
fn saves_pdf(printer: &str) -> bool {
    printer == PDF_FILE || printer.is_empty()
}

/// `lp`'s options: the printer, copies, title, and both sides of the paper if asked. CUPS
/// prints one side on a printer that cannot do both.
fn lp_args(printer: &str, copies: u32, sides: Option<&str>, title: &str) -> Vec<String> {
    let mut args: Vec<String> = ["-d", printer, "-n", &copies.to_string(), "-t", title]
        .map(str::to_owned)
        .into();
    if let Some(sides) = sides {
        args.extend(["-o".to_owned(), format!("sides={sides}")]);
    }
    args
}

/// CUPS's way of printing on both sides for `layout`. Portrait pages turn on the long edge and
/// landscape ones on the short edge, so the back is the right way up. It holds for every page
/// only when they all turn one way, which `layout_and_sides` makes sure of.
pub fn sides(layout: &Layout) -> &'static str {
    match layout.orientation {
        Orientation::Landscape => "two-sided-short-edge",
        _ => "two-sided-long-edge",
    }
}

/// Returns the layout of a job and, when it is printed on `two_sided` paper, its `sides`. lp
/// is told one way to turn the paper for the whole job, so on both sides every page turns as
/// the first one does, whose image is `first` in size: Automatic becomes Portrait or Landscape
/// for all of them.
pub fn layout_and_sides(
    layout: &Layout,
    two_sided: bool,
    first: Option<[u32; 2]>,
) -> (Layout, Option<&'static str>) {
    let mut layout = layout.clone();
    if two_sided && layout.orientation == Orientation::Auto {
        layout.orientation = match first.is_some_and(|size| is_landscape(&layout, &[size])) {
            true => Orientation::Landscape,
            false => Orientation::Portrait,
        };
    }
    let sides = two_sided.then(|| sides(&layout));
    (layout, sides)
}

/// Sends the PDF that `write` makes to `printer` with `lp`, through its input, so no file is
/// left behind (and the Flatpak's private /tmp does not matter). Each page lp takes is
/// progress, and only two minutes without any ends it.
pub fn send(
    printer: &str,
    copies: u32,
    sides: Option<&str>,
    title: &str,
    write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> Result<(), ShownText> {
    let mut child = crate::files::external::stoppable_command("lp")
        .args(lp_args(printer, copies, sides, title))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .map_err(|e| crate::tf!("lp (from CUPS): {e}", e))?;
    // When a CUPS server does not answer, lp is ended after two minutes without progress, and
    // the print is told as failed, instead of the busy pointer for ever. A long print is not
    // ended, because the PDF is made while lp reads it, and each write lp takes feeds the watchdog.
    let watchdog = crate::files::external::Watchdog::new(
        child.id(),
        crate::files::external::PROGRAM_TIME_LIMIT * 4,
    );
    let written = match child.stdin.take() {
        Some(input) => write(&mut WatchdogWriter {
            out: std::io::BufWriter::new(input),
            watchdog: &watchdog,
        }),
        None => Err(std::io::Error::other("no input")),
    };
    #[allow(clippy::disallowed_methods)] // under the Watchdog above
    let out = child
        .wait_with_output()
        .map_err(|e| ShownText::of_error(&e))?;
    if watchdog.gave_up() {
        return Err(crate::support::lang::tr(
            "No answer from the print server in two minutes",
        ));
    }
    if !out.status.success() {
        return Err(ShownText::of_message(
            String::from_utf8_lossy(&out.stderr).trim(),
        ));
    }
    written.map_err(|e| ShownText::of_error(&e))
}

/// The layout the print settings ask for.
pub fn layout_from_settings(c: &crate::files::config::Config) -> Layout {
    let paper = (PAPERS.iter())
        .find(|p| p.0 == c.print_paper)
        .unwrap_or(&PAPERS[0])
        .2;
    Layout {
        orientation: Orientation::from(&c.print_orientation),
        margin: c.print_margin as f32 * POINTS_PER_MM,
        scale: c.print_scale as f32 / 100.0,
        fills_cell: c.print_fill,
        header: c.print_header.clone(),
        footer: c.print_footer.clone(),
        ..Layout::new(paper, c.print_per_page)
    }
}

/// The first page as it will print, laid out by `lay_out_page` as the PDF is. It shows white paper,
/// the images (grey until decoded), their text and the page text.
fn preview(ui: &mut egui::Ui, dialog: &PrintDialog, c: &crate::files::config::Config) {
    let layout = layout_from_settings(c);
    let n = layout.per_page.min(dialog.paths.len());
    let size = |k: usize| {
        (dialog.previews.get(k).and_then(Option::as_ref)).map_or([4, 3], |t| {
            [t.resolution()[0] as u32, t.resolution()[1] as u32]
        })
    };
    let sizes: Vec<[u32; 2]> = (0..n).map(size).collect();
    let page = lay_out_page(&layout, &sizes, c.print_caption);
    let [pw, ph] = page.size;
    let f = 240.0 / pw.max(ph);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(pw * f, ph * f), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, egui::Color32::WHITE);
    let at = |x: f32, y: f32| egui::pos2(rect.left() + x * f, rect.bottom() - y * f);
    let grey = egui::Color32::from_gray(90);
    let text = |s: &ShownText, size: f32, [x, y, w]: [f32; 3]| {
        let font = egui::FontId::proportional((size * f).max(5.0));
        p.show_text(
            at(x + w / 2.0, y),
            egui::Align2::CENTER_BOTTOM,
            s.cut_to((w / (size * 0.5)) as usize),
            font,
            grey,
        );
    };
    let captions = dialog
        .captions
        .as_ref()
        .filter(|c2| c2.0 == c.print_caption_template);
    for (k, cell) in page.cells.iter().enumerate() {
        let [cx, cy, cw, ch] = cell.clip;
        let clip = egui::Rect::from_two_pos(at(cx, cy), at(cx + cw, cy + ch));
        let [x, y, w, h] = cell.image;
        let shown = egui::Rect::from_two_pos(at(x, y), at(x + w, y + h));
        match dialog.previews.get(k).and_then(Option::as_ref) {
            Some(t) => {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                p.with_clip_rect(clip.intersect(rect)).image(
                    t.id(),
                    shown,
                    uv,
                    egui::Color32::WHITE,
                );
            }
            None => drop(p.with_clip_rect(clip).rect_filled(
                shown,
                0.0,
                egui::Color32::from_gray(200),
            )),
        }
        if c.print_caption {
            let name = || escaped_file_name(&dialog.paths[k]);
            let line = captions
                .and_then(|c2| c2.1.get(k).cloned())
                .unwrap_or_else(name);
            text(&line, page.type_size, cell.caption);
        }
    }
    let pages = dialog.paths.len().div_ceil(layout.per_page.max(1));
    for (line, at) in [(&layout.header, page.header), (&layout.footer, page.footer)] {
        if !line.is_empty() {
            text(&page_text(line, 1, pages), 9.0, at);
        }
    }
}

/// The print dialog's settings beside the preview: the printer, paper, orientation, images per
/// page, size, margin, copies and both sides.
fn print_fields(ui: &mut egui::Ui, dialog: &mut PrintDialog, c: &mut Config) {
    let grid = egui::Grid::new("print fields").striped(true);
    grid.show(ui, |ui| {
        ui.show_label(tr("Printer:"));
        let shown = |p: &str| match p {
            p if saves_pdf(p) => tr("PDF file"),
            SYSTEM_DIALOG => tr(SYSTEM_DIALOG),
            // A printer's name, as CUPS gives it.
            p => ShownText::from_file_text_on_one_line(p),
        };
        egui::ComboBox::from_id_salt("printer")
            .selected(shown(&c.print_printer))
            .show_ui(ui, |ui| {
                for p in dialog.printers.iter().flatten() {
                    crate::ui::menus::choice(ui, &mut c.print_printer, p.clone(), shown(p));
                }
                let pdf = PDF_FILE.to_owned();
                crate::ui::menus::choice(ui, &mut c.print_printer, pdf, tr("PDF file"));
            });
        match &dialog.printers {
            None => drop(ui.spinner()),
            Some(p) if p.is_empty() => drop(ui.show_weak(tr("No printers found"))),
            Some(_) => {}
        }
        ui.end_row();
        ui.show_label(tr("Paper:"));
        let paper = (print::PAPERS.iter()).find(|p| p.0 == c.print_paper);
        egui::ComboBox::from_id_salt("paper")
            .selected(ShownText::untranslated(
                paper.unwrap_or(&print::PAPERS[0]).1,
            ))
            .show_ui(ui, |ui| {
                for (value, label, _) in print::PAPERS {
                    let label = ShownText::untranslated(label);
                    crate::ui::menus::choice(ui, &mut c.print_paper, value.to_owned(), label);
                }
            });
        ui.end_row();
        ui.show_label(tr("Orientation:"));
        let labels = [tr("Automatic"), tr("Portrait"), tr("Landscape")];
        let turns: Vec<(&str, ShownText)> = (print::ORIENTATIONS.iter().map(|o| o.0))
            .zip(labels)
            .collect();
        let shown = (turns.iter())
            .find(|t| t.0 == c.print_orientation)
            .map_or(&turns[0].1, |t| &t.1);
        egui::ComboBox::from_id_salt("orientation")
            .selected(shown)
            .show_ui(ui, |ui| {
                for (key, label) in turns {
                    crate::ui::menus::choice(ui, &mut c.print_orientation, key.to_owned(), label);
                }
            });
        ui.end_row();
        ui.show_label(tr("Images per page:"));
        egui::ComboBox::from_id_salt("per page")
            .selected(ShownText::number(c.print_per_page))
            .show_ui(ui, |ui| {
                for (n, [cols, rows]) in print::PER_PAGE {
                    let label = match n {
                        1 => ShownText::number(1),
                        n => tf!("{n} ({cols} × {rows})", n, cols, rows),
                    };
                    crate::ui::menus::choice(ui, &mut c.print_per_page, n, &label);
                }
            });
        ui.end_row();
        if c.print_per_page == 1 {
            ui.show_label(tr("Image size (%):"));
            ui.add(egui::DragValue::new(&mut c.print_scale).range(10..=100));
            ui.end_row();
        }
        ui.show_label(tr("Margin (mm):"));
        ui.add(egui::DragValue::new(&mut c.print_margin).range(0..=50));
        ui.end_row();
        if !saves_pdf(&c.print_printer) {
            ui.show_label(tr("Copies:"));
            ui.add(egui::DragValue::new(&mut dialog.copies).range(1..=99));
            ui.end_row();
            ui.show_label(ShownText::default());
            crate::ui::menus::checkbox(ui, &mut c.print_two_sided, tr("Both sides of the paper"));
            ui.end_row();
        }
    });
}

/// The print dialog's texts: under each image, the fill, and the top and bottom of each page.
fn print_texts(ui: &mut egui::Ui, c: &mut Config) {
    ui.horizontal(|ui| {
        crate::ui::menus::checkbox(ui, &mut c.print_caption, tr("Text under each image:"));
        ui.add_enabled(
            c.print_caption,
            egui::TextEdit::singleline(&mut c.print_caption_template)
                .hint(ShownText::untranslated("%name%"))
                .desired_width(220.0),
        )
        .tip(tr("As the full screen info: %name%, %path%, %position%, %dimensions%, %file_size%, %taken%, %camera%, %keywords%, %comment% …"));
    });
    crate::ui::menus::checkbox(
        ui,
        &mut c.print_fill,
        tr("Fill each box, cutting the image to it"),
    );
    let numbers = tr("%page% is the page's number, %pages% how many there are");
    ui.horizontal(|ui| {
        ui.show_label(tr("Top of each page:"));
        let header = ui.add(egui::TextEdit::singleline(&mut c.print_header).desired_width(260.0));
        crate::support::test_hooks::noted(&header, &tr("Top of each page:")).tip(&numbers);
    });
    ui.horizontal(|ui| {
        ui.show_label(tr("Bottom of each page:"));
        ui.add(
            egui::TextEdit::singleline(&mut c.print_footer)
                .hint(ShownText::untranslated("%page% / %pages%"))
                .desired_width(260.0),
        )
        .tip(numbers);
    });
}

#[cfg(test)]
mod tests {
    /// What `lpstat` prints, damaged in any way, is read without a panic. A printer's name
    /// comes from the CUPS server, which may be another computer's.
    #[test]
    fn survives_broken_lpstat() {
        let (names, default) = (
            b"Office\nHome_Laser\n",
            b"system default destination: Office\n",
        );
        let whole = super::printers_from(
            &String::from_utf8_lossy(names),
            &String::from_utf8_lossy(default),
        );
        assert_eq!(
            whole,
            (
                vec!["Office".into(), "Home_Laser".into()],
                Some("Office".into())
            )
        );
        for (names, default) in crate::support::test_support::broken(names)
            .zip(crate::support::test_support::broken(default))
        {
            super::printers_from(
                &String::from_utf8_lossy(&names),
                &String::from_utf8_lossy(&default),
            );
        }
    }

    /// A PDF file chosen last stays chosen while CUPS has a printer, and so does a printer
    /// chosen last. Nothing chosen yet, or a printer that is gone, gives CUPS's default, and a
    /// PDF file without one. Before, a PDF file was the empty value, which no printer's name
    /// is, so the dialog chose CUPS's default in its place every time.
    #[test]
    fn a_pdf_file_chosen_last_stays_chosen_while_cups_has_a_printer() {
        use super::{PDF_FILE, chosen_printer};
        let names = vec!["Office".to_owned(), "Home_Laser".to_owned()];
        let office = Some("Office".to_owned());
        assert_eq!(chosen_printer(PDF_FILE, &names, office.clone()), PDF_FILE);
        assert_eq!(
            chosen_printer("Home_Laser", &names, office.clone()),
            "Home_Laser"
        );
        assert_eq!(chosen_printer("", &names, office.clone()), "Office");
        assert_eq!(chosen_printer("Gone", &names, office), "Office");
        assert_eq!(chosen_printer("", &[], None), PDF_FILE);
        assert!(super::saves_pdf(PDF_FILE) && super::saves_pdf("") && !super::saves_pdf("Office"));
    }

    /// A page's image that cannot be made a JPEG (wider than JPEG allows) is an error, not an
    /// empty image. Before, the encoder's error was dropped and the page printed blank.
    #[test]
    fn an_image_that_cannot_be_encoded_is_an_error() {
        let too_wide = image::DynamicImage::new_rgb8(70_000, 1);
        assert!(super::image_object(too_wide).is_err());
        let small = image::DynamicImage::new_rgb8(2, 2);
        assert!(super::image_object(small).is_ok());
    }

    /// A margin wider than a third of small paper is held there, and images are decoded for
    /// the room that leaves, not for less.
    #[test]
    fn decodes_for_the_room_left() {
        use super::{Layout, PAPERS, POINTS_PER_MM, max_pixels};
        let photo = PAPERS.iter().find(|p| p.0.starts_with("10")).unwrap().2;
        let wide = Layout {
            margin: 50.0 * POINTS_PER_MM,
            ..Layout::new(photo, 1)
        };
        let third = Layout {
            margin: photo[0] / 3.0,
            ..Layout::new(photo, 1)
        };
        assert_eq!(max_pixels(&wide), max_pixels(&third));
    }

    /// Both sides asked of lp only when chosen.
    #[test]
    fn asks_for_both_sides() {
        use super::{Layout, Orientation, PAPERS, lp_args, sides};
        assert!(!lp_args("p", 1, None, "t").contains(&"-o".to_owned()));
        let both = lp_args("p", 2, Some("two-sided-long-edge"), "t");
        assert_eq!(both[both.len() - 2..], ["-o", "sides=two-sided-long-edge"]);
        assert_eq!(both[..4], ["-d", "p", "-n", "2"]);
        // Landscape pages turn on the short edge.
        let wide = Layout {
            orientation: Orientation::Landscape,
            ..Layout::new(PAPERS[0].2, 1)
        };
        assert_eq!(sides(&wide), "two-sided-short-edge");
        assert_eq!(sides(&Layout::new(PAPERS[0].2, 1)), "two-sided-long-edge");
    }

    /// On both sides of the paper, every page of an Automatic job turns as the first one does,
    /// so the one `sides` lp is told fits each page. Before, wide photos went on landscape pages
    /// while lp was told to turn on the long edge, so their backs came out upside down.
    #[test]
    fn both_sides_turn_every_page_one_way() {
        use super::{Layout, PAPERS, lay_out_page, layout_and_sides};
        let auto = Layout::new(PAPERS[0].2, 1);
        let is_landscape = |l: &Layout, size| {
            let [w, h] = lay_out_page(l, &[size], false).size;
            w > h
        };
        for (first, edge) in [
            ([40, 20], "two-sided-short-edge"),
            ([20, 40], "two-sided-long-edge"),
        ] {
            let (layout, sides) = layout_and_sides(&auto, true, Some(first));
            assert_eq!(sides, Some(edge), "{first:?}");
            let landscape = edge == "two-sided-short-edge";
            for page in [[40, 20], [20, 40]] {
                assert_eq!(is_landscape(&layout, page), landscape, "{first:?} {page:?}");
            }
        }
        // On one side, each page still turns to its own image.
        let (layout, sides) = layout_and_sides(&auto, false, Some([40, 20]));
        assert_eq!(sides, None);
        assert!(is_landscape(&layout, [40, 20]) && !is_landscape(&layout, [20, 40]));
    }

    /// A page's header and footer take %% for a %, as the other templates, so "100%%page%"
    /// is not read as a page number after a %.
    #[test]
    fn page_text_takes_a_percent_sign() {
        assert_eq!(super::page_text("%page%/%pages%", 2, 3), "2/3");
        assert_eq!(super::page_text("100%% · %%page%", 2, 3), "100% · %page%");
        // Two codes side by side, which a split on "%%" took for a "%" between two words.
        assert_eq!(super::page_text("%page%%pages%", 2, 3), "23");
        assert_eq!(super::page_text("%other% 5%", 2, 3), "%other% 5%");
        // A lone `%` before a code: the page numbers are filled in, as 0.75.0's replace did
        // wherever there is no `%%`.
        for text in [
            "Scale 100% · page %page% of %pages%",
            "100% · %page%/%pages%",
            "%page% 50% %pages%",
            "% %page% %",
            "5 % off, page %page%",
        ] {
            let old = text.replace("%page%", "2").replace("%pages%", "3");
            assert_eq!(super::page_text(text, 2, 3), old, "{text}");
        }
    }

    /// Text on every page, with its numbers, gets room made for it, and the image moves down
    /// from the top line.
    #[test]
    fn writes_page_text() {
        use super::{Layout, PAPERS, lay_out_page};
        let a4 = PAPERS[0].2;
        let layout = Layout {
            header: "Trip".into(),
            footer: "Page %page% of %pages%".into(),
            ..Layout::new(a4, 1)
        };
        let mut pdf = Vec::new();
        let images = (0..2).map(|_| (image::DynamicImage::new_rgb8(20, 40), None));
        super::pdf(images, &layout, 2, &mut pdf).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("(Trip) Tj")
                && text.contains("(Page 1 of 2) Tj")
                && text.contains("(Page 2 of 2) Tj")
        );
        let top = |l: &Layout| {
            let c = &lay_out_page(l, &[[20, 40]], false).cells[0];
            c.clip[1] + c.clip[3]
        };
        assert!(top(&layout) < top(&Layout::new(a4, 1)));
    }

    /// The text under an image comes from the template, with its name, position and size. A field
    /// it lacks is left out with the words around it, as in the full screen info.
    #[test]
    fn captions_from_the_template() {
        let file =
            std::env::temp_dir().join(format!("glimt-test-caption-{}.png", std::process::id()));
        image::RgbImage::new(30, 20).save(&file).unwrap();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let text = super::caption(
            "%name% (%position%)|%dimensions%|ISO %iso%",
            &file,
            2,
            9,
            None,
        );
        assert_eq!(text, format!("{name} (3/9) · 30 × 20"));
        // The size is the decoded one, upright, where it is known, not the stored one of the
        // header.
        let turned = super::caption("%dimensions%", &file, 0, 1, Some([20, 30]));
        assert_eq!(turned, "20 × 30");
        std::fs::remove_file(file).unwrap();
    }

    /// Filling its box, a wide image is as high as the box and wider, and cut to it in the PDF.
    /// Fitted, it lies within it.
    #[test]
    fn fills_the_box() {
        use super::{Layout, PAPERS, lay_out_page};
        let a4 = PAPERS[0].2;
        let cell = |fill| {
            lay_out_page(
                &Layout {
                    fills_cell: fill,
                    ..Layout::new(a4, 4)
                },
                &[[300, 100]],
                false,
            )
            .cells
            .remove(0)
        };
        let (fit, fill) = (cell(false), cell(true));
        assert!(fit.image[2] <= fit.clip[2] + 0.01 && fit.image[3] < fit.clip[3]);
        assert!((fill.image[3] - fill.clip[3]).abs() < 0.01 && fill.image[2] > fill.clip[2]);
        let mut pdf = Vec::new();
        let img = image::DynamicImage::new_rgb8(30, 10);
        super::pdf(
            [(img, None)].into_iter(),
            &Layout {
                fills_cell: true,
                ..Layout::new(a4, 4)
            },
            1,
            &mut pdf,
        )
        .unwrap();
        assert!(String::from_utf8_lossy(&pdf).contains(" re W n "));
    }

    /// One image on a page at half size is half as wide, in the middle of the page. A sheet
    /// keeps its images whole.
    #[test]
    fn scales_one_image() {
        use super::{Layout, PAPERS, lay_out_page};
        let a4 = PAPERS[0].2;
        let full = lay_out_page(&Layout::new(a4, 1), &[[100, 100]], false).cells[0].image;
        let half = lay_out_page(
            &Layout {
                scale: 0.5,
                ..Layout::new(a4, 1)
            },
            &[[100, 100]],
            false,
        )
        .cells[0]
            .image;
        assert!((half[2] - full[2] / 2.0).abs() < 0.01);
        assert!((half[0] + half[2] / 2.0 - a4[0] / 2.0).abs() < 0.01);
        let sheet = |scale| {
            lay_out_page(
                &Layout {
                    scale,
                    ..Layout::new(a4, 4)
                },
                &[[100, 100]],
                false,
            )
            .cells[0]
                .image[2]
        };
        assert_eq!(sheet(0.5), sheet(1.0));
    }

    /// The margin around the page. None puts the image at the paper's edge, and 20 mm puts it
    /// 20 mm in from it.
    #[test]
    fn keeps_the_margin() {
        use super::{Layout, PAPERS, POINTS_PER_MM, lay_out_page};
        let a4 = PAPERS[0].2;
        let at = |mm: f32| {
            lay_out_page(
                &Layout {
                    margin: mm * POINTS_PER_MM,
                    ..Layout::new(a4, 1)
                },
                &[[100, 100]],
                false,
            )
            .cells[0]
                .clip
        };
        assert_eq!(at(0.0)[0], 0.0);
        assert!((at(20.0)[0] - 20.0 * POINTS_PER_MM).abs() < 0.01);
        assert!((at(20.0)[2] - (a4[0] - 40.0 * POINTS_PER_MM)).abs() < 0.01);
    }

    /// The paper is turned by the setting, and a sheet turned to landscape turns its grid too.
    /// By the image, a wide one alone goes landscape, and a sheet stays portrait.
    #[test]
    fn turns_the_paper() {
        use super::{Layout, Orientation, PAPERS, lay_out_page};
        let a4 = PAPERS[0].2;
        let wide = [[60, 40]; 6];
        let auto = |per| lay_out_page(&Layout::new(a4, per), &wide[..per], false);
        assert_eq!(auto(1).size, [a4[1], a4[0]]);
        assert_eq!(auto(6).size, a4);
        let landscape = Layout {
            orientation: Orientation::Landscape,
            ..Layout::new(a4, 6)
        };
        let page = lay_out_page(&landscape, &wide, false);
        assert_eq!(page.size, [a4[1], a4[0]]);
        // Three across and two down on the wide page.
        let xs: std::collections::BTreeSet<i32> =
            page.cells.iter().map(|c| c.clip[0] as i32).collect();
        assert_eq!(xs.len(), 3);
        let portrait = Layout {
            orientation: Orientation::Portrait,
            ..Layout::new(a4, 1)
        };
        assert_eq!(lay_out_page(&portrait, &wide[..1], false).size, a4);
    }

    #[test]
    fn writes_a_pdf() {
        let wide = image::DynamicImage::new_rgba8(40, 20);
        let tall = image::DynamicImage::new_rgb8(20, 40);
        let mut pdf = Vec::new();
        let layout = super::Layout::new(super::PAPERS[0].2, 1);
        super::pdf(
            [(wide, Some("Ålesund (1).jpg".into())), (tall, None)].into_iter(),
            &layout,
            2,
            &mut pdf,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Count 2"));
        // The wide image on a landscape page, the tall one on a portrait page.
        assert!(text.contains("/MediaBox [0 0 841.89 595.28]"));
        assert!(text.contains("/MediaBox [0 0 595.28 841.89]"));
        assert!(text.contains("(\\305lesund \\(1\\).jpg) Tj"));
        // Every object where the cross-reference table says.
        let xref = pdf.windows(5).rposition(|w| w == b"xref\n").unwrap();
        let table = String::from_utf8_lossy(&pdf[xref..]);
        for (i, line) in table.lines().skip(3).take(9).enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()));
        }
    }

    /// Print to File over a link writes the PDF under the name chosen and leaves the file the
    /// link points to as it was.
    #[test]
    fn prints_to_a_link_without_following_it() {
        let dir = std::env::temp_dir().join(format!("glimt-test-print-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&png).unwrap();
        let (secret, link) = (dir.join("secret"), dir.join("a.pdf"));
        std::fs::write(&secret, "keep").unwrap();
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let job = super::PrintJob {
            paths: vec![png],
            layout: super::Layout::new(super::PAPERS[0].2, 1),
            caption: None,
            two_sided: false,
            rotate: false,
            copies: 1,
        };
        let at_pick = crate::files::file_io::fingerprint(&link);
        app.print(&ctx, job, super::PrintTo::File(link.clone(), at_pick));
        let told = app.notices.recv_timeout(std::time::Duration::from_secs(5));
        assert!(told.is_ok());
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), "keep");
        let pdf = std::fs::symlink_metadata(&link).unwrap();
        assert!(pdf.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Print to File replaces only the file the chooser let it replace. A file put at a name
    /// that was free at the pick, or put in the place of the file picked, while the pages were
    /// made, stays as it is.
    #[test]
    fn prints_only_over_the_file_picked() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-print-picked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, pdf) = (dir.join("a.png"), dir.join("album.pdf"));
        image::RgbImage::new(4, 4).save(&png).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let mut print_to = |at_pick| {
            let job = super::PrintJob {
                paths: vec![png.clone()],
                layout: super::Layout::new(super::PAPERS[0].2, 1),
                caption: None,
                two_sided: false,
                rotate: false,
                copies: 1,
            };
            app.print(&ctx, job, super::PrintTo::File(pdf.clone(), at_pick));
            let told = app.notices.recv_timeout(std::time::Duration::from_secs(5));
            told.unwrap()
        };
        // Nothing was there at the pick, and another program wrote the name since.
        std::fs::write(&pdf, "theirs").unwrap();
        let told = print_to(None);
        assert_eq!(std::fs::read_to_string(&pdf).unwrap(), "theirs", "{told:?}");
        // Another file took the place of the one picked.
        let at_pick = crate::files::file_io::fingerprint(&pdf);
        std::fs::remove_file(&pdf).unwrap();
        std::fs::write(&pdf, "another one").unwrap();
        let told = print_to(at_pick);
        assert_eq!(
            std::fs::read_to_string(&pdf).unwrap(),
            "another one",
            "{told:?}"
        );
        // The file picked is replaced.
        let told = print_to(crate::files::file_io::fingerprint(&pdf));
        assert!(
            std::fs::read(&pdf).unwrap().starts_with(b"%PDF"),
            "{told:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Print to File under an image's name is refused: the image stays as it was.
    #[test]
    fn prints_never_over_an_image() {
        let dir = std::env::temp_dir().join(format!("glimt-test-print-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let jpg = dir.join("a.jpg");
        image::RgbImage::new(4, 4).save(&jpg).unwrap();
        let before = std::fs::read(&jpg).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let job = super::PrintJob {
            paths: vec![jpg.clone()],
            layout: super::Layout::new(super::PAPERS[0].2, 1),
            caption: None,
            two_sided: false,
            rotate: false,
            copies: 1,
        };
        app.print(&ctx, job, super::PrintTo::File(jpg.clone(), None));
        let told = app.notices.recv_timeout(std::time::Duration::from_secs(5));
        assert!(told.is_ok());
        assert_eq!(std::fs::read(&jpg).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A PDF file that could not be written is told as a failed write, which keeps a close that
    /// waited for it open. Before, it was a plain notice, and the window closed over it.
    #[test]
    fn a_pdf_not_written_is_a_failed_write() {
        let dir =
            std::env::temp_dir().join(format!("glimt-test-print-fails-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("a.png");
        image::RgbImage::new(4, 4).save(&png).unwrap();
        let (mut app, ctx) = crate::support::test_support::app_on(&dir);
        let job = super::PrintJob {
            paths: vec![png],
            layout: super::Layout::new(super::PAPERS[0].2, 1),
            caption: None,
            two_sided: false,
            rotate: false,
            copies: 1,
        };
        let pdf = dir.join("no such folder").join("a.pdf");
        app.print(&ctx, job, super::PrintTo::File(pdf, None));
        let told = app.notices.recv_timeout(std::time::Duration::from_secs(5));
        assert!(matches!(told, Ok(super::Told::FailedWrite(_))), "{told:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file that breaks a reader gets no caption, and the print goes on. Before, the panic
    /// ended the print job with its PDF unwritten and nothing told, and the dialog's preview
    /// asked for the captions again at every frame.
    #[test]
    fn a_file_that_breaks_its_caption_gets_none() {
        let path = std::env::temp_dir().join(format!(
            "glimt-test-caption-breaks-{}.png",
            std::process::id()
        ));
        let breaking = &crate::support::threads::BREAKING_FILES;
        crate::support::threads::lock_even_if_poisoned(breaking).push(path.clone());
        let caption = super::caption("%name%", &path, 0, 1, None);
        crate::support::threads::lock_even_if_poisoned(breaking).retain(|p| *p != path);
        assert_eq!(caption, "");
    }

    /// A name ending in ".pdf" is written even when an added format for PDFs lists it, while
    /// another listed name is still refused.
    #[test]
    fn prints_over_a_listed_pdf() {
        let to = |name: &str| super::PrintTo::File(std::path::PathBuf::from(name), None);
        assert!(!to("first.pdf").is_listed_by(|_| true));
        assert!(!to("FIRST.PDF").is_listed_by(|_| true));
        assert!(to("a.jpg").is_listed_by(|_| true));
        assert!(!to("a.jpg").is_listed_by(|_| false));
    }

    /// Five images four to a page make two pages with five images, each with its name, and
    /// every object is where the table says.
    #[test]
    fn writes_a_contact_sheet() {
        let pages = (0..5u8).map(|k| {
            let img = image::RgbImage::from_pixel(60, 40, image::Rgb([k * 50, 0, 0]));
            (
                img.into(),
                Some(crate::support::format::escaped_name(format!("img{k}.jpg"))),
            )
        });
        let mut pdf = Vec::new();
        super::pdf(
            pages,
            &super::Layout::new(super::PAPERS[0].2, 4),
            2,
            &mut pdf,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Count 2"));
        assert_eq!(text.matches("/Subtype /Image").count(), 5);
        assert!(text.contains("/Im3 ") && text.contains("(img4.jpg) Tj"));
        // A sheet stays portrait, also with wide images.
        assert!(!text.contains("/MediaBox [0 0 841.89 595.28]"));
        let xref = pdf.windows(5).rposition(|w| w == b"xref\n").unwrap();
        let table = String::from_utf8_lossy(&pdf[xref..]);
        for (i, line) in table.lines().skip(3).enumerate() {
            let Ok(at) = line.get(..10).unwrap_or("x").parse::<usize>() else {
                break;
            };
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()));
        }
    }

    /// Each image of a sheet is written before the next one is decoded, so a printer's
    /// watchdog sees progress while a page of slow images decodes.
    #[test]
    fn writes_each_image_as_it_comes() {
        struct Counted<'a>(&'a std::cell::Cell<usize>);
        impl std::io::Write for Counted<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.set(self.0.get() + bytes.len());
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (written, seen) = (std::cell::Cell::new(0), std::cell::RefCell::new(Vec::new()));
        let images = (0..2).map(|_| {
            seen.borrow_mut().push(written.get());
            (image::RgbImage::new(60, 40).into(), None)
        });
        let layout = super::Layout::new(super::PAPERS[0].2, 4);
        super::pdf(images, &layout, 1, Counted(&written)).unwrap();
        let seen = seen.into_inner();
        assert!(seen[1] > seen[0]);
    }
}
