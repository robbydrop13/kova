//! The chat's input box: what may be typed into the pane's PTY, and when.
//!
//! The text goes to Claude Code as typed text then Enter, only once its turn
//! is over: never into a permission prompt or a question, never mid-turn. A
//! message sent meanwhile waits in the box's queue (shown, editable,
//! cancellable) and the queue leaves in order, one message per turn. A draft
//! left in the terminal's prompt goes along with the message.
//!
//! The text is the user's, typed in Kova's own box, but it lands in a
//! terminal: every control character is removed (an ESC would start a
//! sequence, a ^U would erase the line), and it is pasted, bracketed when
//! the app asked for it, so a newline inside is part of the message, not an
//! Enter. Enter goes on its own, a moment later: Claude Code takes a pasted
//! newline as part of the message (the same reason `ask::deliver_late` waits).

/// Longest message accepted: a 20 min dictation (`voice::MAX_AUDIO_MS`) is
/// 13 to 20 KB of text.
pub const TEXT_MAX: usize = 32 * 1024;
/// Between the pasted text and its Enter.
pub const ENTER_DELAY_MS: u64 = 300;
/// An Enter not written this long after it was due is dropped: the chat was
/// out of sight meanwhile, or the pasted text never showed in the prompt.
/// Until then the Enter waits for the text to show: a loaded machine (Kova
/// just launched, sixty sessions resuming) draws a paste seconds late, and
/// the Enter held at 300 ms left the message in the terminal (14/11/2026).
pub const ENTER_STALE_MS: u64 = 8_000;

/// What Claude Code's input line shows, read off the pane's screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Composer {
    Empty,
    /// Something sits in it: the user's own draft, or a collapsed paste.
    Typed,
    /// No `❯` line on screen: a dialog, a menu, a shell.
    Unreadable,
}

/// The composer starts with this character (KovaLink's `COMPOSER_PREFIX`).
const COMPOSER_PREFIX: char = '❯';
/// Lines under the `❯` that still belong to the input: a multi-line paste
/// shows as `[Pasted text #3 +11 lines]` below it.
const COMPOSER_TAIL_LINES: usize = 6;
const PASTED_PREFIX: &str = "[Pasted text";
/// Claude Code's hint in an empty composer at the start of a session.
const PLACEHOLDER_PREFIX: &str = "Try \"";

/// The composer's state on `visible` (the pane's screen as text), on
/// KovaLink's rule (`keygate.ts`, `composerIsEmpty`): the last line that
/// starts with `❯`, empty after it, no collapsed paste below. One more rule
/// than KovaLink's: the `❯` must sit in the first column. A menu or a
/// dialog (a permission prompt's `❯ 1. Yes`, the trust dialog's
/// `❯ No, exit`) indents its marker, and is no composer to type into.
///
/// `ghost`: the screen says all the text of the input is greyed
/// (`TerminalState::prompt`): Claude Code's suggested next message, which
/// reads as a draft in plain text. Nobody typed it: the composer is empty.
pub fn composer(visible: &str, ghost: bool) -> Composer {
    let lines: Vec<&str> = visible.lines().collect();
    let Some(i) = lines.iter().rposition(|l| l.trim_start().starts_with(COMPOSER_PREFIX)) else {
        return Composer::Unreadable;
    };
    let line = lines[i];
    if !line.starts_with(COMPOSER_PREFIX) {
        return Composer::Unreadable;
    }
    let after = line[COMPOSER_PREFIX.len_utf8()..]
        .trim_end_matches(|c: char| c.is_whitespace() || ('\u{2500}'..='\u{257f}').contains(&c))
        .trim();
    // An AskUserQuestion's marker sits in the first column too: `❯ 1. Red`.
    // A draft that starts with `1. ` reads the same, but the composer has
    // its top rule right above it and a menu's first option never does.
    let digits = after.bytes().take_while(u8::is_ascii_digit).count();
    let framed = i > 0 && lines[i - 1].trim_start().starts_with('\u{2500}');
    if digits > 0 && after[digits..].starts_with(". ") && !framed {
        return Composer::Unreadable;
    }
    if ghost {
        return Composer::Empty;
    }
    if !after.is_empty() && !after.starts_with(PLACEHOLDER_PREFIX) {
        return Composer::Typed;
    }
    let tail = &lines[i + 1..lines.len().min(i + COMPOSER_TAIL_LINES)];
    let pasted = tail.iter().any(|l| l.contains(PASTED_PREFIX));
    // A draft that starts with a new line: text under the `❯`, above the
    // composer's bottom rule.
    let below = tail.iter().position(|l| l.trim_start().starts_with('\u{2500}')).is_some_and(|end| tail[..end].iter().any(|l| !l.trim().is_empty()));
    if pasted || below { Composer::Typed } else { Composer::Empty }
}

