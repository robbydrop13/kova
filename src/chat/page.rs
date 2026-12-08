//! The chat's page: one HTML document loaded once per pane, then updated by
//! messages (`kova.update(…)`) carrying only what changed.
//!
//! Every text from the transcript is escaped here, in Rust: what an agent
//! writes (or a web page it fetched) is data. Markdown goes through
//! pulldown-cmark with raw HTML shown as text, links kept only when http(s)
//! or mailto, images never loaded. The page's content security policy runs
//! only the script carrying this load's nonce, so markup that slipped
//! through still could not run anything; the script uses no inline handler.
//!
//! The layout follows KovaLink's readability rules
//! (`link/docs/13-chat-lisibilite.md`): the turn's state above the box, the
//! assistant's text full width without a bubble, the user's message in a
//! quiet bubble on the right, tool calls as compact one-line rows grouped
//! and folded past five, the last exchanges first, nothing folding by
//! itself.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::conversation::{BlockKind, Conversation, Item, Tool};
use crate::links::{self, linkify};

/// How many exchanges (a user message and what follows it) the page opens
/// on; `Show earlier` adds as many again.
pub const EXCHANGES_STEP: usize = 20;
/// A run of tool calls up to this length stays unfolded (rule 9).
pub const GROUP_FOLD_OVER: usize = 5;
/// The script message handler the page posts to.
pub const HANDLER: &str = "kovaChat";

/// One block of the thread as the page shows it, keyed by a stable id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub html: String,
}

impl Entry {
    /// The hash the page compares to keep a node it already has.
    pub fn hash(&self) -> u64 {
        fnv(&self.html)
    }
}

/// The design system's colours, as CSS values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub bg: String,
    pub bg2: String,
    pub t1: String,
    pub t2: String,
    pub t3: String,
    pub b2: String,
    pub b3: String,
    pub accent: String,
    pub working: String,
    pub awaiting: String,
    pub error: String,
    pub ok: String,
}

pub use crate::links::escape;

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Markdown as an HTML fragment: raw HTML as text, a link only to http(s),
/// mailto or a local `.md` / `.html` file, no image source. A URL or such a
/// path in the text is a link too, but not inside code. A ticket or pull
/// request id the text does not tell gets its title from the cache, drawn
/// greyed after its first mention (`refs::untold`): the text is not changed.
pub fn markdown(source: &str) -> String {
    markdown_using(source, &crate::refs::lookup)
}

/// `markdown` with the ids' cache given.
pub fn markdown_using(source: &str, lookup: &dyn Fn(&str) -> Option<crate::refs::Ref>) -> String {
    use pulldown_cmark::{html, CowStr, Event, Options, Parser, Tag, TagEnd, TextMergeStream};
    // The ids of the whole message still waiting for their title.
    let pending = std::cell::RefCell::new(crate::refs::untold(source, lookup));
    // What a link reads as, while inside it: `[CLA-1](url)` gets its title too.
    let mut link_text = String::new();
    let titles_of = |text: &str| -> String {
        crate::refs::mentions(text).iter().map(|m| links::title_after(&m.key, lookup, &pending)).collect()
    };
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    // Inside a link to another scheme: its text stays, the link goes.
    let mut unsafe_link = false;
    // Inside a link to a file: closed by hand, as it was opened.
    let mut path_link = false;
    let mut in_link = 0usize;
    let mut in_code = false;
    // A heading is a title: its ids stay text.
    let mut in_heading = false;
    let parser = TextMergeStream::new(Parser::new_ext(source, options)).map(|event| match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        Event::Text(text) if in_link == 0 && !in_code && in_heading => Event::InlineHtml(CowStr::from(linkify(&text))),
        Event::Text(text) if in_link == 0 && !in_code => {
            Event::InlineHtml(CowStr::from(links::linkify_refs_pending(&text, &links::on_disk, lookup, &pending)))
        }
        Event::Text(text) if in_link > 0 && !in_code => {
            link_text.push_str(&text);
            Event::Text(text)
        }
        Event::Start(Tag::Heading { level, id, classes, attrs }) => {
            in_heading = true;
            Event::Start(Tag::Heading { level, id, classes, attrs })
        }
        Event::End(TagEnd::Heading(level)) => {
            in_heading = false;
            Event::End(TagEnd::Heading(level))
        }
        Event::Start(Tag::CodeBlock(kind)) => {
            in_code = true;
            Event::Start(Tag::CodeBlock(kind))
        }
        Event::End(TagEnd::CodeBlock) => {
            in_code = false;
            Event::End(TagEnd::CodeBlock)
        }
        Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
            let dest = dest_url.trim();
            let lower = dest.to_ascii_lowercase();
            if links::is_panel_path(dest) || links::is_file_path(dest, &links::on_disk) {
                path_link = true;
                in_link += 1;
                return Event::InlineHtml(CowStr::from(links::anchor(dest, links::Kind::Path)));
            }
            if !(links::is_web(dest) || lower.starts_with("mailto:")) {
                unsafe_link = true;
                in_link += 1;
                return Event::Text("".into());
            }
            in_link += 1;
            Event::Start(Tag::Link { link_type, dest_url, title, id })
        }
        Event::End(TagEnd::Link) if unsafe_link => {
            unsafe_link = false;
            in_link = in_link.saturating_sub(1);
            link_text.clear();
            Event::Text("".into())
        }
        Event::End(TagEnd::Link) if path_link => {
            path_link = false;
            in_link = in_link.saturating_sub(1);
            link_text.clear();
            Event::InlineHtml("</a>".into())
        }
        Event::End(TagEnd::Link) => {
            in_link = in_link.saturating_sub(1);
            let titles = titles_of(&std::mem::take(&mut link_text));
            Event::InlineHtml(CowStr::from(format!("</a>{titles}")))
        }
        // A code span that is, whole, the path of a file the panel shows.
        Event::Code(code) if in_link == 0 && links::is_file_path(code.trim(), &links::on_disk) => {
            let path = code.trim();
            Event::InlineHtml(CowStr::from(format!("<code>{}{}</a></code>", links::anchor(path, links::Kind::Path), escape(path))))
        }
        Event::Start(Tag::Image { link_type, title, id, .. }) => {
            Event::Start(Tag::Image { link_type, dest_url: "".into(), title, id })
        }
        other => other,
    });
    let mut out = String::new();
    html::push_html(&mut out, parser);
    // A table too wide for the column scrolls inside its own block (`.tw`),
    // never the thread. (Only the renderer writes these tags: every text of
    // the source is escaped.)
    out.replace("<table>", "<div class=\"tw\"><table>").replace("</table>", "</table></div>")
}

