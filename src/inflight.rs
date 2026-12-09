//! The Cockpit's `En cours` filter (`docs/cockpit.md` § Filtres): what the
//! agents do for the user, as `attn inflight --json` prints it. Every click
//! the user gave (a go, a correction, a consigne, a removal) followed through
//! `Envoyé`, `Reçu`, `Fait`, and the sessions at work with their open
//! consignes.
//!
//! Read like the catch-up band (`crate::catchup`): cached, refreshed on a
//! background thread at most every `MAX_AGE_SECS` while the page shows it,
//! never on the tick. Every text is escaped into the HTML here.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::RwLock;
use serde::Deserialize;
use serde_json::Value;

use crate::attention::Scope;

/// How long a read stays fresh while the filter is on.
pub const MAX_AGE_SECS: u64 = 15;
/// A click received that long ago and still not done is not late; one not
/// received after that is.
pub const LATE_SECS: u64 = 180;
const READ_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InFlight {
    pub clicks: Vec<Click>,
    pub agents: Vec<Agent>,
    /// Sessions that wait on someone else (a review, a merge), not listed.
    pub waiting_others: usize,
    /// The tasks, in the queue's order (by state, then the latest first):
    /// the open ones whatever their age, the done and dropped ones of the
    /// last 24 h. `None` when the queue does not give them (an older one,
    /// or its legacy reading): `En cours` then shows as before.
    pub tasks: Option<Vec<Task>>,
    /// What has a date (`Scheduled`): snoozed cards, waits until a date,
    /// one-shot local routines, by date. Empty from an older queue.
    pub scheduled: Vec<Scheduled>,
}

/// Who works on a task now: a live agent run launched on its message or
/// click (`by` the chief, `desc` the launch's description), or a dedicated
/// session at work that owns it. Measured by the queue, never declared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub run: String,
    pub desc: String,
    pub by: String,
    pub session: String,
    pub since: u64,
}

/// A checkable step of a task (a PR opened, a ticket created, a card
/// posted), as the hook recorded it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskStep {
    pub at: u64,
    /// `pr`, `ticket`, `card`.
    pub kind: String,
    pub reference: String,
    pub title: String,
}

/// One dated thing of the `Scheduled` tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scheduled {
    /// `snooze`, `wait`, `routine`.
    pub kind: String,
    pub at: u64,
    pub scope: Scope,
    pub title: String,
    pub who: String,
    pub task_id: String,
    pub card_id: String,
    pub overdue: bool,
}

/// Where a task stands: the queue's five states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    /// `a_faire`: an agent has to act.
    ToDo,
    /// `attend_robin`: it waits on the user.
    WaitsUser,
    /// `attend_autre`: it waits on someone else.
    WaitsOther,
    /// `fait`: done, with its proof.
    Done,
    /// `abandonne`: dropped, with its reason.
    Dropped,
}

impl TaskState {
    fn parse(word: &str) -> Option<TaskState> {
        match word {
            "a_faire" => Some(TaskState::ToDo),
            "attend_robin" => Some(TaskState::WaitsUser),
            "attend_autre" => Some(TaskState::WaitsOther),
            "fait" => Some(TaskState::Done),
            "abandonne" => Some(TaskState::Dropped),
            _ => None,
        }
    }

