//! Spellcheck in the text boxes (i18n spec §8.5, D12): the [`Speller`] service and the marks
//! of one text box ([`Marks`]).
//!
//! `flaxative-ui` defines [`Speller`], `apps/flaxative` implements it over `flaxative-spell` and
//! the dictionary store and injects it (`app::Services::speller`), and the UI calls it only
//! through `iced::Task::perform`: the third sanctioned I/O path of this crate (`CLAUDE.md`).
//! Parsing a dictionary takes hundreds of milliseconds and a suggestion up to a second (i18n
//! Task 29's measurements), so neither ever runs in `view` or `update`: a [`Speller`] answers
//! with futures, and an implementation does its work on a thread of its own (the blocking
//! pool), never while the future is polled on the executor. Without one ([`NoSpeller`], or
//! none injected) nothing is marked.
//!
//! The draft's text is view state, so the marks are too: each text box's
//! [`Mirror`](crate::widgets::composer::Mirror) keeps a [`Marks`]. An edit bumps its revision
//! and moves the marks after the change with the text; 300 ms ([`DEBOUNCE`]) after the last
//! edit the shell sends the text with that revision ([`Marks::poll`]); an answer for an older
//! revision is dropped ([`Marks::answer`]). The word under the cursor is not marked while it is
//! typed ([`Marks::shown`]). `widgets::squiggles` draws them.

use std::ops::Range;
use std::time::{Duration, Instant};

use iced::futures::future::BoxFuture;

/// How long after the last edit a text is checked (spec §8.5).
pub const DEBOUNCE: Duration = Duration::from_millis(300);

/// What a text is checked with: the account's spellcheck preferences
/// (`flaxative_core::selectors::spellcheck`), as the implementation needs them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpellLanguages {
    /// The dictionaries picked by hand (language tags), in order.
    pub languages: Vec<String>,
    /// "Detect while typing": the implementation detects the text's language among those it
    /// has a dictionary for.
    pub auto_detect: bool,
    /// The personal dictionary: words accepted in every language.
    pub personal: Vec<String>,
}

impl SpellLanguages {
    /// The languages of `prefs`; `None` when spellcheck is off.
    #[must_use]
    pub fn of(prefs: &fluxer_proto::prefs::SpellcheckPrefs) -> Option<Self> {
        prefs.enabled.then(|| Self {
            languages: prefs.languages.clone(),
            auto_detect: prefs.auto_detect,
            personal: prefs.personal_dictionary.clone(),
        })
    }
}

/// Where a language's dictionary stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DictionaryState {
    /// Shipped with the client (English).
    Bundled,
    /// Found on the system (Linux's `hunspell` and `myspell` directories).
    Installed,
    /// Downloaded and verified, in the cache.
    Ready,
    /// Being downloaded: the percentage done.
    Downloading(u8),
    /// The download failed; asking again ([`Speller::ensure`]) retries.
    Failed,
    /// Not here and not being fetched.
    Absent,
}

/// A language's dictionary and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryStatus {
    /// The language tag (`en-US`, `fr`).
    pub tag: String,
    pub state: DictionaryState,
}

/// The spellchecker, as the UI sees it. Every method returns at once: the work happens in the
/// futures, off the UI thread, and the UI runs them through `iced::Task::perform`. No word or
/// text given to it ever leaves the machine.
pub trait Speller: Send + Sync {
    /// The misspelled words of `text`, as byte ranges into it, in order.
    fn check(
        &self,
        text: String,
        languages: SpellLanguages,
    ) -> BoxFuture<'static, Vec<Range<usize>>>;
    /// Corrections for `word`, best first, at most 12.
    fn suggest(&self, word: String, languages: SpellLanguages) -> BoxFuture<'static, Vec<String>>;
    /// Every language's dictionary and where it stands.
    fn status(&self) -> Vec<DictionaryStatus>;
    /// Starts fetching `tag`'s dictionary if it is not here yet.
    fn ensure(&self, tag: String);
}

/// The speller without dictionaries: finds nothing, suggests nothing. What the UI tests run
/// with.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSpeller;

impl Speller for NoSpeller {
    fn check(
        &self,
        _text: String,
        _languages: SpellLanguages,
    ) -> BoxFuture<'static, Vec<Range<usize>>> {
        Box::pin(async { Vec::new() })
    }

    fn suggest(
        &self,
        _word: String,
        _languages: SpellLanguages,
    ) -> BoxFuture<'static, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn status(&self) -> Vec<DictionaryStatus> {
        Vec::new()
    }

    fn ensure(&self, _tag: String) {}
}

/// What a text box's marks want next ([`Marks::poll`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    /// Check the text now, for this revision.
    Check(u64),
    /// Ask again after this long (the debounce runs).
    Wait(Duration),
    /// Nothing to do.
    Idle,
}

