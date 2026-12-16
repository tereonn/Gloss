//! How lines of code are drawn: the numbers and the signs, the colours and the backgrounds, the
//! wrapping, the marks in front of them, and how the column follows the cursor.

use std::ops::RangeInclusive;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::fit::{cells, end_of_path, spaced, wrapped};
use super::{ACCENT, SELECTION, column};
use crate::deps::storage::DialogState;
use crate::deps::tints::{Tint, Tints};
use crate::diff::ShownLine;
use crate::path::RelPath;
use crate::review::screen::{Focus, Panel, Screen, View};
use crate::syntax::{Kind, Piece};

/// Is the column the text of the note of a stop starts at, past the pointer, the bar and
/// `  ▸ `: where the numbers of the lines are, left of the code.
const NOTE_INDENT: usize = 8;

/// Is how many cells are left empty between the lines of the file and the frame on their right,
/// as many as the pointer takes on their left.
const RIGHT_MARGIN: usize = 2;

/// Is how many rows the lines of the file keep in sight above and below the cursor, as
/// `scrolloff` does in vim; fewer when the column is too low for them.
const SCROLL_MARGIN: usize = 3;

/// Is where the lines of the selected file are scrolled to.
#[derive(Default)]
pub struct LinesScroll {
    /// Is the first row shown; it follows the cursor of the screen.
    first: usize,
    /// Is the stop the rows were last brought to, as [`Screen::stop_place`] gives it; a stop
    /// shown anew is brought to the top, under the margin.
    stop: Option<(usize, usize)>,
    /// Is the view the rows were last drawn in and the row of the cursor from the top then: in
    /// the other view the cursor keeps that row.
    view: Option<(View, usize)>,
}

impl LinesScroll {
    /// Moves so that the rows of `cursor`, of `rows` in all, are in sight in `height` rows of the
    /// column, with [`SCROLL_MARGIN`] rows around them; rows that do not fit show from their
    /// start. In another view of `screen` than the last time the cursor keeps its row from the
    /// top; at another stop it is brought to the top, under the margin.
    fn follow(
        &mut self,
        screen: &Screen,
        cursor: &RangeInclusive<usize>,
        rows: usize,
        height: usize,
    ) {
        let margin = SCROLL_MARGIN.min(height.saturating_sub(1) / 2);
        let (top, bottom) = (*cursor.start(), *cursor.end());
        let stop = screen.stop_place();
        let view = screen.view();

        if stop.is_some() && stop != self.stop {
            self.first = top.saturating_sub(margin);
        } else {
            if let Some((last_view, row)) = self.view
                && last_view != view
            {
                self.first = top.saturating_sub(row);
            }
            if top < self.first + margin {
                self.first = top.saturating_sub(margin);
            } else if bottom + margin >= self.first + height {
                self.first = (bottom + margin + 1)
                    .min(rows)
                    .saturating_sub(height)
                    .min(top);
            }
        }
        self.stop = stop;
        self.view = Some((view, top.saturating_sub(self.first)));
    }
}

/// Draws the selected file in `area` as the diff or as the whole file, titled with its path and
/// the view; `scroll` is the first row shown, moved so that the cursor stays in sight. The
/// changed lines have the background of `tints`.
pub fn draw_lines(
    frame: &mut Frame,
    area: Rect,
    screen: &Screen,
    scroll: &mut LinesScroll,
    tints: Option<Tints>,
) {
    // The frame takes a cell on each side.
    let width = usize::from(area.width.saturating_sub(2));
    let height = usize::from(area.height.saturating_sub(2)).max(1);

    let (rows, cursor) = rows(screen, width.saturating_sub(RIGHT_MARGIN), tints);
    scroll.follow(screen, &cursor, rows.len(), height);

    let title = title(screen, width);
    let first = u16::try_from(scroll.first).unwrap_or(u16::MAX);
    let paragraph = Paragraph::new(rows)
        .block(column(&title, screen.focus() == Focus::Diff))
        .scroll((first, 0));
    frame.render_widget(paragraph, area);
}

