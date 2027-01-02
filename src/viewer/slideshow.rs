//! The slideshow: its timer, the images it picks, its round and history, and the fade. It keeps its
//! own state, by the names of the images, and never changes the order of the file list.

use crate::files::config::FADES;
use crate::files::config::MAX_SLIDESHOW_DELAY;
use crate::model::listing::name_hash;
use crate::ui::actions::Action;
use eframe::egui;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::time::Instant;

/// How many images Left can go back through, so that the history's memory is the same in a folder
/// of any size.
const HISTORY: usize = 1_000;

/// A name with its place in the list, `None` when the list no longer holds it.
struct PlacedName {
    name: OsString,
    place: Option<usize>,
}

/// What the plan was made from. The slideshow compares it with what holds now before each look at
/// the plan (`make_plan`), so that no change can leave an old plan behind.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlanMadeFrom {
    list: usize,
    search: usize,
    /// How many images came on screen that the slideshow did not put there, such as a click, a pane
    /// or `--remote show`.
    shown_elsewhere: u64,
    random: bool,
    round: u64,
}

#[derive(Default)]
pub(crate) struct Slideshow {
    /// `None` while the slideshow is off.
    shown_at: Option<Instant>,
    /// Stays on the image until resumed (P).
    paused: bool,
    /// --slideshow: starts once the folder is read.
    start_after_listing: bool,
    /// The pane changed next (0 is the first), when they change one at a time.
    next_pane: usize,
    /// The hashes of the names shown in this round, which ends when every name in the list is among
    /// them. A hash costs 8 bytes, where a name would cost about 50.
    round: HashSet<u64>,
    round_number: u64,
    /// The oldest first, at most `HISTORY`.
    history: VecDeque<PlacedName>,
    /// How many steps Left has gone back in `history`. The next slide and Right go forward through
    /// it again before they pick a new image.
    back: usize,
    /// The image that the slideshow put in the first pane last. The plan goes on from any other
    /// image there.
    showing: Option<OsString>,
    /// As in `PlanMadeFrom`.
    shown_elsewhere: u64,
    planned: VecDeque<PlacedName>,
    /// How many images are shown next and read ahead: the next slide in every pane, and as many
    /// slides after it as browsing reads ahead on one side. The images kept decoded do not grow
    /// however far Left goes back. It is not the memory level's budget for browsing, and can keep
    /// more: 4 images against 3 at Low with one pane, and 29 against about 18 in 2×2 at High.
    plan_length: usize,
    /// In random order, the places that this round has not shown or planned. A pick takes one at
    /// random and swaps the last one into its place, so it costs the same at any size of folder. An
    /// image shown meanwhile in another way is passed over when it is drawn.
    pool: Vec<usize>,
    /// In order, the row of the last image picked among the rows shown.
    cursor: Option<usize>,
    made_from: Option<PlanMadeFrom>,
    /// Whether a pick found no image since the plan was made, so that the next one does not look
    /// through the rows again.
    found_none: bool,
    /// xorshift, seeded at the first random pick.
    random_state: u64,
}

impl Slideshow {
    pub(crate) fn new(start_after_listing: bool) -> Self {
        Slideshow {
            start_after_listing,
            ..Default::default()
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.shown_at.is_some()
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused
    }

    /// Resuming gives the shown image the full delay again.
    pub(crate) fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.shown_at = Some(Instant::now());
    }

    #[cfg(feature = "video")]
    pub(crate) fn pause(&mut self) {
        self.paused = true;
    }

    pub(crate) fn restart_delay(&mut self) {
        if self.shown_at.is_some() {
            self.shown_at = Some(Instant::now());
        }
    }

    /// For a test to run a slideshow on a clock of its own.
    #[cfg(test)]
    pub(crate) fn let_time_pass(&mut self, passed: std::time::Duration) {
        self.shown_at = self.shown_at.and_then(|at| at.checked_sub(passed));
    }

    /// For a test to get the same picks in every run.
    #[cfg(test)]
    pub(crate) fn seed_random_order(&mut self, seed: u64) {
        self.random_state = seed | 1;
    }

    /// Whether --slideshow starts it now. True only once.
    pub(crate) fn starts_now(&mut self, listed: bool) -> bool {
        let now = self.start_after_listing && listed;
        self.start_after_listing &= !now;
        now
    }

    pub(crate) fn first_pane_next(&mut self) {
        self.next_pane = 0;
    }

    /// Forgets the round and the history, because in another folder the same names are other
    /// images.
    pub(crate) fn forget_names(&mut self) {
        self.begin_round([]);
        self.history.clear();
        self.back = 0;
        self.showing = None;
    }

    #[cfg(test)]
    pub(crate) fn has_shown(&self, name: &OsString) -> bool {
        self.round.contains(&name_hash(name.as_encoded_bytes()))
    }

