//! The side panel's page for one harness file (`harness`): its path, a plain
//! text editor, Save (Cmd+S) and Reload. Pure: `render` returns the HTML.
//!
//! The page posts to Kova through the sheet's message handler, which takes it
//! only from `about:blank` while the panel shows this file:
//! `{"type":"harness-save","text","base"}` and `{"type":"harness-reload"}`.
//! `base` is the digest of what the page read; Kova refuses the save when the
//! file changed on disk since (`harness::save`). Kova answers by calling
//! `kovaSaved(digest)` or `kovaSaveFailed(words)`, and `kovaDiskChanged()`
//! when the file moved under a page (reloaded at once unless it has edits).

use crate::window::sidebar::tokens::Palette;

fn hex(c: [f32; 3]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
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

/// The page for the file shown as `shown` (its short path). `file` is its
/// text and digest, or why it cannot be edited (then the page says so and
/// has no editor).
pub fn render(shown: &str, file: Result<(&str, &str), &str>, p: &Palette, light: bool, handler: &str) -> String {
    let body = match file {
        Ok((text, digest)) => format!(
            r#"<textarea id="t" spellcheck="false" autocomplete="off" autocorrect="off" autocapitalize="off" data-base="{digest}">{text}</textarea>"#,
            digest = esc(digest),
            text = esc(text),
        ),
        Err(why) => format!(r#"<p class="why">This file cannot be edited here: {}</p>"#, esc(why)),
    };
    let editable = file.is_ok();
    TEMPLATE
        .replace("{scheme}", if light { "light" } else { "dark" })
        .replace("{bg}", &hex(p.ground))
        .replace("{bg2}", &hex(p.bg2))
        .replace("{t1}", &hex(p.text_primary))
        .replace("{t3}", &hex(p.text_tertiary))
        .replace("{border}", &hex(p.border_subtle))
        .replace("{accent}", &hex(p.accent))
        .replace("{on_fill}", &hex(p.text_on_fill))
        .replace("{crit}", &hex(p.crit_text))
        .replace("{warn}", &hex(p.warn_text))
        .replace("{buttons}", if editable { BUTTONS } else { "" })
        .replace("{handler}", handler)
        .replace("{path}", &esc(shown))
        .replace("{body}", &body)
}

const BUTTONS: &str = r#"<button id="reload" type="button" title="Read the file again from disk">Reload</button><button id="save" type="button" class="primary" title="Save (⌘S)" disabled>Save</button>"#;

const TEMPLATE: &str = r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>{path}</title>
<style>
:root { color-scheme: {scheme}; }
html, body { height: 100%; margin: 0; background: {bg}; }
body { display: flex; flex-direction: column; font: 13px/1.5 "Inter", -apple-system, system-ui, sans-serif; color: {t1}; }
header { display: flex; align-items: center; gap: 8px; padding: 8px 12px; border-bottom: 1px solid {border}; }
.path { flex: 1; min-width: 0; font: 12px ui-monospace, "SF Mono", Menlo, monospace; color: {t3};
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; text-align: left; }
#status { font-size: 12px; color: {t3}; white-space: nowrap; }
#status.dirty { color: {warn}; }
#status.error { color: {crit}; white-space: normal; }
button { font: inherit; font-size: 12px; padding: 4px 10px; border-radius: 6px; border: 1px solid {border};
  background: transparent; color: {t1}; cursor: pointer; }
button.primary { background: {accent}; border-color: {accent}; color: {on_fill}; }
button:disabled { opacity: .45; cursor: default; }
textarea { flex: 1; width: 100%; box-sizing: border-box; margin: 0; padding: 14px 16px 40px; border: 0; outline: none;
  resize: none; background: {bg}; color: {t1}; font: 12.5px/1.55 ui-monospace, "SF Mono", Menlo, monospace;
  tab-size: 2; white-space: pre-wrap; overflow-wrap: anywhere; }
.why { padding: 16px; color: {t3}; }
</style></head><body>
<header><span class="path" title="{path}">&lrm;{path}&lrm;</span><span id="status"></span>{buttons}</header>
{body}
<script>
(function () {
  const ta = document.getElementById('t');
  if (!ta) return;
  const status = document.getElementById('status');
  const saveBtn = document.getElementById('save');
  const reloadBtn = document.getElementById('reload');
  let base = ta.dataset.base;
  let saved = ta.value;
  let pending = null;
  let reloadArmed = false;
  function post(o) { try { window.webkit.messageHandlers.{handler}.postMessage(JSON.stringify(o)); } catch (e) {} }
  function dirty() { return ta.value !== saved; }
  function show(text, cls) { status.textContent = text; status.className = cls || ''; }
  function refresh() {
    saveBtn.disabled = !dirty() || pending !== null;
    if (pending === null) show(dirty() ? 'Unsaved changes' : '', dirty() ? 'dirty' : '');
    reloadArmed = false;
    reloadBtn.textContent = 'Reload';
  }
  function save() {
    if (!dirty() || pending !== null) return;
    pending = ta.value;
    saveBtn.disabled = true;
    show('Saving…');
    post({ type: 'harness-save', text: pending, base: base });
  }
  window.kovaSave = save;
  window.kovaSaved = function (digest) {
    base = digest; saved = pending === null ? saved : pending; pending = null;
    refresh();
    if (!dirty()) show('Saved');
  };
  window.kovaSaveFailed = function (words) { pending = null; refresh(); show(words, 'error'); };
  window.kovaDiskChanged = function () {
    if (!dirty() && pending === null) { post({ type: 'harness-reload' }); return; }
    show('Changed on disk. Reload to see it (your edits are lost), or keep them: Save will refuse until then', 'error');
  };
  ta.addEventListener('input', refresh);
  ta.addEventListener('keydown', function (e) {
    if ((e.metaKey || e.ctrlKey) && (e.key === 's' || e.key === 'S')) { e.preventDefault(); save(); return; }
    if (e.key === 'Tab' && !e.metaKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      ta.setRangeText('  ', ta.selectionStart, ta.selectionEnd, 'end');
      refresh();
    }
  });
  saveBtn.addEventListener('click', save);
  reloadBtn.addEventListener('click', function () {
    if (dirty() && !reloadArmed) { reloadArmed = true; reloadBtn.textContent = 'Discard edits?'; return; }
    post({ type: 'harness-reload' });
  });
  ta.focus();
  ta.setSelectionRange(0, 0);
})();
</script>
</body></html>"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::sidebar::tokens;

    #[test]
    fn the_text_is_escaped_into_the_editor_and_never_runs() {
        let html = render("~/x/SKILL.md", Ok(("</textarea><script>alert(1)</script> & \"q\"", "abc")), tokens::get(), true, "kovaSheet");
        assert!(html.contains("&lt;/textarea&gt;&lt;script&gt;alert(1)&lt;/script&gt; &amp; &quot;q&quot;"));
        assert!(!html.contains("<script>alert(1)"));
        assert!(html.contains(r#"data-base="abc""#));
        assert!(html.contains("window.webkit.messageHandlers.kovaSheet.postMessage"));
        assert!(html.contains("color-scheme: light"));
        assert!(html.contains(r#"id="save""#));
    }

    #[test]
    fn a_file_that_cannot_be_edited_says_why_without_an_editor() {
        let html = render("~/big.json", Err("too large <3 MB>"), tokens::get(), false, "kovaSheet");
        assert!(html.contains("cannot be edited here: too large &lt;3 MB&gt;"));
        assert!(!html.contains("<textarea"));
        assert!(!html.contains(r#"id="save""#));
    }
}