    /// The state in words, always written: nothing rests on a color.
    pub fn word(self) -> &'static str {
        match self {
            TaskState::ToDo => "À faire",
            TaskState::WaitsUser => "Attend Robin",
            TaskState::WaitsOther => "Attend un autre",
            TaskState::Done => "Fait",
            TaskState::Dropped => "Abandonné",
        }
    }

    /// Its section's key and dot class.
    fn key(self) -> (&'static str, &'static str) {
        match self {
            TaskState::ToDo => ("a_faire", "info"),
            TaskState::WaitsUser => ("attend_robin", "warn"),
            TaskState::WaitsOther => ("attend_autre", "gray"),
            TaskState::Done => ("fait", "ok"),
            TaskState::Dropped => ("abandonne", "gray"),
        }
    }

    /// Open: still to act on, shown unfolded whatever its age.
    pub fn open(self) -> bool {
        matches!(self, TaskState::ToDo | TaskState::WaitsUser | TaskState::WaitsOther)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub state: TaskState,
    pub scope: Scope,
    pub title: String,
    /// The session that has to act.
    pub owner: String,
    /// `a_faire`: the next action.
    pub next: String,
    /// `attend_*`: who and what.
    pub waiting_on: String,
    /// `fait`: the proof (a link, a message id, a commit).
    pub proof: String,
    /// `abandonne`: `dismissed`, `nogo`, `superseded`, `retiree`, `ttl`,
    /// `drop`, or the agent's own words; `why` says more.
    pub reason: String,
    pub why: String,
    /// The card is put away, the task waits for its proof.
    pub hidden: bool,
    /// Epoch seconds of its last change; 0 when unknown.
    pub updated: u64,
    /// Epoch seconds of its creation; 0 when unknown.
    pub created: u64,
    /// `a_faire` and held by a live run or a working dedicated session.
    pub active: bool,
    pub held_by: Vec<Held>,
    /// The last steps (five at most), oldest first, and how many in all.
    pub steps: Vec<TaskStep>,
    pub step_count: usize,
    /// Its runs are all over and it has no proof: their end status
    /// (`completed`, `failed`, `killed`, `stale`). Empty otherwise.
    pub run_over: String,
    /// A wait with a date (`attn task wait --until`): it shows in `Scheduled`.
    pub until: u64,
    pub consigne_id: String,
    pub card_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Click {
    pub id: String,
    pub scope: Scope,
    /// The button as the queue records it: `Valider`, `Corriger`,
    /// `instruct`, `dismissed`.
    pub button: String,
    pub title: String,
    pub text: String,
    /// The session the click goes to.
    pub to: String,
    /// Epoch seconds; 0 when not yet.
    pub sent: u64,
    pub received: u64,
    /// Not 0 only once the action is proven (`attn close --proof`).
    pub done: u64,
    /// `preuve : X`, `échec : why`, `carte fermée sans preuve`, or other words.
    pub result: String,
    /// The click is a go: the agent acts on it, and owes a proof.
    pub go: bool,
    /// What became of it, in the queue's own word: `proof`, `superseded`,
    /// `failed`, `no_proof`, `done`, `dismissed`. Empty when the queue does
    /// not say (an older one): `fate` then reads `result`.
    pub outcome: String,
    /// Where its delivery stands, in the queue's own words (`non remis`,
    /// `sans réponse`, `sera lu à son prochain pas`), from its journal:
    /// shown as it is. Empty: nothing to say.
    pub label: String,
}

/// What a click's `result` says, in the queue's own words (`attn inflight`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fate<'a> {
    /// Nothing yet.
    Open,
    /// The action took place: its proof (a message id, a link, a commit, a file).
    Proof(&'a str),
    /// The action failed: why. Its card is back in the list.
    Failed(&'a str),
    /// The card was closed and nothing proves the action took place.
    NoProof,
    /// Nobody knows whether the message left (a send that timed out): what
    /// to check. Not over: the user settles it on the card.
    Uncertain(&'a str),
    /// The command is sending the message itself, no end yet.
    Sending,
    /// The action became pointless (the user did it himself, the subject
    /// went away): why. Over, but neither done nor proven.
    Superseded(&'a str),
    /// Other words (a card updated, a withdrawal passed on).
    Words(&'a str),
}

pub fn fate(c: &Click) -> Fate<'_> {
    let r = c.result.trim();
    let after = |prefix: &str| r.strip_prefix(prefix).map(|rest| rest.trim_start().trim_start_matches(':').trim());
    // The queue's `outcome` decides; `result` only gives the words.
    match c.outcome.as_str() {
        "proof" => return Fate::Proof(after("preuve").unwrap_or(r)),
        "superseded" => return Fate::Superseded(after("sans objet").unwrap_or(r)),
        "failed" => return Fate::Failed(after("échec").unwrap_or(r)),
        "no_proof" => return Fate::NoProof,
        "uncertain" => return Fate::Uncertain(after("peut-être parti").unwrap_or(r)),
        "sending" => return Fate::Sending,
        "done" | "dismissed" => return if r.is_empty() { Fate::Open } else { Fate::Words(r) },
        // Absent, or a word this build does not know: read the text.
        _ => {}
    }
    if r.is_empty() {
        Fate::Open
    } else if let Some(why) = after("sans objet") {
        Fate::Superseded(why)
    } else if let Some(proof) = after("preuve") {
        Fate::Proof(proof)
    } else if let Some(why) = after("échec") {
        Fate::Failed(why)
    } else if r == "carte fermée sans preuve" {
        Fate::NoProof
    } else {
        Fate::Words(r)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    pub state: String,
    pub doing: String,
    /// When the session last wrote its status, epoch seconds.
    pub since: u64,
    pub consignes: Vec<String>,
}

#[derive(Deserialize)]
struct RawInFlight {
    #[serde(default)]
    clicks: Vec<Value>,
    #[serde(default)]
    agents: Vec<Value>,
    #[serde(default)]
    waiting_others: usize,
    #[serde(default)]
    tasks: Option<Vec<Value>>,
    #[serde(default)]
    scheduled: Option<Vec<Value>>,
}

#[derive(Deserialize)]
struct RawTask {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    next: Option<String>,
    #[serde(default)]
    waiting_on: Option<String>,
    #[serde(default)]
    proof: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    hidden: Option<bool>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    en_cours: Option<bool>,
    #[serde(default)]
    held_by: Option<Vec<Value>>,
    #[serde(default)]
    steps: Option<Vec<Value>>,
    #[serde(default)]
    step_count: Option<usize>,
    #[serde(default)]
    run_over: Option<Value>,
    #[serde(default)]
    until: Option<String>,
    #[serde(default)]
    consigne_id: Option<String>,
    #[serde(default)]
    card_id: Option<String>,
}

fn s_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn at_of(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_str).and_then(crate::attention::epoch_of).unwrap_or(0)
}

#[derive(Deserialize)]
struct RawClick {
    #[serde(default)]
    id: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    button: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    sent: Option<String>,
    #[serde(default)]
    received: Option<String>,
    #[serde(default)]
    done: Option<String>,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    go: Option<Value>,
    #[serde(default)]
    outcome: Option<String>,
    #[serde(default)]
    label: Option<Value>,
}

#[derive(Deserialize)]
struct RawAgent {
    name: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    doing: Option<String>,
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    consignes: Vec<Value>,
}

fn epoch(ts: &Option<String>) -> u64 {
    ts.as_deref().and_then(crate::attention::epoch_of).unwrap_or(0)
}

/// Parse the CLI's answer. `None` when it is not the expected object; a click
/// or an agent that does not read is skipped alone.
pub fn parse(text: &str) -> Option<InFlight> {
    let value: Value = serde_json::from_str(text).ok()?;
    if !value.is_object() {
        return None;
    }
    let raw: RawInFlight = serde_json::from_value(value).ok()?;
    let clicks = raw
        .clicks
        .into_iter()
        .filter_map(|v| serde_json::from_value::<RawClick>(v).ok())
        .filter(|c| !c.button.trim().is_empty())
        .map(|c| Click {
            sent: epoch(&c.sent),
            received: epoch(&c.received),
            done: epoch(&c.done),
            id: c.id,
            scope: if c.scope.as_deref() == Some("perso") { Scope::Perso } else { Scope::Pro },
            button: c.button,
            title: c.title.unwrap_or_default(),
            text: c.text.unwrap_or_default(),
            to: c.to.unwrap_or_default(),
            result: c.result.unwrap_or_default(),
            // `true`, or how the go was read (`"explicit"`, `"validated"`).
            go: matches!(&c.go, Some(Value::Bool(true))) || matches!(&c.go, Some(Value::String(s)) if !s.is_empty()),
            outcome: c.outcome.unwrap_or_default().trim().to_string(),
            label: c.label.as_ref().and_then(Value::as_str).unwrap_or_default().trim().chars().filter(|ch| !ch.is_control()).take(80).collect(),
        })
        .collect();
    let agents = raw
        .agents
        .into_iter()
        .filter_map(|v| serde_json::from_value::<RawAgent>(v).ok())
        .filter(|a| !a.name.trim().is_empty())
        .map(|a| Agent {
            name: a.name,
            state: a.state.unwrap_or_default(),
            doing: a.doing.unwrap_or_default(),
            since: epoch(&a.since),
            consignes: a
                .consignes
                .into_iter()
                .filter_map(|c| c.get("text").and_then(Value::as_str).map(str::to_string))
                .filter(|t| !t.trim().is_empty())
                .collect(),
        })
        .collect();
    // A task without a state this build knows, or without a title, is
    // skipped alone; every other field has a default.
    let tasks = raw.tasks.map(|list| {
        list.into_iter()
            .filter_map(|v| serde_json::from_value::<RawTask>(v).ok())
            .filter_map(|t| {
                let text = |s: Option<String>| s.unwrap_or_default().trim().to_string();
                let title = text(t.title);
                Some(Task {
                    state: TaskState::parse(t.state.as_deref()?)?,
                    id: text(t.id),
                    scope: if t.scope.as_deref() == Some("perso") { Scope::Perso } else { Scope::Pro },
                    owner: text(t.owner),
                    next: text(t.next),
                    waiting_on: text(t.waiting_on),
                    proof: text(t.proof),
                    reason: text(t.reason),
                    why: text(t.why),
                    hidden: t.hidden == Some(true),
                    updated: match epoch(&t.updated_at) {
                        0 => epoch(&t.created_at),
                        at => at,
                    },
                    created: epoch(&t.created_at),
                    active: t.en_cours == Some(true),
                    held_by: t
                        .held_by
                        .unwrap_or_default()
                        .iter()
                        .map(|h| Held { run: s_of(h, "run"), desc: s_of(h, "desc"), by: s_of(h, "by"), session: s_of(h, "session"), since: at_of(h, "since") })
                        .collect(),
                    steps: t
                        .steps
                        .unwrap_or_default()
                        .iter()
                        .map(|x| TaskStep { at: at_of(x, "ts"), kind: s_of(x, "kind"), reference: s_of(x, "ref"), title: s_of(x, "title") })
                        .filter(|x| !x.reference.is_empty())
                        .collect(),
                    step_count: t.step_count.unwrap_or(0),
                    run_over: t.run_over.as_ref().map(|v| s_of(v, "status")).unwrap_or_default(),
                    until: epoch(&t.until),
                    consigne_id: text(t.consigne_id),
                    card_id: text(t.card_id),
                    title,
                })
                .filter(|t| !t.title.is_empty())
            })
            .collect()
    });
    let scheduled = raw
        .scheduled
        .unwrap_or_default()
        .iter()
        .map(|v| Scheduled {
            kind: s_of(v, "kind"),
            at: at_of(v, "at"),
            scope: if s_of(v, "scope") == "perso" { Scope::Perso } else { Scope::Pro },
            title: s_of(v, "title"),
            who: s_of(v, "who"),
            task_id: s_of(v, "task_id"),
            card_id: s_of(v, "card_id"),
            overdue: v.get("overdue").and_then(Value::as_bool).unwrap_or(false),
        })
        .filter(|x| x.at > 0 && !(x.title.is_empty() && x.who.is_empty()))
        .collect();
    Some(InFlight { clicks, agents, waiting_others: raw.waiting_others, tasks, scheduled })
}

// ---------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------

/// Where a click stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Sent,
    /// Sent `LATE_SECS` ago or more and still not received.
    Late,
    Received,
    Done,
}

pub fn step(c: &Click, now: u64) -> Step {
    if c.done > 0 {
        Step::Done
    } else if c.received > 0 {
        Step::Received
    } else if c.sent > 0 && now.saturating_sub(c.sent) >= LATE_SECS {
        Step::Late
    } else {
        Step::Sent
    }
}

/// A click that is over: done, or a card the user withdrew (`Retiré`),
/// which never shows as in flight (Robin, 10/11/2026).
pub fn finished(c: &Click, now: u64) -> bool {
    step(c, now) == Step::Done || c.button.eq_ignore_ascii_case("dismissed")
}

/// The clicks one view keeps: `done` the finished ones, else the others.
fn kept<'a>(data: &'a InFlight, scope: Option<Scope>, done: bool, now: u64) -> Vec<&'a Click> {
    data.clicks.iter().filter(|c| scope.is_none_or(|s| c.scope == s) && finished(c, now) == done).collect()
}

/// A session a Kova pane holds: its name, and whether the pane works now.
pub type Pane = (String, bool);

/// The tasks of one side, or of both.
fn tasks_of<'a>(data: &'a InFlight, scope: Option<Scope>) -> impl Iterator<Item = &'a Task> {
    data.tasks.iter().flatten().filter(move |t| scope.is_none_or(|s| t.scope == s))
}