/// The misspelled words of one text box, and when to check it again. Its `Debug` shows
/// counts, never the text.
#[derive(Clone, Default)]
pub struct Marks {
    /// Bumped by every change of the text.
    revision: u64,
    /// The revision the last edit time was read for, and that time: the shell reads the clock
    /// right after the message that edited ([`Self::poll`]).
    stamped: Option<(u64, Instant)>,
    /// The revision last sent for checking.
    asked: Option<u64>,
    /// A wake-up ([`Poll::Wait`]) is out.
    waiting: bool,
    /// The misspelled words, byte ranges into the text as it is now.
    ranges: Vec<Range<usize>>,
    /// The last change was typing: the word under the cursor is not shown.
    typing: bool,
}

impl std::fmt::Debug for Marks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Marks(revision {}, {} ranges, asked {:?}, waiting {})",
            self.revision,
            self.ranges.len(),
            self.asked,
            self.waiting
        )
    }
}

impl Marks {
    /// The text changed from `before` to `after` by typing or an edit of the box: a new
    /// revision; the marks before the change stay, those after it move with the text and those
    /// it touched go.
    pub fn edited(&mut self, before: &str, after: &str) {
        self.changed(before, after);
        self.typing = true;
    }

    /// The text was replaced from outside the box (the store's change: a pick, a send): as
    /// [`Self::edited`], but nothing is being typed.
    pub fn replaced(&mut self, before: &str, after: &str) {
        self.changed(before, after);
        self.typing = false;
    }

    fn changed(&mut self, before: &str, after: &str) {
        if before == after {
            return;
        }
        self.revision += 1;
        let prefix = before
            .bytes()
            .zip(after.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let room = before.len().min(after.len()) - prefix;
        let suffix = before
            .bytes()
            .rev()
            .zip(after.bytes().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        let (old_end, new_end) = (before.len() - suffix, after.len() - suffix);
        self.ranges.retain_mut(|range| {
            if range.end <= prefix {
                true
            } else if range.start >= old_end {
                *range = range.start - old_end + new_end..range.end - old_end + new_end;
                // A move that lands off a character boundary would be a bug; drop the mark.
                after.is_char_boundary(range.start) && after.is_char_boundary(range.end)
            } else {
                false
            }
        });
    }

    /// The cursor moved without a change of the text: the word it left is no longer being
    /// typed.
    pub fn moved(&mut self) {
        self.typing = false;
    }

    /// What to do at `now`: check the text once [`DEBOUNCE`] has passed since its last change,
    /// else wait for the rest of it (once: a wake-up already out is not doubled). A text never
    /// checked is checked at once.
    pub fn poll(&mut self, now: Instant) -> Poll {
        if self.asked == Some(self.revision) {
            return Poll::Idle;
        }
        let edited = match self.stamped {
            Some((revision, at)) if revision == self.revision => at,
            _ if self.revision == 0 => now.checked_sub(DEBOUNCE).unwrap_or(now),
            _ => {
                self.stamped = Some((self.revision, now));
                now
            }
        };
        let due = edited + DEBOUNCE;
        if now >= due {
            self.asked = Some(self.revision);
            self.waiting = false;
            Poll::Check(self.revision)
        } else if self.waiting {
            Poll::Idle
        } else {
            self.waiting = true;
            Poll::Wait(due - now)
        }
    }

    /// The wake-up of a [`Poll::Wait`] arrived.
    pub fn woke(&mut self) {
        self.waiting = false;
    }

    /// The answer for `revision`: the misspelled words of `text` (the box's text now). Dropped
    /// unless it is for the text as it is now; ranges off the text or off its character
    /// boundaries are left out. Returns whether it was taken.
    pub fn answer(&mut self, revision: u64, ranges: Vec<Range<usize>>, text: &str) -> bool {
        if revision != self.revision {
            return false;
        }
        self.ranges = ranges
            .into_iter()
            .filter(|range| {
                range.start < range.end
                    && range.end <= text.len()
                    && text.is_char_boundary(range.start)
                    && text.is_char_boundary(range.end)
            })
            .collect();
        true
    }

    /// Spellcheck is off: no marks, an answer on its way is dropped, and the text is checked
    /// again when it is back on.
    pub fn clear(&mut self) {
        if self.ranges.is_empty() && self.asked.is_none() && !self.waiting {
            return;
        }
        self.ranges.clear();
        self.asked = None;
        self.stamped = None;
        self.waiting = false;
        self.revision += 1;
    }

    /// `word` went into the personal dictionary (or out of it): its marks in `text` (the
    /// box's text now) go, an answer on its way is dropped, and the text is checked again with
    /// the new dictionary once the debounce has passed (the text box's menu, i18n spec §8.6).
    pub fn recheck(&mut self, word: Option<&str>, text: &str) {
        if let Some(word) = word {
            self.ranges
                .retain(|range| text.get(range.clone()).is_none_or(|marked| marked != word));
        }
        self.revision += 1;
        self.stamped = None;
        self.waiting = false;
    }

    /// The text's revision.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Every misspelled word, as byte ranges into the text.
    #[must_use]
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    /// The words to underline with the cursor at byte `cursor`: all of them, but the one under
    /// the cursor while it is being typed.
    #[must_use]
    pub fn shown(&self, cursor: usize) -> Vec<Range<usize>> {
        self.ranges
            .iter()
            .filter(|range| !(self.typing && range.start <= cursor && cursor <= range.end))
            .cloned()
            .collect()
    }
}
