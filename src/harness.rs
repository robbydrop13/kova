//! The Harness view's files: what steers the agent sessions on this Mac
//! (rules, skills, agents, hooks and settings, routine prompts, memories), as
//! a tree the sidebar lists and the side panel edits.
//!
//! Which files: the sections of `~/.config/kova/harness.toml`, or a default
//! set under `~/.claude` when that file does not exist. An entry is a file, a
//! folder, or a path with one `*` component: `~/.claude/skills/*` lists each
//! skill as its own node, `~/.claude/projects/*/memory` each project's memory
//! folder, named after what the star matched.
//!
//! Only text files a person edits are listed (`EDITABLE`), hidden entries and
//! build folders are skipped, and a folder with nothing to edit is left out.
//! `save` writes a file only when the side panel's page says what it read is
//! still what is on disk (`digest`), through a temporary file and a rename,
//! onto the symlink's target so the link stays a link. The panel only saves a
//! path the current tree lists (`lists`): a page cannot write anywhere else.
//!
//! Pure and tested except `snapshot`, which caches a scan for the tick.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

/// The extensions listed, lower case: text a person edits.
pub const EDITABLE: &[&str] =
    &["md", "markdown", "txt", "json", "toml", "yaml", "yml", "sh", "zsh", "bash", "py", "js", "mjs", "ts"];
/// Folders never walked into.
const SKIPPED_DIRS: &[&str] = &["node_modules", "__pycache__", "target", "archive", "logs", "state"];
/// How deep a folder is walked under its listed node.
const MAX_DEPTH: usize = 4;
/// At most this many nodes in the whole tree: a misconfigured `~` stays cheap.
const MAX_NODES: usize = 4000;
/// The largest file the panel edits.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// How often `snapshot` scans the disk again.
const REFRESH: Duration = Duration::from_secs(3);

// ---------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SectionConf {
    pub name: String,
    #[serde(default)]
    pub paths: Vec<String>,
    /// File or folder names never listed in this section, at any depth
    /// (`synced` for the skills an app copies in).
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Deserialize)]
struct ConfFile {
    #[serde(default)]
    section: Vec<SectionConf>,
}

/// `~/.config/kova/harness.toml`.
pub fn config_path(home: &Path) -> PathBuf {
    home.join(".config/kova/harness.toml")
}

/// The sections a `harness.toml` declares, in its order.
pub fn parse(raw: &str) -> Result<Vec<SectionConf>, String> {
    let file: ConfFile = toml::from_str(raw).map_err(|e| e.to_string())?;
    for s in &file.section {
        if s.name.trim().is_empty() {
            return Err("a [[section]] needs a name".into());
        }
    }
    Ok(file.section)
}

/// What Claude Code reads under `~/.claude`, when no `harness.toml` says otherwise.
pub fn default_sections() -> Vec<SectionConf> {
    let s = |name: &str, paths: &[&str]| SectionConf {
        name: name.into(),
        paths: paths.iter().map(|p| p.to_string()).collect(),
        exclude: Vec::new(),
    };
    vec![
        s("Rules", &["~/.claude/CLAUDE.md"]),
        s("Skills", &["~/.claude/skills/*"]),
        s("Agents", &["~/.claude/agents/*"]),
        s("Hooks and settings", &["~/.claude/settings.json", "~/.claude/settings.local.json", "~/.claude/hooks/*"]),
        s("Routines", &["~/.claude/routines/prompts/*"]),
        s("Memories", &["~/.claude/projects/*/memory"]),
    ]
}

/// The user's sections, or the default set; a broken file says why in the log
/// and falls back to the default.
pub fn load_sections(home: &Path) -> Vec<SectionConf> {
    match std::fs::read_to_string(config_path(home)) {
        Ok(raw) => parse(&raw).unwrap_or_else(|e| {
            log::warn!("harness: {} is invalid ({}), showing the default files", config_path(home).display(), e);
            default_sections()
        }),
        Err(_) => default_sections(),
    }
}

// ---------------------------------------------------------------
// The tree
// ---------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Dir { name: String, path: PathBuf, children: Vec<Node> },
    File { name: String, path: PathBuf },
}

impl Node {
    pub fn name(&self) -> &str {
        match self {
            Node::Dir { name, .. } | Node::File { name, .. } => name,
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Node::Dir { path, .. } | Node::File { path, .. } => path,
        }
    }

