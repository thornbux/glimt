//! Fuzzy file name search in the style of fzf: the letters of the query must appear in the name in
//! order, and names where they come together, at the start of a word or early in the name, rank
//! first. Here is also the EXIF index that `exif:` terms search.

#[cfg(feature = "marks")]
use crate::files::file_io::{self, FileFingerprint};
use crate::model::folder::size_through;
use crate::model::folder::{add_sent_sizes, gate_for_sizes, send_sizes_unless_on_a_share};
use crate::model::list::FileRow;
use crate::model::listing::{ImagesAwaited, ReadsFirst};
use crate::support::format::ShownText;
use crate::support::lang::tr;
use crate::support::threads::small_alloc_threads;
use crate::support::threads::{self, Busy, Unwaited};
use crate::support::threads::{Receiving, Took, Working, answer_channel};
use crate::support::threads::{background_threads, in_parts};
use crate::ui::menus::{DrawShown, ShownHint, ShownTip};
use crate::{metadata::exif, metadata::xmp};
use crate::{tf, ui::theme};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc;
use std::time::Instant;

/// Pinned in src/frozen-1.0.txt, as users type them and the help and the website name them.
pub(crate) const PREFIXES: [&str; 5] = ["exif:", "re:", "mark:", "stars:", "date:"];

/// Before a prefixed term or a group.
const NOT: &str = "-";

const OR: &str = "|";

const OPEN: &str = "(";
const CLOSE: &str = ")";

/// Pinned in src/frozen-1.0.txt beside `PREFIXES`, which is all this list is for: the parser reads
/// the words it is made of.
#[cfg(test)]
pub(crate) const OPERATORS: [&str; 4] = [NOT, OR, OPEN, CLOSE];

/// The terms that look in the EXIF index. Both the search and its wait for the files read again go
/// by this list, so a new term cannot be in one and not the other.
const INDEX_TERMS: [(&str, IndexTerm); 2] =
    [("exif:", IndexTerm::Exif), ("date:", IndexTerm::Date)];

/// A `(` nested deeper is an ordinary word, so text pasted with thousands of them cannot overflow
/// the stack.
const MAX_NESTING: usize = 32;

/// A search as a tree. Terms (`exif:canon`, `re:png$`, a fuzzy name) are combined with and (one
/// after the other), or (`|`) and not (`-` before a prefixed term, or `-(` before a group).
#[derive(Debug, PartialEq)]
enum Query {
    Term(String),
    Not(Box<Query>),
    And(Vec<Query>),
    Or(Vec<Query>),
}

impl Query {
    /// Whether a term anywhere in the query starts with one of `prefixes`. What a search depends on
    /// is read from its tree, never from the text typed.
    fn has_term_with(&self, prefixes: &[&str]) -> bool {
        match self {
            Query::Term(text) => prefixes.iter().any(|p| text.starts_with(p)),
            Query::Not(inner) => inner.has_term_with(prefixes),
            Query::And(parts) | Query::Or(parts) => parts.iter().any(|p| p.has_term_with(prefixes)),
        }
    }
}

/// A day of the calendar as the number yyyymmdd, so that days compare in their order. Only
/// `Day::new` makes one, and it refuses a day the month lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Day(u32);

impl Day {
    /// `None` for a day the month lacks, or a year of more than four digits.
    fn new(year: u32, month: u32, day: u32) -> Option<Day> {
        let last = days_in_month(year, month)?;
        let is_valid = (1..=last).contains(&day) && year <= 9999;
        is_valid.then_some(Day(year * 10_000 + month * 100 + day))
    }

    /// The day that a date starts with, written as "YYYY-MM-DD" or as EXIF writes it, "YYYY:MM:DD".
    fn from_text(text: &str) -> Option<Day> {
        let day = text.get(..10)?;
        let separator = day.get(4..5)?;
        if !matches!(separator, "-" | ":") || day.get(7..8)? != separator {
            return None;
        }
        Day::new(
            number(day.get(..4)?, 4)?,
            number(day.get(5..7)?, 2)?,
            number(day.get(8..)?, 2)?,
        )
    }
}

/// A file's EXIF fields and keywords as one lowercase line, for "exif:" terms, and its day for
/// "date:" terms.
#[derive(Debug, Default)]
pub(crate) struct IndexEntry {
    text: String,
    /// As `day_of` tells it.
    day: Option<Day>,
    /// The stars the file holds itself, 0 unless they are read (`read_xmp_stars`).
    stars: u8,
    /// What the stars were last read from, `None` when they were not, or could not be read
    /// (`stars_of_files`).
    #[cfg(feature = "marks")]
    stars_read_from: Option<StarsReadFrom>,
}

/// The fingerprints of a file and of its sidecar, taken before both are read.
#[cfg(feature = "marks")]
type StarsReadFrom = (FileFingerprint, Option<FileFingerprint>);

/// A file's name, its stars and what they were read from.
#[cfg(feature = "marks")]
type StarsRead = (OsString, u8, Option<StarsReadFrom>);

#[derive(Clone, Copy)]
enum IndexTerm {
    Exif,
    Date,
}

/// What the index holds for each file in the folder. It is built at the first "exif:" or "date:"
/// search and dropped with the folder.
#[derive(Default)]
enum ExifIndex {
    #[default]
    NotRead,
    /// The names in the list that it lacks are read at the next search.
    Read(HashMap<OsString, IndexEntry>),
    /// A reading ended without its answer. The names it lacks are not read again until another
    /// folder opens, because the cause, such as a lack of threads, would end each new reading at
    /// once too.
    Died(HashMap<OsString, IndexEntry>),
}

impl ExifIndex {
    fn texts(&self) -> Option<&HashMap<OsString, IndexEntry>> {
        match self {
            ExifIndex::NotRead => None,
            ExifIndex::Read(texts) | ExifIndex::Died(texts) => Some(texts),
        }
    }

    fn add(&mut self, read: HashMap<OsString, IndexEntry>) {
        match self {
            ExifIndex::NotRead => *self = ExifIndex::Read(read),
            ExifIndex::Read(texts) | ExifIndex::Died(texts) => texts.extend(read),
        }
    }

    fn note_died(&mut self) {
        *self = ExifIndex::Died(match std::mem::take(self) {
            ExifIndex::NotRead => HashMap::new(),
            ExifIndex::Read(texts) | ExifIndex::Died(texts) => texts,
        });
    }
}

#[derive(Default)]
pub(crate) struct Search {
    query: String,
    /// Why a term is not valid, shown under the search field.
    error: Option<ShownText>,
    /// At the next frame that draws it (/).
    wants_focus: bool,
    /// The rows among the matches of the shown file and of the file a slideshow of several panes
    /// steps from. They are kept, not found in every frame, because the matches can be 300,000
    /// long.
    match_rows: std::cell::Cell<[Option<FileRow>; 2]>,
    match_size_rx: Receiving<u64>,
    /// When to sum the matches' size, once the search has stayed the same for a moment.
    match_size_due: Option<Instant>,
    exif_index: ExifIndex,
    /// The folder was listed again since the index was read, so another program may have given its
    /// files other stars.
    #[cfg(feature = "marks")]
    stars_may_be_old: bool,
    #[cfg(feature = "marks")]
    stars_rx: Receiving<(Vec<StarsRead>, threads::Working)>,
    /// The files whose keywords or comment changed after they were indexed. The next search in the
    /// index reads only these files again.
    exif_to_read_again: HashSet<OsString>,
    /// Since F5 (`read_whole_index_again`).
    is_index_old: bool,
    /// The thread stops once this no longer waits for it (`Receiving::is_waited_for`).
    exif_index_rx: Receiving<(HashMap<OsString, IndexEntry>, Working)>,
}

impl Search {
    /// Whether a change of marks or stars changes the matches.
    #[cfg(feature = "marks")]
    pub(crate) fn is_about_marks(&self) -> bool {
        self.has_term_with(&["mark:", "stars:"])
    }

    fn has_term_with(&self, prefixes: &[&str]) -> bool {
        parse(&self.query).is_some_and(|q| q.has_term_with(prefixes))
    }

    pub(crate) fn clear_query(&mut self) {
        self.query.clear();
    }

    pub(crate) fn is_in_the_index(&self) -> bool {
        self.has_term_with(&INDEX_TERMS.map(|(word, _)| word))
    }

    /// Has the files read again at the next search in the index, as their keywords or comment
    /// changed.
    pub(crate) fn read_exif_again(&mut self, names: impl IntoIterator<Item = OsString>) {
        self.exif_to_read_again.extend(names);
    }

    /// F5: another program may have changed any file's keywords, comment or date. The next search
    /// for them reads them all again (`take_old_index`), also after a first reading that runs now.
    pub(crate) fn read_whole_index_again(&mut self) {
        self.is_index_old = self.exif_index.texts().is_some() || self.exif_index_rx.is_some();
    }

    /// Before a search of the text or the dates in the index, which answers until the files are
    /// read again. Not for one of the stars, which have a cheaper way (`files_holding_stars`).
    fn take_old_index(&mut self) {
        if let ExifIndex::Read(index) = &self.exif_index
            && self.exif_index_rx.is_none()
            && std::mem::take(&mut self.is_index_old)
        {
            self.exif_to_read_again.extend(index.keys().cloned());
        }
    }

    /// Whether a search in the index waits for files that are read again once their writes end.
    pub(crate) fn indexed_search_waits_for_writes(&self, reads_stars: bool) -> bool {
        let mut words = INDEX_TERMS.map(|(word, _)| word).to_vec();
        words.extend(reads_stars.then_some("stars:"));
        !self.exif_to_read_again.is_empty() && self.has_term_with(&words)
    }

