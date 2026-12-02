# Side panel

A web view down the right edge of the window, the mirror of the sidebar on
the left. It shows what a click in Kova points at that is not a terminal: a
decision sheet (an artifact), a website, a markdown or HTML file.

Code: `src/window/side_panel.rs` (the split, the header, the link rules and
the markdown page are pure and unit-tested; the AppKit view and the
`WKWebView` delegate are not), `KovaView::apply_layout` and `split_frames`
in `src/window/sidebar_ui.rs`.

## Opening it

| From | What |
|---|---|
| Cmd+click in a pane | an http(s) link, or a `.md` / `.markdown` / `.html` / `.htm` path (relative to the pane's directory, then to its parents up to `$HOME`, the nearest existing file first; `~/`, absolute, `file://`, a `:line[:col]` suffix ignored; a path the printing program broke over rows, the next row indented, counts as one, `hard_wrapped_doc_path`). Cmd+hover underlines both. Cmd+Shift+click keeps the old way: the default browser. A link of another scheme still goes to the system |
| The ask card | Open on a `New decision` card (`kova ask --decision <url>`, or `--decisions <file.json>` for a native sheet) |
| The Cockpit | `Décider` on a decision sheet |
| IPC | `open-panel` with `target` (`docs/ipc.md`) |
| View > Side Panel, Cmd+Option+B (`toggle_side_panel`, `toggle-side-panel`) | hides it, or brings back the last page |
| View > Panel History, Cmd+Option+Y (`panel_history`, `panel-history`), or the header's clock button | the list of what the panel opened lately, opening the panel if closed |

A library host's panes keep `url_at` (URLs only): path links are Kova.app's
(`TerminalState::link_at`).

## Layout

Header 38 pt (the sidebar's top row): the page title and, for a web page,
always its host (`Claude · claude.ai`, `header_title`), so a page cannot pass
for another site by its title alone; Inter 13 medium. Then
four ghost buttons at the right, 26 pt square, radius 6: history (lit while
the history shows), back (disabled when
there is nothing to go back to), open in the default browser (the URL the
panel is on now, or the file), close. A double click on the header zooms the
window, a drag moves it. A 1 pt `b3` separator down the left edge, a 5 pt
resize zone over it.

Width: a share of the room right of the sidebar, 0.5 by default, 0.2..0.8,
at least 320 pt, never wider than the room minus `splits.min_width`, and
never over the sidebar. Dragging the edge sets the
share live; it is saved on mouse up as `panel_fraction` in
`~/.config/kova/prefs.json`. Closing keeps the page: the toggle brings it back.

The panel floats over the right of the panes, the Cockpit and the chat
(`split_frames`, `sidebar_ui.rs`): they keep their full width under it, and
it is kept the top subview of the window's container. Before 09/11 it took
its width from the terminal and the Cockpit reflowed narrower; Robin wanted
it above the central area instead. Kova's old width pins (`panel_pin`) come
off at the next layout.

## Web content

- WebKit's default data store, persistent: a login made in the panel stays
  across launches (`~/Library/WebKit/com.micktaiwan.kova`). Kova never types a
  password or approves a consent screen.
- The user agent ends with Safari's tokens, so sites treat the panel as
  Safari.
- A plain `target=_blank` link opens in the panel itself. A `window.open`
  (Sign in with Google, an OAuth consent) gets a real popup window built on
  the configuration WebKit hands over, so `window.opener` works and the login
  reaches the page; it closes itself at the end (`webViewDidClose:`) and
  shares the panel's data store.
- `mailto:`, `slack:` and other schemes go to the system only when the user
  clicked a link in the main frame; a page that redirects to one on its own is
  cancelled (logged). A clicked `file://` link to a markdown file is rendered
  rather than shown as raw text. Kova's rendered markdown runs no JavaScript.
  A local `.html` file runs its own scripts, as in a browser (an artifact
  styled by the Tailwind CDN script is raw HTML without them), and reads only
  its own folder.
- With the web view focused, its page owns the shortcuts (Cmd+W, Cmd+F, Cmd+R…);
  Cmd+A/C/V/X/Z are routed to it (Kova has no Edit menu). Only three Kova
  shortcuts stay Kova's there: the side panel toggle, the sidebar toggle and
  Cmd+J.

## History

Every page, artifact, markdown or HTML file and decision sheet the panel
opens goes to the top of its history (`src/window/panel_history.rs`, pure and
tested): one entry per target, its title once the page names itself, the time
it was opened, at most 50, in `~/.config/kova/panel-history.json` (written
atomically, re-read on launch keeping only what the panel would open: http(s)
URLs, absolute paths, plain question ids). The history page lists them most
recent first (name, host or `~/` path, `12 min ago`), each a
`kova-history:<n>` link the panel catches: a click opens the entry again. The
page has no script. A sheet already answered reopens on its "no longer
waiting" page.

## Decision sheets

`kova ask --decisions <file.json>` (`src/decision_sheet.rs`, tested, pure but
for the images `render` reads):
Kova renders the decision-sheet JSON as a page in the design system's colours:
title, who asks, intro, links, one card per decision (options with the
recommendation tagged, Other, a note), a progress bar, Open only, "Take the
recommendation on the N left" (with a confirm), a general note, Done. Every
text of the sheet is escaped into the HTML by Rust.

An option can carry up to two images (`images: [{"label", "path"}]`, typically
"Aujourd'hui" and "Avec la décision"): side by side under the option, stacked
when the panel is narrow, the label above each, a click enlarges one in the
page (Escape or a click closes it) without picking the option. The page has
no base URL, so Kova reads the files when it renders and embeds them as
`data:` URIs. An absolute or `~/` path, png, jpg, jpeg, webp or gif, 3 MB at
most each and 24 MB for the page; anything else is a note under the option
saying why, never an error (`images_html`). They are read on the main
thread each time the sheet opens: at most 24 MB, a known cost.

It is the one page Kova renders itself that runs a script, and the script only reads
the form and posts it (`window.webkit.messageHandlers.kovaSheet`). A post is
taken only from the panel's own web view, its main frame, on `about:blank` (the
page is loaded from a string with no base URL), while the panel shows a sheet;
the tick keeps it to what the sheet asks (`Sheet::answers_from`). Drafts are
saved on the question, on disk with it, so closing the panel or quitting Kova
loses nothing. Done answers the question with the summary and the panel shows
what was sent. Links in an ask's text are clickable everywhere it is shown:
bare URLs (`http(s)`, `slack://`, `linear://`, `notion://`) and markdown
`[label](url)`, found by `src/text_links.rs`, in the card's message, the
sheet's intro, contexts and option details (plus its links block), and the
long-question page. A web link opens in the side panel (on a sheet or long
question, Back on that first page renders the sheet again, answers kept as
drafts); an app's link opens in that app. Other schemes stay plain text.
The sheet's decision titles (inline only), intro, contexts and option
details, and the long question's text, take simple markdown: `**bold**`,
`*italic*` or `_italic_` (not inside a word), `` `code` ``, `- ` / `* ` /
`• ` lines as a bulleted list, line breaks kept. No headings, tables or raw
HTML: the rest is escaped text.

Open (on the floating card or in the Cockpit) takes the decision off the
floating card, which moves on to the next question: it is answered on the
sheet, and stays in the Cockpit until then. Not kept across a restart:
a relaunch puts it back on the card.

Done with decisions still unanswered (on the sheet, or on the card): the
asker gets what was answered, and the rest stays in the Cockpit as a
sheet of its own (`<title> : N décisions restantes`, `follow_up`), off the floating
card and not withdrawn by a message in the conversation. Its answer reaches
the same conversation later, as a message. The answer names it, so the asker
can drop it once it no longer matters: `kova ask --drop <id>` (`drop-ask`).

## Markdown

Rendered by Kova (`pulldown-cmark`: tables, task lists, strikethrough,
footnotes) into a page in the design system's colours (the palette the
terminal background picks, light or dark): Inter 14, `bg0` ground, code on
`bg2`. Raw HTML in the file is shown as text, never interpreted; a link keeps only an
http(s), mailto or relative target (no `javascript:`), an image only a local
one (a remote image would tell its server the file was opened), and the page
runs no script. The file is checked once a second while the
panel shows it and rendered again when it changes.

## Harness files

A file clicked in the sidebar's Harness list (`PanelTarget::Harness`) opens
in Kova's editor (`src/harness_page.rs`): its short path, a plain monospace
text area, Reload and Save (Cmd+S, caught by `performKeyEquivalent` while
the panel has the keyboard). Tab inserts two spaces. The page is loaded on
`about:blank` and posts through the sheet's handler (`kovaSheet`):
`harness-save` with the text and the digest of what it read, `harness-reload`.
Kova saves only the path the panel shows, and only while the tree lists it
(`harness::lists`, on a fresh scan): a page cannot write anywhere else.
`harness::save` refuses when the file changed on disk since the page read it,
writes through a temporary file renamed onto the symlink's target (the link
stays a link, the mode is kept), and answers `kovaSaved(digest)` or
`kovaSaveFailed(words)`. A change on disk while the file is shown calls
`kovaDiskChanged()`: the page reads it again when it holds no edits, else
says so and keeps them. Files over 2 MB or not UTF-8 show why and no editor.
The panel history does not record these pages. A theme switch leaves the
page as it is, so no edit is lost; reopening it draws it in the new theme.