/// What the pane says, for the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateInput {
    pub has_session: bool,
    /// The turn's state (`banner::status`): only `Ready` takes a message.
    pub status: super::banner::Banner,
    pub composer: Composer,
}

/// Whether a message may be typed now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Send,
    /// Not now, later: the message waits in the queue.
    Wait(&'static str),
}

/// A draft in the terminal's prompt does not bounce the message: the text is
/// pasted after it and both leave together (a paste replaces Claude Code's
/// own grey prompt suggestion).
pub fn gate(input: GateInput) -> Verdict {
    use super::banner::Banner;
    if !input.has_session {
        return Verdict::Wait("part quand Claude tourne dans ce pane");
    }
    match input.status {
        Banner::Waiting => return Verdict::Wait("part une fois la question répondue"),
        Banner::Working { .. } => return Verdict::Wait("part à la fin du tour"),
        Banner::Offline => return Verdict::Wait("part quand Claude tourne dans ce pane"),
        Banner::Done { .. } => {}
    }
    match input.composer {
        Composer::Empty | Composer::Typed => Verdict::Send,
        Composer::Unreadable => Verdict::Wait("part quand l'invite de Claude revient"),
    }
}

/// The message as it may reach a terminal: CRs turned into newlines, every
/// other control character (C0 but tab and newline, DEL, C1) dropped,
/// trimmed. An error says why nothing is sent.
pub fn sanitize(raw: &str) -> Result<String, &'static str> {
    let text: String = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !(c.is_control()))
        .collect();
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Nothing to send");
    }
    if text.len() > TEXT_MAX {
        return Err("Too long: 32 KB at most");
    }
    Ok(text)
}

/// Whether `path` is a file Kova wrote for a pasted image
/// (`appkit_input::pasted_image_path`): `/tmp/kova-paste-<ms>.png`.
pub fn is_pasted_image(path: &str) -> bool {
    path.strip_prefix("/tmp/kova-paste-")
        .and_then(|rest| rest.strip_suffix(".png"))
        .is_some_and(|ms| !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()))
}

/// The message with the images pasted in the box: their paths first, as a
/// paste in the terminal hands them to Claude Code, then the text. Only
/// files Kova wrote for a paste go along.
pub fn with_images(text: &str, images: &[String]) -> String {
    let mut parts: Vec<&str> = images.iter().map(String::as_str).filter(|p| is_pasted_image(p)).collect();
    if !text.trim().is_empty() {
        parts.push(text);
    }
    parts.join(" ")
}

/// The text to paste: as is inside a bracketed paste; on one line when the
/// app did not ask for one, since each newline would be an Enter.
pub fn typed(text: &str, bracketed: bool) -> String {
    if bracketed { text.to_string() } else { text.replace('\n', " ") }
}

/// After an Enter, the next queued message waits this long at least: the
/// turn it started has to show (hook, spinner) before the gate reads idle.
pub const SETTLE_MS: u64 = 1_500;

/// A message waiting for its turn, editable and cancellable until it leaves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub id: u64,
    pub text: String,
}