    /// Gives the index the stars that the file `name` was just read to hold. Returns whether it
    /// held others.
    #[cfg(feature = "marks")]
    pub(crate) fn correct_stars_of(&mut self, name: &std::ffi::OsStr, stars: u8) -> bool {
        let (ExifIndex::Read(index) | ExifIndex::Died(index)) = &mut self.exif_index else {
            return false;
        };
        let Some(entry) = index.get_mut(name).filter(|entry| entry.stars != stars) else {
            return false;
        };
        // Not read from what was noted, so the file is read again next time.
        (entry.stars, entry.stars_read_from) = (stars, None);
        true
    }

    #[cfg(feature = "marks")]
    fn note_stars_read_from(&mut self, name: &std::ffi::OsStr, from: Option<StarsReadFrom>) {
        if let ExifIndex::Read(index) | ExifIndex::Died(index) = &mut self.exif_index
            && let Some(entry) = index.get_mut(name)
        {
            entry.stars_read_from = from;
        }
    }

    /// Drops the index and stops its reading, because another folder opens.
    pub(crate) fn forget_exif_index(&mut self) {
        self.exif_index = ExifIndex::NotRead;
        self.is_index_old = false;
        self.exif_to_read_again.clear();
        self.exif_index_rx = Receiving::none();
        #[cfg(feature = "marks")]
        {
            (self.stars_may_be_old, self.stars_rx) = (false, Receiving::none());
        }
    }

    pub(crate) fn receive_match_size(&mut self, size: &mut u64) {
        add_sent_sizes(&mut self.match_size_rx, size);
    }

    pub(crate) fn match_size_known(&self) -> bool {
        self.match_size_rx.is_none() && self.match_size_due.is_none()
    }

    /// The row of `file` among the matches. `find` looks it up only for a file other than the two
    /// kept.
    pub(crate) fn row_of(
        &self,
        file: usize,
        shown: usize,
        find: impl FnOnce() -> Option<usize>,
    ) -> Option<usize> {
        let mut rows = self.match_rows.get();
        if let Some((_, row)) = rows.iter().flatten().find(|r| r.0 == file) {
            return *row;
        }
        let row = find();
        rows[(file != shown) as usize] = Some((file, row));
        self.match_rows.set(rows);
        row
    }
}

#[cfg(test)]
impl Search {
    pub(crate) fn set_query(&mut self, query: &str) {
        self.query = query.into();
    }

    pub(crate) fn set_exif_index(&mut self, index: HashMap<OsString, String>) {
        let entry = |text| IndexEntry {
            text,
            day: None,
            stars: 0,
            #[cfg(feature = "marks")]
            stars_read_from: None,
        };
        let index = index.into_iter().map(|(n, t)| (n, entry(t)));
        self.exif_index = ExifIndex::Read(index.collect());
    }

    /// Makes the search wait for a reading of stars that ends when what is returned is dropped.
    #[cfg(feature = "marks")]
    pub(crate) fn hold_stars_reading(&mut self) -> mpsc::Sender<impl Sized + use<>> {
        let (tx, rx) = mpsc::channel();
        self.stars_rx = Receiving::of(rx);
        tx
    }

    pub(crate) fn has_exif_index(&self) -> bool {
        self.exif_index.texts().is_some()
    }

    pub(crate) fn reads_exif_again(&self, name: &str) -> bool {
        self.exif_to_read_again.contains(std::ffi::OsStr::new(name))
    }

    pub(crate) fn has_nothing_to_read_again(&self) -> bool {
        self.exif_to_read_again.is_empty()
    }

    pub(crate) fn reads_index(&self) -> bool {
        #[cfg(feature = "marks")]
        if self.stars_rx.is_some() {
            return true;
        }
        self.exif_index_rx.is_some()
    }

    pub(crate) fn drop_index_reading(&mut self) {
        self.exif_index_rx = Receiving::none();
    }
}