/// `To do`, the agents' part: to do and nobody on it (no live run, no
/// working dedicated session), the cards the user must act on aside.
fn to_do(t: &Task) -> bool {
    t.state == TaskState::ToDo && !t.active
}

/// `Active`: held now, or waiting on someone else with no date (a wait
/// with a date is in `Scheduled`).
fn active(t: &Task) -> bool {
    t.active || (t.state == TaskState::WaitsOther && t.until == 0)
}

/// How many tasks the agents have to start: added to the cards on the
/// `To do` badge.
pub fn todo_count(data: &InFlight, scope: Option<Scope>) -> usize {
    tasks_of(data, scope).filter(|t| to_do(t)).count()
}

/// What the page calls a button.
fn verb(button: &str, go: bool) -> (&'static str, &'static str) {
    match button.to_lowercase().as_str() {
        // An instruction that says to act is a go.
        "instruct" if go => ("Go", ""),
        "nogo" => ("No go", " c"),
        "go" => ("Go", ""),
        "ask" => ("Demande", " c"),
        "seen" => ("Vu", " c"),
        "cancel" => ("Demande annulée", " c"),
        "valider" | "envoyer" | "send" => ("Valider", ""),
        "corriger" => ("Corriger", ""),
        "instruct" => ("Consigne", " c"),
        "dismissed" => ("Retiré", " c"),
        "done" => ("Fait", " c"),
        _ => ("Clic", " c"),
    }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// A text of the list as HTML, its links clickable (`links::linkify_refs`).
fn linked(s: &str) -> String {
    crate::links::linkify_refs(s)
}

fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut cut: String = flat.chars().take(max).collect();
    cut.push('\u{2026}');
    cut
}

fn tracker(c: &Click, now: u64, clock: &dyn Fn(u64) -> String) -> String {
    let at = |t: u64| if t > 0 { format!(" <em>{}</em>", esc(&clock(t))) } else { String::new() };
    let st = step(c, now);
    let second = match st {
        Step::Late => {
            let mins = now.saturating_sub(c.sent) / 60;
            format!("<span class=\"st warn\"><i></i>Pas encore reçu <em>{mins} min</em></span>")
        }
        Step::Sent => "<span class=\"st\"><i></i>Reçu</span>".to_string(),
        _ => format!("<span class=\"st ok\"><i></i>Reçu{}</span>", at(c.received)),
    };
    let third = match (st, fate(c)) {
        // Over without having been done: never `Fait`.
        (_, Fate::Superseded(_)) => "<span class=\"st\"><i></i>Sans objet</span>".to_string(),
        (Step::Done, _) => format!("<span class=\"st ok\"><i></i>Fait{}</span>", at(c.done)),
        // Not done: the action failed, or nothing proves it.
        (_, Fate::Failed(_)) => "<span class=\"st crit\"><i></i>Échec</span>".to_string(),
        (_, Fate::NoProof) => "<span class=\"st warn\"><i></i>Sans preuve</span>".to_string(),
        (_, Fate::Uncertain(_)) => "<span class=\"st warn\"><i></i>Peut-être parti</span>".to_string(),
        (_, Fate::Sending) => "<span class=\"st run\"><i></i>Envoi en cours</span>".to_string(),
        (Step::Received, _) => "<span class=\"st run\"><i></i>En cours</span>".to_string(),
        _ => "<span class=\"st\"><i></i>Fait</span>".to_string(),
    };
    let line = |ok: bool| format!("<span class=\"sep{}\"></span>", if ok { " ok" } else { "" });
    format!(
        "<div class=\"trk\"><span class=\"st ok\"><i></i>Envoyé{}</span>{}{second}{}{third}</div>",
        at(c.sent),
        line(c.received > 0),
        line(c.done > 0)
    )
}

fn click_html(c: &Click, now: u64, clock: &dyn Fn(u64) -> String) -> String {
    let (word, class) = verb(&c.button, c.go);
    let quote = if c.text.trim().is_empty() {
        String::new()
    } else {
        format!("<div class=\"q\">\u{ab} {} \u{bb}</div>", linked(&one_line(&c.text, 220)))
    };
    // The result, in En cours as in Fait: a proof is a link when it is one
    // (`links`), a failure is red, a close without proof amber.
    let res = match (fate(c), step(c, now)) {
        (Fate::Proof(proof), _) => format!("<span class=\"ok\"><b>Preuve :</b> {}</span>", linked(&one_line(proof, 200))),
        (Fate::Failed(why), _) => format!("<span class=\"crit\"><b>Échec :</b> {}</span>", linked(&one_line(why, 200))),
        (Fate::Superseded(why), _) => format!("<span class=\"dim\"><b>Sans objet :</b> {}</span>", linked(&one_line(why, 200))),
        (Fate::Uncertain(why), _) => format!("<span class=\"warn\"><b>Peut-être parti :</b> {}</span>", linked(&one_line(why, 220))),
        (Fate::NoProof, _) => "<span class=\"warn\"><b>Sans preuve :</b> la carte a été fermée, rien ne prouve que l'action a eu lieu</span>".to_string(),
        (Fate::Words(words), Step::Done) => format!("<span><b>Résultat :</b> {}</span>", linked(&one_line(words, 160))),
        // The journal's own word on the delivery, before Kova's reading of the times.
        (_, step) if step != Step::Done && !c.label.is_empty() => format!("<span class=\"warn\"><b>{}</b></span>", esc(&c.label)),
        (_, Step::Late) => "<span>Pas encore remis : il le sera à son prochain outil, ou réveillé s'il dort</span>".to_string(),
        _ => String::new(),
    };
    format!(
        "<div class=\"clk{}\" data-act-card=\"{}\"><div class=\"row\"><div class=\"txt\"><div class=\"t\"><span class=\"verb{class}\">{word}</span>{}</div>{quote}\
         <div class=\"res\"><span class=\"tag\"><i></i>{}</span>{res}</div></div>{}</div></div>",
        if step(c, now) == Step::Late { " warn" } else { "" },
        esc(&c.id),
        linked(&c.title),
        esc(&c.to),
        tracker(c, now, clock),
    )
}

/// Why a task was dropped, in words: the queue's reason, then its `why`.
fn dropped_words(t: &Task) -> String {
    let reason = match t.reason.as_str() {
        "dismissed" => "pas pertinent",
        "nogo" => "no go",
        "superseded" => "sans objet",
        "retiree" => "retirée",
        "ttl" => "expirée",
        "drop" => "lâchée",
        other => other,
    };
    match (reason.is_empty(), t.why.is_empty()) {
        (true, true) => String::new(),
        (false, true) => reason.to_string(),
        (true, false) => t.why.clone(),
        (false, false) => format!("{reason} : {}", t.why),
    }
}