/// The box's messages: the queue, in order, and the one typed and waiting
/// for its Enter. Times are milliseconds on any monotonic clock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outbox {
    queue: Vec<Pending>,
    next_id: u64,
    enter_due: Option<u64>,
    /// When the last Enter went: the next message waits `SETTLE_MS`.
    entered_at: Option<u64>,
    /// When the Enter `poll` last handed out was due: `not_shown` waits from it.
    last_due: Option<u64>,
    /// The last Enter was not written: its text waits in the terminal's
    /// prompt and the queue holds until it is sent or cleared there.
    stuck: bool,
}

/// What the caller does now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// Paste this into the PTY; Enter follows from `poll`.
    Type(String),
    Enter,
    /// The Enter came too late and was dropped: the text waits in the
    /// terminal's prompt.
    Stale,
    /// Kept in the queue, for this reason.
    Queued(&'static str),
}

impl Outbox {
    pub fn queue(&self) -> &[Pending] {
        &self.queue
    }

    /// A typed message waits for its Enter: the tick polls every frame.
    pub fn enter_pending(&self) -> bool {
        self.enter_due.is_some()
    }

    fn busy(&self, now: u64) -> bool {
        self.stuck || self.enter_due.is_some() || self.entered_at.is_some_and(|t| now < t + SETTLE_MS)
    }

    /// The Enter of the typed text was not written (`Step::Stale`, or the
    /// screen changed under it): nothing more is typed on top of it.
    pub fn stuck(&mut self) {
        self.stuck = true;
    }

    pub fn is_stuck(&self) -> bool {
        self.stuck
    }

    /// The Enter `poll` just handed out was not written: the prompt does not
    /// show the pasted text yet. True while it is worth waiting: `poll` hands
    /// the Enter out again on the next tick. False once `ENTER_STALE_MS`
    /// passed: the queue holds, as after `Step::Stale`.
    pub fn not_shown(&mut self, now: u64) -> bool {
        match self.last_due {
            Some(due) if now.saturating_sub(due) <= ENTER_STALE_MS => {
                self.enter_due = Some(due);
                self.entered_at = None;
                true
            }
            _ => {
                self.stuck = true;
                false
            }
        }
    }

    /// The text left the terminal's prompt (sent or cleared there).
    pub fn unstick(&mut self) {
        self.stuck = false;
    }

    /// The user pressed Enter in the box with `text` (already sanitized). It
    /// goes now only when nothing waits before it: the order is kept.
    pub fn submit(&mut self, text: String, verdict: Verdict, now: u64) -> Step {
        if self.queue.is_empty() && !self.busy(now) && verdict == Verdict::Send {
            self.enter_due = Some(now + ENTER_DELAY_MS);
            return Step::Type(text);
        }
        self.next_id += 1;
        self.queue.push(Pending { id: self.next_id, text });
        Step::Queued(match verdict {
            Verdict::Wait(reason) => reason,
            Verdict::Send => "part après le message précédent",
        })
    }

    /// On the tick: the Enter of a typed message once its delay ran out, or
    /// the first queued message once the gate opens.
    pub fn poll(&mut self, verdict: Verdict, now: u64) -> Step {
        if let Some(due) = self.enter_due {
            if now < due {
                return Step::Nothing;
            }
            self.enter_due = None;
            self.entered_at = Some(now);
            self.last_due = Some(due);
            if now - due > ENTER_STALE_MS {
                self.stuck = true;
                return Step::Stale;
            }
            return Step::Enter;
        }
        if self.queue.is_empty() || self.busy(now) || verdict != Verdict::Send {
            return Step::Nothing;
        }
        self.enter_due = Some(now + ENTER_DELAY_MS);
        Step::Type(self.queue.remove(0).text)
    }

    /// A queued message rewritten; false once it left (or never was).
    pub fn edit(&mut self, id: u64, text: String) -> bool {
        match self.queue.iter_mut().find(|p| p.id == id) {
            Some(p) => {
                p.text = text;
                true
            }
            None => false,
        }
    }