/// Returns the title of the column `width` wide: the path of the file, or the end of one too
/// long, and what is shown of it.
fn title(screen: &Screen, width: usize) -> String {
    let titled = |path: &RelPath, what: &str| {
        let path = end_of_path(&path.to_string(), width.saturating_sub(cells(what) + 3));
        format!("{path} ({what})")
    };
    let view = match screen.view() {
        View::Diff => "diff",
        View::File => "file",
    };

    let title = match screen.panel() {
        // The whole file at the end of the iteration of the tour.
        Panel::Tours(_) => screen.selected_stop().map(|(tour, stop)| {
            let at = screen
                .iterations()
                .number(tour.iteration)
                .map_or_else(String::new, |number| format!(" at #{number}"));
            titled(&stop.file, &format!("file{at}"))
        }),
        // The selected edit alone, or the iteration the dialog was started in.
        Panel::Edits(_) => screen.selected_edit().and_then(|row| {
            let of = if row.edit.is_some() {
                " of the edit"
            } else {
                ""
            };
            Some(titled(&row.file?.path, &format!("{view}{of}")))
        }),
        Panel::Dialogs => screen.selected_file().map(|file| titled(&file.path, view)),
    };

    title.unwrap_or_else(|| {
        match screen.panel() {
            Panel::Tours(_) => "Tour",
            Panel::Edits(_) => "Edit",
            Panel::Dialogs => "Diff",
        }
        .to_owned()
    })
}

/// Returns the shown lines in rows `width` wide, and which of the rows are under the cursor.
///
/// The line under the cursor is pointed to by `❯` and, when the lines are focused, is in bold.
/// A line a dialog points to has a bar in front: bright for an open dialog, dim for a closed
/// one, thick for the selected one. The selected lines have a background of their own.
///
/// Over a tour the note of the stop stands above its lines, in rows of its own between the
/// lines of the file, under the code and on the bar of the stop; it is under the cursor with
/// the line it stands at.
fn rows(
    screen: &Screen,
    width: usize,
    tints: Option<Tints>,
) -> (Vec<Line<'static>>, RangeInclusive<usize>) {
    let focused = screen.focus() == Focus::Diff;
    let lines = screen.lines();
    let selected = screen.selected_lines();
    let selection = lines.selection();
    let within = |lines: &Option<RangeInclusive<usize>>, index| {
        lines.as_ref().is_some_and(|lines| lines.contains(&index))
    };
    let count = lines.list().len();
    let note = screen
        .stop_note()
        .map(|(at, note)| (at.min(count), note_rows(note, width)));
    let note_at = |index| {
        note.iter()
            .filter(move |(at, _)| *at == index)
            .flat_map(|(_, rows)| rows.clone())
    };

    let mut rows = Vec::new();
    let mut cursor = 0..=0;
    for (index, (line, mark)) in lines.list().iter().zip(screen.marks()).enumerate() {
        let under_cursor = index == lines.cursor();
        let first = rows.len();
        rows.extend(note_at(index));

        let mark = mark_span(mark, within(&selected, index));
        let pointer = pointer_span(under_cursor, focused);
        let no_pointer = pointer_span(false, focused);
        let tint = if within(&selection, index) {
            Some(Tint {
                line: SELECTION,
                words: SELECTION,
            })
        } else {
            line_tint(line, tints)
        };
        // The line under the cursor keeps its colours: a background would fight those of the
        // code.
        let style = if under_cursor && focused {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        let code_width = width.saturating_sub(pointer.width() + mark.width());
        let code = line_rows(line, lines.pieces(index), code_width, tint);
        rows.extend(code.into_iter().enumerate().map(|(row, code)| {
            let pointer = if row == 0 { &pointer } else { &no_pointer };
            let mut spans = vec![pointer.clone(), mark.clone()];
            spans.extend(code);
            Line::from(spans).patch_style(style)
        }));

        if under_cursor {
            cursor = first..=rows.len() - 1;
        }
    }
    rows.extend(note_at(count));

    (rows, cursor)
}

/// Returns the lines the message of the open window is about, in rows `width` wide, with a rule
/// under them, `height` rows at most: what does not fit is counted. Empty when the lines are
/// not among the shown ones.
pub fn modal_code(
    screen: &Screen,
    width: u16,
    height: u16,
    tints: Option<Tints>,
) -> Vec<Line<'static>> {
    /// Is how many rows are too few to leave any of them empty.
    const LOW: usize = 5;
    let (width, height) = (usize::from(width), usize::from(height));
    let Some(range) = screen.modal_lines().filter(|_| height > 1) else {
        return Vec::new();
    };
    let lines = screen.lines();
    let mut rows: Vec<Line> = range
        .filter_map(|index| Some((index, lines.list().get(index)?)))
        .flat_map(|(index, line)| {
            line_rows(line, lines.pieces(index), width, line_tint(line, tints))
        })
        .map(Line::from)
        .collect();

    // An empty row above the code and one under it, unless the window is too low for them.
    let padding = usize::from(height > LOW);
    // The rule takes a row, and so does the count.
    let most = height - 1 - 2 * padding;
    if rows.len() > most {
        let shown = most.saturating_sub(1);
        let more = format!("… {} more rows", rows.len() - shown);
        rows.truncate(shown);
        rows.push(Line::from(more.dim()));
    }
    for _ in 0..padding {
        rows.insert(0, Line::raw(""));
        rows.push(Line::raw(""));
    }
    rows.push(Line::from("─".repeat(width).dim()));

    rows
}