/// Who it waits on: `Thomas : la config` is `Thomas`.
fn waits_on_who(t: &Task) -> String {
    let w = t.waiting_on.split(" : ").next().unwrap_or("").trim();
    if w.is_empty() { "un autre".to_string() } else { one_line(w, 40) }
}

/// The state in words (never a color alone): `En cours`, `À faire`,
/// `Attend Thomas`, `Fait`, `Abandonné`.
fn state_word(t: &Task) -> (String, &'static str) {
    if t.active {
        return ("En cours".to_string(), "en_cours");
    }
    match t.state {
        TaskState::WaitsOther => (format!("Attend {}", waits_on_who(t)), "attend_autre"),
        s => (s.word().to_string(), s.key().0),
    }
}

/// `claap-agent › Ticket+mocks+dev`, or the session holding it.
fn holder(h: &Held, owner: &str) -> String {
    if !h.session.is_empty() {
        return h.session.clone();
    }
    let by = if h.by.is_empty() { owner } else { &h.by };
    let what = if h.desc.is_empty() { &h.run } else { &h.desc };
    format!("{by} \u{203a} {}", one_line(what, 60))
}

fn step_word(kind: &str) -> &'static str {
    match kind {
        "pr" => "PR",
        "ticket" => "Ticket",
        "card" => "Carte",
        _ => "\u{c9}tape",
    }
}

/// One task, folded: title, who holds it (or owns it), the state in words,
/// a flag when its agent ended with nothing proven, its age and its step
/// count. Open: its last steps with time and link, its proof, next action
/// or wait, when it was asked, its id.
fn task_row(t: &Task, now: u64, clock: &dyn Fn(u64) -> String) -> String {
    let (word, key) = state_word(t);
    let who = if t.active && !t.held_by.is_empty() {
        t.held_by.iter().map(|h| holder(h, &t.owner)).collect::<Vec<_>>().join(", ")
    } else {
        t.owner.clone()
    };
    let who = if who.is_empty() { String::new() } else { format!("<span class=\"tag\"><i></i>{}</span>", esc(&who)) };
    let flag = match t.run_over.as_str() {
        "" => String::new(),
        "failed" | "killed" => "<span class=\"warn\"><b>Agent en \u{e9}chec</b>, rien de prouv\u{e9}</span>".to_string(),
        _ if t.state == TaskState::ToDo => "<span class=\"warn\"><b>Travail fini sans preuve</b></span>".to_string(),
        _ => String::new(),
    };
    let since = if t.active { t.held_by.iter().map(|h| h.since).filter(|s| *s > 0).min().unwrap_or(t.created) } else { t.updated };
    let age = crate::cockpit::age(since, now);
    let age = if age.is_empty() { String::new() } else { format!("<span class=\"dim\">{}</span>", esc(&age)) };
    let steps = match t.step_count.max(t.steps.len()) {
        0 => String::new(),
        1 => "<span class=\"dim\">1 \u{e9}tape</span>".to_string(),
        n => format!("<span class=\"dim\">{n} \u{e9}tapes</span>"),
    };
    let put_away = if t.hidden { "<span class=\"dim\">carte rang\u{e9}e, attend sa preuve</span>" } else { "" };
    // Opened.
    let mut more = String::new();
    if !t.steps.is_empty() {
        let items: String = t
            .steps
            .iter()
            .rev()
            .map(|x| {
                let title = if x.title.is_empty() { String::new() } else { format!(" {}", linked(&one_line(&x.title, 120))) };
                format!(
                    "<li><span class=\"dim\">{}</span> <b>{}</b> {}{title}</li>",
                    esc(&clock(x.at)),
                    step_word(&x.kind),
                    linked(&x.reference)
                )
            })
            .collect();
        more.push_str(&format!("<div class=\"lbl\">Derni\u{e8}res \u{e9}tapes</div><ul class=\"stp\">{items}</ul>"));
    }
    let line = |label: &str, text: &str| format!("<div><b>{label} :</b> {}</div>", linked(&one_line(text, 300)));
    match t.state {
        TaskState::Done if !t.proof.is_empty() => more.push_str(&line("Preuve", &t.proof)),
        TaskState::Done => more.push_str("<div><b>Preuve :</b> aucune</div>"),
        TaskState::Dropped => {
            let words = dropped_words(t);
            if !words.is_empty() {
                more.push_str(&line("Raison", &words));
            }
        }
        TaskState::WaitsOther | TaskState::WaitsUser if !t.waiting_on.is_empty() => more.push_str(&line("Attend", &t.waiting_on)),
        _ => {}
    }
    if !t.next.is_empty() && t.state.open() {
        more.push_str(&line("Prochaine action", &t.next));
    }
    if t.active && t.held_by.len() > 1 {
        let list: Vec<String> = t.held_by.iter().map(|h| holder(h, &t.owner)).collect();
        more.push_str(&line("Tenue par", &list.join(", ")));
    }
    let id = if !t.consigne_id.is_empty() { &t.consigne_id } else { &t.card_id };
    let asked = if t.created > 0 { format!("demand\u{e9}e \u{e0} {}", clock(t.created)) } else { String::new() };
    more.push_str(&format!(
        "<div class=\"dim\">{}{}{}</div>",
        esc(&asked),
        if asked.is_empty() || id.is_empty() { "" } else { " \u{b7} " },
        esc(id)
    ));
    format!(
        "<details class=\"tkr\" data-tk=\"row:{}\"><summary class=\"tk\"><div class=\"t\">{}</div><div class=\"res\">{who}<span class=\"w {key}\">{}</span>{flag}{put_away}{age}{steps}</div></summary><div class=\"tkx\">{more}</div></details>",
        esc(&t.id),
        linked(&one_line(&t.title, 200)),
        esc(&word),
    )
}

fn section(head: &str, dot: &str, rows: &[&Task], now: u64, clock: &dyn Fn(u64) -> String) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let body: String = rows.iter().map(|t| task_row(t, now, clock)).collect();
    format!("<div class=\"sec-h\"><span class=\"d {dot}\"></span>{head} <span class=\"k\">{}</span></div><div class=\"box\">{body}</div>", rows.len())
}

/// `To do`, after the user's cards: what the agents have to start, oldest
/// first, a run that ended with nothing proven flagged. Empty when none.
pub fn todo_html(data: &InFlight, scope: Option<Scope>, now: u64, clock: &dyn Fn(u64) -> String) -> String {
    let mut rows: Vec<&Task> = tasks_of(data, scope).filter(|t| to_do(t)).collect();
    rows.sort_by_key(|t| (t.run_over.is_empty(), t.created));
    section("Pour les agents, personne dessus", "info", &rows, now, clock)
}

/// `Active`: the tasks an agent works on now (latest step first), those
/// waiting on someone else, then the user's clicks not over yet.
pub fn active_html(data: &InFlight, scope: Option<Scope>, now: u64, clock: &dyn Fn(u64) -> String) -> String {
    let mut held: Vec<&Task> = tasks_of(data, scope).filter(|t| t.active).collect();
    held.sort_by_key(|t| std::cmp::Reverse(t.steps.last().map(|x| x.at).unwrap_or(0).max(t.held_by.iter().map(|h| h.since).max().unwrap_or(0))));
    let mut waits: Vec<&Task> = tasks_of(data, scope).filter(|t| !t.active && active(t)).collect();
    waits.sort_by_key(|t| std::cmp::Reverse(t.updated));
    let mut out = section("En cours", "info", &held, now, clock);
    out.push_str(&section("En attente d'un autre", "gray", &waits, now, clock));
    let clicks = kept(data, scope, false, now);
    if !clicks.is_empty() {
        out.push_str(&format!("<div class=\"sec-h\"><span class=\"d info\"></span>Tes clics <span class=\"k\">{}</span></div>", clicks.len()));
        for c in clicks {
            out.push_str(&click_html(c, now, clock));
        }
    }
    if out.is_empty() {
        return "<p class=\"empty\">Rien en cours</p>".to_string();
    }
    out
}