impl crate::App {
    pub(crate) fn search_field(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if !self.search.query.is_empty()
                && crate::ui::menus::small_button(ui, ShownText::untranslated(theme::icon::CLOSE))
                    .clicked()
            {
                self.search.query.clear();
                self.update_search(ui.ctx());
                self.panel.scroll_to_shown();
            }
            // A fixed ID, so that the X button appearing in front of the field does not make it a
            // new widget, which would lose the focus after the first letter.
            let hint = match self.config.fuzzy_search {
                true => tr("Search file names (3+ letters), re: pattern, or exif: camera, date …"),
                false => tr("Filter file names by pattern, or exif: camera, date …"),
            };
            let edit = egui::TextEdit::singleline(&mut self.search.query)
                .id(egui::Id::unique("file search"))
                .hint(hint);
            // Laid out from the right, so that the field takes what is left: a row wider than the
            // panel would widen it every frame.
            let geeqie = !self.config.fuzzy_search;
            let mut changed = false;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if geeqie
                    && crate::ui::menus::checkbox(
                        ui,
                        &mut self.config.search_case_sensitive,
                        tr("Case"),
                    )
                    .tip(tr("Tell upper and lower case apart"))
                    .changed()
                {
                    self.config.save();
                    changed = true;
                }
                if crate::ui::menus::selectable(ui, geeqie, ShownText::untranslated(".*"))
                    .tip(tr("Regular expression instead of fuzzy search"))
                    .clicked()
                {
                    self.config.fuzzy_search = geeqie;
                    self.config.save();
                    changed = true;
                }
                let field = ui.add(edit.desired_width(ui.available_width()));
                if std::mem::take(&mut self.search.wants_focus) {
                    field.request_focus();
                }
                changed |= field.changed();
            });
            if changed {
                self.update_search(ui.ctx());
            }
        });
        if let Some(e) = &self.search.error {
            let colour = ui.visuals().error_fg_color;
            ui.show_styled(e.clone(), |t| t.color(colour));
        }
    }

    /// Runs the search again, also when the list changed, as its places did too.
    pub(crate) fn update_search(&mut self, ctx: &egui::Context) {
        let query = self.search.query.trim().to_owned();
        let query = query.as_str();
        self.search.match_rows.set(Default::default());
        // A Shift range of the keys is no longer the rows it was.
        self.list.set_range_end(None);
        // Another search may have as many matches, and the position "[n/m]" told for another pane
        // would stay.
        self.status_bar.forget_position_text();
        self.search.error = None;
        let matches = self.search_matches(ctx, query);
        // The selected files that the search hides are kept apart, so an action acts on what is
        // shown.
        if self.list.set_matches(matches) {
            self.selection_changed(ctx);
        }
        // A new search drops the receiver, which stops the old sum.
        self.list.set_match_size(0);
        self.search.match_size_rx = Receiving::none();
        // Not at each letter typed, because each would copy every match's name, 500,000 for an "a".
        let wait = std::time::Duration::from_millis(200);
        self.search.match_size_due = self.list.matches().is_some().then(|| Instant::now() + wait);
        ctx.request_repaint_after(wait);
    }

    pub(crate) fn sum_match_size(&mut self, ctx: &egui::Context) {
        let Some(due) = self.search.match_size_due else {
            return;
        };
        // Asked again each frame, because a frame drawn before it is due drops the earlier request.
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            return ctx.request_repaint_after(wait);
        }
        self.search.match_size_due = None;
        let Some(m) = self.list.matches() else {
            return;
        };
        let names: Vec<OsString> = m.iter().map(|&i| self.list.files()[i].clone()).collect();
        self.search.match_size_rx = self.sum_in_background(ctx, names);
    }

    /// The sum stops when what is returned is dropped.
    pub(crate) fn sum_in_background(
        &self,
        ctx: &egui::Context,
        names: Vec<OsString>,
    ) -> Receiving<u64> {
        let (tx, rx) = mpsc::channel();
        let with_subfolders = self.folder.walks_subfolders();
        let (dir, places, ctx) = (
            self.folder.dir().to_path_buf(),
            self.folder.places(),
            ctx.clone(),
        );
        let mut gate = gate_for_sizes(&places, self.decoding.images_awaited());
        let sum = Receiving::of(rx);
        let is_wanted = sum.is_waited_for();
        threads::spawn(Busy::NoPointer(Unwaited::LookUp), move || {
            let size = |n: &OsString| size_through(&mut gate, &dir.join(n), &is_wanted);
            let sizes = names.iter().filter_map(size);
            send_sizes_unless_on_a_share(&places, with_subfolders, sizes, tx, &ctx);
        });
        sum
    }

    pub(crate) fn receive_exif_index(&mut self, ctx: &egui::Context) {
        // The busy pointer goes when this returns, once the search has the index.
        let (index, _pointer) = match self.search.exif_index_rx.take() {
            Took::Nothing => return,
            Took::Answer(answer) => (answer.0, Some(answer.1)),
            // Without any index, the search would start reading again at once, so it gets an empty
            // one, and the user is told. The names it lacks are not read again either.
            Took::Gone => {
                self.search.exif_index.note_died();
                self.tell_background_stopped(tr("The EXIF index"));
                (HashMap::new(), None)
            }
        };
        self.search.exif_index.add(index);
        #[cfg(feature = "marks")]
        self.give_index_the_stars_of_rows();
        // Names that came while it was read.
        self.index_new_names();
        self.update_search(ctx);
    }

    /// Makes the next search read the names in the list that the index lacks: renamed, moved in, or
    /// from subfolders turned on.
    pub(crate) fn index_new_names(&mut self) {
        if let ExifIndex::Read(index) = &self.search.exif_index {
            let missing = self.list.files().iter().filter(|n| !index.contains_key(*n));
            self.search.exif_to_read_again.extend(missing.cloned());
        }
    }

    /// The files a search finds: for one term as `term_matches` orders them, and for a combined one
    /// in list order. `None` for no search.
    fn search_matches(&mut self, ctx: &egui::Context, query: &str) -> Option<Vec<usize>> {
        match parse(query)? {
            Query::Term(term) => self.term_matches(ctx, &term, 3),
            // While a term is not known yet, the whole search finds nothing. Taken as "no match", a
            // `-exif:` term would show every file.
            tree => Some(self.query_matches(ctx, &tree).unwrap_or_default()),
        }
    }

    /// The files a part of a combined search finds. An and keeps the order of its first part that
    /// is no "not", and an or that of its parts one after the other. `None` while a term in it is
    /// not known yet.
    fn query_matches(&mut self, ctx: &egui::Context, query: &Query) -> Option<Vec<usize>> {
        use Query;
        let n = self.list.files().len();
        let mask = |hits: &[usize]| {
            let mut mask = vec![false; n];
            hits.iter().for_each(|&i| mask[i] = true);
            mask
        };
        match query {
            Query::Term(term) => match index_term(term) {
                Some((IndexTerm::Exif, words)) => self.exif_matches(ctx, words),
                Some((IndexTerm::Date, dates)) => self.date_matches(ctx, dates),
                None => match self.stars_read_for(term) {
                    Some(n) => self.star_matches(ctx, n),
                    None => {
                        let found = self.term_matches(ctx, term, 1).unwrap_or_default();
                        // A term that cannot be read finds nothing under a "not" too, where taken
                        // as "no match" it would show every file.
                        (self.search.error.is_none()).then_some(found)
                    }
                },
            },
            Query::Not(inner) => {
                let out = mask(&self.query_matches(ctx, inner)?);
                Some((0..n).filter(|&i| !out[i]).collect())
            }
            Query::Or(parts) => {
                let mut seen = vec![false; n];
                let mut found = Vec::new();
                for part in parts {
                    for i in self.query_matches(ctx, part)? {
                        if !std::mem::replace(&mut seen[i], true) {
                            found.push(i);
                        }
                    }
                }
                Some(found)
            }
            Query::And(parts) => {
                let lead = parts.iter().position(|p| !matches!(p, Query::Not(_)));
                let mut found: Vec<usize> = match lead {
                    Some(at) => self.query_matches(ctx, &parts[at])?,
                    None => (0..n).collect(),
                };
                for (at, part) in parts.iter().enumerate() {
                    if Some(at) == lead {
                        continue;
                    }
                    // A "not" is left out directly, and the other parts keep what both find.
                    let (inner, keep) = match part {
                        Query::Not(inner) => (inner.as_ref(), false),
                        part => (part, true),
                    };
                    let hit = mask(&self.query_matches(ctx, inner)?);
                    found.retain(|&i| hit[i] == keep);
                }
                Some(found)
            }
        }
    }

    /// The files one term finds: a prefixed one, or the names, fuzzy from `min` letters or as a
    /// regular expression.
    fn term_matches(&mut self, ctx: &egui::Context, term: &str, min: usize) -> Option<Vec<usize>> {
        // Shown only in Geeqie's mode.
        let case = self.config.search_case_sensitive && !self.config.fuzzy_search;
        let regex = |this: &mut Self, pattern: &str| match regex(pattern, case) {
            Ok(re) => regex_matches(this.list.files(), &re),
            Err(e) => {
                this.search.error = Some(tf!("Not a pattern: {e}", e));
                Vec::new()
            }
        };
        match index_term(term) {
            Some((IndexTerm::Exif, words)) => {
                return Some(self.exif_matches(ctx, words).unwrap_or_default());
            }
            Some((IndexTerm::Date, dates)) => {
                return Some(self.date_matches(ctx, dates).unwrap_or_default());
            }
            None => {}
        }
        if let Some(n) = self.stars_read_for(term) {
            return Some(self.star_matches(ctx, n).unwrap_or_default());
        }
        match term.strip_prefix("re:") {
            Some(pattern) if !pattern.is_empty() => Some(regex(self, pattern)),
            _ => {
                if self.is_unreadable_mark(term) {
                    return Some(Vec::new());
                }
                self.mark_matches(term)
                    .or_else(|| match self.config.fuzzy_search {
                        true => {
                            (term.chars().count() >= min).then(|| matches(self.list.files(), term))
                        }
                        // From the first letter, as in Geeqie's file filter.
                        false => (!term.is_empty()).then(|| regex(self, term)),
                    })
            }
        }
    }

    /// Files whose EXIF contains every word, or that a regular expression after "re:" finds.
    fn exif_matches(&mut self, ctx: &egui::Context, words: &str) -> Option<Vec<usize>> {
        let re = match words.strip_prefix("re:").map(|p| regex(p, false)) {
            Some(Err(e)) => {
                self.search.error = Some(tf!("Not a pattern: {e}", e));
                return None;
            }
            Some(Ok(re)) => Some(re),
            None => None,
        };
        // The index is lowercase, and a regular expression ignores case.
        let words = words.to_lowercase();
        let words: Vec<&str> = words.split_whitespace().collect();
        self.search.take_old_index();
        self.index_matches(ctx, |entry| match &re {
            Some(re) => re.is_match(entry.text.as_bytes()),
            None => words.iter().all(|w| entry.text.contains(w)),
        })
    }

    /// Files whose day is within the dates of a "date:" term. Dates that `parse_dates` cannot read
    /// are told under the search field, and find nothing.
    fn date_matches(&mut self, ctx: &egui::Context, dates: &str) -> Option<Vec<usize>> {
        let Some(range) = parse_dates(dates) else {
            self.search.error = Some(tr(
                "Not a date: write 2024, 2024-06, 2024-06-15 or a range such as 2024-06..2024-08",
            ));
            return None;
        };
        self.search.take_old_index();
        self.index_matches(ctx, |entry| entry.day.is_some_and(|d| range.contains(&d)))
    }

    /// Files whose index entry `hit` takes, in list order. The first search that needs the index
    /// reads all files in the background. `None` until every file in the list is read, as an unread
    /// one may match or not.
    fn index_matches(
        &mut self,
        ctx: &egui::Context,
        hit: impl Fn(&IndexEntry) -> bool + Sync,
    ) -> Option<Vec<usize>> {
        // Files edited since are read again alone, while the search goes on with the index there
        // is. That waits until the keywords are written, so that no file is read before its sidecar
        // landed. Entries that no listing has checked are read once one has seen their files, and
        // that listing searches again.
        if self.list.has_unchecked_entries() {
            return None;
        }
        let with_stars = cfg!(feature = "marks") && self.config.read_xmp_stars;
        let writing = self.file_operations.is_writing_sidecars();
        if !writing
            && self.search.exif_index.texts().is_some()
            && !self.search.exif_to_read_again.is_empty()
            && self.search.exif_index_rx.is_none()
        {
            let (tx, rx) = answer_channel(&self.busy);
            let names: Vec<OsString> = self.search.exif_to_read_again.drain().collect();
            let dir = self.folder.dir().to_path_buf();
            let awaited = self.decoding.images_awaited().clone();
            self.search.exif_index_rx = Receiving::of(rx);
            let is_wanted = self.search.exif_index_rx.is_waited_for();
            threads::spawn_answering(tx, ctx, move || {
                exif_index(&dir, &names, with_stars, (&is_wanted, &awaited))
            });
        }
        let Some(index) = self.search.exif_index.texts() else {
            if self.search.exif_index_rx.is_none() {
                // Marks made while keywords are written are kept for after this first index.
                if !writing {
                    self.search.exif_to_read_again.clear();
                }
                let (tx, rx) = answer_channel(&self.busy);
                let (dir, files) = (self.folder.dir().to_path_buf(), self.list.files().to_vec());
                let awaited = self.decoding.images_awaited().clone();
                self.search.exif_index_rx = Receiving::of(rx);
                let is_wanted = self.search.exif_index_rx.is_waited_for();
                threads::spawn_answering(tx, ctx, move || {
                    exif_index(&dir, &files, with_stars, (&is_wanted, &awaited))
                });
            }
            return None;
        };
        let is_unknown = std::sync::atomic::AtomicBool::new(false);
        // In parallel, because it is 500,000 lookups at each letter typed.
        let hits = in_parts(
            self.list.files(),
            background_threads().min(8),
            |part, at| {
                let mut hits = Vec::new();
                for (i, f) in part.iter().enumerate() {
                    match index.get(f) {
                        Some(entry) if hit(entry) => hits.push(at + i),
                        Some(_) => {}
                        None => is_unknown.store(true, std::sync::atomic::Ordering::Relaxed),
                    }
                }
                hits
            },
        );
        (!is_unknown.into_inner()).then_some(hits)
    }

    /// The stars that `term` asks for, when the files' own stars must be read to answer it, which
    /// none are for 0 stars. A number no photo can have is told (`is_unreadable_mark`).
    fn stars_read_for(&self, term: &str) -> Option<u8> {
        let reads = cfg!(feature = "marks") && self.config.read_xmp_stars;
        let n = term.strip_prefix("stars:").filter(|_| reads)?;
        n.trim().parse().ok().filter(|n| (1..=5).contains(n))
    }

    /// Files that hold `n` stars or more themselves. After the folder was listed again, the stars
    /// of the files that changed are read again, while the index there is answers.
    #[cfg(feature = "marks")]
    fn files_holding_stars(&mut self, ctx: &egui::Context, n: u8) -> Option<Vec<usize>> {
        // Not beside a reading of the index, which would add its older stars after these. The
        // search is run again when that one ends.
        let search = &self.search;
        let is_index_read = search.exif_index.texts().is_some() && search.exif_index_rx.is_none();
        if search.stars_may_be_old && is_index_read && search.stars_rx.is_none() {
            self.search.stars_may_be_old = false;
            let (tx, rx) = answer_channel(&self.busy);
            let index = self.search.exif_index.texts();
            let read_from =
                |name: &OsString| index.and_then(|index| index.get(name)?.stars_read_from);
            let files = (self.list.files().iter()).map(|name| (name.clone(), read_from(name)));
            let (dir, files) = (self.folder.dir().to_path_buf(), files.collect::<Vec<_>>());
            let awaited = self.decoding.images_awaited().clone();
            self.search.stars_rx = Receiving::of(rx);
            let is_wanted = self.search.stars_rx.is_waited_for();
            threads::spawn_answering(tx, ctx, move || {
                stars_of_files(&dir, &files, (&is_wanted, &awaited))
            });
        }
        self.index_matches(ctx, |entry| entry.stars >= n)
    }

    /// A search that ended meanwhile keeps them for the next.
    #[cfg(feature = "marks")]
    pub(crate) fn receive_stars_of_files(&mut self, ctx: &egui::Context) {
        let (read, _pointer) = match self.search.stars_rx.take() {
            Took::Nothing => return,
            Took::Answer(answer) => (answer.0, Some(answer.1)),
            Took::Gone => {
                self.tell_background_stopped(tr("The EXIF index"));
                (Vec::new(), None)
            }
        };
        for (name, stars, read_from) in read {
            self.search.correct_stars_of(&name, stars);
            self.search.note_stars_read_from(&name, read_from);
        }
        self.give_index_the_stars_of_rows();
        if self.search.is_about_marks() {
            self.update_search(ctx);
        }
    }

    /// The folder was listed again: a `stars:` search reads the files' own stars again, at once or
    /// when it is typed.
    #[cfg(feature = "marks")]
    pub(crate) fn read_stars_of_search_again(&mut self, ctx: &egui::Context) {
        let search = &mut self.search;
        let is_read = search.exif_index.texts().is_some() || search.exif_index_rx.is_some();
        search.stars_may_be_old = self.config.read_xmp_stars && is_read;
        if search.stars_may_be_old && search.has_term_with(&["stars:"]) {
            self.update_search(ctx);
        }
    }

    /// Files with `n` stars or more, in Glimt or else in the file itself. `None` until every file
    /// in the list is read.
    #[cfg(feature = "marks")]
    fn star_matches(&mut self, ctx: &egui::Context, n: u8) -> Option<Vec<usize>> {
        let in_files = self.files_holding_stars(ctx, n)?;
        let decided = self.marked_names(crate::metadata::marks::decides_the_stars);
        let own = self.marked_names(|(_, stars)| stars >= n);
        let mut is_hit = vec![false; self.list.files().len()];
        in_files.into_iter().for_each(|i| is_hit[i] = true);
        let files = self.list.files().iter().enumerate();
        let hits = files.filter(|(i, name)| match decided.contains(name.as_os_str()) {
            true => own.contains(name.as_os_str()),
            false => is_hit[*i],
        });
        Some(hits.map(|(i, _)| i).collect())
    }

    #[cfg(not(feature = "marks"))]
    fn star_matches(&mut self, ctx: &egui::Context, n: u8) -> Option<Vec<usize>> {
        self.index_matches(ctx, |entry| entry.stars >= n)
    }

    /// Tells it under the search field when `term` is a "mark:" or "stars:" without a number it
    /// can have. Not taken for a file name, so that a later Glimt can give such a term a meaning.
    #[cfg(feature = "marks")]
    fn is_unreadable_mark(&mut self, term: &str) -> bool {
        let is_in = |n: &str, range: std::ops::RangeInclusive<u8>| {
            n.trim().parse().is_ok_and(|n| range.contains(&n))
        };
        let error = match (term.strip_prefix("mark:"), term.strip_prefix("stars:")) {
            (Some(n), _) if !is_in(n, 1..=6) => tr("Not a mark: write mark:1 to mark:6"),
            (_, Some(n)) if !is_in(n, 0..=5) => {
                tr("Not a number of stars: write stars:0 to stars:5, which finds that many or more")
            }
            _ => return false,
        };
        self.search.error = Some(error);
        true
    }

    /// Every one, in a build without marks.
    #[cfg(not(feature = "marks"))]
    fn is_unreadable_mark(&mut self, term: &str) -> bool {
        let is_one = term.starts_with("mark:") || term.starts_with("stars:");
        if is_one {
            self.search.error = Some(tr("This Glimt was built without marks and stars"));
        }
        is_one
    }

    /// "mark:2" finds the files with mark 2, "stars:3" those with three stars or more, and
    /// "stars:0" every file.
    #[cfg(feature = "marks")]
    fn mark_matches(&self, query: &str) -> Option<Vec<usize>> {
        let (mark, n) = match (query.strip_prefix("mark:"), query.strip_prefix("stars:")) {
            (Some(n), _) => (
                true,
                n.trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=6).contains(n))?,
            ),
            (_, Some(n)) => (false, n.trim().parse::<u8>().ok()?),
            _ => return None,
        };
        if !mark && n == 0 {
            return Some((0..self.list.files().len()).collect());
        }
        let hit = |(bits, stars): (u8, u8)| {
            if mark {
                bits & (1 << (n - 1)) != 0
            } else {
                stars >= n
            }
        };
        let names = self.marked_names(hit);
        Some(
            (0..self.list.files().len())
                .filter(|&i| names.contains(self.list.files()[i].as_os_str()))
                .collect(),
        )
    }

    /// The names in the list of the files whose (marks, stars) `hit` takes. They come from the
    /// marked files, a few thousand at most, rather than a path made for each of 500,000 at every
    /// key press.
    #[cfg(feature = "marks")]
    pub(crate) fn marked_names(&self, hit: impl Fn((u8, u8)) -> bool) -> HashSet<&std::ffi::OsStr> {
        (self.marks.marked())
            .filter(|&(_, v)| hit(v))
            .filter_map(|(p, _)| Some(p.strip_prefix(self.folder.dir()).ok()?.as_os_str()))
            .collect()
    }

    #[cfg(not(feature = "marks"))]
    fn mark_matches(&self, _: &str) -> Option<Vec<usize>> {
        None
    }

    /// Shows the field with the file list, out of full screen, if it was hidden. The / itself is
    /// not typed into it.
    pub(crate) fn focus_search_field(&mut self, ctx: &egui::Context, fullscreen: bool) {
        if !self.config.search_bar {
            self.config.search_bar = true;
            self.config.save();
        }
        self.panel.show();
        if fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        ctx.input_mut(|i| (i.events).retain(|e| *e != egui::Event::Text("/".into())));
        // Given when the field is drawn, because egui drops the focus on a widget not drawn yet.
        self.search.wants_focus = true;
    }
}