/// Returns the rows of the note of a stop in lines `width` wide: an empty row, the note
/// wrapped, an empty row, all on the bar of the stop. The note starts where the numbers of the
/// lines do, with `▸`, in the colour of the bar: placed and coloured unlike the code, it is
/// not read as a line of it.
fn note_rows(note: &str, width: usize) -> Vec<Line<'static>> {
    let row = |marker: &'static str, text: Span<'static>| {
        Line::from(vec![
            Span::raw("  "),
            "▐▌".fg(ACCENT).bold(),
            marker.fg(ACCENT),
            text,
        ])
    };
    let empty = || row("", Span::raw(""));

    let mut rows = vec![empty()];
    for (index, text) in wrapped(note, width.saturating_sub(NOTE_INDENT))
        .into_iter()
        .enumerate()
    {
        let marker = if index == 0 { "  ▸ " } else { "    " };
        rows.push(row(marker, text.fg(ACCENT).italic()));
    }
    rows.push(empty());

    rows
}

/// Returns the column in front of a line that points to it when it is `under_cursor`: bright
/// when the lines are `focused`, dim otherwise; spaces for another line. It keeps the
/// background of the terminal, as the bar of dialogs does.
fn pointer_span(under_cursor: bool, focused: bool) -> Span<'static> {
    let span = match (under_cursor, focused) {
        (false, _) => Span::raw("  "),
        (true, true) => "❯ ".fg(ACCENT).bold(),
        (true, false) => "❯ ".dim(),
    };

    span.bg(Color::Reset)
}

/// Returns the bar in front of a line with the dialogs in state `mark`, a thick one when the
/// line is of the `selected` dialog; spaces when there is none.
///
/// The selected dialog stands out by its bar alone: a background would hide the colours of the
/// diff and of the code. The bar keeps the background of the terminal under the selection.
fn mark_span(mark: Option<DialogState>, selected: bool) -> Span<'static> {
    let bar = if selected { "▐▌" } else { "│ " };
    let span = match mark {
        None => Span::raw("  "),
        Some(DialogState::Open) => bar.fg(ACCENT).bold(),
        Some(DialogState::Closed) => bar.dark_gray(),
    };

    span.bg(Color::Reset)
}

/// Returns the backgrounds of `line` among `tints`; `None` for a line that did not change.
fn line_tint(line: &ShownLine, tints: Option<Tints>) -> Option<Tint> {
    match line {
        ShownLine::Removed { .. } => Some(tints?.removed),
        ShownLine::Added { .. } => Some(tints?.added),
        _ => None,
    }
}

/// Returns the rows of `line` of a file in `width` cells, its code in `pieces` by kind: its
/// head, the numbers and the sign, then the code, which wraps under its start. With `tint` the
/// rows have its backgrounds, to their end.
fn line_rows(
    line: &ShownLine,
    pieces: &[Piece],
    width: usize,
    tint: Option<Tint>,
) -> Vec<Vec<Span<'static>>> {
    let (head, code) = shown_line(line, pieces, tint.map(|tint| tint.words));
    let head_width = head.width();
    let code_width = width.saturating_sub(head_width);

    code_rows(&code, code_width)
        .into_iter()
        .enumerate()
        .map(|(row, code)| {
            let head = if row == 0 {
                head.clone()
            } else {
                Span::raw(" ".repeat(head_width))
            };
            let mut spans = vec![head];
            spans.extend(code);
            if let Some(tint) = tint {
                let used: usize = spans.iter().map(Span::width).sum();
                spans.push(Span::raw(" ".repeat(width.saturating_sub(used))));
                for span in &mut spans {
                    span.style.bg = span.style.bg.or(Some(tint.line));
                }
            }
            spans
        })
        .collect()
}