    /// How many files under this node, itself included.
    pub fn files(&self) -> usize {
        match self {
            Node::File { .. } => 1,
            Node::Dir { children, .. } => children.iter().map(Node::files).sum(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub nodes: Vec<Node>,
}

impl Section {
    pub fn files(&self) -> usize {
        self.nodes.iter().map(Node::files).sum()
    }
}

/// Whether the panel edits a file of this name.
pub fn editable(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| EDITABLE.contains(&e.as_str()))
}

/// `~` expanded; `None` for a relative path (the config names absolute ones).
fn expand_home(raw: &str, home: &Path) -> Option<PathBuf> {
    let raw = raw.trim();
    let path = if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    };
    path.is_absolute().then_some(path)
}

/// A Claude project folder's name (`-Users-me-work-app`) read back as the
/// path under home it encodes (`work-app`): the memory folders are named so.
pub fn pretty_project(name: &str, home: &Path) -> String {
    let encoded: String =
        home.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    if name == encoded {
        return "~".into();
    }
    match name.strip_prefix(&format!("{}-", encoded)) {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => name.to_string(),
    }
}

/// The paths an entry names, each with the name its node shows: the file or
/// folder's own name, or what the `*` matched.
pub fn expand(raw: &str, home: &Path, exclude: &[String]) -> Vec<(String, PathBuf)> {
    let Some(path) = expand_home(raw, home) else { return Vec::new() };
    let parts: Vec<_> = path.components().collect();
    let Some(star) = parts.iter().position(|c| c.as_os_str() == "*") else {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return if path.exists() { vec![(name, path)] } else { Vec::new() };
    };
    let base: PathBuf = parts[..star].iter().collect();
    let rest: PathBuf = parts[star + 1..].iter().collect();
    let Ok(entries) = std::fs::read_dir(&base) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let matched = e.file_name().to_string_lossy().into_owned();
            if matched.starts_with('.') || SKIPPED_DIRS.contains(&matched.as_str()) || exclude.contains(&matched) {
                return None;
            }
            let full = if rest.as_os_str().is_empty() { e.path() } else { e.path().join(&rest) };
            full.exists().then(|| (pretty_project(&matched, home), full))
        })
        .collect();
    out.sort_by_key(|(name, _)| name.to_lowercase());
    out
}

/// A folder's editable files and the folders that hold some, folders first.
fn scan_dir(dir: &Path, depth: usize, budget: &mut usize, exclude: &[String]) -> Vec<Node> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in entries {
        if *budget == 0 {
            break;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || exclude.contains(&name) {
            continue;
        }
        let path = e.path();
        // Follows a symlink: a skill linked in from elsewhere is listed.
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.is_dir() {
            if depth >= MAX_DEPTH || SKIPPED_DIRS.contains(&name.as_str()) {
                continue;
            }
            let children = scan_dir(&path, depth + 1, budget, exclude);
            if !children.is_empty() {
                *budget = budget.saturating_sub(1);
                dirs.push(Node::Dir { name, path, children });
            }
        } else if meta.is_file() && editable(&path) {
            *budget = budget.saturating_sub(1);
            files.push(Node::File { name, path });
        }
    }
    dirs.extend(files);
    dirs
}

/// One entry's node: an editable file, or a folder that holds some.
fn node_for(name: String, path: PathBuf, budget: &mut usize, exclude: &[String]) -> Option<Node> {
    let meta = std::fs::metadata(&path).ok()?;
    if meta.is_dir() {
        let children = scan_dir(&path, 1, budget, exclude);
        (!children.is_empty()).then_some(Node::Dir { name, path, children })
    } else {
        (meta.is_file() && editable(&path)).then_some(Node::File { name, path })
    }
}

/// Top-level files that share a name (`CLAUDE.md` three times) show their
/// folder too: `Claap/CLAUDE.md`.
fn disambiguate(nodes: &mut [Node]) {
    let names: Vec<String> = nodes.iter().map(|n| n.name().to_string()).collect();
    for node in nodes.iter_mut() {
        let shared = names.iter().filter(|n| *n == node.name()).count() > 1;
        if let (true, Node::File { name, path }) = (shared, node) {
            if let Some(parent) = path.parent().and_then(|p| p.file_name()) {
                *name = format!("{}/{}", parent.to_string_lossy(), name);
            }
        }
    }
}

/// The tree the sections name. A file or folder already listed (through a
/// symlink, or twice in the config) is listed once, where it first appears.
pub fn scan(sections: &[SectionConf], home: &Path) -> Vec<Section> {
    let mut budget = MAX_NODES;
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for conf in sections {
        let mut nodes = Vec::new();
        for raw in &conf.paths {
            for (name, path) in expand(raw, home, &conf.exclude) {
                let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if seen.contains(&real) {
                    continue;
                }
                if let Some(node) = node_for(name, path, &mut budget, &conf.exclude) {
                    seen.push(real);
                    nodes.push(node);
                }
            }
        }
        disambiguate(&mut nodes);
        if !nodes.is_empty() {
            out.push(Section { name: conf.name.clone(), nodes });
        }
    }
    out
}