/// The score of the lowercase `name`, higher is better, `None` for no match. Generic over bytes
/// (ASCII names, no allocation) and chars.
fn score<T: Copy + PartialEq>(name: &[T], query: &[T], word: impl Fn(T) -> bool) -> Option<i32> {
    // A plain substring is what people usually type, so it always beats a scattered match.
    if let Some(start) = name.windows(query.len()).position(|w| w == query) {
        let at_word = start == 0 || !word(name[start - 1]);
        return Some(1000 + 50 * at_word as i32 - start.min(100) as i32);
    }
    let (mut score, mut q, mut last) = (0, 0, None::<usize>);
    for (i, &c) in name.iter().enumerate() {
        if q == query.len() {
            break;
        }
        if c != query[q] {
            continue;
        }
        score += 16;
        match last {
            Some(l) if l + 1 == i => score += 15,
            Some(l) => score -= ((i - l - 1) as i32).min(10),
            None => score -= (i as i32).min(20),
        }
        if i == 0 || !word(name[i - 1]) {
            score += 10;
        }
        (q, last) = (q + 1, Some(i));
    }
    (q == query.len()).then_some(score)
}

/// What follows the word of a term that looks in the index, and its kind.
fn index_term(term: &str) -> Option<(IndexTerm, &str)> {
    (INDEX_TERMS.iter()).find_map(|&(word, kind)| Some((kind, term.strip_prefix(word)?)))
}

/// The tree of a search, `None` for an empty one. A term starts at a prefix, and the words after it
/// belong to it, so `exif:canon 2024:05` stays one term. `|` binds loosest, and `(`, `-(` and `)`
/// group, all as words of their own, so a regular expression keeps its own parentheses and bars. A
/// `)` too many is left out, and a missing one is assumed.
fn parse(query: &str) -> Option<Query> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let mut at = 0;
    let parsed = parse_or(&tokens, &mut at, 0);
    // After a stray ")" the rest is read on.
    let mut parts: Vec<Query> = parsed.into_iter().collect();
    while at < tokens.len() {
        at += 1;
        parts.extend(parse_or(&tokens, &mut at, 0));
    }
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(Query::And(parts)),
    }
}

fn prefixed(t: &str) -> bool {
    PREFIXES.iter().any(|p| t.starts_with(p))
}

/// Up to a `)` or the end.
fn parse_or(tokens: &[&str], at: &mut usize, depth: usize) -> Option<Query> {
    let mut parts: Vec<Query> = Vec::new();
    loop {
        parts.extend(parse_and(tokens, at, depth));
        match tokens.get(*at) {
            Some(&OR) => *at += 1,
            _ => break,
        }
    }
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(Query::Or(parts)),
    }
}