    /// A queued message taken back; `None` once it left.
    pub fn cancel(&mut self, id: u64) -> Option<String> {
        let i = self.queue.iter().position(|p| p.id == id)?;
        Some(self.queue.remove(i).text)
    }
}

/// A passage selected in the chat's transcript, as the line the box gets:
/// `- `, the passage on one line (a selection over several lines or
/// paragraphs has its line breaks and runs of spaces turned into one space)
/// and ` : `, French style, for the comment typed right after it (only a
/// space when the passage already ends with `:`).
/// The same selection finished again (a click that leaves it as it was)
/// gives nothing; once the selection is gone, the same passage counts anew.
#[derive(Debug, Default)]
pub struct Quote {
    last: String,
}

impl Quote {
    /// The page's selection when the mouse was released, empty when there
    /// is none: the line to add to the box, if any.
    pub fn take(&mut self, selection: &str) -> Option<String> {
        let line = selection.split_whitespace().collect::<Vec<_>>().join(" ");
        if line == self.last {
            return None;
        }
        self.last = line;
        if self.last.is_empty() {
            return None;
        }
        let colon = if self.last.ends_with(':') { " " } else { " : " };
        Some(format!("- {}{colon}", self.last))
    }
}

/// The most card fields remembered for one pane: past it, a new one is not kept.
pub const DRAFT_FIELDS_MAX: usize = 32;

/// A card's field as typed and not sent: the card's id, the field's class
/// on the page (`ans`, `ins`, `cfield`), its text.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Field {
    pub card: String,
    pub cls: String,
    pub text: String,
}

/// What is typed in one pane's chat and not sent: the box and its cards' fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    pub fields: Vec<Field>,
}

/// What is typed in the chat and not sent, by pane. The page tells it at
/// each change and gets it back when it loads again: the page goes each
/// time the chat is out of sight (the Cockpit left for a tab, the column
/// closed, an overlay over it), and before 04/12/2026 the text went with it.
/// Kept until it is sent or emptied; in memory only, a pane's id does not
/// outlive the app.
#[derive(Debug, Default)]
pub struct Drafts {
    by: std::collections::HashMap<u32, Draft>,
}

impl Drafts {
    /// The box's text as it stands; empty forgets it.
    pub fn set_box(&mut self, pane: u32, text: &str) {
        self.by.entry(pane).or_default().text = text.to_string();
        self.tidy(pane);
    }

    /// A card field's text as it stands; empty forgets it.
    pub fn set_field(&mut self, pane: u32, card: &str, cls: &str, text: &str) {
        let draft = self.by.entry(pane).or_default();
        draft.fields.retain(|f| !(f.card == card && f.cls == cls));
        if !text.is_empty() && draft.fields.len() < DRAFT_FIELDS_MAX {
            draft.fields.push(Field { card: card.to_string(), cls: cls.to_string(), text: text.to_string() });
        }
        self.tidy(pane);
    }

    /// The card was answered or filed: its fields are no longer drafts.
    pub fn clear_card(&mut self, pane: u32, card: &str) {
        if let Some(draft) = self.by.get_mut(&pane) {
            draft.fields.retain(|f| f.card != card);
        }
        self.tidy(pane);
    }

    pub fn get(&self, pane: u32) -> Option<&Draft> {
        self.by.get(&pane)
    }

    /// Drop the drafts of the panes that are gone.
    pub fn retain(&mut self, alive: impl Fn(u32) -> bool) {
        self.by.retain(|pane, _| alive(*pane));
    }