    /// Begins a new round, in which only the images `on_screen` count as shown. The one place a
    /// round begins (`source_rules::a_round_begins_in_one_place`).
    fn begin_round<'a>(&mut self, on_screen: impl IntoIterator<Item = &'a OsString>) {
        self.round.clear();
        self.round_number += 1;
        for name in on_screen {
            self.round.insert(name_hash(name.as_encoded_bytes()));
        }
    }

    /// Notes the images `on_screen` as shown in this round, also those that the slideshow did not
    /// put there.
    fn note_on_screen<'a>(&mut self, on_screen: impl IntoIterator<Item = (usize, &'a OsString)>) {
        for (place, name) in on_screen {
            self.round.insert(name_hash(name.as_encoded_bytes()));
            self.planned.retain(|kept| kept.place != Some(place));
        }
    }

    fn note_shown(&mut self, name: &OsString, place: usize) {
        self.round.insert(name_hash(name.as_encoded_bytes()));
        self.history.push_back(PlacedName {
            name: name.clone(),
            place: Some(place),
        });
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
        self.back = 0;
    }

    fn note_showing(&mut self, name: &OsString) {
        self.showing = Some(name.clone());
    }

    /// Notes that the image `name` came into the first pane in another way than by the slideshow.
    /// It joins the round and the history, and the plan goes on from it.
    fn note_shown_elsewhere(&mut self, name: &OsString, place: usize) {
        self.note_shown(name, place);
        self.note_showing(name);
        self.shown_elsewhere += 1;
    }

    /// Follows files renamed in place, as (old, new), so that an image renamed is not shown again
    /// in its round.
    pub(crate) fn follow_renames(&mut self, renames: &[(OsString, OsString)]) {
        for (old, new) in renames {
            if self.round.remove(&name_hash(old.as_encoded_bytes())) {
                self.round.insert(name_hash(new.as_encoded_bytes()));
            }
            for kept in self.history.iter_mut().chain(self.planned.iter_mut()) {
                if kept.name == *old {
                    kept.name = new.clone();
                }
            }
            if self.showing.as_ref() == Some(old) {
                self.showing = Some(new.clone());
            }
        }
    }

    /// Makes the plan again when `inputs` differ from what it was made from. The one place the plan
    /// is made (`source_rules::the_slideshows_plan_is_made_in_one_place`).
    ///
    /// - For a new version of the list, the places kept are found again by their names, in one
    ///   pass.
    /// - The images planned stay when only the list or the search changed and `shows` still shows
    ///   them, so that their decodes are not lost while the parts of a tree come in.
    /// - In random order the pool is made anew, but when only the image shown changed, the images
    ///   planned go back into it instead.
    fn make_plan(
        &mut self,
        (files, rows): (&[OsString], Option<&[usize]>),
        inputs: PlanMadeFrom,
        from: Option<usize>,
        shows: impl Fn(usize) -> bool,
    ) {
        let old = self.made_from;
        if old == Some(inputs) {
            return;
        }
        self.made_from = Some(inputs);
        self.found_none = false;
        if old.is_none_or(|old| old.list != inputs.list) {
            self.find_places(files);
        }
        let same_order = old.is_some_and(|old| {
            (old.shown_elsewhere, old.random, old.round)
                == (inputs.shown_elsewhere, inputs.random, inputs.round)
        });
        let mut dropped = Vec::new();
        self.planned.retain(|kept| {
            let keep = same_order && kept.place.is_some_and(|i| i < files.len() && shows(i));
            if !keep {
                dropped.extend(kept.place);
            }
            keep
        });
        let pool_holds_the_rows = old.is_some_and(|old| {
            old.random
                && (old.list, old.search, old.round) == (inputs.list, inputs.search, inputs.round)
        });
        if !inputs.random {
            self.pool.clear();
        } else if pool_holds_the_rows {
            self.pool.extend(dropped);
        } else {
            self.pool.clear();
            let planned: HashSet<usize> = self.planned.iter().filter_map(|p| p.place).collect();
            let round = &self.round;
            let unshown = |i: &usize| {
                *i < files.len()
                    && !planned.contains(i)
                    && !round.contains(&name_hash(files[*i].as_encoded_bytes()))
            };
            match rows {
                Some(rows) => self.pool.extend(rows.iter().copied().filter(unshown)),
                None => self.pool.extend((0..files.len()).filter(unshown)),
            }
        }
        let last = self.planned.back().and_then(|kept| kept.place).or(from);
        self.cursor = last.and_then(|i| match rows {
            None => Some(i),
            Some(rows) => rows.iter().position(|&row| row == i),
        });
    }

    fn find_places(&mut self, files: &[OsString]) {
        let mut found: HashMap<u64, Option<usize>> = (self.history.iter())
            .chain(&self.planned)
            .map(|kept| (name_hash(kept.name.as_encoded_bytes()), None))
            .collect();
        if !found.is_empty() {
            for (i, name) in files.iter().enumerate() {
                if let Some(place @ None) = found.get_mut(&name_hash(name.as_encoded_bytes())) {
                    *place = Some(i);
                }
            }
        }
        for kept in self.history.iter_mut().chain(self.planned.iter_mut()) {
            let hash = name_hash(kept.name.as_encoded_bytes());
            let place = found.get(&hash).copied().flatten();
            kept.place = place.filter(|&i| files[i] == kept.name);
        }
    }

    /// Returns the place of the next image to plan, among `rows` (the search's matches) or every
    /// place: one drawn from the pool, or the next row that this round has not shown or planned,
    /// from the first row after the last. After a `None` it looks no more until the plan is made
    /// again. The cost does not grow with the folder, but for the rows an order passes over once in
    /// a round.
    fn pick(&mut self, files: &[OsString], rows: Option<&[usize]>) -> Option<usize> {
        if self.found_none || files.is_empty() {
            return None;
        }
        let unshown = |slideshow: &Slideshow, i: usize| {
            i < files.len()
                && !(slideshow.round).contains(&name_hash(files[i].as_encoded_bytes()))
                && !(slideshow.planned.iter()).any(|kept| kept.place == Some(i))
        };
        let random = self.made_from.is_some_and(|made| made.random);
        let picked = match random {
            true => loop {
                if self.pool.is_empty() {
                    break None;
                }
                let drawn = (self.random() % self.pool.len() as u64) as usize;
                let i = self.pool.swap_remove(drawn);
                if unshown(self, i) {
                    break Some(i);
                }
            },
            false => {
                let n = rows.map_or(files.len(), <[usize]>::len);
                let place = |row: usize| rows.map_or(row, |rows| rows[row]);
                let start = self.cursor.map_or(0, |row| row + 1);
                let row = (0..n)
                    .map(|d| (start + d) % n)
                    .find(|&row| unshown(self, place(row)));
                if row.is_some() {
                    self.cursor = row;
                }
                row.map(place)
            }
        };
        self.found_none = picked.is_none();
        picked
    }

    /// Plans images until `length` are planned or none is left.
    fn plan_next(&mut self, files: &[OsString], rows: Option<&[usize]>, length: usize) {
        self.plan_length = length;
        while self.planned.len() < length {
            let Some(i) = self.pick(files, rows) else {
                return;
            };
            self.planned.push_back(PlacedName {
                name: files[i].clone(),
                place: Some(i),
            });
        }
    }

    pub(crate) fn planned_places(&self) -> impl Iterator<Item = usize> + '_ {
        self.planned.iter().filter_map(|kept| kept.place)
    }

    /// The images that the slideshow shows next, at most `plan_length`: after Left the history
    /// after the one shown, and then the images planned. The next slide, the tick's wait, the
    /// reading ahead and the images awaited on a share all go by this one list, so that they never
    /// disagree.
    pub(crate) fn next_places(&self) -> impl Iterator<Item = usize> + '_ {
        let after_shown = self.history.len() - self.back.min(self.history.len());
        (self.history.range(after_shown..))
            .filter_map(|kept| kept.place)
            .chain(self.planned_places())
            .take(self.plan_length)
    }

    #[cfg(test)]
    pub(crate) fn pool(&self) -> &[usize] {
        &self.pool
    }

    /// The image that Left shows.
    pub(crate) fn previous_place(&self) -> Option<usize> {
        let newest = self.history.len().checked_sub(1 + self.back)?;
        (self.history.range(..newest).rev()).find_map(|kept| kept.place)
    }

    fn take_planned(&mut self, n: usize) -> Vec<usize> {
        let n = n.min(self.planned.len());
        (self.planned.drain(..n))
            .filter_map(|kept| kept.place)
            .collect()
    }

    /// Steps one image back or forward in the history, past the images the list no longer holds.
    /// `None` when it has no image there.
    fn step_through_history(&mut self, older: bool) -> Option<usize> {
        let mut back = self.back;
        loop {
            back = match older {
                true => back + 1,
                false => back.checked_sub(1)?,
            };
            let at = self.history.len().checked_sub(1 + back)?;
            if let Some(place) = self.history[at].place {
                self.back = back;
                self.showing = Some(self.history[at].name.clone());
                return Some(place);
            }
        }
    }

    /// xorshift, seeded from std's random hash key.
    fn random(&mut self) -> u64 {
        if self.random_state == 0 {
            use std::hash::{BuildHasher, Hasher};
            let seed = std::collections::hash_map::RandomState::new().build_hasher();
            self.random_state = seed.finish() | 1;
        }
        let x = &mut self.random_state;
        *x ^= *x << 13;
        *x ^= *x >> 7;
        *x ^= *x << 17;
        *x
    }
}

