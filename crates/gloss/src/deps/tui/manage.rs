//! How the manager is drawn: the tree of files, a row each, the keys below, and in a window over
//! them the warning before a deletion and how far the deletion is.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Padding, Paragraph};

use super::fit::{cells, short_name, wrapped};
use super::{ACCENT, highlight};
use crate::manager::screen::{Button, Mark, Screen};
use crate::manager::tree::{Node, Row};
use crate::text;

/// Is the colour of the warning before something is deleted for good.
const WARNING: Color = Color::Red;

/// Is what the marks and the last column mean; on the frame of the tree, always in sight.
const LEGEND: &str = "[x] followed · [~] in part · [ ] left out · in history: size in the database";

/// Is the keys.
const KEYS: &str = "Space follow / leave out · d delete from history · \
     Enter ← → open, close · ↑ ↓ move · q leave";

/// Is how many cells a window takes at most.
const WINDOW_WIDTH: u16 = 64;

/// Draws `screen` on `frame`; while something is deleted, `deleting` is how many files are done
/// and how many there are.
pub fn draw_manager(frame: &mut Frame, screen: &Screen, deleting: Option<(usize, usize)>) {
    /// Is how many cells the two columns of numbers take: the files and the history.
    const FILES: usize = 20;
    const HISTORY: usize = 11;

    // All of the keys are shown: they take the rows they need.
    let below = wrapped(KEYS, usize::from(frame.area().width).saturating_sub(2));
    let [area, bottom] = Layout::vertical([
        Constraint::Min(5),
        Constraint::Length(u16::try_from(below.len()).unwrap_or(u16::MAX)),
    ])
    .areas(frame.area());
    let below: Vec<Line> = below
        .into_iter()
        .map(|row| Line::from(format!(" {row}").dim()))
        .collect();
    frame.render_widget(Paragraph::new(below), bottom);

    let block = Block::bordered()
        .title(screen.title())
        .title_bottom(LEGEND)
        .border_style(Style::new().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [head, area] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);

    let name_width = usize::from(inner.width).saturating_sub(FILES + HISTORY + 2);
    let columns = format!(
        " {:<name_width$}{:>FILES$}{:>HISTORY$} ",
        "", "files", "in history"
    );
    frame.render_widget(Line::from(columns.dim()), head);

    // The selected row stays in the middle: what is above and below it is in sight. Only the
    // rows in sight are put together, for a directory may have thousands.
    let rows = screen.tree().rows();
    let height = usize::from(area.height);
    let selected = rows
        .iter()
        .position(|row| Some(row.node) == screen.selected())
        .unwrap_or(0);
    let first = selected
        .saturating_sub(height / 2)
        .min(rows.len().saturating_sub(height));
    let lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(index, row)| {
            let mark = screen.mark(row.node);
            let name = name_column(screen.tree().node(row.node), mark, row, name_width);
            let line = Line::from(vec![
                Span::raw(format!(" {name}")),
                Span::raw(format!("{:>FILES$}", screen.files_label(row.node))),
                Span::raw(format!("{:>HISTORY$} ", screen.kept_label(row.node))),
            ]);
            if index == selected {
                line.style(highlight(true))
            } else if mark == Mark::Out {
                line.style(Style::new().dim())
            } else {
                line
            }
        })
        .collect();
    if lines.is_empty() {
        frame.render_widget(Line::from(" no files".dim()), area);
    } else {
        frame.render_widget(Paragraph::new(lines), area);
    }

    if let Some((words, (_, button))) = screen.warning_words().zip(screen.warning()) {
        draw_warning(frame, &words, button);
    }
    if let Some((done, total)) = deleting {
        let progress = Line::raw(text::progress(done, total)).centered();
        draw_window(frame, "Deleting from history", "", vec![progress]);
    }
}

/// Draws over `frame` the window of `warning`, shown before something is deleted, with its two
/// buttons, `selected` one of them.
fn draw_warning(frame: &mut Frame, warning: &str, selected: Button) {
    // The frame and a cell inside it on each side.
    let room = usize::from(WINDOW_WIDTH.min(frame.area().width).saturating_sub(4));
    let mut lines: Vec<Line> = Vec::new();
    for (index, line) in warning.lines().enumerate() {
        // The question stands out from what there is to know.
        let style = if index == 0 {
            Style::new().bold()
        } else {
            Style::new()
        };
        lines.extend(
            wrapped(line, room)
                .into_iter()
                .map(|row| Line::styled(row, style)),
        );
    }
    let button = |label: &'static str, button: Button, colour: Color| {
        if button == selected {
            Span::styled(label, highlight(true).fg(colour).bold())
        } else {
            Span::raw(label)
        }
    };
    lines.push(Line::raw(""));
    lines.push(
        Line::from(vec![
            button("[ Keep ]", Button::Keep, ACCENT),
            Span::raw("   "),
            button("[ Delete ]", Button::Delete, WARNING),
        ])
        .centered(),
    );

    let keys = "← → choose · Enter press · Esc keep";
    draw_window(frame, "Delete from history", keys, lines);
}

/// Draws over the middle of `frame` a window of `lines` with `title`, and its `keys` below, in
/// the colour of a deletion.
fn draw_window(frame: &mut Frame, title: &str, keys: &str, lines: Vec<Line>) {
    let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
    let area = frame.area().centered(
        Constraint::Length(WINDOW_WIDTH.min(frame.area().width)),
        Constraint::Length(height),
    );
    let block = Block::bordered()
        .title(title)
        .title_bottom(keys)
        .padding(Padding::horizontal(1))
        .border_style(Style::new().fg(WARNING));
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// Returns the column of the name of `node`, the node of `row`, `width` cells wide: moved to
/// the right under its directory, with a triangle for a directory and a box that tells whether
/// gloss follows it, as `mark` says: `[x]` all of it, `[~]` a part, `[ ]` nothing.
fn name_column(node: &Node, mark: Mark, row: &Row, width: usize) -> String {
    let fold = match (node.is_dir, node.open) {
        (false, _) => ' ',
        (true, true) => '▾',
        (true, false) => '▸',
    };
    let mark = match mark {
        Mark::Out => ' ',
        Mark::Part => '~',
        Mark::Followed => 'x',
    };
    let start = format!("{}{fold} [{mark}] ", "  ".repeat(row.depth));
    let end = if node.is_dir { "/" } else { "" };
    // A name may have a line break in it, or worse.
    let name = node.name.replace(char::is_control, "?");
    let room = width.saturating_sub(cells(&start) + cells(end) + 1);
    let name = format!("{start}{}{end}", short_name(&name, room));

    let rest = width.saturating_sub(cells(&name));
    format!("{name}{}", " ".repeat(rest))
}