    fn tidy(&mut self, pane: u32) {
        if self.by.get(&pane).is_some_and(|d| d.text.is_empty() && d.fields.is_empty()) {
            self.by.remove(&pane);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passage_selected_in_the_chat_is_one_dash_line_added_once() {
        // Robin, 04/12: selecting a passage of the chat puts it in the box
        // on a line of its own, `- passage : `, his comment typed after it.
        let mut quote = Quote::default();
        assert_eq!(quote.take("Noted in the README, the « human tone » rule").as_deref(), Some("- Noted in the README, the « human tone » rule : "));
        // The mouse released again on the same selection adds nothing.
        assert_eq!(quote.take("Noted in the README, the « human tone » rule"), None);
        // Several lines or paragraphs are one line.
        assert_eq!(quote.take("  first line\nsecond\tline\n\nnext paragraph \n").as_deref(), Some("- first line second line next paragraph : "));
        // No selection adds nothing, and the same passage selected anew counts.
        assert_eq!(quote.take(""), None);
        assert_eq!(quote.take(" \n "), None);
        assert_eq!(quote.take("first line second line next paragraph").as_deref(), Some("- first line second line next paragraph : "));
        // A passage that already ends with a colon does not get a second one.
        assert_eq!(quote.take("Two options:\n").as_deref(), Some("- Two options: "));
        assert_eq!(quote.take("Deux options :").as_deref(), Some("- Deux options : "));
    }

    #[test]
    fn a_draft_is_kept_per_pane_until_sent_or_emptied() {
        let mut drafts = Drafts::default();
        drafts.set_box(7, "relance les");
        drafts.set_box(7, "relance les tests");
        drafts.set_box(9, "autre chef");
        assert_eq!(drafts.get(7).map(|d| d.text.as_str()), Some("relance les tests"), "the last text typed");
        assert_eq!(drafts.get(9).map(|d| d.text.as_str()), Some("autre chef"), "each pane its own");
        assert!(drafts.get(8).is_none());
        // Sent, or erased by hand: nothing comes back.
        drafts.set_box(7, "");
        assert!(drafts.get(7).is_none());
        // A pane closed takes its draft along.
        drafts.retain(|pane| pane != 9);
        assert!(drafts.get(9).is_none());
    }

    #[test]
    fn a_card_field_is_kept_by_card_and_field_until_the_card_is_answered() {
        let mut drafts = Drafts::default();
        drafts.set_field(7, "q-1", "ans", "oui mais");
        drafts.set_field(7, "q-1", "ins", "une consigne");
        drafts.set_field(7, "q-2", "ans", "non");
        drafts.set_field(7, "q-1", "ans", "oui mais demain");
        let of = |d: &Drafts, card: &str, cls: &str| {
            d.get(7).and_then(|d| d.fields.iter().find(|f| f.card == card && f.cls == cls)).map(|f| f.text.clone())
        };
        assert_eq!(of(&drafts, "q-1", "ans").as_deref(), Some("oui mais demain"), "one text per field, the last");
        assert_eq!(of(&drafts, "q-1", "ins").as_deref(), Some("une consigne"));
        assert_eq!(drafts.get(7).map(|d| d.fields.len()), Some(3));
        // The instruction sent: the page empties the field.
        drafts.set_field(7, "q-1", "ins", "");
        assert_eq!(of(&drafts, "q-1", "ins"), None);
        drafts.clear_card(7, "q-1");
        assert_eq!(of(&drafts, "q-1", "ans"), None);
        assert_eq!(of(&drafts, "q-2", "ans").as_deref(), Some("non"), "the other card keeps its own");
        drafts.clear_card(7, "q-2");
        assert!(drafts.get(7).is_none(), "nothing typed, nothing kept");
    }

    #[test]
    fn the_fields_kept_for_a_pane_are_bounded() {
        let mut drafts = Drafts::default();
        for i in 0..DRAFT_FIELDS_MAX + 5 {
            drafts.set_field(1, &format!("q-{i}"), "ans", "x");
        }
        assert_eq!(drafts.get(1).map(|d| d.fields.len()), Some(DRAFT_FIELDS_MAX));
        // A field already kept still follows what is typed.
        drafts.set_field(1, "q-0", "ans", "xy");
        assert!(drafts.get(1).is_some_and(|d| d.fields.iter().any(|f| f.card == "q-0" && f.text == "xy")));
    }

    #[test]
    fn an_ask_user_question_menu_is_no_composer() {
        let screen = include_str!("../../tests/fixtures/prompt/ask-user-question.txt");
        assert_eq!(composer(screen, false), Composer::Unreadable);
    }

    #[test]
    fn pasted_images_go_before_the_text_as_their_paths() {
        let images = vec!["/tmp/kova-paste-1793963274831.png".to_string(), "/etc/passwd".to_string(), "/tmp/kova-paste-x.png".to_string()];
        assert_eq!(with_images("look at this", &images), "/tmp/kova-paste-1793963274831.png look at this", "only a file Kova wrote");
        assert_eq!(with_images("  ", &images[..1]), "/tmp/kova-paste-1793963274831.png", "an image alone is a message");
        assert_eq!(with_images("hi", &[]), "hi");
        assert!(!is_pasted_image("/tmp/kova-paste-1.png\n"));
        assert_eq!(sanitize(&with_images("x", &images[..1])).as_deref(), Ok("/tmp/kova-paste-1793963274831.png x"));
    }

    fn idle() -> GateInput {
        GateInput { has_session: true, status: Banner::Done { at: None }, composer: Composer::Empty }
    }

    use crate::chat::banner::Banner;

    #[test]
    fn the_composer_is_read_off_the_screen() {
        assert_eq!(composer("output\n───\n❯ \n───\n  ? for shortcuts", false), Composer::Empty);
        assert_eq!(composer("❯ fix the bug\n", false), Composer::Typed);
        assert_eq!(composer("❯ \n  [Pasted text #2 +11 lines]", false), Composer::Typed);
        assert_eq!(composer("───\n❯ \n  second line of a draft\n───\n  ? for shortcuts", false), Composer::Typed, "a draft starting with a new line");
        assert_eq!(composer("❯ │", false), Composer::Empty, "the frame's box drawing is not text");
        assert_eq!(composer("❯ \n Do you want to proceed?\n ❯ 1. Yes\n   2. No", false), Composer::Unreadable, "a menu is no composer");
        assert_eq!(composer("❯ Try \"refactor <filepath>\"", false), Composer::Empty, "the start hint is not a draft");
        assert_eq!(composer("~/src $ ", false), Composer::Unreadable);
        // A message that starts like a menu option is still a draft (13/11:
        // `1. …` typed from the chat never got its Enter).
        assert_eq!(composer("answer\n───\n❯ 1. yes 2. no\n───\n  ? for shortcuts", false), Composer::Typed, "a numbered draft");
        assert_eq!(composer("answer\n───\n❯ 1. yes\n  2. no\n───\n  ? for shortcuts", false), Composer::Typed, "a numbered draft on two lines");
        assert_eq!(composer("───\nWhich color?\n\n❯ 1. Red\n  2. Blue\n───\n  3. Chat about this", false), Composer::Unreadable, "a menu under a rule");
        // The last ❯ is the composer, not an echoed one above it.
        assert_eq!(composer("❯ earlier message\nanswer\n❯ ", false), Composer::Empty);
    }

    #[test]
    fn the_gate_sends_only_when_the_turn_is_over() {
        assert_eq!(gate(idle()), Verdict::Send);
        assert!(matches!(gate(GateInput { status: Banner::Working { since: None }, ..idle() }), Verdict::Wait(_)));
        assert!(matches!(gate(GateInput { status: Banner::Waiting, ..idle() }), Verdict::Wait(_)));
        assert!(matches!(gate(GateInput { composer: Composer::Unreadable, ..idle() }), Verdict::Wait(_)));
        assert!(matches!(gate(GateInput { has_session: false, ..idle() }), Verdict::Wait(_)), "kept until Claude is back");
        // A draft in the terminal never bounces the message: it goes with it.
        assert_eq!(gate(GateInput { composer: Composer::Typed, ..idle() }), Verdict::Send);
        assert!(matches!(gate(GateInput { status: Banner::Waiting, composer: Composer::Typed, ..idle() }), Verdict::Wait(_)));
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        assert_eq!(sanitize("  a\x1b[31mb\x15c\x07\u{9b}d\r\ne\tf  ").unwrap(), "a[31mbcd\ne\tf");
        assert!(sanitize(" \n\x1b ").is_err());
        assert!(sanitize(&"x".repeat(TEXT_MAX + 1)).is_err());
        assert_eq!(typed("a\nb", true), "a\nb");
        assert_eq!(typed("a\nb", false), "a b", "without a bracketed paste a newline would be an Enter");
    }

    #[test]
    fn a_message_is_typed_then_entered_after_the_delay() {
        let mut out = Outbox::default();
        assert_eq!(out.submit("hi".into(), Verdict::Send, 1000), Step::Type("hi".into()));
        assert_eq!(out.poll(Verdict::Send, 1000 + ENTER_DELAY_MS - 1), Step::Nothing);
        assert_eq!(out.submit("again".into(), Verdict::Send, 1100), Step::Queued("part après le message précédent"), "queued, never refused");
        assert_eq!(out.poll(Verdict::Wait("busy"), 1000 + ENTER_DELAY_MS), Step::Enter, "the Enter of a typed text always follows");
        assert_eq!(out.queue().len(), 1);
    }

    /// 14/11/2026, 22 s after Kova's launch: the paste was not drawn 300 ms
    /// later and the Enter was held for good, the message left in the
    /// terminal. The Enter now waits for the text to show.
    #[test]
    fn the_enter_waits_for_the_pasted_text_to_show() {
        let mut out = Outbox::default();
        out.submit("hi".into(), Verdict::Send, 0);
        out.submit("next".into(), Verdict::Send, 1);
        assert_eq!(out.poll(Verdict::Send, ENTER_DELAY_MS), Step::Enter);
        assert!(out.not_shown(ENTER_DELAY_MS), "not drawn yet: wait");
        assert!(out.enter_pending() && !out.is_stuck());
        assert_eq!(out.poll(Verdict::Send, 3_000), Step::Enter, "handed out again, nothing typed meanwhile");
        assert!(out.not_shown(3_000));
        assert_eq!(out.poll(Verdict::Send, 5_000), Step::Enter);
        // Written this time: the next message waits for the turn to show.
        assert_eq!(out.poll(Verdict::Send, 5_000 + SETTLE_MS - 1), Step::Nothing);
        assert_eq!(out.poll(Verdict::Send, 5_000 + SETTLE_MS), Step::Type("next".into()));
        // Never shown: after the wait the queue holds.
        let typed = 5_000 + SETTLE_MS;
        assert_eq!(out.poll(Verdict::Send, typed + ENTER_DELAY_MS + ENTER_STALE_MS), Step::Enter);
        assert!(out.not_shown(typed + ENTER_DELAY_MS + ENTER_STALE_MS));
        assert_eq!(out.poll(Verdict::Send, typed + ENTER_DELAY_MS + ENTER_STALE_MS + 1), Step::Stale);
        assert!(out.is_stuck());
        let mut out = Outbox::default();
        out.submit("hi".into(), Verdict::Send, 0);
        assert_eq!(out.poll(Verdict::Send, ENTER_DELAY_MS + ENTER_STALE_MS), Step::Enter);
        assert!(!out.not_shown(ENTER_DELAY_MS + ENTER_STALE_MS + 1), "the wait is over");
        assert!(out.is_stuck());
    }

    /// Claude Code's greyed suggestion reads as a draft in plain text; the
    /// screen's dim bit says nobody typed it.
    #[test]
    fn a_greyed_suggestion_is_an_empty_composer() {
        let screen = "answer\n───\n❯ continue with the tests\n───\n  ? for shortcuts";
        assert_eq!(composer(screen, false), Composer::Typed);
        assert_eq!(composer(screen, true), Composer::Empty);
        assert_eq!(composer("───\n❯ a long suggestion that\n  wraps\n───\n  ? for shortcuts", true), Composer::Empty, "wrapped");
        assert_eq!(composer("Which color?\n\n❯ 1. Red\n  2. Blue", true), Composer::Unreadable, "a menu stays a menu");
    }

    #[test]
    fn a_late_enter_is_dropped() {
        let mut out = Outbox::default();
        out.submit("hi".into(), Verdict::Send, 0);
        assert_eq!(out.poll(Verdict::Send, ENTER_DELAY_MS + ENTER_STALE_MS + 1), Step::Stale);
        assert_eq!(out.poll(Verdict::Send, 60_000), Step::Nothing);
    }

    #[test]
    fn nothing_is_typed_on_top_of_a_text_left_in_the_prompt() {
        let mut out = Outbox::default();
        out.submit("one".into(), Verdict::Send, 0);
        out.submit("two".into(), Verdict::Send, 1);
        assert_eq!(out.poll(Verdict::Send, ENTER_DELAY_MS + ENTER_STALE_MS + 1), Step::Stale);
        assert!(out.is_stuck());
        assert_eq!(out.poll(Verdict::Send, 60_000), Step::Nothing, "two waits while one sits in the prompt");
        // An Enter refused by the caller (a prompt came up) holds the queue too.
        out.unstick();
        assert_eq!(out.poll(Verdict::Send, 60_001), Step::Type("two".into()));
        assert_eq!(out.poll(Verdict::Send, 60_001 + ENTER_DELAY_MS), Step::Enter);
        out.stuck();
        out.submit("three".into(), Verdict::Send, 70_000);
        assert_eq!(out.poll(Verdict::Send, 90_000), Step::Nothing);
        assert_eq!(out.queue().len(), 1);
    }

    #[test]
    fn queued_messages_leave_in_order_one_turn_each() {
        let mut out = Outbox::default();
        assert_eq!(out.submit("one".into(), Verdict::Wait("busy"), 0), Step::Queued("busy"));
        assert!(matches!(out.submit("two".into(), Verdict::Wait("busy"), 1), Step::Queued(_)));
        // The gate opens while one waits: a new message still goes behind it.
        assert!(matches!(out.submit("three".into(), Verdict::Send, 2), Step::Queued(_)));
        assert_eq!(out.queue().iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
        assert_eq!(out.poll(Verdict::Wait("busy"), 10), Step::Nothing);
        assert_eq!(out.poll(Verdict::Send, 20), Step::Type("one".into()));
        assert_eq!(out.poll(Verdict::Send, 20 + ENTER_DELAY_MS), Step::Enter);
        // The turn it started has not shown yet: the next one waits.
        let entered = 20 + ENTER_DELAY_MS;
        assert_eq!(out.poll(Verdict::Send, entered + SETTLE_MS - 1), Step::Nothing);
        assert_eq!(out.poll(Verdict::Wait("busy"), entered + SETTLE_MS), Step::Nothing);
        assert_eq!(out.poll(Verdict::Send, entered + 9_000), Step::Type("two".into()));
    }

    #[test]
    fn a_queued_message_can_be_edited_or_cancelled_until_it_leaves() {
        let mut out = Outbox::default();
        out.submit("one".into(), Verdict::Wait("busy"), 0);
        out.submit("two".into(), Verdict::Wait("busy"), 0);
        let (one, two) = (out.queue()[0].id, out.queue()[1].id);
        assert!(out.edit(two, "two, better".into()));
        assert_eq!(out.cancel(one).as_deref(), Some("one"));
        assert_eq!(out.cancel(one), None, "already gone");
        assert_eq!(out.poll(Verdict::Send, 5), Step::Type("two, better".into()));
        assert!(!out.edit(two, "too late".into()), "it left");
        assert_eq!(out.cancel(two), None);
        assert!(out.queue().is_empty());
    }
}