/// Returns how `line` of a file is drawn: its head, the numbers and the sign, and its code in
/// `pieces` by kind; the code is drawn without colours when there are none. The words that
/// changed in it have the background `words`. A note and the head of a hunk have no head: they
/// are all code.
///
/// The head is the numbers of the line before and after the iteration, then `-` for a removed
/// line and `+` for an added one. What the line is shows in the colour of its numbers and sign
/// too: the code keeps the colours of its kinds.
fn shown_line(
    line: &ShownLine,
    pieces: &[Piece],
    words: Option<Color>,
) -> (Span<'static>, Vec<Span<'static>>) {
    let (head, text, changed, colour) = match line {
        ShownLine::Note(text) => return (Span::raw(""), vec![text.clone().dim().italic()]),
        ShownLine::Hunk(text) => return (Span::raw(""), vec![text.clone().cyan()]),
        ShownLine::Context { old, new, text } => {
            (format!("{old:>4} {new:>4}   "), text, &[][..], None)
        }
        ShownLine::Removed { old, text, words } => (
            format!("{old:>4}      - "),
            text,
            words.as_slice(),
            Some(Color::Red),
        ),
        ShownLine::Added { new, text, words } => (
            format!("     {new:>4} + "),
            text,
            words.as_slice(),
            Some(Color::Green),
        ),
    };

    let head = match colour {
        Some(colour) => head.fg(colour),
        None => Span::raw(head),
    };
    // What the pieces do not cover is drawn too, without a colour.
    let rest = Piece {
        kind: None,
        len: text.len(),
    };
    let mut code = Vec::new();
    let mut start = 0;
    for piece in pieces.iter().chain([&rest]) {
        // The last piece takes the line break too, which `text` is without.
        let end = (start + piece.len).min(text.len());
        // A piece is cut where a changed word starts or ends in it.
        let mut cuts: Vec<usize> = changed
            .iter()
            .flat_map(|word| [word.start, word.end])
            .filter(|cut| (start + 1..end).contains(cut))
            .collect();
        cuts.insert(0, start);
        cuts.push(end);
        for cut in cuts.windows(2) {
            let part = text.get(cut[0]..cut[1]).unwrap_or_default();
            let mut style = piece.kind.map_or_else(Style::new, kind_style);
            if changed.iter().any(|word| word.contains(&cut[0])) {
                style.bg = words;
            }
            code.push(Span::styled(spaced(part), style));
        }
        start = end;
    }

    (head, code)
}

/// Returns `code` in rows of at most `width` cells; a row breaks anywhere, as code has no
/// words to keep whole. Code that fits, and no code, is a single row.
fn code_rows(code: &[Span<'_>], width: usize) -> Vec<Vec<Span<'static>>> {
    let width = width.max(1);
    let mut rows = vec![Vec::new()];
    let mut used = 0;
    for span in code {
        for grapheme in span.styled_graphemes(Style::new()) {
            let cells = cells(grapheme.symbol);
            if used > 0 && used + cells > width {
                rows.push(Vec::new());
                used = 0;
            }
            used += cells;
            let row: &mut Vec<Span<'static>> = rows.last_mut().expect("there is always a row");
            match row.last_mut() {
                Some(last) if last.style == grapheme.style => {
                    last.content.to_mut().push_str(grapheme.symbol);
                }
                _ => row.push(Span::styled(grapheme.symbol.to_owned(), grapheme.style)),
            }
        }
    }

    rows
}

/// Returns how code of `kind` is drawn. Code of no kind has the colour of the text.
///
/// A comment is dimmed rather than grey: grey is the background of the selected dialog.
fn kind_style(kind: Kind) -> Style {
    match kind {
        Kind::Keyword => Style::new().fg(Color::Magenta),
        Kind::Type => Style::new().fg(Color::Cyan),
        Kind::String => Style::new().fg(Color::Green),
        Kind::Constant => Style::new().fg(Color::Yellow),
        Kind::Comment => Style::new().add_modifier(Modifier::DIM | Modifier::ITALIC),
    }
}