/// Whether `path` is a file of the tree: the only files the panel saves.
pub fn lists(sections: &[Section], path: &Path) -> bool {
    fn walk(nodes: &[Node], path: &Path) -> bool {
        nodes.iter().any(|n| match n {
            Node::File { path: p, .. } => p == path,
            Node::Dir { path: p, children, .. } => path.starts_with(p) && walk(children, path),
        })
    }
    sections.iter().any(|s| walk(&s.nodes, path))
}

// ---------------------------------------------------------------
// The sidebar's rows
// ---------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A section header, with how many files it holds.
    Section { count: usize, folded: bool },
    Dir { open: bool },
    File { selected: bool },
}

/// One visible line of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub depth: usize,
    pub name: String,
    pub kind: RowKind,
    /// The section's name for a header, else the node's path.
    pub key: String,
}

/// What the sidebar remembers between scans: the sections folded and the
/// folders opened (folders start closed, sections open).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeState {
    pub folded: Vec<String>,
    pub open: Vec<String>,
}

impl TreeState {
    pub fn toggle_section(&mut self, name: &str) {
        toggle(&mut self.folded, name);
    }

    pub fn toggle_dir(&mut self, key: &str) {
        toggle(&mut self.open, key);
    }
}

fn toggle(list: &mut Vec<String>, key: &str) {
    if let Some(i) = list.iter().position(|k| k == key) {
        list.remove(i);
    } else {
        list.push(key.to_string());
    }
}

/// The lines the sidebar draws: headers, then each open level of the tree.
pub fn rows(sections: &[Section], state: &TreeState, selected: Option<&Path>) -> Vec<TreeRow> {
    fn walk(nodes: &[Node], depth: usize, state: &TreeState, selected: Option<&Path>, out: &mut Vec<TreeRow>) {
        for n in nodes {
            let key = n.path().to_string_lossy().into_owned();
            match n {
                Node::Dir { name, children, .. } => {
                    let open = state.open.contains(&key);
                    out.push(TreeRow { depth, name: name.clone(), kind: RowKind::Dir { open }, key });
                    if open {
                        walk(children, depth + 1, state, selected, out);
                    }
                }
                Node::File { name, path } => {
                    let selected = selected == Some(path.as_path());
                    out.push(TreeRow { depth, name: name.clone(), kind: RowKind::File { selected }, key });
                }
            }
        }
    }
    let mut out = Vec::new();
    for s in sections {
        let folded = state.folded.contains(&s.name);
        out.push(TreeRow {
            depth: 0,
            name: s.name.clone(),
            kind: RowKind::Section { count: s.files(), folded },
            key: s.name.clone(),
        });
        if !folded {
            walk(&s.nodes, 0, state, selected, &mut out);
        }
    }
    out
}

// ---------------------------------------------------------------
// Reading and saving one file
// ---------------------------------------------------------------

/// FNV-1a over the bytes, in hex: what the page read, to tell whether the
/// file moved under it.
pub fn digest(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:016x}", h)
}

/// A file's text and its digest, or why the panel cannot edit it.
pub fn read(path: &Path) -> Result<(String, String), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_BYTES {
        return Err(format!("too large to edit here ({} KB)", meta.len() / 1024));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let d = digest(&bytes);
    let text = String::from_utf8(bytes).map_err(|_| "not UTF-8 text".to_string())?;
    Ok((text, d))
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The file changed on disk since the page read it.
    Changed,
    TooBig,
    Io(String),
}

impl SaveError {
    pub fn words(&self) -> String {
        match self {
            SaveError::Changed => "Changed on disk since you opened it. Reload to see it, your text stays here until then".into(),
            SaveError::TooBig => "Too large to save here".into(),
            SaveError::Io(e) => format!("Not saved: {}", e),
        }
    }
}