impl crate::App {
    /// With the subfolders when set, which it plays as they are read.
    pub(crate) fn start_slideshow(&mut self, ctx: &egui::Context) {
        // Esc goes back to the grid.
        self.panel.open_from_grid();
        // The first slide comes at once, as if the delay has run out. The slideshow runs from here,
        // so every listing of a tree started below sends only the images new to the list
        // (`start_listing`).
        let delay = std::time::Duration::from_secs(self.config.slideshow_delay);
        self.slideshow.shown_at = Some(
            Instant::now()
                .checked_sub(delay)
                .unwrap_or_else(Instant::now),
        );
        self.slideshow.forget_names();
        self.begin_round();
        if let Some(name) = self.list.files().get(self.list.shown()).cloned() {
            self.slideshow.note_shown(&name, self.list.shown());
            self.slideshow.note_showing(&name);
        }
        if self.config.slideshow_subfolders {
            // The images already listed play while the tree is read, which on a share can take
            // minutes. A tree already listed whole is not read again.
            let listed = self.lists_the_tree_whole();
            self.folder.set_recursive(true);
            if !listed {
                self.start_listing(ctx);
            }
        }
        self.follow_list_in_slideshow();
        self.refill_preload();
        self.update_window_title(ctx);
        ctx.request_repaint();
    }

    /// Stops the slideshow at the image shown. One that read the subfolders goes back to the
    /// folder's own images when the image shown is one of them. Otherwise the list keeps the tree,
    /// so that the image stays in it.
    pub(crate) fn stop_slideshow(&mut self, ctx: &egui::Context) {
        self.slideshow.shown_at = None;
        self.slideshow.paused = false;
        self.slideshow.forget_names();
        // No whole list that comes after moves the image the user stopped on.
        self.folder.forget_image_shown_by_itself();
        let shown = self.list.files().get(self.list.shown());
        let in_the_folder = shown.is_some_and(|name| self.folder.holds_as_its_own(name));
        let subfolders = self.folder.subfolders_this_session();
        if self.folder.recursive() != subfolders && (subfolders || in_the_folder || shown.is_none())
        {
            self.folder.set_recursive(subfolders);
            self.start_listing(ctx);
        }
        self.panel.scroll_to_shown();
        self.refill_preload();
        self.update_window_title(ctx);
    }

    fn begin_round(&mut self) {
        let mut on_screen = vec![self.list.shown()];
        on_screen.extend(self.images_in_other_panes());
        let files = self.list.files();
        self.slideshow
            .begin_round(on_screen.into_iter().filter_map(|i| files.get(i)));
    }