/// The entries of the last `exchanges` exchanges, and whether earlier ones
/// exist. `working` says whether a tool call without its result is running
/// (or was stopped).
///
/// KovaLink's way: everything the transcript holds, in its order, nothing
/// hidden and nothing guessed. Every text the assistant wrote shows in
/// full, once; consecutive tool calls make one group (folded past five);
/// notes, another session's message and a finished task are one-line rows.
/// A reasoning the transcript holds the text of (Claude Code's summary,
/// what the terminal marks `· summary`) is the assistant's text too: in
/// full, where it was written, marked `Réflexion` (Robin, 16/11: it was a
/// folded row, drawn after the call it came before, and read as a missing
/// answer). While the agent works with no call running, a `Réflexion` line
/// ends the thread.
///
/// One exception, read off the transcript's structure (`superseded`): an
/// answer a Stop hook sent back for a rewrite, once rewritten, is a
/// `Version précédente` row, unfolded on a click; its rewrite shows.
pub fn entries(conv: &Conversation, exchanges: usize, working: bool) -> (Vec<Entry>, bool) {
    let users: Vec<usize> = conv.items.iter().enumerate().filter(|(_, i)| matches!(i, Item::User { .. })).map(|(n, _)| n).collect();
    let start = if users.len() > exchanges { users[users.len() - exchanges] } else { 0 };
    let shown = &conv.items[start..];
    // Only the current turn's calls can be running: one from an earlier turn
    // that never got its result was stopped.
    let last_user = shown.iter().rposition(|i| matches!(i, Item::User { .. }));
    let (drafts, absorbed) = superseded(shown);
    let mut out = Vec::new();
    let mut tools: Vec<&Tool> = Vec::new();
    let flush = |tools: &mut Vec<&Tool>, out: &mut Vec<Entry>, current: bool| {
        if !tools.is_empty() {
            out.push(tool_group(tools, working && current, out.len()));
            tools.clear();
        }
    };
    for (n, item) in shown.iter().enumerate() {
        let current = last_user.is_none_or(|u| n > u);
        let Item::Assistant { id, blocks, .. } = item else {
            flush(&mut tools, &mut out, current);
            // The hook's line is inside its draft's `Version précédente` row.
            if absorbed.contains(&n) {
                continue;
            }
            out.push(match item {
                Item::User { id, text, .. } => Entry {
                    id: format!("u:{id}"),
                    html: format!(r#"<div class="user"><div class="bubble">{}</div></div>"#, linkify(text)),
                },
                Item::Note { id, text, .. } => Entry { id: format!("n:{id}"), html: format!(r#"<div class="note">{}</div>"#, escape(text)) },
                Item::Behind { id, label, text } => fold_entry(&format!("b:{id}"), label, text),
                Item::Assistant { .. } => unreachable!(),
            });
            continue;
        };
        for (k, block) in blocks.iter().enumerate() {
            if let BlockKind::Tool(t) = &block.kind {
                tools.push(t);
                continue;
            }
            // A thinking block without its text is nothing to show.
            if matches!(&block.kind, BlockKind::Thinking(t) if t.is_empty()) {
                continue;
            }
            flush(&mut tools, &mut out, current);
            match &block.kind {
                BlockKind::Text(text) if drafts.contains_key(&(n, k)) => {
                    let why = match &shown[drafts[&(n, k)]] {
                        Item::Note { text, .. } => text.as_str(),
                        _ => "",
                    };
                    out.push(previous_entry(&format!("v:{id}:{k}"), why, text));
                }
                BlockKind::Text(text) => out.push(Entry { id: format!("t:{id}:{k}"), html: format!(r#"<div class="asst">{}</div>"#, markdown(text)) }),
                BlockKind::Image => out.push(Entry { id: format!("i:{id}:{k}"), html: r#"<div class="note">image</div>"#.to_string() }),
                BlockKind::Thinking(text) => out.push(thought_entry(&format!("k:{id}:{k}"), text)),
                BlockKind::Tool(_) => {}
            }
        }
    }
    let running = working && tools.iter().any(|t| t.result.is_none());
    flush(&mut tools, &mut out, true);
    if working && !running {
        out.push(thinking_entry());
    }
    (out, start > 0)
}

/// The answers a Stop hook sent back for a rewrite and that were rewritten:
/// (item, block) of each draft to the hook's note, and the notes shown inside
/// their draft's row.
///
/// Only what the transcript says, nothing compared or guessed:
/// - the hook asked for a rewrite (`Item::Note { rewrite: true }`, the hook's
///   own wording matched by `[chat] rewrite_markers`): any other Stop hook
///   feedback (a card to post, an instruction to apply) leaves both answers;
/// - the draft is the text that ended the assistant's answer right before
///   the hook's line;
/// - the assistant wrote a text again after it, with nothing but its own
///   calls and reasoning in between. Until then, or when a message (the
///   user's, another session's) came first, the draft stays shown in full.
fn superseded(shown: &[Item]) -> (HashMap<(usize, usize), usize>, HashSet<usize>) {
    let mut drafts = HashMap::new();
    let mut absorbed = HashSet::new();
    for (h, item) in shown.iter().enumerate() {
        if !matches!(item, Item::Note { rewrite: true, .. }) {
            continue;
        }
        let Some(Item::Assistant { blocks, .. }) = h.checked_sub(1).and_then(|p| shown.get(p)) else { continue };
        let Some(k) = blocks.iter().rposition(|b| !matches!(b.kind, BlockKind::Thinking(_))) else { continue };
        if !matches!(blocks[k].kind, BlockKind::Text(_)) {
            continue;
        }
        let rewritten = shown[h + 1..]
            .iter()
            .map_while(|i| match i {
                Item::Assistant { blocks, .. } => Some(blocks),
                _ => None,
            })
            .flatten()
            .any(|b| matches!(b.kind, BlockKind::Text(_)));
        if rewritten {
            drafts.insert((h - 1, k), h);
            absorbed.insert(h);
        }
    }
    (drafts, absorbed)
}

/// `Version précédente`: an answer its rewrite replaced, one quiet row. A
/// click unfolds why the hook sent it back and the answer as it was written.
fn previous_entry(key: &str, why: &str, text: &str) -> Entry {
    let why = if why.is_empty() { String::new() } else { format!(r#"<div class="note">{}</div>"#, escape(why)) };
    Entry {
        id: key.to_string(),
        html: format!(
            r#"<div class="tools"><div class="tool prev" data-id="{key}"><button class="trow" data-act="fold"><span class="verb">Version précédente</span></button><div class="fold">{why}<div class="asst">{body}</div></div></div></div>"#,
            key = escape(key),
            body = markdown(text),
        ),
    }
}

/// A one-line row of its own (a reasoning, another session's message, a
/// finished task): its label, its text unfolded on a click.
fn fold_entry(key: &str, label: &str, text: &str) -> Entry {
    Entry { id: key.to_string(), html: format!(r#"<div class="tools">{}</div>"#, fold_row(key, label, text)) }
}

/// A folded row: its label, its text unfolded.
fn fold_row(key: &str, label: &str, text: &str) -> String {
    let body = if text.is_empty() { String::new() } else { format!(r#"<pre class="tres">{}</pre>"#, linkify(text)) };
    format!(
        r#"<div class="tool" data-id="{key}"><button class="trow" data-act="fold"><span class="verb">{label}</span></button><div class="fold">{body}</div></div>"#,
        key = escape(key),
        label = escape(label),
    )
}

/// `Réflexion` while the model thinks, a light sweeping across it.
fn thinking_entry() -> Entry {
    Entry { id: "r:live".to_string(), html: r#"<div class="think"><span class="shimmer">Réflexion</span></div>"#.to_string() }
}

/// A reasoning with its text: the text in full, as an answer is, under a
/// quiet `Réflexion` mark (a word, not a colour alone).
fn thought_entry(key: &str, text: &str) -> Entry {
    Entry { id: key.to_string(), html: format!(r#"<div class="asst thought"><div class="mark">Réflexion</div>{}</div>"#, markdown(text)) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Stopped,
    Ok,
    Error,
}

fn state_of(tool: &Tool, working: bool) -> State {
    match &tool.result {
        Some(r) if r.is_error => State::Error,
        Some(_) => State::Ok,
        None if working => State::Running,
        None => State::Stopped,
    }
}

fn state_class(s: State) -> &'static str {
    match s {
        State::Running => "run",
        State::Stopped => "stop",
        State::Ok => "ok",
        State::Error => "err",
    }
}

fn tool_row(tool: &Tool, working: bool) -> String {
    let state = state_of(tool, working);
    let detail = tool.detail.as_deref().map(|d| format!(r#"<span class="tdet">{}</span>"#, escape(d))).unwrap_or_default();
    let result = match &tool.result {
        Some(r) if !r.text.is_empty() => {
            let cut = if r.truncated { r#"<div class="cut">cut, the full output is in the terminal</div>"# } else { "" };
            format!(r#"<pre class="tres">{}</pre>{cut}"#, escape(&r.text))
        }
        Some(_) => r#"<div class="cut">no output</div>"#.to_string(),
        None => String::new(),
    };
    format!(
        r#"<div class="tool" data-id="t:{id}"><button class="trow" data-act="fold"><span class="verb">{verb}</span><span class="target">{target}</span>{detail}<span class="st {st}"></span></button><div class="fold">{result}</div></div>"#,
        id = escape(&tool.id),
        verb = escape(&tool.verb),
        target = escape(&tool.target),
        st = state_class(state),
    )
}

fn tool_group(tools: &[&Tool], working: bool, at: usize) -> Entry {
    // A call without an id (never seen, but nothing forbids it) is keyed by
    // its place, so two of them do not share one node on the page.
    let id = if tools[0].id.is_empty() { format!("g:@{at}") } else { format!("g:{}", tools[0].id) };
    let rows: String = tools.iter().map(|t| tool_row(t, working)).collect();
    if tools.len() <= GROUP_FOLD_OVER {
        return Entry { id, html: format!(r#"<div class="tools">{rows}</div>"#) };
    }
    let states: Vec<State> = tools.iter().map(|t| state_of(t, working)).collect();
    let st = if states.contains(&State::Running) {
        State::Running
    } else if states.contains(&State::Error) {
        State::Error
    } else if states.contains(&State::Stopped) {
        State::Stopped
    } else {
        State::Ok
    };
    let last = tools[tools.len() - 1];
    Entry {
        html: format!(
            r#"<div class="tools group" data-id="{gid}"><button class="trow ghead" data-act="fold"><span class="verb">{n} actions</span><span class="target">{verb} {target}</span><span class="st {st}"></span></button><div class="fold">{rows}</div></div>"#,
            gid = escape(&id),
            n = tools.len(),
            verb = escape(&last.verb),
            target = escape(&last.target),
            st = state_class(st),
        ),
        id,
    }
}

/// A permission card's HTML: its message, its detail, its field, its
/// buttons. An ask's card is the Cockpit's (`cards::ask_card_html`).
pub fn card_html(card: &super::cards::Card) -> String {
    use super::cards::Act;
    let detail = card.detail.as_deref().map(|d| format!(r#"<pre class="cdet">{}</pre>"#, escape(d))).unwrap_or_default();
    let field = if card.input { r#"<textarea autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" class="cfield" rows="1" placeholder="Answer"></textarea>"# } else { "" };
    let buttons: String = card
        .buttons
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let (act, extra) = match &b.act {
                Act::Answer { action } => ("answer", format!(r#" data-action="{}""#, escape(action))),
                Act::Open => ("open", String::new()),
                Act::Permission { choice } => (
                    "permission",
                    format!(r#" data-choice="{}""#, serde_json::to_value(choice).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()),
                ),
            };
            let class = if i == 0 { "cbtn primary" } else { "cbtn" };
            let needs = if b.needs_text { r#" data-needs-text="1""# } else { "" };
            format!(r#"<button class="{class}" data-act="{act}"{extra}{needs}>{}</button>"#, escape(&b.label))
        })
        .collect();
    let hint = card.hint.as_deref().map(|h| format!(r#"<div class="chint">{}</div>"#, escape(h))).unwrap_or_default();
    let kind = serde_json::to_value(&card.kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    format!(
        r#"<div class="pcard {kind}" data-id="{id}"><div class="cfrom">{from}</div><div class="cmsg">{msg}</div>{detail}{field}<div class="cbtns">{buttons}</div>{hint}</div>"#,
        id = escape(&card.id),
        from = escape(&card.from),
        msg = escape(&card.message),
    )
}

/// What one update tells the page.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Update {
    pub banner: Option<BannerWire>,
    pub working: bool,
    /// Every entry in order; `html` only for those the page does not hold.
    pub entries: Option<Vec<WireEntry>>,
    pub more: bool,
    pub cards: Option<Vec<WireEntry>>,
    /// The messages waiting in the queue, in order, when it changed.
    pub queued: Option<Vec<Queued>>,
    /// A one-off line under the box.
    pub note: Option<String>,
    /// Text to put back in the box (a message that was not sent, or what
    /// was typed before the page went).
    pub restore: Option<String>,
    /// What was typed in the cards' fields before the page went, to put back.
    pub fields: Option<Vec<super::input::Field>>,
    /// Images just pasted: their chips in the box.
    pub attach: Option<Vec<Attach>>,
    /// The voice typing pill, when it changed.
    pub voice: Option<crate::voice::Pill>,
    /// Dictated text to insert at the cursor.
    pub dictated: Option<Dictated>,
    /// The page was just loaded: place the view on the last exchange.
    pub first: bool,
    /// Give the box the keyboard.
    pub focus: bool,
    /// A passage of the transcript was just quoted in the box (`restore`):
    /// the box takes the keyboard, its cursor at the end, for the comment.
    pub quoted: bool,
}

/// The banner as the page shows it: its state (a class) and its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BannerWire {
    pub state: &'static str,
    pub text: String,
    /// A menu that takes text waits: the box answers it at once.
    pub answers: bool,
}

/// A dictation's clean text, and whether the box sends right after
/// (`[chat] voice_auto_send`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Dictated {
    pub text: String,
    pub send: bool,
}

/// A pasted image as the box shows it: its file, and a `data:` URL of it
/// when it is small enough to show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Attach {
    pub path: String,
    pub src: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Queued {
    pub id: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WireEntry {
    pub id: String,
    pub h: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
}

/// The entries as the page receives them: the html only of those not in
/// `sent` (id -> hash already on the page), which is updated.
pub fn wire(entries: &[Entry], sent: &mut std::collections::HashMap<String, u64>) -> Vec<WireEntry> {
    let mut out = Vec::with_capacity(entries.len());
    let mut kept = std::collections::HashMap::with_capacity(entries.len());
    for e in entries {
        let h = e.hash();
        let known = sent.get(&e.id) == Some(&h);
        out.push(WireEntry { id: e.id.clone(), h: format!("{h:016x}"), html: (!known).then(|| e.html.clone()) });
        kept.insert(e.id.clone(), h);
    }
    *sent = kept;
    out
}

/// The JavaScript call that applies `update` (a JSON literal is valid JavaScript).
pub fn update_script(update: &Update) -> String {
    format!("window.kova && window.kova.update({})", serde_json::to_string(update).unwrap_or_else(|_| "{}".into()))
}

/// The user's own messages: a very light blue bubble (a subtle blue in
/// dark), so they stand apart from the assistant's text by more than their
/// place on the right. The text stays `--t1`. Returns (background, border).
fn user_bubble(dark: bool) -> (&'static str, &'static str) {
    if dark { ("#1C2A47", "#2C4373") } else { ("#EAF3FF", "#C8DCF8") }
}

/// The page, loaded once per pane the Cockpit's chat shows.
/// The page's colours switched in place (`theme::restyle_script`): the same
/// variables as the `:root` rule of `shell`.
pub fn restyle_script(t: &Theme) -> String {
    let decls = format!(
        "--bg:{};--bg2:{};--t1:{};--t2:{};--t3:{};--b2:{};--b3:{};--accent:{};--working:{};--awaiting:{};--err:{};--ok:{};--ubg:{};--ubd:{};",
        t.bg, t.bg2, t.t1, t.t2, t.t3, t.b2, t.b3, t.accent, t.working, t.awaiting, t.error, t.ok,
        user_bubble(t.dark).0, user_bubble(t.dark).1
    );
    // The ask cards keep the design system's own variables, set on `#asks`.
    let asks = serde_json::to_string(&crate::cockpit::vars(!t.dark)).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "{}var a=document.getElementById('asks');if(a)a.setAttribute('style',{asks});",
        crate::theme::restyle_script(!t.dark, &decls)
    )
}

pub fn shell(theme: &Theme, title: &str, nonce: &str) -> String {
    let t = theme;
    format!(
        r##"<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; script-src 'nonce-{nonce}'">
<title>{title}</title>
<style>
:root {{ color-scheme: {scheme}; --bg:{bg}; --bg2:{bg2}; --t1:{t1}; --t2:{t2}; --t3:{t3}; --b2:{b2}; --b3:{b3};
  --accent:{accent}; --working:{working}; --awaiting:{awaiting}; --err:{error}; --ok:{ok}; --ubg:{ubg}; --ubd:{ubd}; }}
* {{ box-sizing: border-box; }}
html, body {{ margin: 0; height: 100%; background: var(--bg); color: var(--t1);
  font: 14.5px/1.6 "Inter", -apple-system, system-ui, sans-serif; }}
body {{ display: flex; flex-direction: column; overflow-x: hidden; }}
#banner {{ display: flex; align-items: center; gap: 8px; min-height: 26px; padding: 0 2px; margin-bottom: 4px;
  font-size: 12.5px; color: var(--t2); }}
#banner #state {{ min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }}
#banner .dot {{ width: 8px; height: 8px; border-radius: 50%; background: var(--t3); flex: none; }}
#banner.working .dot {{ background: var(--working); animation: pulse 1.2s ease-in-out infinite; }}
#banner.waiting .dot {{ background: var(--awaiting); }}
#banner.waiting {{ color: var(--t1); font-weight: 600; }}
@keyframes pulse {{ 0%, 100% {{ opacity: .35; }} 50% {{ opacity: 1; }} }}
/* The thread scrolls down only, never sideways: what is too wide wraps
   (text, paths, code), or scrolls inside its own block (a table). */
#scroll {{ flex: 1; overflow-y: auto; overflow-x: hidden; padding: 16px 18px 8px; position: relative; }}
#log {{ max-width: 860px; min-width: 0; margin: 0 auto; }}
#more {{ display: none; margin: 0 auto 12px; font: inherit; font-size: 12px; color: var(--t3); background: none;
  border: 1px solid var(--b3); border-radius: 6px; padding: 3px 10px; cursor: pointer; }}
#more.on {{ display: block; }}
.user {{ display: flex; justify-content: flex-end; margin: 18px 0 10px; }}
.bubble {{ max-width: 80%; background: var(--ubg); border: 1px solid var(--ubd); border-radius: 14px; padding: 7px 12px;
  white-space: pre-wrap; overflow-wrap: anywhere; }}
.asst {{ margin: 8px 0; min-width: 0; color: var(--t1); overflow-wrap: anywhere; }}
.asst p {{ margin: .5em 0; }} .asst ul, .asst ol {{ margin: .4em 0; padding-left: 1.4em; }}
.asst h1, .asst h2, .asst h3 {{ font-size: 15px; margin: 1em 0 .4em; }}
.rt {{ color: var(--t3); }}
.asst a {{ color: var(--accent); text-decoration: none; }} .asst a:hover {{ text-decoration: underline; }}
.asst code {{ font: 12.5px/1.5 "SF Mono", Menlo, monospace; background: var(--bg2); border: 1px solid var(--b3);
  border-radius: 4px; padding: 0 4px; }}
.asst pre {{ background: var(--bg2); border: 1px solid var(--b3); border-radius: 8px; padding: 10px 12px;
  white-space: pre-wrap; overflow-wrap: anywhere; overflow-x: hidden; }}
.asst .tw {{ max-width: 100%; overflow-x: auto; }}
.asst pre code {{ background: none; border: 0; padding: 0; }}
.asst table {{ border-collapse: collapse; font-size: 13px; }} .asst th, .asst td {{ border: 1px solid var(--b3); padding: 4px 8px; }}
.asst blockquote {{ margin: .6em 0; padding: 0 12px; border-left: 3px solid var(--b2); color: var(--t3); }}
#log > :last-child.asst.streaming::after {{ content: ""; display: inline-block; width: 7px; height: 7px; margin-left: 4px;
  border-radius: 50%; background: var(--working); animation: pulse 1.2s ease-in-out infinite; }}
.thought .mark {{ font-size: 12px; color: var(--t3); margin-bottom: -.2em; }}
.note {{ margin: 10px 0; text-align: center; font-size: 12px; color: var(--t3); }}
.tools {{ margin: 4px 0; min-width: 0; }} .tool {{ min-width: 0; }}
.trow {{ display: flex; align-items: center; gap: 8px; width: 100%; height: 26px; padding: 0 6px; margin: 0;
  font: inherit; font-size: 13px; color: var(--t2); background: none; border: 0; border-radius: 6px; cursor: pointer; text-align: left; }}
.trow:hover {{ background: var(--bg2); }}
/* A long label (another session's message, a finished task) is cut with an
   ellipsis: it never pushes the row past the column. */
.verb {{ flex: 0 1 auto; min-width: 0; max-width: 100%; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;
  color: var(--t1); font-weight: 500; }}
.target {{ flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;
  font: 12.5px "SF Mono", Menlo, monospace; color: var(--t3); }}
.tdet {{ flex: none; font-size: 12px; color: var(--t3); }}
.st {{ flex: none; width: 14px; text-align: center; font-size: 12px; }}
.st.ok::before {{ content: "✓"; color: var(--ok); }}
.st.err::before {{ content: "✕"; color: var(--err); }}
.st.stop::before {{ content: "·"; color: var(--t3); }}
.st.run::before {{ content: ""; display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: var(--working);
  animation: pulse 1.2s ease-in-out infinite; }}
.fold {{ display: none; }}
.open > .fold {{ display: block; }}
.group > .fold, .prev > .fold {{ padding-left: 14px; border-left: 1px solid var(--b3); margin-left: 9px; }}
.prev > .trow .verb {{ color: var(--t3); font-weight: 400; }}
.prev .note {{ text-align: left; margin: 6px 0 0; }}
.prev .asst {{ color: var(--t2); }}
.tres {{ margin: 2px 0 6px 6px; max-height: 320px; overflow: auto; background: var(--bg2); border: 1px solid var(--b3);
  border-radius: 6px; padding: 8px 10px; font: 12px/1.45 "SF Mono", Menlo, monospace; color: var(--t2); white-space: pre-wrap; overflow-wrap: anywhere; }}
.cut {{ margin: 0 0 6px 10px; font-size: 11.5px; color: var(--t3); }}
#asks {{ flex: none; {ask_vars} line-height: normal; font-family: Inter, "SF Pro Text", -apple-system, system-ui, sans-serif;
  -webkit-font-smoothing: antialiased; }}
{card_css}
#cards {{ max-width: 860px; width: 100%; min-width: 0; margin: 0 auto; padding: 0 18px; overflow-x: hidden; }}
#cards > .card {{ margin: 8px 0; cursor: auto; }}
#cards .pcard {{ line-height: 1.6; margin: 8px 0; padding: 10px 12px; border: 1px solid var(--b2); border-radius: 10px; background: var(--bg2); }}
.cfrom {{ font-size: 11.5px; color: var(--t3); text-transform: uppercase; letter-spacing: .04em; }}
.cmsg {{ margin: 2px 0 6px; white-space: pre-wrap; overflow-wrap: anywhere; }}
.cdet {{ margin: 4px 0 8px; padding: 6px 8px; background: var(--bg); border: 1px solid var(--b3); border-radius: 6px;
  font: 12px/1.45 "SF Mono", Menlo, monospace; white-space: pre-wrap; overflow-wrap: anywhere; max-height: 160px; overflow: auto; }}
.cfield {{ width: 100%; margin: 2px 0 8px; resize: none; font: inherit; color: var(--t1); background: var(--bg);
  border: 1px solid var(--b3); border-radius: 6px; padding: 5px 8px; }}
.cbtns {{ display: flex; flex-wrap: wrap; gap: 6px; }}
#cards .cbtn {{ font: inherit; font-size: 13px; color: var(--t1); background: var(--bg); border: 1px solid var(--b2);
  border-radius: 6px; padding: 3px 12px; cursor: pointer; }}
#cards .cbtn.primary {{ background: var(--accent); border-color: var(--accent); color: #fff; }}
#cards .cbtn:disabled {{ opacity: .5; cursor: default; }}
.chint {{ margin-top: 6px; font-size: 12px; color: var(--t3); }}
#foot {{ flex: none; max-width: 860px; width: 100%; margin: 0 auto; padding: 6px 18px 12px; }}
#pending {{ max-width: 860px; margin: 0 auto; }}
.pend {{ flex-direction: column; align-items: flex-end; margin: 10px 0; }}
.pend .bubble {{ opacity: .7; border-style: dashed; white-space: pre-wrap; }}
.pend textarea {{ width: 80%; resize: none; font: inherit; color: var(--t1); background: var(--bg2); border: 1px solid var(--accent);
  border-radius: 14px; padding: 7px 12px; outline: none; }}
.pmeta {{ display: flex; gap: 8px; align-items: center; margin-top: 3px; font-size: 12px; color: var(--t3); }}
.pmeta button {{ font: inherit; color: var(--t3); background: none; border: 0; padding: 0; cursor: pointer; }}
.pmeta button:hover {{ color: var(--t1); text-decoration: underline; }}
#inrow {{ display: flex; align-items: flex-end; gap: 6px; }}
.mic {{ flex: none; display: flex; align-items: center; justify-content: center; width: 38px; height: 38px; padding: 0;
  color: var(--t3); background: var(--bg2); border: 1px solid var(--b2); border-radius: 10px; cursor: pointer; }}
.mic:hover {{ color: var(--t1); }}
#mic.on {{ color: #fff; background: var(--err); border-color: var(--err); }}
#hist {{ display: none; }} #hist.on {{ display: flex; }}
#foot {{ position: relative; }}
#pill {{ display: none; position: absolute; left: 50%; bottom: calc(100% + 6px); transform: translateX(-50%); z-index: 5;
  height: 28px; align-items: center; gap: 8px; padding: 0 12px; border-radius: 14px; font-size: 12.5px; white-space: nowrap;
  color: #fff; background: rgba(24, 24, 27, .94); box-shadow: 0 4px 14px rgba(0, 0, 0, .25); }}
#pill.hold, #pill.free, #pill.working, #pill.error, #pill.info {{ display: flex; }}
#pill.error {{ background: var(--err); }}
#pill .bars {{ display: none; align-items: center; gap: 2px; height: 16px; }}
#pill.hold .bars, #pill.free .bars, #pill.working .bars {{ display: flex; }}
#pill .bar {{ width: 3px; height: 16px; border-radius: 2px; background: var(--ok); transform: scaleY(.15); transition: transform .18s ease-out; }}
#pill.working .bar {{ animation: wave 1s ease-in-out infinite; }}
@keyframes wave {{ 0%, 100% {{ transform: scaleY(.2); }} 50% {{ transform: scaleY(.8); }} }}
@media (prefers-reduced-motion: reduce) {{ #pill.working .bar {{ animation: none; transform: scaleY(.5); }} }}
#pill .pbtn {{ display: none; width: 20px; height: 20px; padding: 0; border: 0; border-radius: 10px; cursor: pointer;
  color: #fff; background: rgba(255, 255, 255, .16); font-size: 12px; line-height: 20px; }}
#pill.free .pbtn {{ display: block; }} #pill .pbtn.ok {{ background: var(--ok); }}
#vhist {{ display: none; position: absolute; right: 18px; bottom: calc(100% + 6px); z-index: 6; width: min(420px, 90%);
  max-height: 50vh; overflow: auto; padding: 4px; background: var(--bg2); border: 1px solid var(--b2); border-radius: 10px;
  box-shadow: 0 6px 18px rgba(0, 0, 0, .2); }}
#vhist.on {{ display: block; }}
#vhist .vtitle {{ padding: 4px 8px; font-size: 11.5px; color: var(--t3); }}
#vhist button {{ display: block; width: 100%; text-align: left; font: inherit; font-size: 13px; color: var(--t1); background: none;
  border: 0; border-radius: 6px; padding: 5px 8px; cursor: pointer; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }}
#vhist button:hover {{ background: var(--bg); }}
#box {{ flex: 1; width: 100%; min-height: 38px; max-height: 40vh; resize: none; font: inherit; color: var(--t1); background: var(--bg2);
  border: 1px solid var(--b2); border-radius: 10px; padding: 8px 12px; outline: none; }}
#box:focus {{ border-color: var(--accent); }}
#note {{ min-height: 16px; margin-top: 4px; font-size: 12px; color: var(--t3); }}
.think {{ margin: 6px 0; font-size: 13px; }} .think > .shimmer {{ padding: 0 6px; }}
.shimmer {{ color: var(--t3); background: linear-gradient(90deg, var(--t3) 35%, var(--t1) 50%, var(--t3) 65%);
  background-size: 250% 100%; -webkit-background-clip: text; background-clip: text; -webkit-text-fill-color: transparent;
  animation: shimmer 2.2s linear infinite; }}
@keyframes shimmer {{ from {{ background-position: 100% 0; }} to {{ background-position: 0 0; }} }}
@media (prefers-reduced-motion: reduce) {{ .shimmer {{ animation: none; -webkit-text-fill-color: var(--t3); }} }}
a.path {{ color: var(--accent); text-decoration: none; }} a.path:hover, .bubble a:hover, .tres a:hover {{ text-decoration: underline; }}
.bubble a, .tres a {{ color: var(--accent); text-decoration: none; }}
#chips {{ display: none; flex-wrap: wrap; gap: 6px; margin-bottom: 6px; }}
#chips.on {{ display: flex; }}
.chip {{ position: relative; display: flex; align-items: center; justify-content: center; width: 56px; height: 56px;
  border: 1px solid var(--b2); border-radius: 8px; background: var(--bg2); font-size: 11px; color: var(--t3); overflow: hidden; }}
.chip img {{ width: 100%; height: 100%; object-fit: cover; }}
.chip button {{ position: absolute; top: 2px; right: 2px; width: 16px; height: 16px; padding: 0; border: 0; border-radius: 50%;
  font-size: 11px; line-height: 16px; color: #fff; background: rgba(0,0,0,.6); cursor: pointer; }}
</style></head><body>
<div id="scroll"><div id="log"><button id="more" data-act="more">Show earlier</button></div><div id="pending"></div></div>
<div id="asks"><div id="cards"></div>{snooze_html}</div>
<div id="foot"><div id="chips"></div><div id="banner"><span class="dot"></span><span id="state">…</span></div>
<div id="pill"><span class="bars"><span class="bar"></span><span class="bar"></span><span class="bar"></span><span class="bar"></span><span class="bar"></span><span class="bar"></span><span class="bar"></span><span class="bar"></span><span class="bar"></span></span><span id="pline"></span><button class="pbtn" data-act="vcancel" title="Annuler">✕</button><button class="pbtn ok" data-act="vfinish" title="Terminer">✓</button></div>
<div id="vhist"></div>
<div id="inrow"><textarea autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" id="box" rows="1" placeholder="Message à Claude"></textarea><button id="hist" class="mic" data-act="vhist" title="Dictées récentes"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg></button><button id="mic" class="mic" title="Dictée : maintenir ⌘⇧M pour parler, toucher pour continuer"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="2" width="6" height="12" rx="3"/><path d="M5 10a7 7 0 0 0 14 0M12 17v5"/></svg></button></div><div id="note"></div></div>
<script nonce="{nonce}">
(function () {{
  // Each message carries this load's nonce: Kova drops one from another load.
  const post = (m) => {{ try {{ m.load = "{nonce}"; window.webkit.messageHandlers.{handler}.postMessage(JSON.stringify(m)); }} catch (e) {{}} }};
  const $ = (id) => document.getElementById(id);
  const log = $("log"), scroll = $("scroll"), box = $("box"), cardsEl = $("cards");
  const opened = new Set();
  let noteTimer = null;
  // What is typed and not sent is told to Kova at each change: the page goes
  // when the chat is out of sight, and the text comes back with the next one.
  const saved = new Map();
  const fieldKey = (card, cls) => card + "\n" + cls;
  function keepBox() {{ post({{ type: "draft", text: box.value }}); }}
  function keepField(t) {{
    const c = t.closest("[data-key]");
    if (c && cardsEl.contains(c)) post({{ type: "draft", card: c.dataset.key, cls: t.className, text: t.value }});
  }}
  document.addEventListener("input", (e) => {{
    const t = e.target;
    if (t === box) keepBox(); else if (t.tagName === "TEXTAREA") keepField(t);
  }});
  // A passage selected in the transcript goes to the box as a `- … : `
  // line: the page tells the selection when the mouse is released (after
  // the last click of a double or triple one), Kova answers with the line
  // (`restore`, `quoted`) and the box takes the keyboard, its cursor at
  // the end, for the comment.
  let quoteTimer = null;
  document.addEventListener("mouseup", (e) => {{
    clearTimeout(quoteTimer);
    quoteTimer = setTimeout(() => {{
      const sel = window.getSelection();
      const inLog = sel.rangeCount && !sel.isCollapsed && log.contains(sel.getRangeAt(0).commonAncestorContainer);
      post({{ type: "quote", text: inLog ? String(sel) : "" }});
    }}, e.detail > 1 ? 350 : 0);
  }});
  // Voice typing: the pill Kova drives, the clean text inserted at the
  // cursor, the last dictations to put back.
  const pill = $("pill"), bars = Array.from(pill.querySelectorAll(".bar"));
  const shape = [.45, .7, .9, 1, .8, 1, .9, .7, .45];
  let vHist = [];
  function applyVoice(v) {{
    pill.className = v.state;
    const on = v.state === "hold" || v.state === "free";
    $("mic").classList.toggle("on", on);
    $("pline").textContent = v.line;
    bars.forEach((b, i) => {{ b.style.transform = on ? "scaleY(" + Math.max(.15, shape[i] * v.level / 10) + ")" : ""; }});
    vHist = v.history;
    $("hist").classList.toggle("on", vHist.length > 0);
    if ($("vhist").classList.contains("on")) histList();
  }}
  function insertAt(text) {{
    // Never focused, its cursor is at 0: then the text goes at the end.
    const at = document.activeElement === box;
    const s = at ? box.selectionStart : box.value.length, e = at ? box.selectionEnd : s;
    const before = box.value.slice(0, s), after = box.value.slice(e);
    const lead = before && !/\s$/.test(before) ? " " : "";
    const tail = after && !/^\s/.test(after) ? " " : "";
    box.setRangeText(lead + text + tail, s, e, "end");
    box.focus(); grow(); keepBox();
  }}
  function histList() {{
    const el = $("vhist");
    el.textContent = "";
    const title = document.createElement("div");
    title.className = "vtitle"; title.textContent = "Dictées récentes";
    el.appendChild(title);
    vHist.forEach((t) => {{
      const b = document.createElement("button");
      b.textContent = t; b.title = t;
      b.addEventListener("click", () => {{ el.classList.remove("on"); insertAt(t); }});
      el.appendChild(b);
    }});
  }}
  // Hold the button to talk, tap it to keep listening: Kova tells them apart.
  const mic = $("mic");
  mic.addEventListener("pointerdown", (e) => {{ e.preventDefault(); mic.setPointerCapture(e.pointerId); post({{ type: "voice-press" }}); }});
  mic.addEventListener("pointerup", () => post({{ type: "voice-release" }}));
  mic.addEventListener("pointercancel", () => post({{ type: "voice-release" }}));
  // Images pasted into the box, sent with the next message: their paths.
  let images = [];
  function chips() {{
    const el = $("chips");
    el.replaceChildren();
    images.forEach((im, i) => {{
      const c = document.createElement("span");
      c.className = "chip"; c.title = im.path;
      if (im.src) {{ const img = document.createElement("img"); img.src = im.src; c.appendChild(img); }}
      else c.appendChild(document.createTextNode("image"));
      const x = document.createElement("button");
      x.textContent = "×"; x.dataset.act = "unchip"; x.dataset.i = String(i);
      c.appendChild(x); el.appendChild(c);
    }});
    el.classList.toggle("on", images.length > 0);
  }}
  function nodeFrom(html) {{
    const t = document.createElement("template");
    t.innerHTML = html;
    return t.content.firstElementChild;
  }}
  function reopen(node) {{
    if (node.dataset.id && opened.has(node.dataset.id)) node.classList.add("open");
    node.querySelectorAll("[data-id]").forEach((n) => {{ if (opened.has(n.dataset.id)) n.classList.add("open"); }});
  }}
  function reconcile(parent, list, anchor) {{
    const have = new Map();
    for (const n of Array.from(parent.children)) if (n.dataset.key) have.set(n.dataset.key, n);
    let missing = false, prev = anchor;
    const keep = new Set();
    for (const e of list) {{
      let n = have.get(e.id);
      // Html sent again for the same hash is a card to enable again.
      if (!n || n.dataset.h !== e.h || e.html !== undefined) {{
        if (e.html === undefined) {{ missing = true; if (!n) continue; }}
        else {{
          const fresh = nodeFrom(e.html);
          if (!fresh) continue;
          fresh.dataset.key = e.id; fresh.dataset.h = e.h;
          if (n) {{
            // A card keeps what was typed in its fields, and the one typed in.
            const olds = n.querySelectorAll("textarea"), neus = fresh.querySelectorAll("textarea");
            const a = document.activeElement;
            let focus = null;
            neus.forEach((t, i) => {{
              const o = olds[i];
              if (!o || o.className !== t.className) return;
              t.value = o.value;
              if (o === a) focus = [t, o.selectionStart, o.selectionEnd];
            }});
            n.replaceWith(fresh);
            if (focus) {{ focus[0].focus(); focus[0].setSelectionRange(focus[1], focus[2]); }}
          }}
          // What was typed in a card's field before the page went.
          if (parent === cardsEl) fresh.querySelectorAll("textarea").forEach((t) => {{
            const k = fieldKey(e.id, t.className);
            if (!saved.has(k)) return;
            if (!t.value) t.value = saved.get(k);
            saved.delete(k);
          }});
          n = fresh; reopen(n);
        }}
      }}
      keep.add(e.id);
      const next = prev ? prev.nextSibling : parent.firstChild;
      if (n !== next) parent.insertBefore(n, next);
      prev = n;
    }}
    for (const [k, n] of have) if (!keep.has(k)) n.remove();
    return missing;
  }}
  function update(m) {{
    if (m.banner) {{ $("state").textContent = m.banner.text; $("banner").className = m.banner.state; }}
    const atBottom = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 48;
    let missing = false;
    if (m.entries) {{
      missing = reconcile(log, m.entries, $("more")) || missing;
      $("more").classList.toggle("on", !!m.more);
    }}
    if (m.fields) m.fields.forEach((f) => saved.set(fieldKey(f.card, f.cls), f.text));
    if (m.cards) missing = reconcile(cardsEl, m.cards, null) || missing;
    const last = log.lastElementChild;
    log.querySelectorAll(".streaming").forEach((n) => {{ if (n !== last || !m.working) n.classList.remove("streaming"); }});
    if (last && m.working && last.classList.contains("asst")) last.classList.add("streaming");
    if (m.banner) {{
      box.placeholder = m.banner.answers ? "Ta réponse à Claude, elle part tout de suite"
        : m.banner.state === "done" ? "Message à Claude" : "Message à Claude, il partira à son tour";
    }}
    if (m.queued) pending(m.queued);
    if (m.attach) {{ images.push(...m.attach); chips(); }}
    if (m.voice) applyVoice(m.voice);
    if (m.dictated) {{ insertAt(m.dictated.text); if (m.dictated.send) send(); }}
    if (m.restore) {{ box.value = box.value && !box.value.endsWith("\n") ? box.value + "\n" + m.restore : box.value + m.restore; grow(); box.scrollTop = box.scrollHeight; keepBox(); }}
    if (m.note) {{
      $("note").textContent = m.note;
      clearTimeout(noteTimer);
      noteTimer = setTimeout(() => {{ $("note").textContent = ""; }}, 6000);
    }}
    if (m.first) {{
      const users = log.querySelectorAll(".user");
      const u = users[users.length - 1];
      if (u && log.scrollHeight - u.offsetTop > scroll.clientHeight) scroll.scrollTop = u.offsetTop - 12;
      else scroll.scrollTop = scroll.scrollHeight;
    }} else if (atBottom && (m.entries || m.cards || m.queued)) {{
      scroll.scrollTop = scroll.scrollHeight;
    }}
    if (m.focus) box.focus();
    if (m.quoted) {{ box.focus(); box.setSelectionRange(box.value.length, box.value.length); box.scrollTop = box.scrollHeight; }}
    if (missing) post({{ type: "resync" }});
  }}
  // The queue as "en attente" bubbles, editable and cancellable until they
  // leave. One being edited keeps its field.
  let editing = null;
  function pending(list) {{
    const el = $("pending");
    if (editing !== null && !list.some((p) => p.id === editing)) editing = null;
    el.querySelectorAll(".pend").forEach((n) => {{ if (Number(n.dataset.id) !== editing) n.remove(); }});
    for (const p of list) {{
      let n = el.querySelector(`.pend[data-id="${{p.id}}"]`);
      if (n) {{ el.appendChild(n); continue; }}
      n = document.createElement("div");
      n.className = "user pend"; n.dataset.id = p.id;
      const b = document.createElement("div"); b.className = "bubble"; b.textContent = p.text;
      const meta = document.createElement("div"); meta.className = "pmeta";
      meta.innerHTML = '<span>En attente</span><button data-act="pedit">Modifier</button><button data-act="pcancel">Annuler</button>';
      n.append(b, meta);
      el.appendChild(n);
    }}
  }}
  function editPending(n) {{
    const b = n.querySelector(".bubble");
    if (!b) return;
    editing = Number(n.dataset.id);
    const f = document.createElement("textarea");
    f.value = b.textContent; f.rows = Math.min(8, f.value.split("\n").length + 1);
    b.replaceWith(f);
    n.querySelector(".pmeta").innerHTML = '<button data-act="psave">Enregistrer</button><button data-act="pcancel">Annuler le message</button>';
    f.focus();
    f.addEventListener("keydown", (e) => {{
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {{ e.preventDefault(); savePending(n); }}
    }});
  }}
  function savePending(n) {{
    const f = n.querySelector("textarea");
    const id = Number(n.dataset.id);
    editing = null;
    n.remove();
    post({{ type: "edit", id, text: f ? f.value : "" }});
  }}
  function grow() {{ box.style.height = "auto"; box.style.height = Math.min(box.scrollHeight + 2, window.innerHeight * 0.4) + "px"; }}
  box.addEventListener("input", grow);
  function send() {{
    const text = box.value;
    if (!text.trim() && !images.length) return;
    const paths = images.map((im) => im.path);
    box.value = ""; grow(); images = []; chips();
    post({{ type: "send", text, images: paths }});
  }}
  box.addEventListener("keydown", (e) => {{
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {{
      e.preventDefault();
      send();
    }} else if (e.key === "Escape" && $("vhist").classList.contains("on")) {{
      $("vhist").classList.remove("on");
    }}
  }});
  // An image on the pasteboard (Cmd+V): Kova writes it to a file, the box
  // shows it, its path goes with the message.
  box.addEventListener("paste", (e) => {{
    const items = e.clipboardData ? Array.from(e.clipboardData.items) : [];
    if (items.some((i) => i.kind === "file" && i.type.startsWith("image/"))) {{
      e.preventDefault();
      post({{ type: "paste-image" }});
    }}
  }});
  // An ask card's icons, as on the Cockpit: the snooze menu, remove, done.
  {snooze_js}
  let snzKey = null;
  function snzClose() {{ $("snz").hidden = true; $("snzPick").hidden = true; snzKey = null; }}
  function hideCard(key) {{ const c = cardsEl.querySelector('.card[data-key="' + CSS.escape(key) + '"]'); if (c) c.style.display = "none"; }}
  function snzClick(e) {{
    const b = e.target.closest("button");
    if (!b || !snzKey) return;
    if (b.dataset.when === "pick") {{ $("snzPick").hidden = false; $("snzAt").focus(); return; }}
    const d = when(b.dataset.when);
    if (!d || isNaN(d) || d <= new Date()) return;
    const id = snzKey;
    snzClose(); hideCard(id);
    post({{ type: "ask", id, act: "snooze", text: iso(d) }});
  }}
  function snzOpen(b, key) {{
    snzKey = key;
    const r = b.getBoundingClientRect(), m = $("snz");
    m.hidden = false;
    m.style.top = Math.max(8, r.top - m.offsetHeight - 4) + "px";
    m.style.left = Math.max(8, Math.min(r.right - m.offsetWidth, window.innerWidth - m.offsetWidth - 8)) + "px";
    $("snzAt").value = iso(new Date(Date.now() + 3600e3)).slice(0, 16);
  }}
  // An instruction on an ask card: Enter sends it, Shift+Enter is a new line.
  cardsEl.addEventListener("keydown", (e) => {{
    const t = e.target;
    if (e.key !== "Enter" || e.shiftKey || e.isComposing || !t.classList.contains("ins")) return;
    e.preventDefault();
    if (t.readOnly || !t.value.trim()) return;
    post({{ type: "ask", id: t.closest(".card").dataset.key, act: "instruct", text: t.value }});
    t.value = ""; keepField(t);
  }});
  document.addEventListener("keydown", (e) => {{ if (e.key === "Escape" && !$("snz").hidden) snzClose(); }});
  document.addEventListener("click", (e) => {{
    if (e.target.closest("#snz")) return snzClick(e);
    if (!$("snz").hidden) snzClose();
    if (!e.target.closest("#vhist, #hist")) $("vhist").classList.remove("on");
    const a = e.target.closest("a");
    if (a) {{
      // Every link opens in Kova's side panel, never in this page.
      e.preventDefault();
      const href = a.dataset.path || a.getAttribute("href");
      if (href && href !== "#") post({{ type: "link", href }});
      return;
    }}
    const b = e.target.closest("[data-act]");
    if (!b) return;
    const act = b.dataset.act;
    if (act === "unchip") {{ images.splice(Number(b.dataset.i), 1); chips(); return; }}
    if (act === "fold") {{
      const holder = b.parentElement;
      holder.classList.toggle("open");
      if (holder.classList.contains("open")) opened.add(holder.dataset.id); else opened.delete(holder.dataset.id);
      return;
    }}
    const card = b.closest(".card, .pcard");
    if (act === "answer" && card) {{
      const field = card.querySelector("textarea.cfield, textarea.ans");
      const text = field ? field.value : "";
      if ((b.dataset.needsText || b.dataset.text) && !text.trim()) {{ if (field) field.focus(); return; }}
      card.querySelectorAll("button").forEach((x) => x.disabled = true);
      post({{ type: "answer", id: card.dataset.key, action: b.dataset.action || b.dataset.arg, text }});
    }} else if (act === "permission" && card) {{
      card.querySelectorAll("button").forEach((x) => x.disabled = true);
      post({{ type: "permission", id: card.dataset.key, choice: b.dataset.choice }});
    }} else if (act === "open" && card) {{
      post({{ type: "open", id: card.dataset.key }});
    }} else if (act === "snooze" && card) {{
      snzOpen(b, card.dataset.key);
    }} else if (act === "link" && b.dataset.arg) {{
      post({{ type: "link", href: b.dataset.arg }});
    }} else if ((act === "hide" || act === "done") && card) {{
      hideCard(card.dataset.key);
      post({{ type: "ask", id: card.dataset.key, act }});
    }} else if (act === "vcancel" || act === "vfinish") {{
      post({{ type: act === "vcancel" ? "voice-cancel" : "voice-finish" }});
    }} else if (act === "vhist") {{
      if ($("vhist").classList.toggle("on")) histList();
    }} else if (act === "pedit" || act === "psave" || act === "pcancel") {{
      const n = b.closest(".pend");
      if (!n) return;
      if (act === "pedit") editPending(n);
      else if (act === "psave") savePending(n);
      else {{ if (editing === Number(n.dataset.id)) editing = null; n.remove(); post({{ type: "cancel", id: Number(n.dataset.id) }}); }}
    }} else if (act === "more") {{
      post({{ type: act }});
    }}
  }});
  window.kova = {{ update }};
  post({{ type: "ready" }});
}})();
</script></body></html>"##,
        nonce = nonce,
        handler = HANDLER,
        ask_vars = crate::cockpit::vars(!t.dark),
        card_css = crate::cockpit::scoped_card_css("#asks"),
        snooze_html = crate::cockpit::SNOOZE_HTML,
        snooze_js = crate::cockpit::SNOOZE_JS,
        title = escape(title),
        scheme = if t.dark { "dark" } else { "light" },
        bg = t.bg,
        bg2 = t.bg2,
        t1 = t.t1,
        t2 = t.t2,
        t3 = t.t3,
        b2 = t.b2,
        b3 = t.b3,
        accent = t.accent,
        working = t.working,
        awaiting = t.awaiting,
        error = t.error,
        ok = t.ok,
        ubg = user_bubble(t.dark).0,
        ubd = user_bubble(t.dark).1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::tail::RawLine;
    use serde_json::json;

    fn conv(lines: Vec<serde_json::Value>) -> Conversation {
        let mut c = Conversation::new();
        for (i, value) in lines.into_iter().enumerate() {
            c.apply(&RawLine { offset: i as u64, value });
        }
        c
    }

    fn user(id: &str, text: &str) -> serde_json::Value {
        json!({"type": "user", "uuid": id, "message": {"content": text}})
    }

    fn tool(req: &str, i: i64, id: &str) -> serde_json::Value {
        json!({"type": "assistant", "requestId": req, "apiBlockIndex": i, "uuid": format!("{req}{i}"),
               "message": {"content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": format!("echo {id}")}}]}})
    }

    fn text(req: &str, i: i64, t: &str) -> serde_json::Value {
        json!({"type": "assistant", "requestId": req, "apiBlockIndex": i, "uuid": format!("{req}{i}"),
               "message": {"content": [{"type": "text", "text": t}]}})
    }

    fn result(id: &str, uuid: &str, err: bool) -> serde_json::Value {
        json!({"type": "user", "uuid": uuid, "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": "out", "is_error": err}]}})
    }

    fn ids(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.id.as_str()).collect()
    }

    #[test]
    fn every_text_shows_in_order_and_consecutive_calls_group() {
        let c = conv(vec![
            user("u1", "go"),
            text("r0", 0, "Let me look."),
            tool("r1", 0, "a"),
            json!({"type": "assistant", "requestId": "r2", "uuid": "r2t", "message": {"content": [{"type": "thinking", "thinking": ""}]}}),
            tool("r2", 1, "b"),
            text("r3", 0, "Done."),
            json!({"type": "attachment", "uuid": "q", "attachment": {"type": "queued_command", "commandMode": "prompt", "origin": {"kind": "peer"},
                   "prompt": "<cross-session-message from-name=\"pm\">hi</cross-session-message>"}}),
            user("u2", "<system-reminder>x</system-reminder>"),
            user("u3", "and now?"),
            json!({"type": "user", "uuid": "n", "message": {"content": "[Request interrupted by user]"}}),
        ]);
        let (e, more) = entries(&c, EXCHANGES_STEP, false);
        assert!(!more);
        assert_eq!(ids(&e), ["u:u1", "t:r0:0", "g:a", "t:r3:0", "b:q", "u:u3", "n:n"]);
        assert_eq!(e[2].html.matches(r#"class="tool""#).count(), 2, "two calls, an empty thinking between them is nothing");
        assert!(!e.iter().any(|x| x.html.contains("coulisse")), "nothing is folded away");
        assert!(e[4].html.contains("Message de pm"));
        assert!(e[6].html.contains("Interrupted"));
    }

    #[test]
    fn a_text_stays_when_a_call_follows_it() {
        let mut lines = vec![user("u1", "go"), text("r1", 0, "Looking.")];
        let (e, _) = entries(&conv(lines.clone()), EXCHANGES_STEP, true);
        assert_eq!(ids(&e), ["u:u1", "t:r1:0", "r:live"], "the model thinks: the Réflexion line ends the thread");
        lines.push(tool("r2", 0, "a"));
        let (e, _) = entries(&conv(lines), EXCHANGES_STEP, true);
        assert_eq!(ids(&e), ["u:u1", "t:r1:0", "g:a"], "a call runs: no Réflexion line");
        assert!(e[2].html.contains(r#"class="st run""#));
    }

    /// The assistant's text blocks of `lines`, in order, each once.
    fn texts_of(lines: &[serde_json::Value]) -> Vec<String> {
        lines
            .iter()
            .filter(|v| v["type"] == "assistant")
            .flat_map(|v| v["message"]["content"].as_array().cloned().unwrap_or_default())
            .filter(|b| b["type"] == "text")
            .map(|b| b["text"].as_str().unwrap().to_string())
            .collect()
    }

    /// Each text block's markdown appears exactly once in the page, in the
    /// order of the transcript.
    fn assert_each_text_once(e: &[Entry], texts: &[String]) {
        let page: String = e.iter().map(|x| x.html.as_str()).collect();
        let mut at = 0;
        for t in texts {
            let m = markdown(t);
            assert_eq!(page.matches(m.as_str()).count(), 1, "{t:?} once");
            let found = page[at..].find(m.as_str()).unwrap_or_else(|| panic!("{t:?} out of order"));
            at += found + m.len();
        }
    }

    /// A Stop hook that blocks the end of a turn makes the agent answer again:
    /// both answers are in the transcript, both show, each once, with the
    /// hook's line between them.
    #[test]
    fn a_stop_hook_rewrite_shows_every_text_once() {
        const FIXTURE: &str = include_str!("../../tests/fixtures/transcripts/stop_hook_rewrite.jsonl");
        let lines: Vec<serde_json::Value> = FIXTURE.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let texts = texts_of(&lines);
        assert_eq!(texts.len(), 3);
        let (e, _) = entries(&conv(lines), EXCHANGES_STEP, false);
        assert_each_text_once(&e, &texts);
        assert_eq!(ids(&e), ["u:u1", "t:req_1:1", "g:t1", "t:req_2:0", "n:h1", "g:t2", "t:req_4:0"]);
        assert!(e[4].html.contains("Stop hook: [hook] An instruction is waiting on card a-1"), "{}", e[4].html);
    }

    /// Real lines (Claude Code 2.1.322, texts made generic): an answer the
    /// Stop hook sends back for its form, rewritten at once; a second block
    /// that asks for something else; then a rewrite asked but a message from
    /// the user comes before the next text.
    #[test]
    fn a_rewritten_answer_folds_into_version_precedente() {
        const FIXTURE: &str = include_str!("../../tests/fixtures/transcripts/stop_hook_form_rewrite.jsonl");
        let lines: Vec<serde_json::Value> = FIXTURE.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let texts = texts_of(&lines);
        assert_eq!(texts.len(), 5);
        let mut c = Conversation::with_rewrite_markers(&["Rewrite it in full".to_string()]);
        for (i, value) in lines.iter().enumerate() {
            c.apply(&RawLine { offset: i as u64, value: value.clone() });
        }
        let (e, _) = entries(&c, EXCHANGES_STEP, false);
        assert_each_text_once(&e, &texts);
        assert_eq!(
            ids(&e),
            ["u:u1", "g:t1", "v:req_2:0", "t:req_3:0", "n:h2", "g:t2", "t:req_5:0", "u:u2", "t:req_6:1", "n:h3", "g:t3", "b:q1", "u:q2", "t:req_8:0"]
        );
        // The draft: one row, its text and the hook's reason inside the fold.
        let fold = e[2].html.split_once(r#"<div class="fold">"#).expect("a fold").1;
        assert!(e[2].html.contains(r#"<span class="verb">Version précédente</span>"#) && e[2].html.contains(r#"data-act="fold""#));
        assert!(fold.contains("say go and I merge #41.") && fold.contains("Stop hook: [hook] Your answer fails the form check."), "{fold}");
        // Its rewrite shows in full; the block that asked for a card hides nothing.
        assert!(e[3].html.starts_with(r#"<div class="asst">"#) && e[3].html.contains("(login fix)"));
        assert!(e[4].html.contains("Stop hook: [hook] The user has not answered"));
        assert!(e[6].html.starts_with(r#"<div class="asst">"#));
        // The user wrote before the next text: that text is not a rewrite, the first answer stays.
        assert!(e[8].html.starts_with(r#"<div class="asst">"#) && e[8].html.contains("The tests of #43 go first"));
        // Without the marker (the default), every answer shows as written.
        let (plain, _) = entries(&conv(lines), EXCHANGES_STEP, false);
        assert!(plain.iter().all(|x| !x.html.contains("Version précédente")));
        assert_eq!(plain.len(), e.len() + 1, "the first hook's line is back in the thread");
    }

    /// The draft stays in full until its rewrite is written: nothing is ever
    /// hidden on a promise.
    #[test]
    fn a_draft_stays_shown_until_its_rewrite_is_there() {
        let hook = json!({"type": "user", "uuid": "h", "isMeta": true, "message": {"content": "Stop hook feedback:\nREDO: a dash"}});
        let build = |lines: Vec<serde_json::Value>| {
            let mut c = Conversation::with_rewrite_markers(&["REDO".to_string()]);
            for (i, value) in lines.into_iter().enumerate() {
                c.apply(&RawLine { offset: i as u64, value });
            }
            c
        };
        let mut lines = vec![user("u1", "go"), text("r1", 0, "Done - all good."), hook];
        let (e, _) = entries(&build(lines.clone()), EXCHANGES_STEP, true);
        assert_eq!(ids(&e), ["u:u1", "t:r1:0", "n:h", "r:live"], "asked, not rewritten yet");
        lines.push(tool("r2", 0, "a"));
        let (e, _) = entries(&build(lines.clone()), EXCHANGES_STEP, true);
        assert_eq!(ids(&e), ["u:u1", "t:r1:0", "n:h", "g:a"], "a call is not a rewrite");
        lines.push(text("r3", 0, "Done, all good."));
        let (e, _) = entries(&build(lines.clone()), EXCHANGES_STEP, false);
        assert_eq!(ids(&e), ["u:u1", "v:r1:0", "g:a", "t:r3:0"]);
        // A turn that ended on a call (no answer to rewrite) folds nothing.
        let (e, _) = entries(&build(vec![user("u1", "go"), tool("r1", 0, "a"), lines[2].clone(), text("r3", 0, "Ok.")]), EXCHANGES_STEP, false);
        assert_eq!(ids(&e), ["u:u1", "g:a", "n:h", "t:r3:0"]);
    }

    /// The incremental reader can hand a line again (the window read at open
    /// overlapping what is appended, a watcher firing twice): its block shows once.
    #[test]
    fn a_block_read_twice_by_the_tail_shows_once() {
        use crate::chat::tail::Tail;
        use std::io::Write as _;
        const FIXTURE: &str = include_str!("../../tests/fixtures/transcripts/stop_hook_rewrite.jsonl");
        let path = std::env::temp_dir().join(format!("kova-chat-twice-{}.jsonl", crate::ask::new_question_id()));
        let (head, rest) = FIXTURE.split_at(FIXTURE.find("\n").unwrap() + 1);
        std::fs::write(&path, head).unwrap();
        let (mut tail, first) = Tail::open(&path);
        let mut c = Conversation::new();
        c.apply_all(&first);
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        for l in rest.lines() {
            file.write_all(format!("{l}\n").as_bytes()).unwrap();
            let read = tail.read_more();
            c.apply_all(&read.lines);
            c.apply_all(&read.lines);
        }
        // The whole file read again from scratch on top: nothing new.
        c.apply_all(&Tail::open(&path).1);
        std::fs::remove_file(&path).ok();
        let lines: Vec<serde_json::Value> = FIXTURE.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let (e, _) = entries(&c, EXCHANGES_STEP, false);
        assert_each_text_once(&e, &texts_of(&lines));
        assert_eq!(e.len(), 7);
    }

    #[test]
    fn a_reasoning_with_its_text_shows_in_full_where_it_was_written() {
        // Robin, 16/11: calls, a reasoning the transcript has the text of
        // (the terminal's `· summary`), one more call, then the answer. The
        // reasoning was a folded `Réflexion` row drawn after that last call.
        let think = |id: &str, t: &str| json!({"type": "assistant", "requestId": id, "apiBlockIndex": 0, "uuid": format!("{id}k"), "message": {"content": [{"type": "thinking", "thinking": t}]}});
        let lines = vec![
            user("u1", "go"),
            think("r1", ""),
            tool("r1", 1, "a"),
            result("a", "ra", false),
            think("r2", "Granola also reads the page.\n\nSo I pass the idea <on>."),
            tool("r2", 1, "b"),
            result("b", "rb", false),
            text("r3", 0, "Next step."),
        ];
        let (e, _) = entries(&conv(lines), EXCHANGES_STEP, false);
        assert_eq!(ids(&e), ["u:u1", "g:a", "k:r2:0", "g:b", "t:r3:0"], "in the transcript's order, before the call it came before");
        let thought = &e[2].html;
        assert!(thought.contains("Granola also reads the page.") && thought.contains("So I pass the idea &lt;on&gt;."), "all of it");
        assert!(thought.contains(r#"class="asst thought""#) && thought.contains("Réflexion"), "marked by a word");
        assert!(!thought.contains("data-act") && !thought.contains("fold"), "nothing folded, nothing to click");
    }

    #[test]
    fn the_reflexion_line_ends_the_thread_only_while_the_model_thinks() {
        let think = |t: &str| json!({"type": "assistant", "requestId": "k", "uuid": format!("k{t}"), "message": {"content": [{"type": "thinking", "thinking": t}]}});
        let (e, _) = entries(&conv(vec![user("u1", "go"), think("")]), EXCHANGES_STEP, true);
        assert_eq!(ids(&e), ["u:u1", "r:live"], "a reasoning without its text is nothing but the line");
        assert!(e[1].html.contains("shimmer") && !e[1].html.contains("data-act"));
        let (e, _) = entries(&conv(vec![user("u1", "go"), think("weigh both")]), EXCHANGES_STEP, true);
        assert_eq!(ids(&e), ["u:u1", "k:k:0", "r:live"], "its text shows as it comes, the line after it");
        let (e, _) = entries(&conv(vec![user("u1", "go"), think("x")]), EXCHANGES_STEP, false);
        assert_eq!(ids(&e), ["u:u1", "k:k:0"], "idle: no Réflexion line, the text stays");
    }

    #[test]
    fn an_answer_s_untold_ids_get_their_title_and_told_ones_none() {
        use crate::refs::Ref;
        let cache = |k: &str| match k {
            "CLA-10040" => Some(Ref { title: "Send the video during the call".into(), url: None }),
            "CLA-9905" => Some(Ref { title: "Film the meeting in front".into(), url: None }),
            "CLA-9914" => Some(Ref { title: "Live upload".into(), url: None }),
            "#13937" => Some(Ref { title: "fix: sign out".into(), url: None }),
            _ => None,
        };
        // The chief's real answer of 10/11 16:33.
        let html = markdown_using("Les 4 sous-tickets de CLA-9914 (vidéo de réunion envoyée pendant l'appel) sont prêts. CLA-10040 et CLA-9905 attendent ta relecture.", &cache);
        assert!(html.contains(r#">CLA-10040</a><span class="rt"> (Send the video during the call)</span> et <a "#), "{html}");
        assert!(html.contains(r#">CLA-9905</a><span class="rt"> (Film the meeting in front)</span> attendent"#), "{html}");
        assert!(html.contains(">CLA-9914</a> (vidéo de réunion") && !html.contains("Live upload"), "already told: {html}");
        // Across the message's paragraphs and lists: once per id, a subject anywhere is enough.
        let html = markdown_using("**CLA-10040** is ready.\n\n- CLA-10040 again\n- [CLA-9905](https://linear.app/x/CLA-9905) too\n- #13937 (sign out fix)\n\n`CLA-9914` in code, #13937 again.", &cache);
        assert_eq!(html.matches("Send the video during the call").count(), 1, "{html}");
        assert!(html.contains(r#"<strong><a href="https://linear.app/claap/issue/CLA-10040">CLA-10040</a><span class="rt"> (Send the video during the call)</span></strong>"#), "{html}");
        assert!(html.contains(r#"<a href="https://linear.app/x/CLA-9905">CLA-9905</a><span class="rt"> (Film the meeting in front)</span> too"#), "a markdown link to it: {html}");
        assert!(!html.contains("fix: sign out") && !html.contains("Live upload"), "told, or only in code: {html}");
        // No cache: the answer as written.
        assert!(!markdown_using("CLA-10040 et CLA-9905", &|_| None).contains("rt"));
    }

    #[test]
    fn the_thread_never_scrolls_sideways() {
        let page = shell(
            &Theme {
                dark: true,
                bg: "#000".into(),
                bg2: "#111".into(),
                t1: "#fff".into(),
                t2: "#eee".into(),
                t3: "#ddd".into(),
                b2: "#333".into(),
                b3: "#222".into(),
                accent: "#36f".into(),
                working: "#3c6".into(),
                awaiting: "#fa0".into(),
                error: "#f33".into(),
                ok: "#3c6".into(),
            },
            "t",
            "n",
        );
        // Down only; a code block wraps; a table scrolls in its own block.
        assert!(page.contains("#scroll { flex: 1; overflow-y: auto; overflow-x: hidden;"), "the thread");
        assert!(page.contains("body { display: flex; flex-direction: column; overflow-x: hidden; }"));
        assert!(page.contains(".verb { flex: 0 1 auto; min-width: 0; max-width: 100%; overflow: hidden; white-space: nowrap; text-overflow: ellipsis;"), "a long row label is cut, not wider than the column");
        assert!(page.contains("white-space: pre-wrap; overflow-wrap: anywhere; overflow-x: hidden; }") && page.contains(".asst .tw { max-width: 100%; overflow-x: auto; }"));
        let html = markdown("| a | b |\n|---|---|\n| 1 | <table> |\n\n```\nlong line\n```");
        assert!(html.contains("<div class=\"tw\"><table>") && html.contains("</table></div>"), "{html}");
        assert_eq!(html.matches("<table>").count(), 1, "a `<table>` in the text is text: {html}");
        assert!(html.contains("&lt;table&gt;"));
    }

    #[test]
    fn bare_ids_link_outside_code_links_and_headings() {
        let html = markdown("## CLA-1 done\n\nShipped CLA-9513 in #13544, not `CLA-2` nor [CLA-3](https://x.io/3) nor #1234.\n\n```\nCLA-4 #13545\n```");
        assert!(html.contains(r#"<a href="https://linear.app/claap/issue/CLA-9513">CLA-9513</a>"#));
        assert!(html.contains(r#"<a href="https://github.com/claap-app/claap/pull/13544">#13544</a>"#));
        assert!(html.contains("<h2>CLA-1 done</h2>"), "a heading stays a title: {html}");
        assert!(html.contains("<code>CLA-2</code>"));
        assert!(html.contains(r#"<a href="https://x.io/3">CLA-3</a>"#));
        assert!(!html.contains("issue/CLA-4") && !html.contains("pull/13545") && !html.contains("pull/1234"));
    }

    #[test]
    fn a_file_s_path_links_in_code_relative_or_with_spaces_when_it_exists() {
        let dir = std::env::temp_dir().join(format!("kova chat links {}", crate::ask::new_question_id()));
        std::fs::create_dir_all(dir.join("docs/night qa")).unwrap();
        for f in ["docs/plan.md", "docs/night qa/shot.png", "docs/run.log"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let abs = dir.join("docs/night qa/shot.png").to_string_lossy().into_owned();
        crate::links::set_base(Some(&dir));
        let html = markdown(&format!(
            "Plan in `docs/plan.md`, capture `{abs}`, log docs/run.log and [the plan](docs/plan.md).\n\nNot `docs/none.md`, `cargo test docs/plan.md` nor `src/main.rs`.\n\n```\ndocs/plan.md\n```"
        ));
        crate::links::set_base(None);
        std::fs::remove_dir_all(&dir).ok();
        assert!(html.contains(r##"<code><a href="#" class="path" data-path="docs/plan.md">docs/plan.md</a></code>"##), "relative to the pane's folder: {html}");
        assert!(html.contains(&format!(r#"data-path="{abs}">{abs}</a></code>"#)), "absolute, with spaces: {html}");
        assert!(html.contains(r#"data-path="docs/run.log">docs/run.log</a>"#), "outside code too: {html}");
        assert!(html.contains("<code>docs/none.md</code>") && html.contains("<code>cargo test docs/plan.md</code>") && html.contains("<code>src/main.rs</code>"));
        assert!(html.contains(r#"data-path="docs/plan.md">the plan</a>"#), "a markdown link to it: {html}");
        assert_eq!(html.matches("data-path").count(), 4, "a missing file, a command, another type and a code block stay text: {html}");
    }

    #[test]
    fn a_code_span_to_a_video_or_a_folder_links_when_it_exists() {
        let dir = std::env::temp_dir().join(format!("kova chat any {}", crate::ask::new_question_id()));
        std::fs::create_dir_all(dir.join("build dev")).unwrap();
        std::fs::write(dir.join("run 2.mp4"), "x").unwrap();
        let [video, folder, missing] = [dir.join("run 2.mp4"), dir.join("build dev"), dir.join("none.mp4")].map(|p| p.to_string_lossy().into_owned());
        let html = markdown(&format!("Video `{video}`, folder `{folder}`, gone `{missing}`."));
        std::fs::remove_dir_all(&dir).ok();
        assert!(html.contains(&format!(r#"data-path="{video}">{video}</a></code>"#)), "{html}");
        assert!(html.contains(&format!(r#"data-path="{folder}">{folder}</a></code>"#)), "{html}");
        assert!(html.contains(&format!("<code>{missing}</code>")), "a missing path stays plain: {html}");
    }

    #[test]
    fn links_open_in_the_panel_but_not_inside_code() {
        let html = markdown("See https://github.com/a/b/pull/1 and /tmp/r.md, `/tmp/c.md` and `https://x.io`\n\n```\nhttps://y.io\n```\n[plan](~/p/plan.md) [s](/etc/hosts) [n](/nowhere/kova/x.rs)");
        assert!(html.contains(r#"<a href="https://github.com/a/b/pull/1">"#));
        assert!(html.contains(r#"data-path="/tmp/r.md""#));
        assert!(html.contains(r#"<code>/tmp/c.md</code>"#) && html.contains(r#"<code>https://x.io</code>"#), "{html}");
        assert!(!html.contains(r#"href="https://y.io""#), "a code block stays text");
        assert!(html.contains(r#"data-path="~/p/plan.md">plan</a>"#));
        assert!(html.contains(r#"data-path="/etc/hosts">s</a>"#), "another file that is there opens in its app: {html}");
        assert!(!html.contains("/nowhere/kova/x.rs"), "a link to nothing keeps its text only");
        let c = conv(vec![user("u1", "open https://linear.app/x/issue/CLA-1")]);
        assert!(entries(&c, EXCHANGES_STEP, false).0[0].html.contains(r#"<a href="https://linear.app/x/issue/CLA-1">"#));
    }

    #[test]
    fn only_the_current_turn_has_a_running_call() {
        let c = conv(vec![user("u1", "go"), tool("r1", 0, "old"), user("u2", "next"), tool("r2", 0, "new")]);
        let (e, _) = entries(&c, EXCHANGES_STEP, true);
        assert!(e[1].html.contains(r#"class="st stop""#), "an earlier turn's call without result was stopped");
        assert!(e[3].html.contains(r#"class="st run""#));
    }

    #[test]
    fn a_run_past_five_folds_into_n_actions() {
        let mut lines = vec![user("u1", "go")];
        for i in 0..6 {
            lines.push(tool(&format!("r{i}"), 0, &format!("t{i}")));
            if i < 5 {
                lines.push(result(&format!("t{i}"), &format!("res{i}"), i == 2));
            }
        }
        let (e, _) = entries(&conv(lines.clone()), EXCHANGES_STEP, true);
        assert!(e[1].html.contains("6 actions"));
        assert!(e[1].html.contains(r#"<span class="st run">"#), "the call still running shows on the group");
        let (e, _) = entries(&conv(lines), EXCHANGES_STEP, false);
        assert!(e[1].html.contains("ghead"));
        assert!(e[1].html.contains(r#"class="st err""#) && e[1].html.contains(r#"class="st stop""#));
    }

    #[test]
    fn the_page_opens_on_the_last_exchanges() {
        let c = conv(vec![user("u1", "one"), text("a", 0, "1"), user("u2", "two"), text("b", 0, "2"), user("u3", "three")]);
        let (e, more) = entries(&c, 2, false);
        assert!(more);
        assert_eq!(ids(&e), ["u:u2", "t:b:0", "u:u3"]);
    }

    #[test]
    fn transcript_text_is_data_never_markup() {
        let c = conv(vec![
            user("u1", "<img src=x onerror=alert(1)>"),
            text("a", 0, "<script>alert(1)</script>\n\n[x](javascript:alert(1)) ![i](https://tracker/p.png) [ok](https://a.b)"),
        ]);
        let (e, _) = entries(&c, EXCHANGES_STEP, false);
        assert!(e[0].html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(!e[1].html.contains("<script>"));
        assert!(e[1].html.contains("&lt;script&gt;"), "raw HTML is shown as text");
        assert!(!e[1].html.contains("javascript:"));
        assert!(e[1].html.contains("<p>x "), "a link to another scheme keeps its text, not the link");
        assert!(!e[1].html.contains(r#"href="""#), "no empty link: clicking one would blank the page");
        assert!(!e[1].html.contains("tracker"), "no remote image is ever fetched");
        assert!(e[1].html.contains(r#"href="https://a.b""#));
    }

    #[test]
    fn only_what_changed_goes_over_the_wire() {
        let mut sent = std::collections::HashMap::new();
        let a = Entry { id: "a".into(), html: "<p>a</p>".into() };
        let b = Entry { id: "b".into(), html: "<p>b</p>".into() };
        let first = wire(&[a.clone(), b.clone()], &mut sent);
        assert!(first.iter().all(|w| w.html.is_some()));
        let b2 = Entry { id: "b".into(), html: "<p>b, more</p>".into() };
        let second = wire(&[a, b2], &mut sent);
        assert_eq!(second[0].html, None);
        assert_eq!(second[1].html.as_deref(), Some("<p>b, more</p>"));
    }

    #[test]
    fn the_page_runs_only_its_own_script() {
        let theme = Theme {
            dark: true,
            bg: "#000".into(),
            bg2: "#111".into(),
            t1: "#fff".into(),
            t2: "#eee".into(),
            t3: "#ddd".into(),
            b2: "#333".into(),
            b3: "#222".into(),
            accent: "#36f".into(),
            working: "#3c6".into(),
            awaiting: "#fa0".into(),
            error: "#f33".into(),
            ok: "#3c6".into(),
        };
        let page = shell(&theme, "<x>", "abc123");
        assert!(page.contains("script-src 'nonce-abc123'"));
        assert_eq!(page.matches("<script").count(), 1);
        assert!(page.contains(r#"<script nonce="abc123">"#));
        assert!(!page.contains("onclick"), "no inline handler: the policy would refuse it anyway");
        assert!(page.contains("<title>&lt;x&gt;</title>"));
        // What is typed is told to Kova at each change, and put back.
        assert!(page.contains(r#"post({ type: "draft", text: box.value })"#), "the box");
        assert!(page.contains(r#"post({ type: "draft", card: c.dataset.key, cls: t.className, text: t.value })"#), "a card's field");
        assert!(page.contains("if (m.fields) m.fields.forEach((f) => saved.set(fieldKey(f.card, f.cls), f.text));"));
        assert!(page.contains(r#"box.value + m.restore; grow(); box.scrollTop = box.scrollHeight; keepBox(); }"#), "a text put back is a draft again");
        assert!(page.contains(r#"box.value && !box.value.endsWith("\n") ? box.value + "\n" + m.restore"#), "on a line of its own");
        // A passage selected in the transcript is told when the mouse is
        // released, and only there: the box and the cards quote nothing.
        assert!(page.contains(r#"document.addEventListener("mouseup""#));
        assert!(page.contains(r#"log.contains(sel.getRangeAt(0).commonAncestorContainer)"#));
        assert!(page.contains(r#"post({ type: "quote", text: inLog ? String(sel) : "" })"#));
        // The quoted passage gives the box the keyboard, its cursor at the
        // end, after the line is put in (`restore` runs before).
        let quoted = page.find(r#"if (m.quoted) { box.focus(); box.setSelectionRange(box.value.length, box.value.length);"#).expect("quoted");
        assert!(page.find("if (m.restore)").is_some_and(|r| r < quoted));
        // The Cockpit's chat has no terminal to go back to.
        assert!(!page.contains(r#"data-act="terminal""#));
        // The ask cards: the Cockpit's look on the design system's dark
        // tokens, its snooze menu, never the old orange bar.
        let dark = crate::cockpit::vars(false);
        assert!(page.contains(&format!("#asks {{ flex: none; {dark}")), "the tokens are scoped to the cards");
        assert!(page.contains("#asks .card .t{font-size:15px") && page.contains(r#"<div class="snz" id="snz" hidden>"#));
        assert!(page.contains("function iso(d)") && !page.contains("border-left: 3px solid var(--awaiting)"));
        assert!(restyle_script(&Theme { dark: false, ..theme }).contains(&crate::cockpit::vars(true)[..20]));
    }
}
