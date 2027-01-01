//! The message shown over the image, and the failures it tells. Only the setters of errors take a
//! failure, and its text stays inside this module.

use crate::support::format::ShownText;
use std::time::Instant;

/// How long a warning stays under later notices once drawn, so that it can be read and read out.
const READ_TIME: std::time::Duration = std::time::Duration::from_secs(5);

/// The text of something that went wrong or was refused. A type of its own, so that only the
/// setters of errors take it and it cannot be given as an ordinary notice. Nothing outside this
/// module turns it back into a text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Failure {
    heading: ShownText,
    cause: ShownText,
}

impl Failure {
    /// `cause` is drawn smaller under `heading`.
    pub(crate) fn because(heading: ShownText, cause: ShownText) -> Self {
        Failure { heading, cause }
    }

    /// Prints it on stderr, for where no window shows it.
    pub(crate) fn print(&self) {
        eprintln!("{}", self.message().text());
    }

    fn message(&self) -> NoticeMessage {
        NoticeMessage {
            heading: self.heading.clone(),
            detail: self.cause.clone(),
            kind: MessageKind::Error,
        }
    }

    /// Returns the failure with its heading put into other words.
    pub(crate) fn reworded(self, reword: impl FnOnce(ShownText) -> ShownText) -> Self {
        Failure {
            heading: reword(self.heading),
            ..self
        }
    }

    /// The text, its cause on a line of its own, for the answer to a `--remote … --wait`. It is a
    /// `String`, which no notice takes, so it cannot be given again as an ordinary one.
    pub(crate) fn answer_text(&self) -> String {
        self.message().text().to_string()
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        self.message().text().to_string()
    }
}

#[cfg(test)]
impl From<&'static str> for Failure {
    fn from(heading: &'static str) -> Self {
        Failure::from(ShownText::from(heading))
    }
}

impl From<ShownText> for Failure {
    fn from(heading: ShownText) -> Self {
        Failure::because(heading, ShownText::default())
    }
}

/// The heading and the detail are given apart, because one text cut at its first ": " could be cut
/// inside a file name such as "Trip: Paris.jpg".
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NoticeMessage {
    heading: ShownText,
    detail: ShownText,
    kind: MessageKind,
}

impl NoticeMessage {
    fn new(heading: ShownText, kind: MessageKind) -> Self {
        NoticeMessage {
            heading,
            detail: ShownText::default(),
            kind,
        }
    }

    pub(crate) fn is_error(&self) -> bool {
        self.kind == MessageKind::Error
    }