    /// Makes the plan again when what it was made from changed, and plans the images to come next.
    /// Every look at the plan comes after it, so no change of the list, the search or the order
    /// needs a caller that remembers the plan. An image in the first pane that the slideshow did
    /// not put there is noted as shown. The changes of the list call it too, so that they pay for
    /// the pass over the list, and a slide costs the same at any size of folder.
    pub(crate) fn follow_list_in_slideshow(&mut self) {
        if !self.slideshow.is_running() {
            return;
        }
        let shown = self.list.shown();
        let on_screen = self.list.files().get(shown);
        if let Some(name) = on_screen.filter(|&name| self.slideshow.showing.as_ref() != Some(name))
        {
            let name = name.clone();
            self.slideshow.note_shown_elsewhere(&name, shown);
        }
        let n = self.list.panes().len() + 1;
        let ahead = self.decoding.preload_count();
        let slideshow = &mut self.slideshow;
        let inputs = PlanMadeFrom {
            list: self.list.version(),
            search: self.list.matches_version(),
            shown_elsewhere: slideshow.shown_elsewhere,
            random: self.config.slideshow_random,
            round: slideshow.round_number,
        };
        let from = match slideshow.back {
            0 => Some(shown),
            _ => slideshow.history.back().and_then(|kept| kept.place),
        };
        let list = &self.list;
        let (files, rows) = (list.files(), list.matches());
        slideshow.make_plan((files, rows), inputs, from, |i| list.shows_file(i));
        slideshow.plan_next(files, rows, n * (1 + ahead));
    }

    /// Shows the next slide when the time is up and it is decoded, so the slideshow never shows a
    /// black screen.
    pub(crate) fn slideshow_tick(&mut self, ctx: &egui::Context) {
        let Some(last) = self.slideshow.shown_at else {
            return;
        };
        // Waits while Rename or a delete asks about the shown image.
        if self.list.files().is_empty() || self.slideshow.paused || self.dialogs.asks_about_files()
        {
            return;
        }
        let delay = std::time::Duration::from_secs(self.config.slideshow_delay);
        let left = delay.saturating_sub(last.elapsed());
        // Asked for before anything else, so that no move below can leave the slideshow standing
        // still. While it waits for a decode, it looks again soon.
        ctx.request_repaint_after(left.max(std::time::Duration::from_millis(50)));
        if !left.is_zero() {
            return;
        }
        self.follow_list_in_slideshow();
        let next = self.slideshow.next_places().next();
        let pending = next.is_some_and(|i| self.list.decodes_pending().contains_key(&(i, false)));
        if pending {
            return;
        }
        self.next_slide(ctx);
    }

    /// Shows the next slide. When every image listed has been shown, Repeat begins a new round, and
    /// the slideshow stops without it. It never waits for the listing of a tree, whose images join
    /// the round as they come.
    fn next_slide(&mut self, ctx: &egui::Context) {
        if let Some(place) = self.slideshow.step_through_history(false) {
            self.show_file(ctx, place);
            self.slideshow.shown_at = Some(Instant::now());
            return;
        }
        // Several panes change together, or one at a time.
        let n = self.list.panes().len() + 1;
        let turns = n > 1 && self.changes_one_pane_at_a_time();
        let wanted = if turns { 1 } else { n };
        self.follow_list_in_slideshow();
        let mut on_screen = vec![self.list.shown()];
        on_screen.extend(self.images_in_other_panes());
        let files = self.list.files();
        let on_screen = on_screen
            .into_iter()
            .filter_map(|i| Some((i, files.get(i)?)));
        self.slideshow.note_on_screen(on_screen);
        self.follow_list_in_slideshow();
        let mut picks = self.slideshow.take_planned(wanted);
        if picks.is_empty() {
            if !self.config.slideshow_repeat {
                return self.stop_slideshow(ctx);
            }
            self.begin_round();
            self.follow_list_in_slideshow();
            picks = self.slideshow.take_planned(wanted);
        }
        let Some(&first) = picks.first() else {
            // The list holds only the images on screen.
            self.slideshow.shown_at = Some(Instant::now());
            return;
        };
        for &i in &picks {
            let name = self.list.files()[i].clone();
            self.slideshow.note_shown(&name, i);
        }
        self.follow_list_in_slideshow();
        let before = self.shown_textures();
        if turns && self.slideshow.next_pane > 0 {
            self.list.set_pane(self.slideshow.next_pane - 1, first);
            self.refill_preload();
        } else {
            let name = self.list.files()[first].clone();
            self.slideshow.note_showing(&name);
            self.show_file(ctx, first);
        }
        if !turns && n > 1 {
            for (k, &i) in picks.iter().enumerate().skip(1) {
                self.list.set_pane(k - 1, i);
            }
            self.refill_preload();
        }
        self.decoding.fade_from(before);
        if turns {
            self.list.set_last_slide(first);
            self.slideshow.next_pane = (self.slideshow.next_pane + 1) % n;
        }
        self.slideshow.shown_at = Some(Instant::now());
    }

    /// First, Previous, Next and Last while the slideshow runs. Left and Right go through the
    /// images shown, and past the newest one Right shows the next slide. Home begins a new round,
    /// and End shows the last image, so the next slide goes on from the start of the list. Returns
    /// whether the slideshow took the key.
    pub(crate) fn move_in_slideshow(&mut self, ctx: &egui::Context, action: Action) -> bool {
        if !self.slideshow.is_running() {
            return false;
        }
        match action {
            Action::Previous => {
                if let Some(place) = self.slideshow.step_through_history(true) {
                    self.show_file(ctx, place);
                }
            }
            Action::Next => self.next_slide(ctx),
            Action::First | Action::Last => {
                let delta = match action {
                    Action::First => -isize::MAX / 2,
                    _ => isize::MAX / 2,
                };
                let Some(to) = self.step(delta, false) else {
                    return true;
                };
                self.show_file(ctx, to);
                if action == Action::First {
                    self.begin_round();
                }
                self.refill_preload();
            }
            _ => return false,
        }
        true
    }