/// `Thu 10/12 09:13` in this Mac's zone.
fn day_time(epoch: u64, clock: &dyn Fn(u64) -> String) -> String {
    let date = crate::catchup::local_date(epoch);
    let mut parts = date.split('-').skip(1);
    let (m, d) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    format!("{d}/{m} {}", clock(epoch))
}

/// `Scheduled`: what has a date, the soonest first: snoozed cards, waits
/// until a date, one-shot routines (a follow-up, a reminder), each with
/// the task it serves when the queue knows it.
pub fn scheduled_html(data: &InFlight, scope: Option<Scope>, now: u64, clock: &dyn Fn(u64) -> String) -> String {
    let mut rows: Vec<&Scheduled> = data.scheduled.iter().filter(|x| scope.is_none_or(|s| x.scope == s)).collect();
    rows.sort_by_key(|x| x.at);
    if rows.is_empty() {
        return "<p class=\"empty\">Rien de pr\u{e9}vu</p>".to_string();
    }
    let title_of = |id: &str| tasks_of(data, None).find(|t| t.id == id).map(|t| t.title.clone());
    let body: String = rows
        .iter()
        .map(|x| {
            let kind = match x.kind.as_str() {
                "snooze" => "Plus tard",
                "wait" => "Attente",
                "routine" => "Routine",
                _ => "Date",
            };
            let late = if x.overdue || x.at < now { "<span class=\"warn\"><b>en retard</b></span>" } else { "" };
            let task = match title_of(&x.task_id) {
                Some(t) if t != x.title => format!("<span>pour : {}</span>", linked(&one_line(&t, 120))),
                _ => String::new(),
            };
            let who = if x.who.is_empty() { String::new() } else { format!("<span class=\"tag\"><i></i>{}</span>", esc(&one_line(&x.who, 40))) };
            format!(
                "<div class=\"tk\"><div class=\"t\"><span class=\"when\">{}</span> {}</div><div class=\"res\">{who}<span class=\"w\">{kind}</span>{late}{task}</div></div>",
                esc(&day_time(x.at, clock)),
                linked(&one_line(if x.title.is_empty() { &x.who } else { &x.title }, 200)),
            )
        })
        .collect();
    format!("<div class=\"sec-h\"><span class=\"d info\"></span>\u{c0} venir <span class=\"k\">{}</span></div><div class=\"box\">{body}</div>", rows.len())
}

/// `Done`: the tasks done or dropped in the queue's window (7 days), the
/// latest first, each with its proof or reason. From an older queue
/// without tasks: the clicks over, as before.
pub fn done_html(data: &InFlight, scope: Option<Scope>, now: u64, clock: &dyn Fn(u64) -> String) -> String {
    if data.tasks.is_none() {
        let clicks = kept(data, scope, true, now);
        if clicks.is_empty() {
            return "<p class=\"empty\">Rien de fait ces derni\u{e8}res 24 h</p>".to_string();
        }
        let mut out = format!("<div class=\"sec-h\"><span class=\"d ok\"></span>Fait <span class=\"k\">{}</span></div>", clicks.len());
        for c in clicks {
            out.push_str(&click_html(c, now, clock));
        }
        return out;
    }
    let mut done: Vec<&Task> = tasks_of(data, scope).filter(|t| t.state == TaskState::Done).collect();
    done.sort_by_key(|t| std::cmp::Reverse(t.updated));
    let mut dropped: Vec<&Task> = tasks_of(data, scope).filter(|t| t.state == TaskState::Dropped).collect();
    dropped.sort_by_key(|t| std::cmp::Reverse(t.updated));
    let out = section("Fait", "ok", &done, now, clock) + &section("Abandonn\u{e9}", "gray", &dropped, now, clock);
    if out.is_empty() { "<p class=\"empty\">Rien de fait ces 7 derniers jours</p>".to_string() } else { out }
}

/// The sessions with open work, for the launch waker: the owners of the
/// tasks an agent has to act on or that wait on someone else, and the
/// sessions that say they work.
pub fn open_owners_of(data: &InFlight) -> std::collections::HashSet<String> {
    let tasks = data.tasks.iter().flatten().filter(|t| matches!(t.state, TaskState::ToDo | TaskState::WaitsOther)).map(|t| t.owner.clone());
    let working = data.agents.iter().filter(|a| a.state == "working").map(|a| a.name.clone());
    tasks.chain(working).filter(|n| !n.trim().is_empty()).collect()
}

/// `open_owners_of` what the in-flight command prints, read now with
/// `deadline`. Empty when it does not answer in time or cannot be read.
pub fn open_owners(deadline: std::time::Duration) -> std::collections::HashSet<String> {
    let argv = COMMAND.read().clone();
    let Some((bin, args)) = argv.split_first() else { return Default::default() };
    match crate::exec::run_with_deadline(std::process::Command::new(bin).args(args), deadline) {
        Ok(out) if out.status.success() => parse(&String::from_utf8_lossy(&out.stdout)).map(|d| open_owners_of(&d)).unwrap_or_default(),
        Ok(out) => {
            log::warn!("Launch wake: the queue exited with {}, the chiefs only", out.status);
            Default::default()
        }
        Err(e) => {
            log::warn!("Launch wake: {e}, the chiefs only");
            Default::default()
        }
    }
}

// ---------------------------------------------------------------
// Reading
// ---------------------------------------------------------------

static COMMAND: RwLock<Vec<String>> = RwLock::new(Vec::new());
static CACHE: RwLock<Option<Arc<InFlight>>> = RwLock::new(None);
static FILLED_AT: AtomicU64 = AtomicU64::new(0);
static REFRESHING: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Adopt the configured command; an empty one turns the filter's list off.
pub fn set_command(argv: &[String]) {
    if *COMMAND.read() == argv {
        return;
    }
    *COMMAND.write() = argv.to_vec();
    *CACHE.write() = None;
    GENERATION.fetch_add(1, Ordering::Relaxed);
    FILLED_AT.store(0, Ordering::Relaxed);
}

/// The list as last read, and a read in the background once it aged out.
/// `None` while off or before the first read lands.
pub fn snapshot() -> Option<Arc<InFlight>> {
    let argv = COMMAND.read().clone();
    if argv.is_empty() {
        return None;
    }
    let age = now_secs().saturating_sub(FILLED_AT.load(Ordering::Relaxed));
    if age >= MAX_AGE_SECS && !REFRESHING.swap(true, Ordering::AcqRel) {
        let generation = GENERATION.load(Ordering::Relaxed);
        std::thread::spawn(move || {
            let read = read(&argv);
            if GENERATION.load(Ordering::Relaxed) == generation {
                if let Some(data) = read {
                    *CACHE.write() = Some(Arc::new(data));
                }
                FILLED_AT.store(now_secs(), Ordering::Relaxed);
            }
            REFRESHING.store(false, Ordering::Release);
        });
    }
    CACHE.read().clone()
}

/// Read again on the next `snapshot`: the filter was switched on.
pub fn refresh() {
    FILLED_AT.store(0, Ordering::Relaxed);
}