/// Write `text` to `path` if the file is still what the page read (`base`),
/// and return the new digest. The write lands on the symlink's target, through
/// a temporary file in the same folder renamed over it, with the old mode.
pub fn save(path: &Path, text: &str, base: &str) -> Result<String, SaveError> {
    if text.len() as u64 > MAX_BYTES {
        return Err(SaveError::TooBig);
    }
    let current = std::fs::read(path).map_err(|e| SaveError::Io(e.to_string()))?;
    if digest(&current) != base {
        return Err(SaveError::Changed);
    }
    let target = std::fs::canonicalize(path).map_err(|e| SaveError::Io(e.to_string()))?;
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = target.with_file_name(format!(".{}.kova-{}", name, std::process::id()));
    let io = |e: std::io::Error| SaveError::Io(e.to_string());
    std::fs::write(&tmp, text.as_bytes()).map_err(io)?;
    if let Ok(meta) = std::fs::metadata(&target) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(e));
    }
    Ok(digest(text.as_bytes()))
}

// ---------------------------------------------------------------
// The cached scan
// ---------------------------------------------------------------

static CACHE: Mutex<Option<(Instant, Vec<Section>)>> = Mutex::new(None);

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The tree, scanned again at most every `REFRESH` (`fresh` forces it).
pub fn snapshot(fresh: bool) -> Vec<Section> {
    let Ok(mut cache) = CACHE.lock() else { return Vec::new() };
    if !fresh && let Some((at, sections)) = cache.as_ref() && at.elapsed() < REFRESH {
        return sections.clone();
    }
    let Some(home) = home() else { return Vec::new() };
    let sections = scan(&load_sections(&home), &home);
    *cache = Some((Instant::now(), sections.clone()));
    sections
}

