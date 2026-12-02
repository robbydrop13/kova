//! The Harness view of the sidebar: the files that steer the agent sessions
//! (`crate::harness`) as a plain file tree. Section headers fold like the
//! Scheduled view's, a folder opens under its chevron, a file opens in the
//! side panel's editor and stays selected while the panel shows it.
//!
//! Pure: `layout` turns the model's rows into rects; `draw` paints one row.
//! `sidebar_ui` runs the clicks and keeps the folding between ticks.

use super::feather::Icon;
use super::sidebar::tokens;
use super::sidebar_view::{
    Align, LIST_BOTTOM, LIST_TOP, ListHit, PAD_H, Rect, Row, RowKind, Shared, Style, draw_text, fill_round, stroke_icon,
};
use crate::harness::{RowKind as TreeKind, TreeRow};

/// A line of the tree: 24 pt, 2 apart, like a compact file browser.
pub const ROW_H: f64 = 24.0;
const ROW_GAP: f64 = 1.0;
/// The section header, and the space above every header but the first.
const SECTION_H: f64 = 24.0;
const SECTION_GAP: f64 = 8.0;
const RADIUS: f64 = 6.0;
/// Each level of the tree moves the row's content this far right.
pub const INDENT: f64 = 14.0;
const PAD_X: f64 = 6.0;
const CHEVRON: f64 = 12.0;
const ICON: f64 = 13.0;
const ICON_GAP: f64 = 5.0;
const COUNT_GAP: f64 = 6.0;

/// The rows' rects, in the order of `rows`, and the list's height.
pub fn layout(rows: &[TreeRow], width: f64) -> (Vec<Row>, Option<f64>, f64) {
    let x0 = PAD_H;
    let w = (width - 2.0 * PAD_H).max(40.0);
    let mut y = LIST_TOP;
    let mut out = Vec::with_capacity(rows.len());
    for (index, r) in rows.iter().enumerate() {
        let h = match r.kind {
            TreeKind::Section { .. } => {
                if index > 0 {
                    y += SECTION_GAP;
                }
                SECTION_H
            }
            _ => ROW_H,
        };
        out.push(Row::plain(RowKind::Harness { index }, Rect::new(x0, y, w, h)));
        y += h + ROW_GAP;
    }
    // The empty list says so on the hint line.
    let hint_y = rows.is_empty().then_some(y);
    if rows.is_empty() {
        y += super::sidebar_view::HINT_H;
    }
    (out, hint_y, y + LIST_BOTTOM)
}

/// Where a row's content starts: its level's indent.
pub fn content_x(frame: &Rect, depth: usize) -> f64 {
    frame.x + PAD_X + depth as f64 * INDENT
}

/// Draw the row `index` of `rows` in `frame`.
pub(super) fn draw(sh: &Shared, rows: &[TreeRow], index: usize, frame: &Rect, hovered: ListHit, pressed: ListHit, alpha: f64) {
    let Some(r) = rows.get(index) else { return };
    let hovered = hovered == ListHit::Harness(index);
    let pressed = pressed == ListHit::Harness(index);
    let p = tokens::get();
    let cy = frame.y + frame.h / 2.0;
    let x = content_x(frame, r.depth);
    match &r.kind {
        TreeKind::Section { count, folded } => {
            let chevron = if *folded { Icon::ChevronRight } else { Icon::ChevronDown };
            stroke_icon(chevron, &Rect::new(x, cy - CHEVRON / 2.0, CHEVRON, CHEVRON), CHEVRON, p.text_tertiary, alpha);
            let lx = x + CHEVRON + 6.0;
            let w = draw_text(sh, &r.name, &Rect::new(lx, frame.y, frame.right() - lx, frame.h), Style::Chip, p.text_secondary, alpha, Align::Left, false);
            let cx = lx + w + COUNT_GAP;
            draw_text(sh, &count.to_string(), &Rect::new(cx, frame.y, (frame.right() - cx).max(0.0), frame.h), Style::Chip, p.text_tertiary, alpha, Align::Left, false);
        }
        TreeKind::Dir { open } => {
            if hovered || pressed {
                fill_round(frame, RADIUS, if pressed { p.tile_pressed } else { p.tile_hover }, alpha);
            }
            let chevron = if *open { Icon::ChevronDown } else { Icon::ChevronRight };
            stroke_icon(chevron, &Rect::new(x, cy - CHEVRON / 2.0, CHEVRON, CHEVRON), CHEVRON, p.text_tertiary, alpha);
            let ix = x + CHEVRON + 2.0;
            stroke_icon(Icon::Folder, &Rect::new(ix, cy - ICON / 2.0, ICON, ICON), ICON, p.text_tertiary, alpha);
            let tx = ix + ICON + ICON_GAP;
            draw_text(sh, &r.name, &Rect::new(tx, frame.y, (frame.right() - PAD_X - tx).max(0.0), frame.h), Style::Title, p.text_primary, alpha, Align::Left, false);
        }
        TreeKind::File { selected } => {
            if *selected {
                fill_round(frame, RADIUS, p.sel_bg, alpha);
            } else if hovered || pressed {
                fill_round(frame, RADIUS, if pressed { p.tile_pressed } else { p.tile_hover }, alpha);
            }
            let fg = if *selected { p.sel_text } else { p.text_primary };
            let icon_fg = if *selected { p.sel_text } else { p.text_tertiary };
            // A file sits under its folder's name, past the chevron's column.
            let ix = x + CHEVRON + 2.0;
            stroke_icon(Icon::FileText, &Rect::new(ix, cy - ICON / 2.0, ICON, ICON), ICON, icon_fg, alpha);
            let tx = ix + ICON + ICON_GAP;
            draw_text(sh, &r.name, &Rect::new(tx, frame.y, (frame.right() - PAD_X - tx).max(0.0), frame.h), Style::Title, fg, alpha, Align::Left, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, depth: usize, kind: TreeKind) -> TreeRow {
        TreeRow { depth, name: name.into(), kind, key: name.into() }
    }

    #[test]
    fn rows_stack_with_a_gap_before_each_later_section() {
        let rows = vec![
            row("Rules", 0, TreeKind::Section { count: 1, folded: false }),
            row("CLAUDE.md", 0, TreeKind::File { selected: false }),
            row("Skills", 0, TreeKind::Section { count: 2, folded: false }),
            row("alpha", 0, TreeKind::Dir { open: true }),
            row("SKILL.md", 1, TreeKind::File { selected: true }),
        ];
        let (out, hint, h) = layout(&rows, 260.0);
        assert_eq!(out.len(), 5);
        assert_eq!(out[0].frame.y, LIST_TOP);
        assert_eq!(out[1].frame.y, LIST_TOP + SECTION_H + ROW_GAP);
        assert_eq!(out[2].frame.y, out[1].frame.bottom() + ROW_GAP + SECTION_GAP);
        assert_eq!(out[4].kind, RowKind::Harness { index: 4 });
        assert!(hint.is_none());
        assert_eq!(h, out[4].frame.bottom() + ROW_GAP + LIST_BOTTOM);
        assert_eq!(content_x(&out[4].frame, 1) - content_x(&out[3].frame, 0), INDENT);
    }

    #[test]
    fn an_empty_tree_keeps_the_hint_line() {
        let (out, hint, _) = layout(&[], 260.0);
        assert!(out.is_empty());
        assert_eq!(hint, Some(LIST_TOP));
    }
}