fn read(argv: &[String]) -> Option<InFlight> {
    let (bin, args) = argv.split_first()?;
    if !Path::new(bin).is_file() {
        log::warn!("inflight: {bin} is not a file");
        return None;
    }
    let out = match crate::exec::run_with_deadline(std::process::Command::new(bin).args(args), READ_DEADLINE) {
        Ok(out) => out,
        Err(e) => {
            log::warn!("inflight: {e}");
            return None;
        }
    };
    if !out.status.success() {
        log::warn!("inflight: {bin} exited with {}", out.status);
        return None;
    }
    let data = parse(&String::from_utf8_lossy(&out.stdout));
    if data.is_none() {
        log::warn!("inflight: cannot read the list");
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
 "clicks": [
  {"act_id": "c-1", "id": "a-1", "scope": "pro", "button": "instruct", "title": "Réponse à <Alex>",
   "text": "il a répondu depuis,\n mets à jour", "to": "claap-agent",
   "sent": "2026-11-10T14:46:35+01:00", "received": "2026-11-10T14:47:00+01:00", "done": "2026-11-10T14:49:54+01:00",
   "result": "carte mise à jour"},
  {"act_id": "c-2", "id": "a-2", "scope": "pro", "button": "Valider", "title": "Mail à Sam", "text": null,
   "to": "claap-agent", "sent": "2026-11-10T14:48:01+01:00", "received": "2026-11-10T14:48:02+01:00", "done": null},
  {"act_id": "c-3", "id": "a-3", "scope": "perso", "button": "instruct", "title": "Montre", "text": "teste",
   "to": "watch-app", "sent": "2026-11-10T15:02:00+01:00", "received": null, "done": null},
  {"act_id": "c-4", "title": "no button"}
 ],
 "agents": [
  {"name": "builder", "state": "done", "doing": "x", "consignes": [{"id": "k-1", "text": "Un filtre de plus"}]},
  {"name": "claap-agent", "state": null, "doing": null, "consignes": []},
  {"name": "idle", "state": "awaiting-you", "doing": "rien", "consignes": []}
 ],
 "waiting_others": 11
}"#;

    fn at(ts: &str) -> u64 {
        crate::attention::epoch_of(ts).unwrap()
    }

    #[test]
    fn the_cli_answer_parses_and_a_click_without_button_is_skipped() {
        let data = parse(SAMPLE).expect("parses");
        assert_eq!(data.clicks.len(), 3);
        assert_eq!(data.clicks[2].scope, Scope::Perso);
        assert_eq!(data.clicks[1].done, 0);
        assert_eq!(data.agents[0].consignes, ["Un filtre de plus"]);
        assert_eq!(data.waiting_others, 11);
        assert_eq!(parse("[]"), None);
    }

    #[test]
    fn a_click_steps_from_sent_to_done_and_turns_late_when_not_received() {
        let data = parse(SAMPLE).unwrap();
        let now = at("2026-11-10T15:10:00+01:00");
        assert_eq!(step(&data.clicks[0], now), Step::Done);
        assert_eq!(step(&data.clicks[1], now), Step::Received);
        assert_eq!(step(&data.clicks[2], now), Step::Late);
        assert_eq!(step(&data.clicks[2], at("2026-11-10T15:02:30+01:00")), Step::Sent);
    }

    #[test]
    fn the_list_shows_the_tracker_escaped_and_the_scope_filter_keeps_one_side() {
        let data = parse(SAMPLE).unwrap();
        let now = at("2026-11-10T15:10:00+01:00");
        let clock = |t: u64| crate::catchup::clock(t, 3600);
        // Both views together: the done click sits in `Fait (24 h)`.
        let html = active_html(&data, None, now, &clock) + &done_html(&data, None, now, &clock);
        assert!(html.contains("Réponse à &lt;Alex&gt;"), "{html}");
        assert!(html.contains("\u{ab} il a répondu depuis, mets à jour \u{bb}"), "{html}");
        assert!(html.contains("<span class=\"st ok\"><i></i>Fait <em>14h49</em></span>"), "{html}");
        assert!(html.contains("<b>Résultat :</b> carte mise à jour"));
        assert!(html.contains("<span class=\"st run\"><i></i>En cours</span>"));
        assert!(html.contains("class=\"clk warn\"") && html.contains("Pas encore reçu <em>8 min</em>"), "{html}");
        let pro = active_html(&data, Some(Scope::Pro), now, &clock);
        assert!(!pro.contains("Montre") && pro.contains("Mail à Sam"));
    }

    #[test]
    fn en_cours_keeps_only_what_moves_fait_keeps_the_rest() {
        let mut data = parse(SAMPLE).unwrap();
        let now = at("2026-11-10T15:10:00+01:00");
        let clock = |t: u64| crate::catchup::clock(t, 3600);
        let mut withdrawn = data.clicks[1].clone();
        withdrawn.id = "c-x".into();
        withdrawn.button = "dismissed".into();
        withdrawn.title = "Carte retirée".into();
        data.clicks.push(withdrawn);
        let live = active_html(&data, None, now, &clock);
        assert!(!live.contains("Alex"), "a done click leaves En cours: {live}");
        assert!(!live.contains("Carte retirée"), "Retiré never shows in En cours");
        assert!(live.contains("Tes clics <span class=\"k\">2</span>"), "{live}");
        let done = done_html(&data, None, now, &clock);
        assert!(done.contains("Alex") && done.contains("Carte retirée"), "{done}");
        
        
    }

    #[test]
    fn a_click_s_title_instruction_and_result_and_an_agent_s_lines_carry_their_links() {
        let data = parse(
            r#"{"clicks":[{"act_id":"c-1","id":"a-1","scope":"pro","button":"instruct","title":"Read /tmp/plan.md for CLA-12","from":"pm",
                "text":"see https://x.io/a and #12345","to":"pm","sent":"2026-11-10T10:00:00+01:00","received":"2026-11-10T10:00:05+01:00",
                "done":"2026-11-10T10:05:00+01:00","result":"written to ~/out/report.html"}],
               "agents":[{"name":"pm","state":"working","doing":"plan in /tmp/plan.md","since":"2026-11-10T10:00:00+01:00",
                "consignes":[{"id":"k-1","text":"ticket CLA-7 <first>","ts":"2026-11-10T10:00:00+01:00"}]}]}"#,
        )
        .expect("inflight json");
        let now = crate::attention::epoch_of("2026-11-10T10:06:00+01:00").unwrap();
        let done = done_html(&data, None, now, &|_| String::new());
        assert!(done.contains(r##"Read <a href="#" class="path" data-path="/tmp/plan.md">/tmp/plan.md</a> for <a href="https://linear.app/claap/issue/CLA-12">CLA-12</a>"##), "{done}");
        assert!(done.contains(r#"see <a href="https://x.io/a">https://x.io/a</a> and <a href="https://github.com/claap-app/claap/pull/12345">#12345</a>"#), "{done}");
        assert!(done.contains(r##"written to <a href="#" class="path" data-path="~/out/report.html">~/out/report.html</a>"##), "{done}");
    }

    #[test]
    fn a_go_shows_its_proof_its_failure_or_that_nothing_proves_it() {
        let data = parse(
            r#"{"clicks":[
              {"act_id":"c-1","id":"a-1","scope":"pro","button":"Valider","title":"Send the plan","to":"pm","go":true,
               "sent":"2026-11-10T10:00:00+01:00","received":"2026-11-10T10:00:05+01:00","done":"2026-11-10T10:05:00+01:00","result":"preuve : https://x.slack.com/archives/C1/p17"},
              {"act_id":"c-2","id":"a-2","scope":"pro","button":"Valider","title":"Send the mail","to":"pm","go":true,
               "sent":"2026-11-10T10:00:00+01:00","received":"2026-11-10T10:00:05+01:00","done":null,"result":"échec : mailbox <full>"},
              {"act_id":"c-3","id":"a-3","scope":"pro","button":"instruct","title":"Post it","text":"envoie direct","to":"pm","go":"explicit",
               "sent":"2026-11-10T10:00:00+01:00","received":"2026-11-10T10:00:05+01:00","done":null,"result":"carte fermée sans preuve"},
              {"act_id":"c-4","id":"a-4","scope":"pro","button":"instruct","title":"Change it","text":"plus court","to":"pm","go":false,
               "sent":"2026-11-10T10:00:00+01:00","received":"2026-11-10T10:00:05+01:00","done":"2026-11-10T10:05:00+01:00","result":"carte mise à jour"}
            ]}"#,
        )
        .expect("inflight json");
        assert_eq!(data.clicks.iter().map(|c| c.go).collect::<Vec<_>>(), [true, true, true, false]);
        assert_eq!(fate(&data.clicks[0]), Fate::Proof("https://x.slack.com/archives/C1/p17"));
        assert_eq!(fate(&data.clicks[1]), Fate::Failed("mailbox <full>"));
        assert_eq!(fate(&data.clicks[2]), Fate::NoProof);
        assert_eq!(fate(&data.clicks[3]), Fate::Words("carte mise à jour"));
        let now = crate::attention::epoch_of("2026-11-10T10:06:00+01:00").unwrap();
        // Fait: only what is proven or over.
        let done = done_html(&data, None, now, &|_| String::new());
        assert!(done.contains(r#"<span class="ok"><b>Preuve :</b> <a href="https://x.slack.com/archives/C1/p17">https://x.slack.com/archives/C1/p17</a></span>"#), "{done}");
        assert!(done.contains("<b>Résultat :</b> carte mise à jour") && !done.contains("Échec") && !done.contains("Sans preuve"), "{done}");
        // En cours: the failure in red, the close without proof in amber, both said.
        let list = active_html(&data, None, now, &|_| String::new());
        assert!(list.contains(r#"<span class="crit"><b>Échec :</b> mailbox &lt;full&gt;</span>"#) && list.contains(r#"<span class="st crit"><i></i>Échec</span>"#), "{list}");
        assert!(list.contains(r#"<span class="warn"><b>Sans preuve :</b>"#) && list.contains(r#"<span class="st warn"><i></i>Sans preuve</span>"#), "{list}");
        assert!(list.contains(r#"<span class="verb">Go</span>"#), "an instruction that is a go: {list}");
    }

    /// The six ends the queue names (`outcome`), real shapes of 10/11.
    #[test]
    fn the_queue_s_outcome_decides_and_a_superseded_click_is_neither_done_nor_proven() {
        let click = |n: u8, outcome: &str, done: bool, result: &str| {
            format!(
                r#"{{"act_id":"c-{n}","id":"a-{n}","scope":"pro","button":"Valider","title":"T{n}","to":"pm","go":true,"sent":"2026-11-10T10:00:00+01:00","received":"2026-11-10T10:00:05+01:00","done":{},"result":{},"outcome":"{outcome}"}}"#,
                if done { "\"2026-11-10T10:05:00+01:00\"" } else { "null" },
                serde_json::to_string(result).unwrap()
            )
        };
        let raw = format!(
            r#"{{"clicks":[{},{},{},{},{},{}]}}"#,
            click(1, "proof", true, "preuve : Slack DM https://x.slack.com/archives/D1/p17"),
            click(2, "superseded", true, "sans objet : Robin lui a répondu lui-même (https://x.slack.com/archives/D1/p18)"),
            click(3, "failed", false, "échec : canal archivé"),
            click(4, "no_proof", false, "carte fermée sans preuve"),
            click(5, "done", true, "carte mise à jour"),
            click(6, "dismissed", true, "retrait transmis"),
        );
        let data = parse(&raw).expect("inflight json");
        assert_eq!(fate(&data.clicks[0]), Fate::Proof("Slack DM https://x.slack.com/archives/D1/p17"));
        assert_eq!(fate(&data.clicks[1]), Fate::Superseded("Robin lui a répondu lui-même (https://x.slack.com/archives/D1/p18)"));
        assert_eq!(fate(&data.clicks[2]), Fate::Failed("canal archivé"));
        assert_eq!(fate(&data.clicks[3]), Fate::NoProof);
        assert_eq!((fate(&data.clicks[4]), fate(&data.clicks[5])), (Fate::Words("carte mise à jour"), Fate::Words("retrait transmis")));
        // A send by the command itself: on its way, then maybe gone.
        let mut code = data.clicks[3].clone();
        code.outcome = "uncertain".into();
        code.result = "peut-être parti : timeout ; vérification dans Slack, sinon C'est parti ou Renvoyer".into();
        assert_eq!(fate(&code), Fate::Uncertain("timeout ; vérification dans Slack, sinon C'est parti ou Renvoyer"));
        code.outcome = "sending".into();
        assert_eq!(fate(&code), Fate::Sending);
        // The field wins over the text; without it, the text is read as before.
        let mut odd = data.clicks[0].clone();
        odd.outcome = "superseded".into();
        assert!(matches!(fate(&odd), Fate::Superseded(_)), "the queue's word, whatever the text starts with");
        odd.outcome = String::new();
        odd.result = "sans objet : plus besoin".into();
        assert_eq!(fate(&odd), Fate::Superseded("plus besoin"), "an older queue: the text");
        let now = crate::attention::epoch_of("2026-11-10T10:06:00+01:00").unwrap();
        let done = done_html(&data, None, now, &|_| String::new());
        // Sans objet: in Fait, grey, its reason linked, never `Fait` nor `Preuve`.
        let row = done.split("<div class=\"clk").find(|r| r.contains("T2")).expect("the superseded click is in Fait");
        assert!(row.contains(r#"<span class="dim"><b>Sans objet :</b> Robin lui a répondu lui-même (<a href="https://x.slack.com/archives/D1/p18">"#), "{row}");
        assert!(row.contains(r#"<span class="st"><i></i>Sans objet</span>"#) && !row.contains("Fait") && !row.contains("Preuve"), "{row}");
        assert!(done.contains("<b>Preuve :</b> Slack DM <a href=") && done.contains("carte mise à jour") && done.contains("retrait transmis"));
        let list = active_html(&data, None, now, &|_| String::new());
        assert!(list.contains("<b>Échec :</b> canal archivé") && list.contains("<b>Sans preuve :</b>") && !list.contains("Sans objet"), "{list}");
    }

    /// The four tabs on the queue's tasks, shaped as `attn inflight --json`
    /// prints them since 09/12 (runs, held_by, steps, run_over, scheduled).
    const TABS: &str = r#"{"source":"tasks","clicks":[],"agents":[],"done_days":7,"tasks":[
      {"id":"t-k-8e1a2e","state":"a_faire","scope":"pro","title":"Créer le ticket du toggle <Desktop>","owner":"claap-agent",
       "created_at":"2026-12-09T20:56:35+01:00","updated_at":"2026-12-09T20:56:35+01:00","consigne_id":"k-8e1a2e","src":"m-bef276",
       "en_cours":true,"held_by":[{"run":"a2e35863c33f16ddc","desc":"Ticket+mocks+dev: show desktop UI","by":"claap-agent","since":"2026-12-09T20:56:24+01:00"}],
       "steps":[{"ts":"2026-12-09T21:02:00+01:00","kind":"ticket","ref":"CLA-10863","title":"Toggle"},
                {"ts":"2026-12-09T21:09:00+01:00","kind":"pr","ref":"https://github.com/claap-app/claap/pull/14750"}],"step_count":2,
       "runs":[{"run":"a2e35863c33f16ddc","live":true}]},
      {"id":"t-k-1","state":"a_faire","scope":"pro","title":"Nobody on it","owner":"claap-agent","created_at":"2026-12-09T10:00:00+01:00",
       "en_cours":false,"held_by":[],"steps":[],"step_count":0,"runs":[]},
      {"id":"t-k-2","state":"a_faire","scope":"pro","title":"Agent ended","owner":"claap-agent","created_at":"2026-12-09T11:00:00+01:00",
       "en_cours":false,"run_over":{"status":"completed","run":"r1"},"runs":[{"run":"r1","live":false,"status":"completed"}]},
      {"id":"t-k-3","state":"attend_autre","scope":"pro","title":"Config de prod","owner":"claap-agent","waiting_on":"Thomas : la config","updated_at":"2026-12-09T12:00:00+01:00"},
      {"id":"t-k-4","state":"attend_autre","scope":"pro","title":"Relance datée","owner":"claap-agent","waiting_on":"Julien : réponse","until":"2026-12-11T09:00:00+01:00"},
      {"id":"t-a-5","state":"attend_robin","scope":"pro","title":"Card for Robin","owner":"claap-agent"},
      {"id":"t-k-6","state":"fait","scope":"perso","title":"Done perso","owner":"perso-agent","proof":"CLA-1","updated_at":"2026-12-05T12:00:00+01:00"},
      {"id":"t-k-7","state":"abandonne","scope":"pro","title":"Dropped","owner":"claap-agent","reason":"superseded","why":"plus besoin"},
      {"id":"t-k-8","state":"a_faire","scope":"perso","title":"Perso to do","owner":"perso-agent"}],
     "scheduled":[
      {"kind":"routine","at":"2026-12-14T09:13:00+01:00","scope":"pro","title":"Relance Thomas","who":"relance-thomas","task_id":"t-k-1"},
      {"kind":"snooze","at":"2026-12-10T09:00:00+01:00","scope":"pro","title":"Plus tard <x>","who":"claap-agent","card_id":"a-5"},
      {"kind":"wait","at":"2026-12-11T09:00:00+01:00","scope":"pro","title":"Relance datée","who":"Julien : réponse","task_id":"t-k-4"},
      {"kind":"routine","at":"2026-12-12T09:00:00+01:00","scope":"perso","title":"Perso routine","who":"r"}]}"#;

    #[test]
    fn to_do_lists_the_agents_tasks_nobody_holds_and_flags_a_run_over_without_proof() {
        let data = parse(TABS).expect("parses");
        let now = at("2026-12-09T21:10:00+01:00");
        let clock = |t: u64| crate::catchup::clock(t, 3600);
        let t = &data.tasks.as_ref().unwrap()[0];
        assert!(t.active && t.held_by[0].run == "a2e35863c33f16ddc" && t.steps.len() == 2 && t.step_count == 2);
        let html = todo_html(&data, None, now, &clock);
        assert!(html.contains("Nobody on it") && html.contains("Agent ended") && html.contains("Perso to do"), "{html}");
        assert!(!html.contains("toggle") && !html.contains("Config de prod") && !html.contains("Card for Robin"), "{html}");
        assert!(html.contains("<b>Travail fini sans preuve</b>"), "{html}");
        assert!(html.find("Agent ended").unwrap() < html.find("Nobody on it").unwrap(), "the flagged one first");
        assert_eq!((todo_count(&data, None), todo_count(&data, Some(Scope::Pro))), (3, 2));
        assert!(!todo_html(&data, Some(Scope::Pro), now, &clock).contains("Perso to do"));
    }

    #[test]
    fn active_shows_who_holds_it_its_steps_and_who_the_others_wait_on() {
        let data = parse(TABS).unwrap();
        let now = at("2026-12-09T21:10:00+01:00");
        let clock = |t: u64| crate::catchup::clock(t, 3600);
        let html = active_html(&data, None, now, &clock);
        assert!(html.contains("Créer le ticket du toggle &lt;Desktop&gt;"), "escaped: {html}");
        assert!(html.contains("<span class=\"tag\"><i></i>claap-agent \u{203a} Ticket+mocks+dev: show desktop UI</span><span class=\"w en_cours\">En cours</span>"), "{html}");
        assert!(html.contains("2 \u{e9}tapes") && html.contains("<b>Ticket</b> <a href=\"https://linear.app/claap/issue/CLA-10863\">CLA-10863</a>"), "{html}");
        assert!(html.contains("<b>PR</b> <a href=\"https://github.com/claap-app/claap/pull/14750\">"), "{html}");
        assert!(html.find("<b>PR</b>").unwrap() < html.find("<b>Ticket</b>").unwrap(), "latest step first");
        assert!(html.contains("data-tk=\"row:t-k-8e1a2e\"") && html.contains("k-8e1a2e</div>"), "opens in place, keeps open: {html}");
        assert!(html.contains("<span class=\"w attend_autre\">Attend Thomas</span>"), "{html}");
        assert!(!html.contains("Relance datée"), "a dated wait is in Scheduled");
        assert!(!html.contains("Nobody on it") && !html.contains("Done perso"));
    }

    #[test]
    fn scheduled_is_by_date_with_its_kind_in_words_and_done_has_proof_or_reason() {
        let data = parse(TABS).unwrap();
        let now = at("2026-12-09T21:10:00+01:00");
        let clock = |t: u64| crate::catchup::clock(t, 3600);
        let html = scheduled_html(&data, Some(Scope::Pro), now, &clock);
        let (a, b, c) = (html.find("Plus tard &lt;x&gt;").unwrap(), html.find("Relance datée").unwrap(), html.find("Relance Thomas").unwrap());
        assert!(a < b && b < c, "by date: {html}");
        assert!(html.contains("<span class=\"w\">Routine</span>") && html.contains("pour : Nobody on it") && !html.contains("Perso routine"), "{html}");
        assert!(scheduled_html(&InFlight::default(), None, now, &clock).contains("Rien de pr\u{e9}vu"));
        let done = done_html(&data, None, now, &clock);
        assert!(done.contains("<b>Preuve :</b> <a href=\"https://linear.app/claap/issue/CLA-1\">CLA-1</a>") && done.contains("<b>Raison :</b> sans objet : plus besoin"), "{done}");
        assert!(done.contains("<span class=\"w fait\">Fait</span>") && !done.contains("Nobody on it"));
    }

    #[test]
    fn an_older_queue_without_the_new_fields_still_reads() {
        let data = parse(r#"{"clicks":[],"agents":[],"tasks":[{"id":"t","state":"a_faire","title":"x","owner":"pm"},{"id":"t-x","state":"later","title":"y"}]}"#).unwrap();
        let t = &data.tasks.as_ref().unwrap();
        assert_eq!(t.len(), 1, "an unknown state is skipped alone");
        assert!(!t[0].active && t[0].held_by.is_empty() && data.scheduled.is_empty());
        assert_eq!(todo_count(&data, None), 1);
        assert!(active_html(&data, None, 0, &|_| String::new()).contains("Rien en cours"));
        let mut owners: Vec<String> = open_owners_of(&parse(r#"{"clicks":[],"agents":[{"name":"qa","state":"working"}],"tasks":[
            {"id":"t","state":"a_faire","title":"x","owner":"pm"},{"id":"u","state":"attend_autre","title":"x","owner":"dev"},
            {"id":"w","state":"fait","title":"x","owner":"done"}]}"#).unwrap()).into_iter().collect();
        owners.sort();
        assert_eq!(owners, ["dev", "pm", "qa"]);
    }

    #[test]
    fn nothing_in_flight_says_so() {
        let empty = InFlight::default();
        assert!(active_html(&empty, None, 0, &|_| String::new()).contains("Rien en cours"));
    }
    #[test]
    fn a_click_shows_the_journal_s_word_on_its_delivery() {
        let now = at("2026-11-10T15:10:00+01:00");
        let data = parse(
            r#"{"clicks":[
              {"act_id":"c-1","id":"a-1","scope":"pro","button":"ask","title":"T","text":"pourquoi ?","to":"pm","sent":"2026-11-10T15:00:00+01:00","label":"non remis"},
              {"act_id":"c-2","id":"a-2","scope":"pro","button":"ask","title":"T","to":"pm","sent":"2026-11-10T15:00:00+01:00","received":"2026-11-10T15:00:05+01:00","label":"sans réponse"},
              {"act_id":"c-3","id":"a-3","scope":"pro","button":"go","title":"T","to":"pm","sent":"2026-11-10T15:00:00+01:00","label":null}],"agents":[]}"#,
        )
        .unwrap();
        assert_eq!(data.clicks.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["non remis", "sans réponse", ""]);
        let html = active_html(&data, None, now, &|_| "15:00".to_string());
        assert!(html.contains("<span class=\"warn\"><b>non remis</b></span>") && html.contains("<b>sans réponse</b>"), "{html}");
        assert_eq!(html.matches("Pas encore remis : il le sera").count(), 1, "the journal's word replaces Kova's own, which the click without a label keeps: {html}");
        assert!(html.contains(">Demande</span>") && html.contains(">Go</span>"), "{html}");
    }

}