    /// The text as a screen reader reads it.
    fn text(&self) -> ShownText {
        match self.detail.is_empty() {
            true => self.heading.clone(),
            false => ShownText::join(
                [&self.heading, &self.detail],
                &ShownText::untranslated("\n"),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MessageKind {
    Ordinary,
    /// That the window closes when the file operations are done. A failed write that keeps the
    /// window open makes it untrue, so it is known by this kind also in a later notice that
    /// `keep_until_drawn` made of it.
    CloseWaiting,
    Error,
}

/// The message shown over the image until the next image. Its number tells a screen reader that a
/// notice with the same text is new.
#[derive(Default)]
pub(crate) struct Notice {
    /// The messages, and their number.
    shown: Option<(Vec<NoticeMessage>, u64)>,
    /// The messages' texts, one to a line.
    text: ShownText,
    given: u64,
    /// The warnings that must reach the user, each with when a frame first drew it. Every notice
    /// shows them under its own text until they have been on screen for `READ_TIME`.
    kept_until_drawn: Vec<(Failure, Option<Instant>)>,
    /// The value of `given` when a frame last took the failed writes: a notice with a higher number
    /// came since.
    given_when_failures_taken: u64,
}

impl Notice {
    /// The notice the window starts with: the problems met, then the old marks file left, then the
    /// desktop files no longer read. They are told at each start, because remembering that they
    /// were told would need a new file or setting.
    pub(crate) fn told_at_start(
        errors: [Option<Failure>; 3],
        old_marks_file_left: Option<ShownText>,
        old_files: &[ShownText],
    ) -> Self {
        let old_files = old_files.first().map(|first| {
            let mut first = first.clone();
            if old_files.len() > 1 {
                let n = old_files.len() - 1;
                first.push(&crate::tf!("; and {n} more (glimt --check-config)", n));
            }
            first
        });
        let errors = errors.into_iter().flatten();
        let errors = errors.map(|e| e.message());
        let notes = old_marks_file_left.into_iter().chain(old_files);
        let notes = notes.map(|n| NoticeMessage::new(n, MessageKind::Ordinary));
        let messages: Vec<NoticeMessage> = errors.chain(notes).collect();
        let mut notice = Notice::default();
        if !messages.is_empty() {
            notice.show(messages);
        }
        notice
    }

    /// Shows `text` as a new notice, also when the same text is shown already, with the warnings
    /// not yet drawn under it.
    pub(crate) fn give(&mut self, text: ShownText) {
        self.show(vec![NoticeMessage::new(text, MessageKind::Ordinary)]);
    }

    /// As `give`, for the text that `clear_if_it_tells_of_a_close` takes away again.
    pub(crate) fn give_close_waiting(&mut self, text: ShownText) {
        self.show(vec![NoticeMessage::new(text, MessageKind::CloseWaiting)]);
    }

    /// Shows them all as one notice, as each given alone would take the place of the one before.
    pub(crate) fn give_all(&mut self, texts: Vec<ShownText>, failures: Vec<Failure>) {
        let texts = texts
            .into_iter()
            .map(|t| NoticeMessage::new(t, MessageKind::Ordinary));
        self.show(texts.chain(failures.iter().map(Failure::message)).collect());
    }

    pub(crate) fn give_error(&mut self, failure: impl Into<Failure>) {
        self.show(vec![failure.into().message()]);
    }

    /// Shows `firsts`, with the warnings not yet drawn under them.
    fn show(&mut self, firsts: Vec<NoticeMessage>) {
        let kept = (self.kept_until_drawn.iter()).map(|(warning, _)| warning.message());
        let messages = firsts.into_iter().chain(kept);
        let messages = messages.filter(|m| !m.heading.is_empty()).collect();
        self.given += 1;
        self.set_shown(Some((messages, self.given)));
    }

    fn set_shown(&mut self, shown: Option<(Vec<NoticeMessage>, u64)>) {
        let messages = shown.iter().flat_map(|(messages, _)| messages);
        let texts: Vec<ShownText> = messages.map(NoticeMessage::text).collect();
        self.text = ShownText::join(&texts, &ShownText::untranslated("\n"));
        self.shown = shown;
    }

    /// Shows `warning` as an error under this notice and every later one, until it has been drawn
    /// for `READ_TIME`. A single frame is not enough, as a notice milliseconds later would hide it.
    pub(crate) fn keep_until_drawn(&mut self, warning: Failure) {
        let mut messages = self.set_aside().map(|(m, _)| m).unwrap_or_default();
        messages.push(warning.message());
        messages.retain(|m| !m.heading.is_empty());
        self.given += 1;
        self.set_shown(Some((messages, self.given)));
        self.kept_until_drawn.push((warning, None));
    }

    /// Shows the failed writes that a frame takes, each kept until drawn. A notice that an earlier
    /// frame has shown is taken away first, so that a failure is not read as part of it. One of
    /// this frame stays, such as Add to Collection's "added" (#301).
    pub(crate) fn show_failed_writes(&mut self, failures: Vec<Failure>) {
        let since = self.given_when_failures_taken;
        let is_new = (self.shown.as_ref()).is_some_and(|(_, number)| *number > since);
        if !failures.is_empty() && !is_new {
            self.clear();
        }
        for failure in failures {
            self.keep_until_drawn(failure);
        }
        self.given_when_failures_taken = self.given;
    }

    /// Lets the warnings go that have been drawn for `READ_TIME`. They stay shown until the next
    /// notice.
    pub(crate) fn frame_drawn(&mut self, now: Instant) {
        self.kept_until_drawn.retain_mut(|(_, drawn)| {
            now.saturating_duration_since(*drawn.get_or_insert(now)) < READ_TIME
        });
    }

    /// Takes the notice away when it still tells that the window closes (`give_close_waiting`). A
    /// later notice stays.
    pub(crate) fn clear_if_it_tells_of_a_close(&mut self) {
        let kinds = self.messages().iter().map(|m| m.kind);
        if kinds
            .into_iter()
            .any(|kind| kind == MessageKind::CloseWaiting)
        {
            self.clear();
        }
    }

    /// Takes the notice away. The warnings not yet drawn stay.
    pub(crate) fn clear(&mut self) {
        self.set_shown(None);
        if !self.kept_until_drawn.is_empty() {
            self.give(ShownText::default());
        }
    }

    pub(crate) fn text(&self) -> Option<&str> {
        self.shown.as_ref().map(|_| self.text.as_str())
    }

    #[cfg(feature = "accessibility")]
    pub(crate) fn shown_text(&self) -> Option<&ShownText> {
        self.shown.as_ref().map(|_| &self.text)
    }

    #[cfg(test)]
    pub(crate) fn error_texts(&self) -> Vec<String> {
        let errors = self.messages().iter().filter(|m| m.is_error());
        errors.map(|m| m.text().to_string()).collect()
    }

    /// Gives `draw` the messages' texts in their order, each with whether it is a detail, which is
    /// drawn smaller. Every text but the first starts with a line break.
    pub(crate) fn draw_texts(&self, mut draw: impl FnMut(&ShownText, bool)) {
        let line_break = ShownText::untranslated("\n");
        for (i, message) in self.messages().iter().enumerate() {
            match i > 0 {
                true => draw(&ShownText::concat([&line_break, &message.heading]), false),
                false => draw(&message.heading, false),
            }
            if !message.detail.is_empty() {
                draw(&ShownText::concat([&line_break, &message.detail]), true);
            }
        }
    }

    pub(crate) fn messages(&self) -> &[NoticeMessage] {
        self.shown.as_ref().map_or(&[], |(messages, _)| messages)
    }

    #[cfg(feature = "accessibility")]
    pub(crate) fn number(&self) -> Option<u64> {
        self.shown.as_ref().map(|&(_, number)| number)
    }

    /// Takes the notice away and returns it, for `put_back`.
    pub(crate) fn set_aside(&mut self) -> Option<(Vec<NoticeMessage>, u64)> {
        let shown = self.shown.take();
        self.text = ShownText::default();
        shown
    }

    /// Shows again what `set_aside` returned, as the same notice, so that a screen reader does not
    /// read it again. A number that this notice never gave was not set aside, and is shown as a new
    /// notice.
    pub(crate) fn put_back(&mut self, kept: Option<(Vec<NoticeMessage>, u64)>) {
        match kept {
            Some((messages, number)) if number == 0 || number > self.given => {
                self.given += 1;
                self.set_shown(Some((messages, self.given)));
            }
            None => self.clear(),
            kept => self.set_shown(kept),
        }
    }
}

#[cfg(test)]
mod tests {
    /// A pair that was never set aside gets a new number, so a screen reader is not told an old
    /// number for a new text.
    #[test]
    fn a_notice_put_back_keeps_only_its_own_number() {
        let mut notice = super::Notice::told_at_start([Some("a".into()), None, None], None, &[]);
        let kept = notice.set_aside();
        notice.put_back(kept.clone());
        assert_eq!(notice.set_aside(), kept);
        let b = vec![super::NoticeMessage::new(
            "b".into(),
            super::MessageKind::Ordinary,
        )];
        notice.put_back(Some((b.clone(), 99)));
        assert_eq!(notice.set_aside(), Some((b, 2)));
    }

    /// One message at the start does not hide the others.
    #[test]
    fn a_start_notice_shows_every_message() {
        let errors = [
            Some("Settings file: bad line".into()),
            None,
            Some("t.desktop".into()),
        ];
        let left = Some("The old marks file is left".into());
        let old = ["plugins/ is no longer read".into(), "decoders/ too".into()];
        let notice = super::Notice::told_at_start(errors, left, &old);
        let kinds: Vec<bool> = notice.messages().iter().map(|m| m.is_error()).collect();
        assert_eq!(kinds, [true, true, false, false]);
        let text = notice.text().unwrap_or_default();
        assert!(text.ends_with("plugins/ is no longer read; and 1 more (glimt --check-config)"));
        assert_eq!(
            super::Notice::told_at_start([None, None, None], None, &[]).text(),
            None
        );
    }

    /// Errors are shown as errors, also under a later ordinary notice, and a file name holding ": "
    /// does not split a heading.
    #[test]
    fn errors_are_told_from_ordinary_notices() {
        let is_error = |notice: &super::Notice| notice.messages().iter().any(|m| m.is_error());
        let headings = |notice: &super::Notice| {
            (notice.messages().iter())
                .map(|m| (m.heading.clone(), m.detail.clone()))
                .collect::<Vec<_>>()
        };
        let mut notice = super::Notice::default();
        notice.give("Saved a.jpg: done".into());
        assert!(!is_error(&notice));
        assert_eq!(headings(&notice), [("Saved a.jpg: done".into(), "".into())]);
        let refused = "\"Trip: Paris.jpg\": a vfat file system allows none of : ? *";
        notice.give_error(refused);
        assert!(is_error(&notice));
        assert_eq!(headings(&notice), [(refused.into(), "".into())]);
        notice.give_error(super::Failure::because(
            "Could not open Trip: Paris".into(),
            "No such file".into(),
        ));
        let open = ("Could not open Trip: Paris".into(), "No such file".into());
        assert_eq!(headings(&notice), [open]);
        assert_eq!(
            notice.text(),
            Some("Could not open Trip: Paris\nNo such file")
        );
        notice.clear();
        notice.keep_until_drawn("Could not save b.jpg: Permission denied".into());
        notice.keep_until_drawn("Could not save marks: Read-only file system".into());
        notice.give("Copied 3 files".into());
        assert!(is_error(&notice));
        let text = notice.text().unwrap_or_default();
        assert_eq!(
            text,
            "Copied 3 files\nCould not save b.jpg: Permission denied\nCould not save marks: \
             Read-only file system"
        );
        assert_eq!(notice.messages().len(), 3);
        assert!(notice.messages()[1..].iter().all(|m| m.is_error()));
    }
}