    /// None in power saving, where every frame counts.
    pub(crate) fn fade_ms(&self) -> u64 {
        match self.config.cpu_use {
            0 => 0,
            _ => FADES[self.config.slideshow_fade].2,
        }
    }

    /// In a running slideshow it changes only how the next images are picked: the round and the
    /// images shown stay, and the list keeps its order.
    pub(crate) fn set_random_order(&mut self, ctx: &egui::Context, on: bool) {
        self.config.slideshow_random = on;
        self.config.save();
        // The images read ahead are picked again.
        if self.slideshow.is_running() {
            self.refill_preload();
        }
        self.update_window_title(ctx);
    }

    /// Ctrl+= and Ctrl+-, by a second.
    pub(crate) fn change_delay(&mut self, ctx: &egui::Context, action: Action) {
        let step = if action == Action::SlideshowFaster {
            -1
        } else {
            1
        };
        self.config.slideshow_delay = self
            .config
            .slideshow_delay
            .saturating_add_signed(step)
            .clamp(1, MAX_SLIDESHOW_DELAY);
        self.config.save();
        self.update_window_title(ctx);
    }
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::{
        TempDir, app_on, run_background_until, temp_dir, wait_until,
    };
    use crate::ui::actions;
    use std::collections::HashSet;
    use std::ffi::OsString;
    use std::time::{Duration, Instant};

    fn folder_of(names: &[&str]) -> TempDir {
        let d = temp_dir();
        for name in names {
            std::fs::create_dir_all(d.join(name).parent().unwrap()).unwrap();
            image::RgbImage::new(2, 2).save(d.join(name)).unwrap();
        }
        d
    }

    fn shown(app: &crate::App) -> OsString {
        app.list.files()[app.list.shown()].clone()
    }

    /// Lets the delay run out, takes the decodes in flight and gives the slideshow its tick.
    fn tick(app: &mut crate::App, ctx: &eframe::egui::Context) {
        let start = Instant::now();
        while !app.list.decodes_pending().is_empty() && start.elapsed() < Duration::from_secs(5) {
            app.receive_decoded(ctx);
        }
        app.slideshow.shown_at = Some(Instant::now() - Duration::from_secs(9999));
        app.slideshow_tick(ctx);
    }

    /// A tree already listed whole is not read again, but it is when Show Hidden Files changed
    /// since.
    #[test]
    fn a_slideshow_of_a_tree_listed_whole_does_not_read_it_again() {
        let d = folder_of(&["a.png", "s1/b.png", "s2/c.png"]);
        let (mut app, ctx) = app_on(&d);
        // So that the stop below keeps the tree.
        app.config.slideshow_subfolders = true;
        app.folder.include_subfolders(true);
        app.start_listing(&ctx);
        let listings = app.folder.last_listed();
        wait_until(&mut app, &ctx, |app| app.folder.last_listed() > listings);
        assert_eq!(app.list.files().len(), 3);
        app.start_slideshow(&ctx);
        assert!(!app.folder.is_listing(), "the tree was read again");
        app.stop_slideshow(&ctx);
        assert!(!run_background_until(&mut app, &ctx, |app| app
            .folder
            .is_listing()));
        app.config.show_hidden = !app.config.show_hidden;
        app.start_slideshow(&ctx);
        assert!(app.folder.is_listing(), "a list of other files was played");
    }

    /// The list stays in its sort order, and every image of the tree is shown once.
    #[test]
    fn a_random_slideshow_keeps_the_list_sorted_and_shows_every_image_once() {
        let names: Vec<String> = (0..5)
            .flat_map(|i| [format!("{i}.png"), format!("sub/{i}.png")])
            .collect();
        let d = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (mut app, ctx) = app_on(&d);
        app.show_file(&ctx, 4);
        app.config.slideshow_subfolders = true;
        app.config.slideshow_random = true;
        app.config.slideshow_repeat = false;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        // The first slide would come at once, while the tree is read.
        app.slideshow.shown_at = Some(Instant::now());
        let mut seen = vec![shown(&app)];
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        let mut sorted = app.list.files().to_vec();
        sorted.sort();
        assert_eq!(app.list.files(), sorted, "the list in its sort order");
        assert_eq!(sorted.len(), 10);
        while app.slideshow.is_running() && seen.len() < 20 {
            tick(&mut app, &ctx);
            if app.slideshow.is_running() {
                seen.push(shown(&app));
            }
        }
        let once: HashSet<&OsString> = seen.iter().collect();
        assert_eq!(
            (seen.len(), once.len()),
            (10, 10),
            "each image once: {seen:?}"
        );
        assert!(
            !app.slideshow.is_running(),
            "it stops once every image was shown"
        );
        assert_eq!(shown(&app), seen[9], "the last image shown stays shown");
        assert_eq!(app.list.files(), sorted, "the list in its sort order");
    }