/// Up to a `|`, a `)` or the end.
fn parse_and(tokens: &[&str], at: &mut usize, depth: usize) -> Option<Query> {
    let mut parts: Vec<Query> = Vec::new();
    // Words after a term belong to it, and after a group they start a search of the names.
    let mut open_term = false;
    while let Some(&token) = tokens.get(*at) {
        let is_open = |t: &str| t == OPEN || t.strip_prefix(NOT) == Some(OPEN);
        match token {
            OR | CLOSE => break,
            _ if is_open(token) && depth < MAX_NESTING => {
                *at += 1;
                let inner = parse_or(tokens, at, depth + 1);
                if tokens.get(*at) == Some(&CLOSE) {
                    *at += 1;
                }
                if let Some(inner) = inner {
                    parts.push(match token {
                        OPEN => inner,
                        _ => Query::Not(Box::new(inner)),
                    });
                }
                open_term = false;
            }
            _ => {
                *at += 1;
                // A date has no spaces, so the words after a "date:" term start a search of the
                // names.
                let takes_words = !token.trim_start_matches(NOT).starts_with("date:");
                match token.strip_prefix(NOT).filter(|rest| prefixed(rest)) {
                    Some(rest) => {
                        parts.push(Query::Not(Box::new(Query::Term(rest.to_owned()))));
                        open_term = takes_words;
                    }
                    None if open_term && !prefixed(token) => {
                        let last = match parts.last_mut() {
                            Some(Query::Not(inner)) => inner.as_mut(),
                            Some(last) => last,
                            None => unreachable!("a term is open"),
                        };
                        if let Query::Term(text) = last {
                            text.push(' ');
                            text.push_str(token);
                        }
                    }
                    None => {
                        parts.push(Query::Term(token.to_owned()));
                        open_term = takes_words;
                    }
                }
            }
        }
    }
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(Query::And(parts)),
    }
}

/// For a pattern that is not valid, returns why, to show while typing.
fn regex(pattern: &str, case: bool) -> Result<regex::bytes::Regex, ShownText> {
    regex::bytes::RegexBuilder::new(pattern)
        .case_insensitive(!case)
        .build()
        .map_err(|e| {
            // The last line says what is wrong, and the ones before point at where.
            let text = e.to_string();
            let last = text.lines().last().unwrap_or_default();
            ShownText::of_message(last.trim_start_matches("error: "))
        })
}

/// In list order.
fn regex_matches(names: &[std::ffi::OsString], re: &regex::bytes::Regex) -> Vec<usize> {
    let hits = in_parallel(names, |name, _| {
        re.is_match(name.as_encoded_bytes()).then_some(0)
    });
    hits.into_iter().map(|h| h.1).collect()
}

/// The matching names, best first, then in list order. 300,000 names take a few milliseconds.
fn matches(names: &[std::ffi::OsString], query: &str) -> Vec<usize> {
    let query_chars: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let query_bytes = query
        .is_ascii()
        .then(|| query.to_ascii_lowercase().into_bytes());
    let score_one = |name: &std::ffi::OsString, buf: &mut Vec<u8>| {
        let bytes = name.as_encoded_bytes();
        match &query_bytes {
            Some(q) if bytes.is_ascii() => {
                buf.clear();
                buf.extend(bytes.iter().map(u8::to_ascii_lowercase));
                score(buf, q, |b: u8| b.is_ascii_alphanumeric())
            }
            _ => {
                let lower: Vec<char> = name
                    .to_string_lossy()
                    .chars()
                    .flat_map(char::to_lowercase)
                    .collect();
                score(&lower, &query_chars, char::is_alphanumeric)
            }
        }
    };
    let mut hits = in_parallel(names, score_one);
    hits.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|h| h.1).collect()
}

/// (score, index) of the names `score_one` matches, in list order. Each thread lends it a buffer of
/// its own.
fn in_parallel(
    names: &[std::ffi::OsString],
    score_one: impl Fn(&std::ffi::OsString, &mut Vec<u8>) -> Option<i32> + Sync,
) -> Vec<(i32, usize)> {
    crate::support::threads::in_parts(
        names,
        crate::support::threads::background_threads().min(8),
        |part, at| {
            let mut buf = Vec::new();
            (part.iter().enumerate())
                .filter_map(|(i, n)| Some((score_one(n, &mut buf)?, at + i)))
                .collect()
        },
    )
}

/// The days a "date:" term covers, ends included: `2024`, `2024-06` or `2024-06-15`, or a range
/// `FROM..TO`, where either end may be left out. `None` for any other text, a bare `..`, or a range
/// that ends before it starts.
fn parse_dates(text: &str) -> Option<std::ops::RangeInclusive<Day>> {
    let (from, to) = match text.split_once("..") {
        Some(("", "")) => return None,
        Some(ends) => ends,
        None => return days_of(text),
    };
    let from = match from {
        "" => Day(0),
        from => *days_of(from)?.start(),
    };
    let to = match to {
        "" => Day(u32::MAX),
        to => *days_of(to)?.end(),
    };
    (from <= to).then_some(from..=to)
}

/// The days that `2024`, `2024-06` or `2024-06-15` covers.
fn days_of(date: &str) -> Option<std::ops::RangeInclusive<Day>> {
    let parts: Vec<&str> = date.split('-').collect();
    match parts[..] {
        [year] => {
            let year = number(year, 4)?;
            Some(Day::new(year, 1, 1)?..=Day::new(year, 12, 31)?)
        }
        [year, month] => {
            let (year, month) = (number(year, 4)?, number(month, 2)?);
            let last = days_in_month(year, month)?;
            Some(Day::new(year, month, 1)?..=Day::new(year, month, last)?)
        }
        [year, month, day] => {
            let day = Day::new(number(year, 4)?, number(month, 2)?, number(day, 2)?)?;
            Some(day..=day)
        }
        _ => None,
    }
}

/// The number written with exactly `digits` digits. `None` for a sign or a space.
fn number(text: &str, digits: usize) -> Option<u32> {
    let is_digits = text.len() == digits && text.bytes().all(|b| b.is_ascii_digit());
    is_digits.then(|| text.parse().ok())?
}

fn days_in_month(year: u32, month: u32) -> Option<u32> {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    Some(match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    })
}

/// The day of its EXIF DateTimeOriginal as written, with no change of time zone, else of its
/// modification time in local time. `None` when neither can be read.
fn day_of(path: &Path, exif_date: Option<&str>) -> Option<Day> {
    exif_date.and_then(Day::from_text).or_else(|| {
        let modified = crate::files::file_io::look_through(path)
            .metadata()
            .ok()?
            .modified()
            .ok()?;
        let secs = modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Day::from_text(&crate::support::format::local_time(
            i64::try_from(secs).ok()?,
        ))
    })
}

/// The stars that each of `files` holds itself, but for those unchanged since their stars were last
/// read. Each star that Glimt writes to a sidecar has the folder listed again, which must not read
/// every file (#434).
#[cfg(feature = "marks")]
fn stars_of_files(
    dir: &Path,
    files: &[(OsString, Option<StarsReadFrom>)],
    (is_wanted, awaited): (&(dyn Fn() -> bool + Sync), &ImagesAwaited),
) -> Vec<StarsRead> {
    crate::support::threads::in_parts(files, small_alloc_threads(), |part, _| {
        let mut gate = ReadsFirst::for_files_anywhere(awaited);
        let mut out = Vec::new();
        for (name, before) in part.iter().take_while(|_| is_wanted()) {
            let path = dir.join(name);
            gate.before_a_look(&path);
            let now = stars_read_from(&path);
            if now.is_some() && now == *before {
                continue;
            }
            // What could not be read is read again the next time, though nothing changed.
            let read = threads::catch_panic(|| crate::metadata::xmp::stars(&path)).flatten();
            out.push((
                name.clone(),
                read.unwrap_or(0),
                now.filter(|_| read.is_some()),
            ));
        }
        out
    })
}

/// The fingerprints of the file at `path` and its sidecar. `None` when a look failed, and when
/// either was changed in the last few seconds: a file system may keep times of whole seconds, two
/// on FAT, so another change just after this look could leave the same fingerprint.
#[cfg(feature = "marks")]
fn stars_read_from(path: &Path) -> Option<StarsReadFrom> {
    let side = file_io::fingerprint_if_there(&crate::metadata::xmp::sidecar(path)).ok()?;
    let file = file_io::fingerprint_of_file_read(path)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let settled = i64::try_from(now.ok()?.as_secs()).ok()? - 3;
    let is_settled = |f: &FileFingerprint| f.2.0 < settled;
    (is_settled(&file) && side.as_ref().is_none_or(is_settled)).then_some((file, side))
}