/// A home path written short: `~/…`.
pub fn short_home(path: &Path) -> String {
    let s = path.to_string_lossy().into_owned();
    match home().map(|h| h.to_string_lossy().into_owned()) {
        Some(h) if s.starts_with(&format!("{}/", h)) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch home, removed when dropped.
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture() -> (Scratch, PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let home = std::env::temp_dir().join(format!("kova-harness-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let dir = Scratch(home.clone());
        let w = |p: &str, s: &str| {
            let p = home.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w(".claude/CLAUDE.md", "global");
        w("work/CLAUDE.md", "work");
        w(".claude/skills/alpha/SKILL.md", "a");
        w(".claude/skills/alpha/reference.md", "r");
        w(".claude/skills/alpha/logo.png", "png");
        w(".claude/skills/beta/SKILL.md", "b");
        w(".claude/skills/beta/__pycache__/x.py", "x");
        w(".claude/skills/empty/image.png", "png");
        w(".claude/skills/.hidden/SKILL.md", "h");
        w(".claude/projects/-HOME-work/memory/MEMORY.md", "m");
        w(".claude/projects/-HOME-work/memory/fact.md", "f");
        w(".claude/projects/-HOME-other/notes.md", "no memory folder");
        (dir, home)
    }

    fn conf(sections: &[(&str, &[&str])]) -> Vec<SectionConf> {
        sections
            .iter()
            .map(|(n, p)| SectionConf {
                name: n.to_string(),
                paths: p.iter().map(|s| s.to_string()).collect(),
                exclude: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn a_config_names_its_sections_in_order() {
        let raw = "[[section]]\nname = \"Rules\"\npaths = [\"~/.claude/CLAUDE.md\"]\n\n[[section]]\nname = \"Skills\"\npaths = [\"~/.claude/skills/*\"]\n";
        let s = parse(raw).unwrap();
        assert_eq!(s.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Rules", "Skills"]);
        assert!(parse("[[section]]\nname = \"\"\n").is_err());
        assert!(parse("not toml [").is_err());
    }

    #[test]
    fn a_star_lists_each_match_and_skips_hidden_and_empty_folders() {
        let (_d, home) = fixture();
        let tree = scan(&conf(&[("Skills", &["~/.claude/skills/*"])]), &home);
        assert_eq!(tree.len(), 1);
        let names: Vec<&str> = tree[0].nodes.iter().map(Node::name).collect();
        // `empty` holds only an image, `.hidden` is hidden.
        assert_eq!(names, ["alpha", "beta"]);
        let Node::Dir { children, .. } = &tree[0].nodes[0] else { panic!() };
        let files: Vec<&str> = children.iter().map(Node::name).collect();
        assert_eq!(files, ["reference.md", "SKILL.md"]);
        // `__pycache__` is never walked into.
        let Node::Dir { children, .. } = &tree[0].nodes[1] else { panic!() };
        assert_eq!(children.len(), 1);
    }

    #[test]
    fn an_excluded_name_is_never_listed() {
        let (_d, home) = fixture();
        let mut c = conf(&[("Skills", &["~/.claude/skills/*"])]);
        c[0].exclude = vec!["beta".into(), "reference.md".into()];
        let tree = scan(&c, &home);
        assert_eq!(tree[0].nodes.iter().map(Node::name).collect::<Vec<_>>(), ["alpha"]);
        assert_eq!(tree[0].files(), 1);
        let parsed = parse("[[section]]\nname = \"S\"\npaths = []\nexclude = [\"synced\"]\n").unwrap();
        assert_eq!(parsed[0].exclude, ["synced"]);
    }

    #[test]
    fn memory_folders_are_named_after_their_project() {
        let (_d, home) = fixture();
        let tree = scan(&conf(&[("Memories", &["~/.claude/projects/*/memory"])]), &home);
        let names: Vec<&str> = tree[0].nodes.iter().map(Node::name).collect();
        assert_eq!(names.len(), 1, "a project without a memory folder is not listed");
        assert!(names[0].ends_with("work"));
        assert_eq!(tree[0].files(), 2);
        let encoded: String =
            home.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        assert_eq!(pretty_project(&format!("{}-AI-directory", encoded), &home), "AI-directory");
        assert_eq!(pretty_project(&encoded, &home), "~");
        assert_eq!(pretty_project("-elsewhere", &home), "-elsewhere");
    }

    #[test]
    fn files_of_the_same_name_show_their_folder_and_a_path_is_listed_once() {
        let (_d, home) = fixture();
        let tree = scan(
            &conf(&[("Rules", &["~/.claude/CLAUDE.md", "~/work/CLAUDE.md", "~/missing.md"]), ("Again", &["~/work/CLAUDE.md"])]),
            &home,
        );
        let names: Vec<&str> = tree[0].nodes.iter().map(Node::name).collect();
        assert_eq!(names, [".claude/CLAUDE.md", "work/CLAUDE.md"]);
        assert_eq!(tree.len(), 1, "a section whose files are all listed above is left out");
    }

    #[test]
    fn only_listed_files_are_saved_by_the_panel() {
        let (_d, home) = fixture();
        let tree = scan(&conf(&[("Skills", &["~/.claude/skills/*"])]), &home);
        assert!(lists(&tree, &home.join(".claude/skills/alpha/SKILL.md")));
        assert!(!lists(&tree, &home.join(".claude/skills/alpha/logo.png")));
        assert!(!lists(&tree, &home.join(".claude/CLAUDE.md")));
        assert!(!lists(&tree, &home.join(".claude/skills/alpha")));
    }

    #[test]
    fn the_rows_follow_folding_and_opening() {
        let (_d, home) = fixture();
        let tree = scan(&conf(&[("Rules", &["~/.claude/CLAUDE.md"]), ("Skills", &["~/.claude/skills/*"])]), &home);
        let mut state = TreeState::default();
        let r = rows(&tree, &state, None);
        let names: Vec<&str> = r.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Rules", "CLAUDE.md", "Skills", "alpha", "beta"]);
        assert_eq!(r[0].kind, RowKind::Section { count: 1, folded: false });
        assert_eq!(r[2].kind, RowKind::Section { count: 3, folded: false });

        let skill = home.join(".claude/skills/alpha/SKILL.md");
        state.toggle_dir(&home.join(".claude/skills/alpha").to_string_lossy());
        let r = rows(&tree, &state, Some(&skill));
        let names: Vec<&str> = r.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Rules", "CLAUDE.md", "Skills", "alpha", "reference.md", "SKILL.md", "beta"]);
        assert_eq!(r[5].kind, RowKind::File { selected: true });
        assert_eq!(r[5].depth, 1);

        state.toggle_section("Skills");
        assert_eq!(rows(&tree, &state, None).len(), 3);
        state.toggle_section("Skills");
        state.toggle_dir(&r[3].key);
        assert_eq!(rows(&tree, &state, None).len(), 5);
    }

    #[test]
    fn a_save_refuses_a_file_that_moved_and_keeps_a_symlink_a_link() {
        let (_d, home) = fixture();
        let real = home.join("work/CLAUDE.md");
        let link = home.join("link.md");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (text, base) = read(&link).unwrap();
        assert_eq!(text, "work");

        let new = save(&link, "work, edited", &base).unwrap();
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "work, edited");
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(new, digest(b"work, edited"));

        // The page still holds the first digest: someone else's write won.
        assert_eq!(save(&link, "stale", &base), Err(SaveError::Changed));
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "work, edited");
        // No temporary file is left behind.
        let left: Vec<_> = std::fs::read_dir(home.join("work")).unwrap().filter_map(|e| e.ok()).collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn the_default_set_reads_what_claude_code_reads() {
        let (_d, home) = fixture();
        let tree = scan(&default_sections(), &home);
        let names: Vec<&str> = tree.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Rules", "Skills", "Memories"]);
    }
}