    /// A stop keeps the image shown, also one in a subfolder with View → Subfolders off.
    #[test]
    fn a_stop_keeps_the_image_shown() {
        let d = folder_of(&["a.png", "b.png", "sub/c.png"]);
        for in_sub in [false, true] {
            let (mut app, ctx) = app_on(&d);
            app.config.slideshow_subfolders = true;
            app.config.slideshow_random = true;
            app.config.slideshow_delay = 3600;
            app.start_slideshow(&ctx);
            app.slideshow.shown_at = Some(Instant::now());
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            let name: OsString = if in_sub { "sub/c.png" } else { "b.png" }.into();
            let at = app.list.files().iter().position(|f| *f == name).unwrap();
            app.show_file(&ctx, at);
            app.stop_slideshow(&ctx);
            assert_eq!(
                shown(&app),
                name,
                "the image shown, in a subfolder: {in_sub}"
            );
            assert!(app.panel.scrolls_to_shown(), "scrolled to it");
            wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
            let list: Vec<OsString> = match in_sub {
                true => ["a.png", "b.png", "sub/c.png"].map(Into::into).to_vec(),
                false => ["a.png", "b.png"].map(Into::into).to_vec(),
            };
            assert_eq!(app.list.files(), list, "in a subfolder: {in_sub}");
            assert_eq!(
                shown(&app),
                name,
                "the image shown, in a subfolder: {in_sub}"
            );
        }
    }

    /// A random slideshow steps while the whole tree is read again (#256).
    #[test]
    fn a_random_slideshow_steps_while_its_list_is_read() {
        let d = folder_of(&["0.png", "1.png", "2.png", "3.png", "4.png"]);
        let (mut app, ctx) = app_on(&d);
        app.config.slideshow_subfolders = true;
        app.config.slideshow_random = true;
        app.config.slideshow_repeat = false;
        app.start_slideshow(&ctx);
        let first = shown(&app);
        // Only the decodes are taken here. The 5 s leave room for a decode on a loaded machine.
        let stepped = (0..250).any(|_| {
            app.receive_decoded(&ctx);
            app.slideshow.shown_at = Some(Instant::now() - Duration::from_secs(99));
            app.slideshow_tick(&ctx);
            std::thread::sleep(Duration::from_millis(20));
            shown(&app) != first
        });
        assert!(app.folder.is_listing(), "the list is still being read");
        assert!(stepped, "no slide while the list is read");
        assert!(
            app.slideshow.shown_at.is_some(),
            "ended before its list came"
        );
    }

    /// A slideshow plays a tree as its parts come: every image once, an image planned stays the
    /// next one, and the end of the round does not wait for the walk (#256).
    #[test]
    fn a_slideshow_of_a_tree_in_name_order_plays_it_as_it_is_read() {
        let d = folder_of(&["b.png", "a/1.png", "c/3.png"]);
        let (mut app, ctx) = app_on(&d);
        // View → Subfolders on, but the folder was listed before without them.
        app.folder.include_subfolders(true);
        app.config.slideshow_subfolders = true;
        app.config.slideshow_random = false;
        app.config.slideshow_repeat = false;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        let mut played = vec![shown(&app)];
        // The part waits in its channel until it is taken here.
        let part = app.folder.wait_for_part().expect("no part of the tree");
        app.take_listed_files(&ctx, part, false);
        // The next part, as the walk would send it after the subfolders on a share.
        let part: Vec<_> = (["a/1.png", "c/3.png"].into_iter())
            .filter(|name| !app.list.files().iter().any(|f| f == name))
            .map(|name| (name.into(), None))
            .collect();
        app.take_listed_files(&ctx, part, false);
        let sorted: Vec<OsString> = ["a/1.png", "b.png", "c/3.png"].map(Into::into).to_vec();
        assert_eq!(app.list.files(), sorted, "the parts in the sort order");
        while played.len() < 3 && app.slideshow.is_running() {
            tick(&mut app, &ctx);
            played.push(shown(&app));
        }
        // a/1.png is the next one after b.png from the start of the list, and c/3.png comes after
        // it.
        let order: Vec<OsString> = ["b.png", "a/1.png", "c/3.png"].map(Into::into).to_vec();
        assert_eq!(played, order, "on from the start, then the image after it");
        assert!(app.folder.is_listing(), "the whole tree has not come yet");
        tick(&mut app, &ctx);
        assert!(
            !app.slideshow.is_running(),
            "ended once every image listed was shown, without waiting for the walk"
        );
        wait_until(&mut app, &ctx, |a| !a.folder.is_listing());
        assert_eq!(app.list.files(), sorted, "the sort order");
    }

    /// R changes only how the next image is picked: no image is shown twice in the round, and the
    /// list keeps its order.
    #[test]
    fn r_changes_only_how_the_next_image_is_picked() {
        let names: Vec<String> = (0..40).map(|i| format!("{i:02}.png")).collect();
        let d = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (mut app, ctx) = app_on(&d);
        let sorted = app.list.files().to_vec();
        app.config.slideshow_subfolders = false;
        app.config.slideshow_random = false;
        app.config.slideshow_repeat = false;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        let mut seen = vec![shown(&app)];
        for k in 0..60 {
            if k % 7 == 3 {
                let on = !app.config.slideshow_random;
                app.set_random_order(&ctx, on);
                assert_eq!(app.list.files(), sorted, "R keeps the list as it is");
            }
            let random = app.config.slideshow_random;
            let at = app.list.shown();
            tick(&mut app, &ctx);
            if !app.slideshow.is_running() {
                break;
            }
            if !random {
                let next = (1..sorted.len())
                    .map(|d| (at + d) % sorted.len())
                    .find(|&i| !seen.contains(&sorted[i]));
                assert_eq!(Some(app.list.shown()), next, "the next image not shown");
            }
            seen.push(shown(&app));
        }
        let once: HashSet<&OsString> = seen.iter().collect();
        assert_eq!((seen.len(), once.len()), (40, 40), "each image once");
        assert_eq!(app.list.files(), sorted);
    }