/// Reads the index entry of every file in parallel (`small_alloc_threads`) until `is_wanted` says
/// nobody waits for it. On a share each read waits for the images `awaited` first.
fn exif_index(
    dir: &Path,
    files: &[OsString],
    with_stars: bool,
    (is_wanted, awaited): (&(dyn Fn() -> bool + Sync), &ImagesAwaited),
) -> HashMap<OsString, IndexEntry> {
    let index = crate::support::threads::in_parts(files, small_alloc_threads(), |part, _| {
        let mut out = Vec::with_capacity(part.len());
        let mut gate = ReadsFirst::for_files_anywhere(awaited);
        for name in part {
            if !is_wanted() {
                break;
            }
            let path = dir.join(name);
            gate.before_a_look(&path);
            // A file that breaks its reader has no text. A whole part lost would leave 1/N of the
            // folder out of every exif: search, in silence.
            let entry = crate::support::threads::catch_panic(|| {
                let (rows, date) = exif::read_with_date(&path);
                let mut text: Vec<&str> = rows.iter().map(|r| r.1.as_str()).collect();
                // Before they are read, as `stars_of_files` does.
                #[cfg(feature = "marks")]
                let read_from = with_stars.then(|| stars_read_from(&path)).flatten();
                let (meta, stars) = match with_stars {
                    true => xmp::read_with_stars(&path),
                    false => (xmp::read(&path), None),
                };
                let meta = meta.text();
                text.push(&meta);
                let day = day_of(&path, date.as_deref());
                IndexEntry {
                    text: text.join(" ").to_lowercase(),
                    day,
                    stars: stars.unwrap_or(0),
                    #[cfg(feature = "marks")]
                    stars_read_from: read_from.filter(|_| stars.is_some()),
                }
            });
            out.push((name.clone(), entry.unwrap_or_default()));
        }
        out
    });
    index.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::{app_on, broken, exif_with_every_row, temp_dir, wait_until};
    use crate::support::threads;
    use crate::ui::actions::Action;
    use std::fs;
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::{Duration, UNIX_EPOCH};

    /// Noon in UTC, which is that day in the time zones of the test runs.
    const JUNE_15_2024: u64 = 1_718_452_800;

    /// Risk: a date: search keeps a file's old day after Glimt changed the file while sidecars were
    /// written.
    #[test]
    fn a_search_in_the_index_waits_for_the_files_read_again() {
        let mut search = super::Search::default();
        search.read_exif_again([std::ffi::OsString::from("a.jpg")]);
        let waits = [
            ("exif:canon", true),
            ("date:2024", true),
            ("a -date:2024", true),
        ];
        for (query, waits) in waits.into_iter().chain([("re:a", false), ("abc", false)]) {
            search.set_query(query);
            assert_eq!(
                search.indexed_search_waits_for_writes(false),
                waits,
                "{query}"
            );
        }
    }

    /// A file action acts on what is on screen, not on a selected file that the search hides.
    #[test]
    fn a_search_keeps_the_selection_to_its_matches() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let names = ["a.jpg", "b.jpg", "beach.jpg", "beach2.jpg"];
        app.list.set_files(names.iter().map(Into::into).collect());
        app.list.select([1, 2].into());
        app.search.set_query("beach");
        app.update_search(&ctx);
        assert_eq!(app.list.selected(), &[2].into());
        assert_eq!(app.targets().as_deref(), Some(&[2][..]));
        // Ctrl+click adds the shown image the first time, but not when the search hides it.
        app.list.clear_selection();
        app.list.add_to_selection([app.list.shown(), 3]);
        app.list.toggle_selected(0);
        app.list.set_selected(1, true);
        app.set_selection(&ctx, [0, 1, 2].into());
        assert_eq!(app.list.selected(), &[2].into());
        app.list.select_one(1);
        assert!(app.list.selected().is_empty());
        app.list.add_to_selection([2, 3]);
        // It is selected again when it is shown again.
        app.search.set_query("beach2");
        app.update_search(&ctx);
        assert_eq!(app.list.selected(), &[3].into());
        assert_eq!(app.targets().as_deref(), Some(&[3][..]));
        app.search.set_query("");
        app.update_search(&ctx);
        assert_eq!(app.list.selected(), &[2, 3].into());
        // Each lets go of the hidden selected files too.
        let ways: [fn(&mut crate::App, &eframe::egui::Context); 3] = [
            |a, c| a.run(c, Action::SelectNone),
            |a, _| a.list.select_one(3),
            |a, c| a.run(c, Action::SelectAll),
        ];
        for select in ways {
            app.list.select([1, 3].into());
            app.search.set_query("beach2");
            app.update_search(&ctx);
            select(&mut app, &ctx);
            app.search.set_query("");
            app.update_search(&ctx);
            assert!(!app.list.selected().contains(&1));
        }
    }

    /// A query on its way to the one meant finds nothing for a moment, such as `re:` before
    /// `re:IMG`. The selection comes back once its files show again.
    #[test]
    fn a_query_typed_letter_by_letter_keeps_the_selection() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        let names = ["IMG_1.jpg", "IMG_2.jpg", "other.jpg"];
        app.list.set_files(names.iter().map(Into::into).collect());
        let typed = |app: &mut crate::App, steps: &[&str]| {
            app.list.select([0, 1].into());
            for q in steps {
                app.search.set_query(q);
                app.update_search(&ctx);
            }
            app.list.selected().clone()
        };
        assert_eq!(typed(&mut app, &["re:", "re:I", "re:IMG"]), [0, 1].into());
        assert_eq!(typed(&mut app, &["re:(", "re:(IMG)"]), [0, 1].into());
        assert_eq!(typed(&mut app, &["imx", "im", "img"]), [0, 1].into());
        app.config.fuzzy_search = false;
        assert_eq!(typed(&mut app, &["IMG(", "IMG(_)"]), [0, 1].into());
        app.config.fuzzy_search = true;
        // The EXIF index finds nothing until it is read.
        assert!(typed(&mut app, &["exi", "exif:canon"]).is_empty());
        assert!(app.targets().is_none());
        assert_eq!(typed(&mut app, &["exif:canon", ""]), [0, 1].into());
        let read = |a: &crate::App| a.search.has_exif_index();
        wait_until(&mut app, &ctx, read);
    }

    /// Risk: a reading of the EXIF index that dies is started again in every frame.
    #[test]
    fn an_index_reading_that_died_is_not_started_again() {
        use std::collections::HashMap;
        use std::ffi::OsString;
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.jpg", "b.jpg"].iter().map(Into::into).collect());
        app.search.set_query("exif:canon");
        let (tx, rx) = mpsc::channel::<(HashMap<OsString, super::IndexEntry>, threads::Working)>();
        drop(tx);
        app.search.exif_index_rx = threads::Receiving::of(rx);
        app.receive_exif_index(&ctx);
        assert!(!app.search.reads_index(), "a new reading was started");
        assert!(app.search.has_nothing_to_read_again());
        app.search.forget_exif_index();
        app.update_search(&ctx);
        assert!(app.search.reads_index());
        let read = |a: &crate::App| a.search.has_exif_index();
        wait_until(&mut app, &ctx, read);
    }

    /// Risk: `-exif:canon` shows the Canon photos while the index is read.
    #[test]
    fn a_term_not_known_yet_hides_every_file() {
        let dir = temp_dir();
        let (mut app, ctx) = app_on(&dir);
        app.list
            .set_files(["a.jpg", "b.jpg"].iter().map(Into::into).collect());
        let shown = |app: &mut crate::App, query: &str| {
            app.search.set_query(query);
            app.update_search(&ctx);
            app.list.matches().map(<[usize]>::to_vec)
        };
        for query in [
            "-exif:canon",
            "a ( exif:canon | re:b )",
            "re:jpg -exif:canon",
        ] {
            assert_eq!(shown(&mut app, query), Some(Vec::new()), "{query}");
        }
        let read = |a: &crate::App| a.search.has_exif_index();
        wait_until(&mut app, &ctx, read);
        assert_eq!(shown(&mut app, "-exif:canon"), Some(vec![0, 1]));
        // A name the index has not read yet is not known either.
        let super::ExifIndex::Read(texts) = &mut app.search.exif_index else {
            panic!("the index was not read");
        };
        texts.remove(std::ffi::OsStr::new("b.jpg"));
        assert_eq!(shown(&mut app, "-exif:canon"), Some(Vec::new()));
    }

    /// The matches follow a change of marks wherever the term stands in the query. A photo given
    /// one star would keep its row under `sunset stars:3`, and Select All take it in.
    #[cfg(feature = "marks")]
    #[test]
    fn a_search_by_marks_follows_their_change_wherever_its_term_stands() {
        let dir = temp_dir();
        let names = ["sunset1.jpg", "sunset2.jpg", "other.jpg"];
        let paths: Vec<_> = names.iter().map(|n| dir.join(n)).collect();
        use crate::support::test_support::unlisted;
        let cases = [
            ("sunset stars:3", Action::Rate1),
            (" stars:3", Action::Rate1),
            ("( stars:3 | re:^nothing$ )", Action::Rate1),
            ("-mark:1", Action::Mark1),
        ];
        for (query, action) in cases {
            let (mut app, ctx) = app_on(&dir);
            app.list.set_files(names.iter().map(Into::into).collect());
            app.marks.rate(&unlisted(&paths), 3);
            app.search.set_query(query);
            app.update_search(&ctx);
            let shown = |app: &crate::App| app.list.matches().unwrap().contains(&0);
            assert!(shown(&app), "{query}");
            app.list.select([0].into());
            app.run(&ctx, action);
            app.receive_answers(&ctx);
            assert!(!shown(&app), "{query} after {action:?}");
            // Stars given another way than a key, such as a Lightroom import, count too.
            app.marks.rate(&unlisted(&paths[1..2]), 1);
            app.receive_answers(&ctx);
            assert!(!app.list.matches().unwrap().contains(&1) || query == "-mark:1");
        }
    }

    /// Risk: a term that cannot be read, under a "not", shows every file, and Select All and Delete
    /// take those it was meant to leave out.
    #[cfg(feature = "marks")]
    #[test]
    fn a_term_that_cannot_be_read_finds_nothing_and_is_told() {
        let dir = temp_dir();
        fs::write(dir.join("a.png"), b"").unwrap();
        let (mut app, ctx) = app_on(&dir);
        let bad = [
            "stars:3-5",
            "stars:6",
            "stars:",
            "mark:9",
            "re:[",
            "date:junk",
            "exif:re:[",
        ];
        app.config.read_xmp_stars = true;
        for bad in bad {
            for query in [bad.to_owned(), format!("-{bad}"), format!("a | -{bad}")] {
                app.search.set_query(&query);
                app.update_search(&ctx);
                assert_eq!(app.list.matches(), Some(&[][..]), "{query}");
                assert!(app.search.error.is_some(), "{query}");
            }
        }
        app.config.read_xmp_stars = false;
        for (query, found) in [("stars:0", &[0][..]), ("-stars:0", &[]), ("-stars:5", &[0])] {
            app.search.set_query(query);
            app.update_search(&ctx);
            assert_eq!(app.list.matches(), Some(found), "{query}");
            assert!(app.search.error.is_none(), "{query}");
        }
    }

    /// As `a_term_that_cannot_be_read_finds_nothing_and_is_told`.
    #[cfg(not(feature = "marks"))]
    #[test]
    fn a_build_without_marks_refuses_their_terms() {
        let dir = temp_dir();
        fs::write(dir.join("a.png"), b"").unwrap();
        let (mut app, ctx) = app_on(&dir);
        for query in ["stars:3", "-stars:3", "-mark:2"] {
            app.search.set_query(query);
            app.update_search(&ctx);
            assert_eq!(app.list.matches(), Some(&[][..]), "{query}");
            assert!(app.search.error.is_some(), "{query}");
        }
    }

    /// Risk: a photo rated by another program stays under `-stars:1`, off screen, and is deleted.
    #[test]
    #[cfg(feature = "marks")]
    fn stars_are_read_again_after_the_index_is_read() {
        let dir = crate::support::test_support::contract_folder();
        let (mut app, ctx) = app_on(&dir);
        app.config.read_xmp_stars = true;
        app.search.set_exif_index(Default::default());
        app.search.set_query("-stars:1");
        let (_reads, rx) = mpsc::channel();
        app.search.exif_index_rx = super::Receiving::of(rx);
        app.read_stars_of_search_again(&ctx);
        assert!(app.search.stars_rx.is_none(), "read beside the index");
        app.search.exif_index_rx = super::Receiving::none();
        app.update_search(&ctx);
        assert!(app.search.stars_rx.is_some(), "not read after it");
    }

    /// Risk: with a `stars:` search shown, each star given reads a whole folder on a share.
    #[test]
    #[cfg(feature = "marks")]
    fn only_changed_files_have_their_stars_read_again() {
        let dir = temp_dir();
        let names = ["a.png", "b.png", "c.png"].map(std::ffi::OsString::from);
        for name in &names {
            image::RgbImage::new(4, 4).save(dir.join(name)).unwrap();
        }
        let long_ago = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let set_time = |path: &Path| {
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(long_ago).unwrap();
        };
        names.iter().for_each(|name| set_time(&dir.join(name)));
        let read = |files: &[(std::ffi::OsString, _)]| {
            super::stars_of_files(&dir, files, (&|| true, &Default::default()))
        };
        let index = super::exif_index(&dir, &names, true, (&|| true, &Default::default()));
        let known: Vec<_> = (index.into_iter())
            .map(|(name, entry)| (name, entry.stars_read_from))
            .collect();
        assert_eq!(known.len(), names.len());
        assert!(read(&known).is_empty(), "read again though nothing changed");
        let path = dir.join(&names[1]);
        let side = crate::metadata::xmp::sidecar(&path);
        crate::metadata::marks::write_xmp(&path, 4).unwrap();
        for changed in ["just now", "settled"] {
            let again = read(&known);
            assert_eq!(again.len(), 1, "{changed}");
            assert_eq!((&again[0].0, again[0].1), (&names[1], 4), "{changed}");
            assert_eq!(again[0].2.is_some(), changed == "settled");
            set_time(&side);
        }
    }

    /// The text typed is read only by `parse`, or edited, emptied or set
    /// (`query_text_read_other_ways`), as a second look at it misses a term that does not stand
    /// first.
    #[test]
    fn what_a_search_depends_on_is_read_from_its_tree() {
        let wrong = query_text_read_other_ways(include_str!("search.rs"));
        assert!(wrong.is_empty(), "use has_term_with: {wrong:?}");
        let uses = |q: &str| super::parse(q).is_some_and(|q| q.has_term_with(&["stars:"]));
        assert!(uses("a ( b | -stars:2 )") && uses(" stars:1") && !uses("a astars:1"));
    }

    /// Risk: a search term read from the text typed, not from the query's tree, passes unseen
    /// (#165).
    #[test]
    fn finds_the_text_typed_read_another_way() {
        let text = "fn a(&self) {\n    parse(&self.query);\n    self.query.clear();\n    \
            if self.search.query.is_empty() {}\n    let e = TextEdit::singleline(&mut self.search.query);\n    \
            self.query = query.into();\n    let query = self.search.query.trim().to_owned();\n    \
            self.search.query.contains(\"exif:\");\n    let q = &self.query;\n    \
            self.query.split_whitespace().any(|t| t == \"x\");\n    matches!(self.query.as_str(), \"a\");\n}\n\
            #[cfg(test)]\nmod tests {\n    fn t() { self.query.contains(\"x\"); }\n}\n";
        assert_eq!(query_text_read_other_ways(text), [8, 9, 10, 11]);
    }

    /// The lines (from 1) of `text`, outside the tests, that read the field `query` other than in
    /// the ways that keep it to `parse`: given to `parse` or to the field to edit, emptied, asked
    /// whether it is empty, set, or trimmed for `search_matches`, which parses it.
    fn query_text_read_other_ways(text: &str) -> Vec<usize> {
        const KEPT: [&str; 3] = [
            "parse(&self.query)",
            "&mut self.search.query",
            "self.search.query.trim().to_owned()",
        ];
        let lines = crate::support::source_rules::code_lines(text);
        let end = (lines.iter().position(|l| l == "mod tests {")).unwrap_or(lines.len());
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut wrong = Vec::new();
        for (i, line) in lines[..end].iter().enumerate() {
            let read_other_way = (line.match_indices(".query")).any(|(at, field)| {
                let after = &line[at + field.len()..];
                let field_end = after.trim_start();
                let kept = KEPT.iter().any(|k| {
                    (line.match_indices(k)).any(|(from, _)| (from..from + k.len()).contains(&at))
                });
                !after.starts_with(is_word)
                    && !kept
                    && ![".clear()", ".is_empty()"]
                        .iter()
                        .any(|m| field_end.starts_with(m))
                    && !(field_end.starts_with('=') && !field_end.starts_with("=="))
            });
            if read_other_way {
                wrong.push(i + 1);
            }
        }
        wrong
    }

    #[test]
    fn finds_and_ranks() {
        let names: Vec<std::ffi::OsString> = [
            "Screenshot From 2026-04-10.png",
            "holiday_beach.jpg",
            "BEACH-sunset.JPG",
            "b_e_a_c_h.png",
            "other.png",
        ]
        .iter()
        .map(Into::into)
        .collect();
        // A substring at the start of a word ranks above one inside a word, and a scattered match
        // comes last.
        assert_eq!(super::matches(&names, "beach"), [2, 1, 3]);
        assert_eq!(super::matches(&names, "shot"), [0]);
        assert_eq!(super::matches(&names, "sfr"), [0]);
        assert!(super::matches(&names, "xyz").is_empty());
        // Outside ASCII they take the char path.
        let names: Vec<std::ffi::OsString> = ["Blåbær.jpg", "BLÅBÆR2.jpg"]
            .iter()
            .map(Into::into)
            .collect();
        assert_eq!(super::matches(&names, "BÆR"), [0, 1]);
    }

    #[test]
    fn parses_searches() {
        use super::Query::{And, Not, Or, Term};
        let t = |s: &str| Term(s.to_owned());
        let not = |q| Not(Box::new(q));
        let p = |q: &str| super::parse(q);
        assert_eq!(p("exif:canon 2024:05"), Some(t("exif:canon 2024:05")));
        assert_eq!(
            p("sunset re:^IMG -exif:iphone stars:3"),
            Some(And(vec![
                t("sunset"),
                t("re:^IMG"),
                not(t("exif:iphone")),
                t("stars:3")
            ]))
        );
        assert_eq!(
            p("sunset ( exif:canon | exif:nikon 2024 ) -( re:png$ | stars:1 )"),
            Some(And(vec![
                t("sunset"),
                Or(vec![t("exif:canon"), t("exif:nikon 2024")]),
                not(Or(vec![t("re:png$"), t("stars:1")])),
            ]))
        );
        assert_eq!(p("a b | c"), Some(Or(vec![t("a b"), t("c")])));
        assert_eq!(p("re:^(IMG|DSC)_"), Some(t("re:^(IMG|DSC)_")));
        // A name with a dash is a name. A missing ")" is assumed, and one too many is left out.
        assert_eq!(p("-draft"), Some(t("-draft")));
        assert_eq!(p("( mark:2"), Some(t("mark:2")));
        assert_eq!(
            p("mark:2 ) stars:3"),
            Some(And(vec![t("mark:2"), t("stars:3")]))
        );
        assert_eq!(p("| ( ) |"), None);
        assert_eq!(p("  "), None);
        assert_eq!(
            p("date:2024 beach day -date:..2023 sun"),
            Some(And(vec![
                t("date:2024"),
                t("beach day"),
                not(t("date:..2023")),
                t("sun")
            ]))
        );
    }

    /// Risk: a date term finds the wrong days, or a typo finds nothing in silence.
    #[test]
    fn parses_dates() {
        use super::{Day, parse_dates};
        let day = |y, m, d| Day::new(y, m, d).unwrap();
        let days = |text| parse_dates(text).map(|r| (*r.start(), *r.end()));
        assert_eq!(days("2024"), Some((day(2024, 1, 1), day(2024, 12, 31))));
        assert_eq!(days("2024-06"), Some((day(2024, 6, 1), day(2024, 6, 30))));
        assert_eq!(days("2024-02"), Some((day(2024, 2, 1), day(2024, 2, 29))));
        assert_eq!(days("2023-02"), Some((day(2023, 2, 1), day(2023, 2, 28))));
        assert_eq!(days("1900-02"), Some((day(1900, 2, 1), day(1900, 2, 28))));
        assert_eq!(
            days("2024-06-15"),
            Some((day(2024, 6, 15), day(2024, 6, 15)))
        );
        assert_eq!(
            days("2024-02-29"),
            Some((day(2024, 2, 29), day(2024, 2, 29)))
        );
        assert_eq!(
            days("2024-06..2024-08"),
            Some((day(2024, 6, 1), day(2024, 8, 31)))
        );
        assert_eq!(
            days("2023..2024-01-02"),
            Some((day(2023, 1, 1), day(2024, 1, 2)))
        );
        assert_eq!(days("2024-06-15..2024-06-15"), days("2024-06-15"));
        let until = parse_dates("..2023").unwrap();
        assert!(until.contains(&day(1, 1, 1)) && until.contains(&day(2023, 12, 31)));
        assert!(!until.contains(&day(2024, 1, 1)));
        let from = parse_dates("2024..").unwrap();
        assert!(from.contains(&day(2024, 1, 1)) && from.contains(&day(9999, 12, 31)));
        assert!(!from.contains(&day(2023, 12, 31)));
        for bad in [
            "",
            "..",
            "...",
            "2024..2023",
            "2023-02-29",
            "2024-13",
            "2024-00",
            "2024-06-31",
            "2024-6",
            "24",
            "20245",
            "2024-06-15-01",
            "2024/06",
            "+2024",
            "2024-06-1x",
            "2024..2025..2026",
            "2024-06-15T10",
            " 2024",
            "2024:06:15",
            "\u{661}\u{662}\u{663}\u{664}",
        ] {
            assert_eq!(parse_dates(bad), None, "{bad:?}");
        }
    }

    /// Risk: a file without a readable EXIF date is found by no date term, or by a wrong one.
    #[test]
    fn a_file_has_its_exif_day_else_its_modification_day() {
        use super::{Day, day_of};
        let dir = temp_dir();
        let file = dir.join("a.jpg");
        fs::write(&file, b"x").unwrap();
        let when = modified_at(&file, JUNE_15_2024);
        assert_eq!(
            day_of(&file, Some("2020:01:02 03:04:05")),
            Day::new(2020, 1, 2)
        );
        assert_eq!(
            day_of(&file, Some("2020-01-02 03:04:05")),
            Day::new(2020, 1, 2)
        );
        for not_a_day in [
            "0000:00:00 00:00:00",
            "    :  :     :  :  ",
            "2023:02:29",
            "2020",
        ] {
            assert_eq!(day_of(&file, Some(not_a_day)), Some(when), "{not_a_day:?}");
        }
        assert_eq!(day_of(&file, None), Some(when));
        assert_eq!(day_of(&dir.join("gone.jpg"), None), None);
    }

    /// Risk: a file is found by its modification time although its EXIF date is outside.
    #[test]
    fn a_date_term_finds_the_files_of_its_days() {
        let dir = temp_dir();
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        let exif = exif_with_every_row();
        jpeg.extend(u16::try_from(exif.len() + 2).unwrap().to_be_bytes());
        jpeg.extend(&exif);
        let mut base = Vec::new();
        let image = image::RgbImage::new(8, 8);
        let mut cursor = std::io::Cursor::new(&mut base);
        image
            .write_to(&mut cursor, image::ImageFormat::Jpeg)
            .unwrap();
        jpeg.extend(&base[2..]);
        // The EXIF date of every_row.jpg is 2020-01-02, and its modification day is in June 2024 as
        // plain.jpg's is.
        fs::write(dir.join("every_row.jpg"), &jpeg).unwrap();
        fs::write(dir.join("plain.jpg"), b"no exif").unwrap();
        modified_at(&dir.join("every_row.jpg"), JUNE_15_2024);
        let june = modified_at(&dir.join("plain.jpg"), JUNE_15_2024 + 5 * 86_400);
        assert_eq!(june, super::Day::new(2024, 6, 20).unwrap());
        let (mut app, ctx) = app_on(&dir);
        app.list.set_files(
            ["every_row.jpg", "plain.jpg"]
                .iter()
                .map(Into::into)
                .collect(),
        );
        let mut shown = |query: &str| {
            app.search.set_query(query);
            app.update_search(&ctx);
            let read = |a: &crate::App| a.search.has_exif_index() && !a.search.reads_index();
            wait_until(&mut app, &ctx, read);
            app.update_search(&ctx);
            (
                app.list.matches().map(<[usize]>::to_vec),
                app.search.error.is_some(),
            )
        };
        let found = |files: &[usize]| (Some(files.to_vec()), false);
        assert_eq!(shown("date:2024-06"), found(&[1]));
        assert_eq!(shown("date:2020-01-02"), found(&[0]));
        assert_eq!(shown("date:..2020"), found(&[0]));
        assert_eq!(shown("date:2020..2024-06-20"), found(&[0, 1]));
        assert_eq!(shown("date:2020..2024-06-19"), found(&[0]));
        assert_eq!(shown("date:2024-07.."), found(&[]));
        assert_eq!(shown("-date:2020"), found(&[1]));
        assert_eq!(shown("date:2020 | date:2024"), found(&[0, 1]));
        assert_eq!(shown("plain date:2020..2024"), found(&[1]));
        assert_eq!(shown("date:2020..2024 every"), found(&[0]));
        assert_eq!(shown("date:2024-06-31"), (Some(Vec::new()), true));
        assert_eq!(shown("plain date:junk"), (Some(Vec::new()), true));
        // Another program gives plain.jpg an EXIF date, and F5 finds it. Risk: a photo given a
        // keyword or a date elsewhere is not found until the folder is left.
        assert_eq!(shown("date:2020"), found(&[0]));
        fs::write(dir.join("plain.jpg"), &jpeg).unwrap();
        app.refresh(&ctx);
        wait_until(&mut app, &ctx, |a| a.list.matches() == Some(&[0, 1][..]));
        // Also while the first reading runs, which may have read the file before it changed.
        app.search.forget_exif_index();
        app.update_search(&ctx);
        assert!(app.search.reads_index());
        app.refresh(&ctx);
        assert!(
            app.search.is_index_old,
            "F5 during the first reading is lost"
        );
    }

    /// Risk: stars given by another program are not found after F5.
    #[cfg(feature = "marks")]
    #[test]
    fn f5_reads_the_stars_that_a_search_finds_again() {
        let dir = temp_dir();
        crate::support::test_support::save_images(&dir, 4, &["a.png", "b.png"]);
        let (mut app, ctx) = app_on(&dir);
        app.config.read_xmp_stars = true;
        wait_until(&mut app, &ctx, |a| a.list.files().len() == 2);
        app.search.set_query("stars:3");
        app.update_search(&ctx);
        let read = |a: &crate::App| a.search.has_exif_index() && !a.search.reads_index();
        wait_until(&mut app, &ctx, read);
        app.update_search(&ctx);
        assert_eq!(app.list.matches(), Some(&[][..]));
        let rated = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
            xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
            rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"3\"/>\
            </rdf:RDF></x:xmpmeta>";
        fs::write(dir.join("b.png.xmp"), rated).unwrap();
        app.refresh(&ctx);
        wait_until(&mut app, &ctx, |a| a.list.matches() == Some(&[1][..]));
    }

    /// Returns its day in local time.
    fn modified_at(file: &Path, secs: u64) -> super::Day {
        let when = UNIX_EPOCH + Duration::from_secs(secs);
        let opened = fs::File::options().write(true).open(file);
        opened.unwrap().set_modified(when).unwrap();
        let local = crate::support::format::local_time(i64::try_from(secs).unwrap());
        super::Day::from_text(&local).unwrap()
    }

    /// Risk: 100,000 nested groups, as pasted text may be, overflow the window's stack.
    #[test]
    fn deep_groups_are_read_as_words() {
        use super::Query;
        fn depth(q: &Query) -> usize {
            match q {
                Query::Term(_) => 1,
                Query::Not(inner) => 1 + depth(inner),
                Query::And(parts) | Query::Or(parts) => {
                    1 + parts.iter().map(depth).max().unwrap_or(0)
                }
            }
        }
        for open in ["( ", "-( "] {
            let query = super::parse(&(open.repeat(100_000) + "mark:2 a")).unwrap();
            assert!(depth(&query) <= super::MAX_NESTING + 2, "{open}");
        }
        // Up to the limit, a group is a group.
        let nested = "-( ".repeat(super::MAX_NESTING) + "mark:2";
        assert!(!format!("{:?}", super::parse(&nested)).contains("-("));
    }

    #[test]
    fn survives_broken_searches() {
        let seed = b"sunset ( exif:canon | -exif:nikon 2024 ) -( re:^(a|b) | stars:1 ) mark:2 \
            date:2024-06..2024-08-15";
        for bytes in broken(seed) {
            let text = String::from_utf8_lossy(&bytes);
            super::parse(&text);
            for word in text.split_whitespace() {
                super::parse_dates(word);
            }
        }
    }

    /// A broken pattern says why in one line.
    #[test]
    fn finds_by_regex() {
        let names: Vec<std::ffi::OsString> =
            ["IMG_0012.JPG", "img_0013.png", "Blåbær 7.jpg", "notes.txt"]
                .iter()
                .map(Into::into)
                .collect();
        let find = |p| super::regex_matches(&names, &super::regex(p, false).unwrap());
        assert_eq!(find(r"^img_\d+\.jpe?g$"), [0]);
        assert_eq!(find(r"\.(jpg|png)$"), [0, 1, 2]);
        assert_eq!(find("blåbær \\d"), [2]);
        assert!(find("^x").is_empty());
        assert_eq!(super::regex("(", false).unwrap_err(), "unclosed group");
        // Case, as Geeqie's checkbox.
        let re = super::regex("^img", true).unwrap();
        assert_eq!(super::regex_matches(&names, &re), [1]);
    }
}
