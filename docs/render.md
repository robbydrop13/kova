# kova render: the pages without the app

`kova render` writes the Cockpit, the chat and the decision sheets as HTML
files, with no window and without a running Kova. The pages are the app's
own: the same Rust builds them (`cockpit::parts`, `chat::page::entries`,
`decision_sheet::render`), in the same shell with the same script. What the
web view adds (clicks reaching Kova, the live data) is not there.

For an agent: look at what a change shows, and attach a before and an after
to the work, without asking the user to launch anything. Code:
`src/render_cli.rs`.

## Which binary

One binary only: the installed app's, `/Applications/Kova.app/Contents/MacOS/kova`
(`kova` below stands for it). `./build.sh` puts the build there.

Never a binary found under a `target/` folder, in this repo or elsewhere: it
can be months old. One from before `render` existed does not know the word
and starts the whole app instead: a window with the user's session restored,
its PTYs, a socket, `session.json` written (18/11/2026: two full Kova started
that way on the user's Mac, from a `target/release/kova` dated 30/04/2026).
Do not try an unknown binary to see what it knows: trying is what starts
the app.

What the code does since then, so the mistake costs nothing with a current
binary: a word that is not a subcommand exits 2 without starting the app
(`stray_subcommand`, `src/main.rs`), and a Kova started while another one
runs on the same home folder quits at once with exit 3, before any window,
PTY or socket (`session::claim_at_launch`, on the session lock).

## Commands

```
kova render cockpit --list <json> --out <dir>
      [--inflight <json>] [--panes <json>] [--catchup <json>] [--open <card id>] [--light]
      [--state <card id>=delivered|noted|running|failed:<why>]... [--refs <json>]
      [--filed <card id>=go|nogo|seen[:<text>]]... [--toast <card id>=go|nogo|seen[:<text>]]...
      [--toast-failed <card id>=<why>]...
      [--journal <file.md>] [--ask <question.json>]...
kova render chat --transcript <jsonl> --out <file.html>
      [--markers "a|b"] [--base <the pane's folder>] [--exchanges N] [--unfold] [--light]
      [--refs <json>]
kova render sheet --sheet <json> --out <file.html> [--from <who>] [--light]
kova render question --message <text or @file> --out <file.html>
      [--from <who>] [--button <label>]... [--input] [--light]
kova render harness --out <file.html> [--file <path>] [--light]
```

The pages are what the app would show: `[chat] rewrite_markers` and
`[links] refs_file` (the titles drawn after the ticket and pull request ids
a text does not tell, `docs/links.md`) are read from Kova's config, as the
app does. `--markers` and `--refs` replace them; `--no-config` ignores the
config, for a page that depends on the flags alone (a test, a fixture).

Each prints the files it wrote. Exit 0 when written, 2 on a bad call (the
reason on stderr, nothing written).

| Page | Reads | Writes |
|---|---|---|
| `cockpit` | what the `[attention]` commands print, saved to files: the queue (`command`, e.g. `attn list --open --json --scope all`), the clicks in flight (`inflight_command`), the catch-up (`catchup_command`); `--panes` is `[["session name", working], ...]` | `default.html` (the cards), `menu.html` (the filter menu open), `chips.html` (one space, Active), `active.html`, `scheduled.html`, `done.html`, and `card.html` (the card `--open` names, opened with its detail). With `--catchup`, the band is on every page, unfolded, every project opened. `--filed` shows a card as its receipt, the gesture just filed with the text that left with it; `--state` shows a card as a click left it (handed to the agent, recorded, running, failed with its reason); `--ask` adds a waiting `kova ask` (a sheet or a question) from its file of the board's store (`~/.config/kova/ask/questions/<id>.json`); a state that starts with `envoi par le code` is the line of a send by the command itself |
| `chat` | a Claude transcript, read as the chat reads it (the window from the end, widened until it holds the exchanges shown) | the thread. `--markers` is `[chat] rewrite_markers`, `--base` the folder relative paths are read against, `--unfold` opens the `Version précédente` rows. Prints what it read; exit 1 when a text the assistant wrote in the exchanges shown is not on the page |
| `sheet` | a decision sheet file (`kova ask --decisions`) | the sheet as the side panel shows it, unanswered |
| `question` | a long `kova ask` message | the question as the side panel shows it |
| `harness` | `~/.config/kova/harness.toml` (or the default set) and one file of it | the file in the side panel's editor (the tree's first file without `--file`); prints the tree the sidebar's Harness list shows, every folder open |

Not rendered: what Kova draws natively (the terminal, the sidebar, the
floating `kova ask` card), and the Cockpit's chat column inside the Cockpit
page (`chat` renders it on its own).

## A screenshot

`scripts/render-shot.sh <file.html> <file.png> [width,height]` runs a
headless Chrome on the file (default 1100,1400; the chat column is about
560 wide). Nothing shows on screen. The image is the window's size: give a
height that holds what must be seen.

## Before and after

```sh
kova render cockpit --list list.json --inflight inflight.json --out before/   # on main
kova render cockpit --list list.json --inflight inflight.json --out after/    # on the branch
scripts/render-shot.sh before/active.html before.png
scripts/render-shot.sh after/active.html after.png
```

Same data both times: save the JSON once. From a worktree whose build is
not installed, `cargo run --release -- render …` runs the same command
(it never opens the app): cargo builds that worktree's source first, so
what runs is never stale. That is the one exception to the rule above;
the file cargo leaves under `target/` is not called by its path.