    /// Left and Right go through the images shown, also after the next slide. Home begins a new
    /// round, and End goes on from the start.
    #[test]
    fn left_and_right_go_through_the_images_shown() {
        use actions::Action;
        let names: Vec<String> = (0..12).map(|i| format!("{i:02}.png")).collect();
        let d = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (mut app, ctx) = app_on(&d);
        app.config.slideshow_random = true;
        app.config.slideshow_repeat = true;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        let mut seen = vec![shown(&app)];
        for _ in 0..4 {
            tick(&mut app, &ctx);
            seen.push(shown(&app));
        }
        for back in (1..=3).rev() {
            app.move_along(&ctx, Action::Previous);
            assert_eq!(shown(&app), seen[back], "Left");
        }
        app.move_along(&ctx, Action::Next);
        assert_eq!(shown(&app), seen[2], "Right");
        tick(&mut app, &ctx);
        assert_eq!(shown(&app), seen[3], "the next slide after Left");
        app.move_along(&ctx, Action::Next);
        app.move_along(&ctx, Action::Next);
        assert!(!seen.contains(&shown(&app)), "a new image past the newest");
        app.move_along(&ctx, Action::First);
        assert_eq!(app.list.shown(), 0, "Home");
        // Only the image Home shows counts as shown in the new round (#287).
        let first = shown(&app);
        let still_shown: Vec<&OsString> = (app.list.files().iter())
            .filter(|f| **f != first && app.slideshow.has_shown(f))
            .collect();
        assert!(
            still_shown.is_empty() && app.slideshow.has_shown(&first),
            "Home begins a new round: {still_shown:?}"
        );
        app.set_random_order(&ctx, false);
        app.move_along(&ctx, Action::Last);
        assert_eq!(app.list.shown(), 11, "End");
        tick(&mut app, &ctx);
        assert_eq!(
            app.list.shown(),
            1,
            "on from the start, past the first shown at Home"
        );
    }

    /// After Left, the image that the next slide shows is read ahead and awaited, also on a share,
    /// and the tick waits for its decode.
    #[test]
    fn after_left_the_next_slide_is_read_ahead_and_awaited() {
        use actions::Action;
        let names: Vec<String> = (0..12).map(|i| format!("{i:02}.png")).collect();
        let d = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (mut app, ctx) = app_on(&d);
        app.config.slideshow_random = true;
        app.config.slideshow_delay = 3600;
        app.list.keep_loaded_images(|_, _| false);
        app.refill_preload();
        assert!(app.decoding.images_awaited().are_any_read_ahead());
        app.start_slideshow(&ctx);
        for _ in 0..3 {
            tick(&mut app, &ctx);
        }
        let newest = app.list.shown();
        app.move_along(&ctx, Action::Previous);
        let back_at = app.list.shown();
        assert_ne!(back_at, newest, "Left");
        // So that each image read ahead is asked for again.
        app.list.keep_loaded_images(|_, _| false);
        app.refill_preload();
        let (kept, _) = app.kept_places();
        assert_eq!(
            kept.get(1),
            Some(&newest),
            "the next image after Left, read ahead"
        );
        let awaited = app.decoding.images_awaited().paths();
        assert!(awaited.contains(&app.path(newest)), "awaited: {awaited:?}");
        // The readers of a tree wait for each decode only while the user browses.
        assert!(!app.decoding.images_awaited().are_any_read_ahead());
        app.slideshow.toggle_pause();
        app.list.keep_loaded_images(|_, _| false);
        app.refill_preload();
        assert!(
            app.decoding.images_awaited().are_any_read_ahead(),
            "paused, the user steps by hand"
        );
        app.slideshow.toggle_pause();
        app.refill_preload();
        // Its decode is not taken yet, so the tick waits for it.
        app.slideshow.shown_at = Some(Instant::now() - Duration::from_secs(9999));
        app.slideshow_tick(&ctx);
        assert_eq!(
            app.list.shown(),
            back_at,
            "the tick waits for the next image"
        );
        tick(&mut app, &ctx);
        assert_eq!(app.list.shown(), newest, "the next slide after Left");
    }

    /// However many times Left goes back, the images kept decoded stay within the slideshow's
    /// bound. One is 33 MB at 4K.
    #[test]
    fn left_many_times_keeps_the_images_decoded_within_the_bound() {
        use actions::Action;
        let names: Vec<String> = (0..60).map(|i| format!("{i:02}.png")).collect();
        let d = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (mut app, ctx) = app_on(&d);
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        for _ in 0..40 {
            tick(&mut app, &ctx);
        }
        let bound = 2 + (1 + app.decoding.preload_count());
        for press in 0..30 {
            app.move_along(&ctx, Action::Previous);
            let start = Instant::now();
            while !app.list.decodes_pending().is_empty() && start.elapsed() < Duration::from_secs(5)
            {
                app.receive_decoded(&ctx);
            }
            let (kept, _) = app.kept_places();
            let decoded = app.list.loaded_images().len();
            assert!(
                kept.len() <= bound && decoded <= bound,
                "after {} presses: {} kept, {decoded} decoded, bound {bound}",
                press + 1,
                kept.len()
            );
        }
    }

    /// A slideshow goes on, whatever the layout, order and search, and without Repeat it stops once
    /// every image was shown, and not before.
    #[test]
    fn slideshow_advances_on_every_tick() {
        let names: Vec<String> = (0..7).map(|i| format!("{i}.png")).collect();
        let d = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
        for layout in ["1x1", "2x2"] {
            for search in ["", "[135]"] {
                for (repeat, random) in [(true, false), (true, true), (false, false), (false, true)]
                {
                    let case = format!("{layout}, {search:?}, repeat {repeat}, random {random}");
                    let (mut app, ctx) = app_on(&d);
                    app.config.layout = layout.into();
                    app.config.slideshow_one_image_at_a_time = String::new();
                    app.config.slideshow_repeat = repeat;
                    app.config.slideshow_random = random;
                    app.config.slideshow_delay = 3600;
                    if !search.is_empty() {
                        app.search.set_query(&format!("re:{search}"));
                        app.update_search(&ctx);
                    }
                    let rows = app.list.matches().map_or(7, <[usize]>::len);
                    app.refill_preload();
                    app.start_slideshow(&ctx);
                    let on_screen = |app: &crate::App| {
                        let mut all = vec![app.list.shown()];
                        all.extend(app.list.panes());
                        all
                    };
                    let mut shown_in_round: HashSet<usize> = on_screen(&app).into_iter().collect();
                    let mut ticks = 0;
                    for _ in 0..20 {
                        let before = on_screen(&app);
                        tick(&mut app, &ctx);
                        if !app.slideshow.is_running() {
                            break;
                        }
                        ticks += 1;
                        // Only when the images on screen are not all the search shows.
                        if rows > before.len() {
                            assert_ne!(on_screen(&app), before, "no advance: {case}");
                            assert!(
                                app.list.shows_file(app.list.shown()),
                                "a match only: {case}"
                            );
                        }
                        shown_in_round.extend(on_screen(&app));
                    }
                    if !repeat {
                        assert!(!app.slideshow.is_running(), "never stopped: {case}");
                        let panes = app.list.panes().len() + 1;
                        assert!(ticks * panes + panes >= rows, "stopped early: {case}");
                        let shown_rows = (shown_in_round.iter())
                            .filter(|&&i| app.list.shows_file(i))
                            .count();
                        assert_eq!(shown_rows, rows, "every match shown: {case}");
                    } else {
                        assert!(app.slideshow.is_running(), "stopped: {case}");
                    }
                }
            }
        }
    }

    /// A slideshow goes on from an image shown by hand, and a search changed while it runs reaches
    /// its plan at once.
    #[test]
    fn the_plan_follows_an_image_shown_by_hand_and_the_search() {
        let names: Vec<String> = (0..10).map(|i| format!("{i}.png")).collect();
        let d = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (mut app, ctx) = app_on(&d);
        app.config.slideshow_random = false;
        app.config.slideshow_repeat = false;
        app.config.slideshow_delay = 3600;
        app.start_slideshow(&ctx);
        tick(&mut app, &ctx);
        assert_eq!(shown(&app), OsString::from("1.png"));
        app.show_file(&ctx, 6);
        tick(&mut app, &ctx);
        assert_eq!(shown(&app), OsString::from("7.png"), "after a click");
        app.search.set_query("re:[0-3]");
        app.update_search(&ctx);
        app.refill_preload();
        let hidden: Vec<usize> = (app.slideshow.planned_places())
            .filter(|&i| !app.list.shows_file(i))
            .collect();
        assert!(hidden.is_empty(), "planned, the search hides {hidden:?}");
        tick(&mut app, &ctx);
        assert_eq!(shown(&app), OsString::from("2.png"), "the next match");
        app.stop_slideshow(&ctx);
        // Random, with a search of two matches, which is cleared after the first slide.
        app.search.set_query("re:[45]");
        app.update_search(&ctx);
        app.show_file(&ctx, 4);
        app.config.slideshow_random = true;
        app.start_slideshow(&ctx);
        tick(&mut app, &ctx);
        app.search.set_query("");
        app.update_search(&ctx);
        let mut seen: HashSet<OsString> = ["4.png", "5.png"].map(OsString::from).into();
        while app.slideshow.is_running() && seen.len() < 20 {
            tick(&mut app, &ctx);
            seen.insert(shown(&app));
        }
        assert_eq!(seen.len(), 10, "every image of the wider search: {seen:?}");
    }

    /// A pick costs the same at any size of folder, also when a round finds nothing but the image
    /// on screen. The cost is the processor time of the test's thread, which a loaded machine does
    /// not stretch.
    #[test]
    fn a_pick_costs_the_same_at_any_size() {
        let used = || crate::support::threads::processor_time_of_this_thread().unwrap();
        let mut slideshow = super::Slideshow::default();
        let files: Vec<OsString> = (0..500_000).map(|i| format!("{i:06}.png").into()).collect();
        let inputs = |slideshow: &super::Slideshow, random| super::PlanMadeFrom {
            list: 1,
            search: 0,
            shown_elsewhere: 0,
            random,
            round: slideshow.round_number,
        };
        for random in [false, true] {
            slideshow.forget_names();
            slideshow.make_plan((&files, None), inputs(&slideshow, random), Some(0), |_| {
                true
            });
            let start = used();
            for _ in 0..1_000 {
                let shown = slideshow.pick(&files, None).unwrap();
                slideshow.note_shown(&files[shown].clone(), shown);
            }
            let took = used() - start;
            assert!(
                took < Duration::from_millis(50),
                "1,000 picks in {took:?}, random {random}"
            );
            let one_match: &[usize] = &[7];
            let start = used();
            for _ in 0..1_000 {
                slideshow.begin_round([&files[7]]);
                let made = super::PlanMadeFrom {
                    search: 1,
                    ..inputs(&slideshow, random)
                };
                slideshow.make_plan((&files, Some(one_match)), made, Some(7), |i| i == 7);
                assert_eq!(slideshow.pick(&files, Some(one_match)), None);
            }
            let took = used() - start;
            assert!(
                took < Duration::from_millis(50),
                "1,000 rounds of one match in {took:?}, random {random}"
            );
        }
    }
}
