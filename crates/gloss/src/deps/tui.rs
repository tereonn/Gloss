//! How the interface is drawn: ratatui and crossterm, the raw mode, the layout of the columns,
//! the colours, reading the keys.

use std::io;
use std::ops::RangeInclusive;
use std::time::Duration;

use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::{execute, terminal};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Clear, HighlightSpacing, List, ListItem, ListState, Padding, Paragraph, Wrap,
};
use ratatui::{DefaultTerminal, Frame};

use crate::carry::Change;
use crate::deps::storage::{
    self, About, Author, Dialog, DialogState, DiffOf, IterationId, Message,
};
use crate::diff::{self, ShownLine};
use crate::path::RelPath;
use crate::record::Status;
use crate::review::edits::Edits;
use crate::review::screen::{Entry, Focus, HELP, Key, Origin, Panel, Quit, Screen, View};
use crate::review::tours::Walk;
use crate::syntax::{Kind, Piece};
use crate::target::Target;

/// Is the width of each side column, in cells.
const SIDE_WIDTH: u16 = 32;

// Every colour is one of the 16 the terminal's theme defines: the interface looks as the
// reviewer set their terminal up, in a dark theme and in a light one.

/// Is the colour of what stands out: the focused column, the open window, open dialogs, the
/// reviewer's name.
const ACCENT: Color = Color::Yellow;

/// Is the colour that marks the selected dialog: the background of its row in the list out of
/// focus, and the thin line left of its messages on the place the window is open on. In the
/// diff its lines have a thick bar instead: a background would hide the colours there.
const SELECTED_DIALOG: Color = Color::DarkGray;

/// Is the column the text of the note of a stop starts at, past the pointer, the bar and
/// `  ▸ `: where the numbers of the lines are, left of the code.
const NOTE_INDENT: usize = 8;

/// Is the background of the lines the reviewer selects for a new dialog.
const SELECTION: Color = Color::Blue;

/// Is how many rows the lines of the file keep in sight above and below the cursor, as
/// `scrolloff` does in vim; fewer when the column is too low for them.
const SCROLL_MARGIN: usize = 3;

/// Is the terminal taken by the review.
/// Is where the lines of the selected file are scrolled to.
#[derive(Default)]
struct LinesScroll {
    /// Is the first row shown; it follows the cursor of the screen.
    first: usize,
    /// Is the stop the rows were last brought to, as [`Screen::stop_place`] gives it; a stop
    /// shown anew is brought to the top, under the margin.
    stop: Option<(usize, usize)>,
    /// Is the view the rows were last drawn in and the row of the cursor from the top then: in
    /// the other view the cursor keeps that row.
    view: Option<(View, usize)>,
}

pub struct Tui {
    /// Is the terminal in the full-screen mode.
    terminal: DefaultTerminal,
    /// Is where the lines of the selected file are scrolled to.
    lines_scroll: LinesScroll,
    /// Is whether the terminal was asked to tell keys apart that it sends alike by default,
    /// such as `Shift-Enter` and `Enter`; it is asked back when the `Tui` is dropped.
    enhanced_keys: bool,
}

impl Tui {
    /// Puts the terminal in the full-screen mode; it is put back when the `Tui` is dropped.
    /// A terminal that can tell `Shift-Enter` from `Enter` is asked to.
    ///
    /// # Errors
    ///
    /// Returns the error of the terminal.
    pub fn open() -> io::Result<Tui> {
        let terminal = ratatui::try_init()?;
        let enhanced_keys = terminal::supports_keyboard_enhancement().unwrap_or(false);
        if enhanced_keys {
            execute!(
                io::stdout(),
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            )?;
        }

        Ok(Tui {
            terminal,
            lines_scroll: LinesScroll::default(),
            enhanced_keys,
        })
    }

    /// Draws `screen`: iterations and files on the left, the diff in the middle, the messages
    /// on the right.
    ///
    /// # Errors
    ///
    /// Returns the error of the terminal.
    pub fn draw(&mut self, screen: &Screen) -> io::Result<()> {
        let lines_scroll = &mut self.lines_scroll;
        self.terminal
            .draw(|frame| draw(frame, screen, lines_scroll))?;

        Ok(())
    }

    /// Waits up to `wait` for a key and returns it as pressed; `None` when none came. Keys the
    /// screen does not know are skipped.
    ///
    /// # Errors
    ///
    /// Returns the error of the terminal.
    pub fn next_key(&mut self, wait: Duration) -> io::Result<Option<Key>> {
        if !event::poll(wait)? {
            return Ok(None);
        }
        let Event::Key(key) = event::read()? else {
            return Ok(None);
        };
        if key.kind != KeyEventKind::Press {
            return Ok(None);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return Ok(match key.code {
                KeyCode::Char('c') => Some(Key::Interrupt),
                KeyCode::Char(c) => Some(Key::Ctrl(c)),
                _ => None,
            });
        }

        Ok(match key.code {
            KeyCode::Esc => Some(Key::Escape),
            // Only a terminal asked in `open` tells `Shift-Enter` apart.
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => Some(Key::NewLine),
            KeyCode::Enter => Some(Key::Enter),
            KeyCode::Backspace => Some(Key::Backspace),
            KeyCode::Tab => Some(Key::NextColumn),
            KeyCode::BackTab => Some(Key::PreviousColumn),
            KeyCode::Down => Some(Key::Down),
            KeyCode::Up => Some(Key::Up),
            KeyCode::Char(c) => Some(Key::Char(c)),
            _ => None,
        })
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        if self.enhanced_keys {
            // The terminal is put back as well as it can be; an error here has nowhere to go.
            let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
        }
        ratatui::restore();
    }
}

/// Draws `screen` on `frame`; `lines_scroll` is where the lines of the selected file are
/// scrolled to, moved so that the cursor stays in sight.
fn draw(frame: &mut Frame, screen: &Screen, lines_scroll: &mut LinesScroll) {
    let [columns, status] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());
    let [left, center, right] = Layout::horizontal([
        Constraint::Length(SIDE_WIDTH),
        Constraint::Min(20),
        Constraint::Length(SIDE_WIDTH),
    ])
    .areas(columns);
    draw_status(frame, status, screen);
    let [iterations_area, files_area] =
        Layout::vertical([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(left);

    draw_iterations(frame, iterations_area, screen);
    draw_files(frame, files_area, screen);
    draw_lines(frame, center, screen, lines_scroll);
    draw_dialogs(frame, right, screen);
    draw_modal(frame, center, screen);
    draw_sessions(frame, center, screen);
    draw_help(frame, columns, screen);
}

/// Draws the help on the keys over `area` when it is shown: the sections in two columns, each
/// its title and then a row a key, the keys lined up.
fn draw_help(frame: &mut Frame, area: Rect, screen: &Screen) {
    if !screen.help() {
        return;
    }
    let area = area.inner(Margin::new(2, 0));
    let block = Block::bordered()
        .title("Keys")
        .title_bottom("any key closes")
        .border_style(Style::new().fg(ACCENT));
    let inner = block.inner(area).inner(Margin::new(1, 0));
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);

    let width = HELP
        .iter()
        .flat_map(|(_, rows)| rows.iter())
        .map(|(keys, _)| keys.chars().count())
        .max()
        .unwrap_or(0);
    let mut lines: Vec<Line> = Vec::new();
    // The right column starts with the section that would take the left past half the lines.
    let total: usize = HELP.iter().map(|(_, rows)| rows.len() + 1).sum();
    let mut split = None;
    for (title, rows) in HELP {
        if split.is_none() && (lines.len() + rows.len() + 1) * 2 > total {
            split = Some(lines.len());
        }
        if !title.is_empty() {
            lines.push(Line::from(title.fg(ACCENT).bold()));
        }
        for (keys, what) in *rows {
            lines.push(if keys.is_empty() {
                Line::from(what.dim())
            } else {
                Line::from(vec![format!("  {keys:<width$}  ").bold(), (*what).into()])
            });
        }
    }
    let split = split.unwrap_or(lines.len());
    let right = lines.split_off(split);

    let [left_area, right_area] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(inner);
    frame.render_widget(Paragraph::new(lines), left_area);
    frame.render_widget(Paragraph::new(right), right_area);
}

/// Returns how the reviewer sees the session named `name`; the one without a name is the
/// whole history.
fn session_label(name: Option<&str>) -> &str {
    name.unwrap_or("all history")
}

/// Draws the open window of sessions over the middle of `area`: a row each, the active one
/// marked, and below either the name of a new session being written, the question whether
/// to delete the selected one, or the keys. Nothing is drawn when the window is not open.
fn draw_sessions(frame: &mut Frame, area: Rect, screen: &Screen) {
    let Some(window) = screen.sessions() else {
        return;
    };
    let area = area.inner(Margin::new(6, 3));
    let block = Block::bordered()
        .title("Sessions")
        .border_style(Style::new().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);

    let [list_area, bottom] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(3)]).areas(inner);
    let items: Vec<ListItem> = window
        .list()
        .iter()
        .map(|session| {
            let mark = if session.active { "●" } else { " " };
            let since = match screen.iteration_number(session.mark) {
                Some(number) => format!("  marked on #{number}"),
                None => String::new(),
            };
            ListItem::new(Line::from(vec![
                format!("{mark} {}", session_label(session.name.as_deref())).into(),
                since.dim(),
            ]))
        })
        .collect();
    let selected = window
        .selected_session()
        .and_then(|selected| position(window.list(), selected));
    let rows = list(
        items,
        Block::new(),
        highlight(window.naming().is_none() && !window.confirming()),
    );
    let mut state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(rows, list_area, &mut state);

    let (title, text) = match (window.naming(), window.confirming()) {
        (Some(name), _) => (
            "Name of the new session · empty: date and time".into(),
            Line::from(vec![name.into(), " ".reversed()]),
        ),
        (None, true) => (
            "Delete the session? Its mark only goes. y/n"
                .fg(ACCENT)
                .bold(),
            Line::raw(""),
        ),
        (None, false) => (
            Span::raw(""),
            Line::from("Enter switch · n new · d delete · Esc close".dim()),
        ),
    };
    frame.render_widget(
        Paragraph::new(text).block(Block::bordered().title(title)),
        bottom,
    );
}

/// Draws the open window of a dialog over the middle of `area`: the messages, each under the
/// name of who wrote it, and the field with the message being written. Nothing is drawn when
/// no window is open.
fn draw_modal(frame: &mut Frame, area: Rect, screen: &Screen) {
    let Some(modal) = screen.modal() else {
        return;
    };
    let area = area.inner(Margin::new(4, 2));
    let title = match (modal.dialog(), modal.about(), screen.modal_about()) {
        (Some(_), Some(DiffOf::Edit(_)), Some(about)) => format!(
            "{} · {}",
            modal.target(),
            edit_label(
                screen,
                about.iteration,
                &about.file.path,
                modal.about_lines()
            )
        ),
        (Some(_), Some(DiffOf::Iteration(iteration)), _) => format!(
            "{} in {} · dialog from {}",
            modal.target(),
            number_label(screen, iteration),
            span_label(screen, modal.span()).unwrap_or_else(|| "another iteration".to_owned())
        ),
        (Some(_), _, _) => modal.target().to_string(),
        (None, _, _) => format!("new dialog on {}", modal.target()),
    };
    let keys = if modal.editing().is_some() {
        "Enter save · emptied, Enter deletes · ↑↓ another · Esc drop the change"
    } else if screen.modal_taken() {
        "the agent is on this dialog · Enter send · Shift-Enter new line · Esc close"
    } else {
        "Enter send · Shift-Enter new line · ↑ edit yours · Esc close"
    };
    let block = Block::bordered()
        .title(title)
        .title_bottom(keys)
        .border_style(Style::new().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);

    // The input grows with what is written, up to half the window; the frame takes two rows.
    let mut input_lines: Vec<Line> = modal.input().split('\n').map(Line::raw).collect();
    // Text is only added and erased at its end, so the cursor stands there; it is drawn as a
    // cell, which wraps with the text. A question takes the keys instead: no cursor then.
    if modal.confirming().is_none()
        && let Some(last) = input_lines.last_mut()
    {
        last.push_span(" ".reversed());
    }
    let input = Paragraph::new(input_lines).wrap(Wrap { trim: false });
    let input_rows = input.line_count(inner.width.saturating_sub(2));
    let input_height = u16::try_from(input_rows)
        .unwrap_or(u16::MAX)
        .saturating_add(2)
        .min(inner.height / 2);
    let [feed_area, input_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(input_height)]).areas(inner);

    let mut feed: Vec<(Line, bool)> = Vec::new();
    for entry in screen.modal_feed() {
        match entry {
            Entry::Message(message) => {
                let author = match message.author {
                    Author::Reviewer => "Reviewer".fg(ACCENT).bold(),
                    Author::Agent => "Agent".cyan().bold(),
                };
                let mut head = Line::from(author);
                let label = match &message.about {
                    Some(About::Edit(edited)) => Some(edit_label(
                        screen,
                        edited.iteration,
                        &edited.file.path,
                        message.lines.as_ref(),
                    )),
                    Some(About::Iteration(iteration)) => {
                        let number = number_label(screen, *iteration);
                        Some(match &message.lines {
                            Some(lines) => format!("in {number}: {lines}"),
                            None => format!("in {number}"),
                        })
                    }
                    None => None,
                };
                if let Some(label) = label {
                    head.push_span(format!(" · {label}").dim());
                }
                if modal.editing() == Some(message.id) {
                    head.push_span(" · editing".fg(ACCENT).bold());
                }
                // The messages on the place the window was opened on stand out by a line on
                // their left.
                let on_place = modal.is_on_place(message);
                feed.push((head, on_place));
                feed.extend(
                    message
                        .text
                        .split('\n')
                        .map(|line| (Line::raw(line), on_place)),
                );
            }
            Entry::Unanswered(_) => {
                feed.push((
                    Line::from("Agent took it and did not answer".yellow().bold()),
                    false,
                ));
            }
        }
        feed.push((Line::raw(""), false));
    }
    draw_feed(frame, feed_area, feed);

    let input_title = match (modal.confirming(), modal.editing()) {
        (Some(true), _) => "Delete the message and its whole dialog? y/n"
            .fg(ACCENT)
            .bold(),
        (Some(false), _) => "Delete the message? y/n".fg(ACCENT).bold(),
        (None, Some(_)) => "Editing your message".into(),
        (None, None) => "Message".into(),
    };
    let input = scrolled_to_end(
        input,
        input_area.width.saturating_sub(2),
        input_area.height.saturating_sub(2),
    )
    .block(Block::bordered().title(input_title));
    frame.render_widget(input, input_area);
}

/// Draws the messages of a dialog window in `area`, a line each of `feed` wrapped, scrolled so
/// that the newest are in sight. A line marked in `feed` has a thin line on its left, down all
/// its rows.
fn draw_feed(frame: &mut Frame, area: Rect, feed: Vec<(Line<'_>, bool)>) {
    let [bar_area, text_area] =
        Layout::horizontal([Constraint::Length(2), Constraint::Min(1)]).areas(area);
    let mut bars = Vec::new();
    let mut lines = Vec::new();
    for (line, marked) in feed {
        let rows = Paragraph::new(line.clone())
            .wrap(Wrap { trim: false })
            .line_count(text_area.width);
        let bar = if marked {
            Line::from("▎".fg(SELECTED_DIALOG))
        } else {
            Line::raw("")
        };
        bars.extend(std::iter::repeat_n(bar, rows));
        lines.push(line);
    }
    let hidden = bars.len().saturating_sub(usize::from(text_area.height));
    let scroll = (u16::try_from(hidden).unwrap_or(u16::MAX), 0);

    frame.render_widget(Paragraph::new(bars).scroll(scroll), bar_area);
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll(scroll),
        text_area,
    );
}

/// Returns what names the file `path` of an edit of the agent in `iteration`, or `lines` of
/// its diff when there are any.
fn edit_label(
    screen: &Screen,
    iteration: IterationId,
    path: &RelPath,
    lines: Option<&Target>,
) -> String {
    let place = lines.map_or_else(|| path.to_string(), ToString::to_string);
    match screen.iteration_number(iteration) {
        Some(number) => format!("on the edit in #{number}: {place}"),
        None => format!("on the edit of {place}"),
    }
}

/// Returns `paragraph` scrolled so that its last row is in sight when its lines are wrapped to
/// `width` and `height` rows are shown.
fn scrolled_to_end(paragraph: Paragraph<'_>, width: u16, height: u16) -> Paragraph<'_> {
    let hidden = paragraph
        .line_count(width)
        .saturating_sub(usize::from(height));

    paragraph.scroll((u16::try_from(hidden).unwrap_or(u16::MAX), 0))
}

/// Draws the shown dialogs of the selected iteration in `area`, titled with what is shown: a
/// row each, with its state, file and lines and the number of messages, and the start of its
/// first message under it.
fn draw_dialogs(frame: &mut Frame, area: Rect, screen: &Screen) {
    match screen.panel() {
        Panel::Tours(walk) => return draw_tours(frame, area, screen, walk),
        Panel::Edits(edits) => return draw_edits(frame, area, screen, edits),
        Panel::Dialogs => {}
    }
    let focused = screen.focus() == Focus::Messages;
    let title = if screen.show_closed() {
        "Messages (all)"
    } else {
        "Messages (open)"
    };
    let block = column(title, focused);
    let dialogs = screen.dialogs();
    if dialogs.is_empty() {
        let empty = list(
            [ListItem::new("no messages yet".dim())],
            block,
            Style::new(),
        );
        frame.render_widget(empty, area);
        return;
    }

    let items: Vec<ListItem> = dialogs
        .iter()
        .map(|dialog| dialog_item(screen, dialog))
        .collect();
    let selected = screen.selected_dialog().and_then(|selected| {
        dialogs
            .iter()
            .position(|shown| std::ptr::eq(*shown, selected))
    });
    // Out of focus the selected dialog keeps a quiet background.
    let style = if focused {
        highlight(true)
    } else {
        Style::new().bg(SELECTED_DIALOG)
    };
    let list = list(items, block, style);
    let mut state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(list, area, &mut state);
}

/// Draws in `area` the shown `edits` of a dialog, with the selected file marked: first the
/// origin, the file as it was commented, then the edits in the order they were made.
///
/// Each of them opens with a line of the iteration and who spoke: the first line of the comment
/// for the origin, of the answer that closed an edit, or that the agent did not answer. Under
/// it go its files, a row each, with the status and the path.
fn draw_edits(frame: &mut Frame, area: Rect, screen: &Screen, edits: &Edits) {
    let title = format!("Edits of dialog {}", edits.dialog());
    let block = column(&title, screen.focus() == Focus::Messages).title_bottom("t back");

    let rows = screen.edit_rows();
    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let first_line =
                |message: &Message| message.text.lines().next().unwrap_or_default().to_owned();
            let mut file = vec![row.file.map_or_else(
                || Line::from("   no file changed".dim()),
                |file| Line::from(format!("   {} {}", status_letter(file.status), file.path)),
            )];
            file.extend(row.replies.iter().map(|reply| {
                Line::from(format!("     Reviewer: {}", first_line(reply)).fg(ACCENT))
            }));
            let same_edit = index > 0
                && row.edit.map(|edit| edit.id) == rows[index - 1].edit.map(|edit| edit.id);
            if same_edit {
                return ListItem::new(file);
            }

            let place = span_label(screen, row.span).unwrap_or_else(|| "  ".to_owned());
            let said = match (row.edit, row.message) {
                (None, Some(message)) => format!("Reviewer: {}", first_line(message)).fg(ACCENT),
                (Some(_), Some(message)) => format!("Agent: {}", first_line(message)).cyan(),
                (_, None) => "no answer".yellow(),
            };
            let mut lines = vec![Line::from(vec![format!("{place} ").into(), said])];
            lines.extend(file);
            ListItem::new(lines)
        })
        .collect();
    let list = list(items, block, highlight(screen.focus() == Focus::Messages));
    let mut state = ListState::default().with_selected(Some(edits.row()));
    frame.render_stateful_widget(list, area, &mut state);
}

/// Draws in `area` the tours as `walk` goes through them: the list of them, newest first, with
/// the selected one marked; or the tour it is in, its question and then its stops.
///
/// In the list a tour is its iteration and its question, `new` in front while the reviewer has
/// not opened it, and how many stops it has under them. In a tour each stop is a row with the
/// path and the lines and the note under them; the stops of a route are numbered, those of a
/// set of places have a dot. The question and the notes wrap to the width of the column, under
/// their own start.
fn draw_tours(frame: &mut Frame, area: Rect, screen: &Screen, walk: &Walk) {
    // The frame takes a cell on each side, the mark of the selected row one more.
    let width = usize::from(area.width.saturating_sub(3));
    let focused = screen.focus() == Focus::Messages;
    let tours = screen.tours();
    let Some(tour) = tours.entered(walk) else {
        let title = format!("Tours ({})", tours.list().len());
        let block = column(&title, focused).title_bottom("Enter open · d delete · T back");
        if tours.list().is_empty() {
            let empty = list([ListItem::new("no tours yet".dim())], block, Style::new());
            frame.render_widget(empty, area);
            return;
        }
        let items: Vec<ListItem> = tours
            .list()
            .iter()
            .map(|tour| {
                let mut lines = tour_head(screen, tour, width);
                let count = tour.stops.len();
                let what = match (tour.list, count) {
                    (true, 1) => "place",
                    (true, _) => "places",
                    (false, 1) => "stop",
                    (false, _) => "stops",
                };
                lines.push(Line::from(format!("  {count} {what}").dim()));
                ListItem::new(lines)
            })
            .collect();
        let list = list(items, block, highlight(focused));
        let mut state = ListState::default().with_selected(tours.tour_row(walk));
        frame.render_stateful_widget(list, area, &mut state);
        return;
    };

    let block = column("Tour", focused).title_bottom("Esc tours · d delete · T back");
    // The question heads the tour; the stops are the rows under it.
    let mut items = vec![ListItem::new(tour_head(screen, tour, width))];
    let selected = tours.stop_index(walk).map(|index| index + 1);
    for (index, stop) in tour.stops.iter().enumerate() {
        let lead = if tour.list {
            "  ·".to_owned()
        } else {
            format!("{:>3}.", index + 1)
        };
        let place = match &stop.lines {
            Some(lines) if lines.start() == lines.end() => {
                format!("{}:{}", stop.file, lines.start())
            }
            Some(lines) => format!("{}:{}-{}", stop.file, lines.start(), lines.end()),
            None => stop.file.to_string(),
        };
        let mut lines = vec![Line::from(format!("{lead} {place}"))];
        if let Some(note) = &stop.note {
            let indent = 5;
            lines.extend(
                wrapped(note, width.saturating_sub(indent))
                    .into_iter()
                    .map(|line| Line::from(format!("{:indent$}{line}", "").dim())),
            );
        }
        items.push(ListItem::new(lines));
    }
    let list = list(items, block, highlight(focused));
    let mut state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(list, area, &mut state);
}

/// Returns the head of `tour` in a column `width` wide: `new` while the reviewer has not opened
/// it, its iteration and its question, which wraps under its own start.
fn tour_head<'a>(screen: &Screen, tour: &'a storage::Tour, width: usize) -> Vec<Line<'a>> {
    let mut head = Vec::new();
    if !tour.opened {
        head.push("new ".fg(ACCENT));
    }
    if let Some(number) = screen.iteration_number(tour.iteration) {
        head.push(format!("#{number} ").dim());
    }
    let indent = head.iter().map(Span::width).sum::<usize>();
    let mut question = wrapped(&tour.question, width.saturating_sub(indent)).into_iter();
    head.push(question.next().unwrap_or_default().bold());
    let mut lines = vec![Line::from(head)];
    lines.extend(question.map(|rest| Line::from(format!("{:indent$}{rest}", "").bold())));

    lines
}

/// Returns `text` in lines of at most `width` characters, broken between words; a word longer
/// than a line is broken inside. Always at least one line.
fn wrapped(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        let used = line.chars().count();
        if used > 0 && used + 1 + word.len() <= width {
            line.push(' ');
            line.extend(word);
            continue;
        }
        if used > 0 {
            lines.push(std::mem::take(&mut line));
        }
        while word.len() > width {
            lines.push(word.drain(..width).collect());
        }
        line = word.into_iter().collect();
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }

    lines
}

/// Returns the row of `dialog` in the list of dialogs of `screen`; a dialog carried from an
/// earlier iteration says from which and what happened to its lines.
fn dialog_item<'a>(screen: &Screen, dialog: &'a Dialog) -> ListItem<'a> {
    let icon = match dialog.data.state {
        DialogState::Open => "●",
        DialogState::Closed => "○",
    };
    let count = dialog.messages.len();
    let first = dialog
        .messages
        .first()
        .and_then(|message| message.text.lines().next())
        .unwrap_or_default();

    let mut lines = vec![Line::from(format!(
        "{icon} {}  ({count})",
        dialog.data.target
    ))];
    // On a line of its own: the column is narrow.
    let from =
        span_label(screen, dialog.data.span()).unwrap_or_else(|| "another iteration".to_owned());
    match screen.origin(dialog) {
        Origin::Own => {}
        Origin::Range => lines.push(Line::from(format!("  from {from}").italic())),
        Origin::Carried(carried) => {
            let change = match carried.change {
                Change::Rewritten => "rewritten",
                Change::Removed => "removed",
            };
            lines.push(Line::from(format!("  from {from}, {change}").italic()));
        }
    }
    lines.push(Line::from(format!("  {first}").dim()));

    ListItem::new(lines)
}

/// Returns how the reviewer sees `span`: `#N` for one iteration, `#A..#B` for a range; `None`
/// when an end is not shown.
fn span_label(screen: &Screen, span: storage::Span) -> Option<String> {
    let first = screen.iteration_number(span.first)?;
    let last = screen.iteration_number(span.last)?;

    Some(if first == last {
        format!("#{last}")
    } else {
        format!("#{first}..#{last}")
    })
}

/// Returns how the reviewer sees `iteration`: its number, or a word when it is not shown.
fn number_label(screen: &Screen, iteration: IterationId) -> String {
    screen.iteration_number(iteration).map_or_else(
        || "another iteration".to_owned(),
        |number| format!("#{number}"),
    )
}

/// Draws the selected file in `area` as the diff or as the whole file, titled with its path and
/// the view, with the line under the cursor pointed to by `❯` and, when the lines are focused,
/// in bold; `scroll` is the first row shown, moved so that the cursor stays in sight with
/// [`SCROLL_MARGIN`] rows around it. In the other view the cursor keeps its row from the top.
///
/// A diff line has the numbers of the line before and after the iteration, then `-` for a
/// removed line and `+` for an added one; a line of the whole file has its number, and `+` when
/// the iteration changed it. A line a dialog points to has a bar in front: bright for an open
/// dialog, dim for a closed one, thick for the selected one. The selected lines have a
/// background. Code too long for the column wraps under its start, with the bar in front.
///
/// Over a tour the note of the stop stands above its lines, in rows of its own between the
/// lines of the file, under the code and on the bar of the stop; it is brought in sight with
/// them. A stop selected anew is brought to the top, under the margin: its note, or its first
/// line.
fn draw_lines(frame: &mut Frame, area: Rect, screen: &Screen, scroll: &mut LinesScroll) {
    let view = match screen.view() {
        View::Diff => "diff",
        View::File => "file",
    };
    // Over the edits of a dialog the lines are of the selected edit alone, or of the iteration
    // the dialog was started in; over a tour, the whole file at the end of its iteration.
    let stop = screen.selected_stop().map(|(tour, stop)| {
        let at = screen
            .iteration_number(tour.iteration)
            .map_or_else(String::new, |number| format!(" at #{number}"));
        format!("{} (file{at})", stop.file)
    });
    let title = match screen.panel() {
        Panel::Tours(_) => stop.unwrap_or_else(|| "Tour".to_owned()),
        Panel::Edits(_) => match screen.selected_edit() {
            Some(row) => {
                let of = if row.edit.is_some() {
                    " of the edit"
                } else {
                    ""
                };
                row.file.map_or_else(
                    || "Edit".to_owned(),
                    |file| format!("{} ({view}{of})", file.path),
                )
            }
            None => "Edit".to_owned(),
        },
        Panel::Dialogs => screen.selected_file().map_or_else(
            || "Diff".to_owned(),
            |file| format!("{} ({view})", file.path),
        ),
    };
    let focused = screen.focus() == Focus::Diff;
    let cursor = screen.cursor();
    let marks = screen.marks();
    let selected = screen.selected_lines();
    let selection = screen.selection();
    let within = |lines: &Option<RangeInclusive<usize>>, index| {
        lines.as_ref().is_some_and(|lines| lines.contains(&index))
    };
    // The frame takes a column on each side.
    let width = usize::from(area.width.saturating_sub(2));
    let shown: Vec<Vec<Line>> = screen
        .lines()
        .iter()
        .zip(marks)
        .enumerate()
        .map(|(index, (line, mark))| {
            let (head, code) = shown_line(line, screen.pieces(index));
            let pointer = pointer_span(index == cursor, focused);
            let mark = mark_span(mark, within(&selected, index));
            let gutter = pointer.width() + mark.width() + head.width();
            let under_head = Span::raw(" ".repeat(head.width()));
            let mut style = Style::new();
            if within(&selection, index) {
                style = style.bg(SELECTION);
            }
            // The line under the cursor keeps its colours: a background would fight those of
            // the code.
            if index == cursor && focused {
                style = style.add_modifier(Modifier::BOLD);
            }

            code_rows(&code, width.saturating_sub(gutter))
                .into_iter()
                .enumerate()
                .map(|(row, code)| {
                    let mut spans = if row == 0 {
                        vec![pointer.clone(), mark.clone(), head.clone()]
                    } else {
                        vec![
                            pointer_span(false, focused),
                            mark.clone(),
                            under_head.clone(),
                        ]
                    };
                    spans.extend(code);
                    Line::from(spans).patch_style(style)
                })
                .collect()
        })
        .collect();

    // The note of a stop takes rows of its own above the line it stands at. Each line is
    // known by its first and its last row.
    let mut note = screen
        .stop_note()
        .map(|(at, note)| (at.min(shown.len()), note_rows(note, width)));
    let note_at = note.as_ref().map(|(at, _)| *at);
    let mut note_row = 0;
    let mut lines = Vec::new();
    let mut rows_of = Vec::with_capacity(shown.len());
    for (index, rows) in shown.into_iter().enumerate() {
        if note_at == Some(index)
            && let Some((_, note)) = note.take()
        {
            note_row = lines.len();
            lines.extend(note);
        }
        rows_of.push((lines.len(), lines.len() + rows.len().max(1) - 1));
        lines.extend(rows);
    }
    if let Some((_, note)) = note {
        note_row = lines.len();
        lines.extend(note);
    }

    // The frame takes a row above and below. The cursor stays in sight with the margin around
    // it; on the line the note stands at, the note does too. A line taller than the column
    // shows from its start.
    let height = usize::from(area.height.saturating_sub(2)).max(1);
    let margin = SCROLL_MARGIN.min(height.saturating_sub(1) / 2);
    let (first_row, bottom) = rows_of.get(cursor).copied().unwrap_or((0, 0));
    let top = if note_at == Some(cursor) {
        note_row
    } else {
        first_row
    };
    let stop = screen.stop_place();
    let view = screen.view();
    if stop.is_some() && stop != scroll.stop {
        scroll.first = top.saturating_sub(margin);
    } else {
        if let Some((last_view, row)) = scroll.view
            && last_view != view
        {
            scroll.first = top.saturating_sub(row);
        }
        if top < scroll.first + margin {
            scroll.first = top.saturating_sub(margin);
        } else if bottom + margin >= scroll.first + height {
            scroll.first = (bottom + margin + 1)
                .min(lines.len())
                .saturating_sub(height)
                .min(top);
        }
    }
    scroll.stop = stop;
    scroll.view = Some((view, top.saturating_sub(scroll.first)));

    let offset = u16::try_from(scroll.first).unwrap_or(u16::MAX);
    let paragraph = Paragraph::new(lines)
        .block(column(&title, focused))
        .scroll((offset, 0));
    frame.render_widget(paragraph, area);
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

/// Returns how `line` of the selected file is drawn: its head, the numbers and the sign, and
/// its code in `pieces` by kind; the code is drawn without colours when there are none. A note
/// and the head of a hunk have no head: they are all code.
///
/// What the line is in the diff shows in the colour of its numbers and sign: the code keeps
/// the colours of its kinds.
fn shown_line<'a>(line: &'a ShownLine, pieces: &[Piece]) -> (Span<'a>, Vec<Span<'a>>) {
    let (head, text, colour) = match line {
        ShownLine::Note(text) => return (Span::raw(""), vec![text.as_str().dim().italic()]),
        ShownLine::Hunk(text) => return (Span::raw(""), vec![text.as_str().cyan()]),
        ShownLine::Context { old, new, text } => (format!("{old:>4} {new:>4}   "), text, None),
        ShownLine::File { new, text, changed } => {
            let colour = changed.then_some(Color::Green);
            let sign = if *changed { '+' } else { ' ' };
            (format!("{new:>4} {sign} "), text, colour)
        }
        ShownLine::Removed { old, text } => (format!("{old:>4}      - "), text, Some(Color::Red)),
        ShownLine::Added { new, text } => (format!("     {new:>4} + "), text, Some(Color::Green)),
    };

    let head = match colour {
        Some(colour) => head.fg(colour),
        None => Span::raw(head),
    };
    let code = if pieces.is_empty() {
        vec![Span::raw(diff::shown(text))]
    } else {
        pieces
            .iter()
            .map(|piece| {
                let text = diff::shown(&piece.text);
                match piece.kind {
                    None => Span::raw(text),
                    Some(kind) => Span::styled(text, kind_style(kind)),
                }
            })
            .collect()
    };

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
            let cells = Span::raw(grapheme.symbol).width();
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

/// Draws the list of iterations in `area`: a row each, with its number, how many of the files
/// it changed are reviewed, a check when all are, and how many of its dialogs are open.
fn draw_iterations(frame: &mut Frame, area: Rect, screen: &Screen) {
    // The rows of a selected range are marked as the selected lines are: they make one diff.
    let range = screen.span_rows().filter(|rows| rows.start() != rows.end());
    // Above the iterations, where the next one comes: a row nothing selects.
    let agent = agent_row(screen);
    let head = usize::from(agent.is_some());
    let items: Vec<ListItem> = agent
        .into_iter()
        .chain(
            screen
                .iterations()
                .iter()
                .enumerate()
                .map(|(index, iteration)| {
                    let files = iteration.files;
                    let noun = if files == 1 { "file" } else { "files" };
                    let check = reviewed_mark(iteration.reviewed == files);
                    let item = ListItem::new(format!(
                        "#{:<3} {check} {}/{files} {noun}  {} open",
                        iteration.number, iteration.reviewed, iteration.open_dialogs
                    ));
                    if range.as_ref().is_some_and(|rows| rows.contains(&index)) {
                        item.style(Style::new().bg(SELECTION))
                    } else {
                        item
                    }
                }),
        )
        .collect();

    let focused = screen.focus() == Focus::Iterations;
    let title = format!("Iterations · {}", session_label(screen.session_name()));
    let keys = if range.is_some() {
        "Esc drop range · s sessions"
    } else {
        "v range · s sessions"
    };
    // A line between the title and the rows, so that the first one does not stick to it.
    let block = column(&title, focused)
        .title_bottom(keys)
        .padding(Padding::top(1));
    if screen.iterations().is_empty() {
        let empty = items
            .into_iter()
            .chain([ListItem::new("no iterations yet".dim())]);
        frame.render_widget(list(empty, block, Style::new()), area);
        return;
    }

    let selected = screen
        .selected_iteration()
        .and_then(|selected| position(screen.iterations(), selected))
        .map(|index| index + head);
    let list = list(items, block, highlight(focused));
    let mut state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(list, area, &mut state);
}

/// Draws the status line in `area`: the question whether to leave while it stands, otherwise
/// how much the history holds, as "1 234 files · 12 ignored · db 64 KB", empty before the
/// first look at the database, then the later version of gloss when one is out, and on the
/// right the key of the help while it is not shown.
fn draw_status(frame: &mut Frame, area: Rect, screen: &Screen) {
    if let Some(key) = screen.quitting() {
        let key = match key {
            Quit::Q => "q",
            Quit::Escape => "Esc",
        };
        let text = format!(" Leave the review? {key} again to leave, any other key to stay");
        frame.render_widget(Paragraph::new(text.fg(ACCENT)), area);
        return;
    }
    if let Some(tour) = screen.tours().deleting() {
        let text = format!(
            " Delete the tour \"{}\"? y to delete, any other key to keep",
            tour.question
        );
        frame.render_widget(Paragraph::new(text.fg(ACCENT)), area);
        return;
    }
    let mut spans = Vec::new();
    let new = screen.tours().unopened();
    if new > 0 {
        let tours = if new == 1 { "tour" } else { "tours" };
        spans.push(format!(" ▶ {new} new {tours} — T ·").fg(ACCENT));
    }
    if let Some(footprint) = screen.footprint() {
        spans.push(
            format!(
                " {} files · {} ignored · db {}",
                grouped(footprint.tracked),
                grouped(footprint.ignored),
                bytes(footprint.bytes)
            )
            .dim(),
        );
    }
    if let Some(later) = screen.later() {
        spans.push(format!(" · {later} available · gloss update").fg(ACCENT));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    if !screen.help() {
        frame.render_widget(Line::from("? help ".dim()).right_aligned(), area);
    }
}

/// Returns `number` with its digits in groups of three, as "1 234 567".
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(' ');
        }
        grouped.push(digit);
    }
    grouped
}

/// Returns `bytes` in the largest unit that keeps the number at 1 or more, with one decimal
/// above bytes: "512 B", "64.0 KB", "1.2 MB".
fn bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    // Precision is lost only far beyond any database.
    #[allow(clippy::cast_precision_loss)]
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

/// Returns the row of the agent's state: working, or on the dialog it took, with a spinner that
/// steps with each look at the database; `None` when the agent is not in its turn. The words
/// say no more than the records do. It is laid out as the row of the iteration it becomes: the
/// spinner in place of the number, the words where the files are.
fn agent_row(screen: &Screen) -> Option<ListItem<'static>> {
    const FRAMES: [&str; 4] = ["⠋", "⠙", "⠹", "⠸"];
    if !screen.working() {
        return None;
    }
    let spinner = FRAMES[screen.looks() % FRAMES.len()];
    let words = match screen.taken() {
        Some(dialog) => format!("agent on dialog {dialog}"),
        None => "agent working".to_owned(),
    };

    Some(ListItem::new(format!("{spinner:<4}   {words}").fg(ACCENT)))
}

/// Draws the list of files of the selected iteration in `area`.
fn draw_files(frame: &mut Frame, area: Rect, screen: &Screen) {
    let items: Vec<ListItem> = screen
        .files()
        .iter()
        .map(|file| {
            ListItem::new(format!(
                "{} {} {}",
                reviewed_mark(screen.is_reviewed(&file.path)),
                status_letter(file.status),
                file.path
            ))
        })
        .collect();

    let focused = screen.focus() == Focus::Files;
    let selected = screen
        .selected_file()
        .and_then(|selected| position(screen.files(), selected));
    let list = list(items, column("Changed files", focused), highlight(focused));
    let mut state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(list, area, &mut state);
}

/// Returns the mark of what the reviewer has `reviewed`: a check, or a space in its place.
fn reviewed_mark(reviewed: bool) -> char {
    if reviewed { '✓' } else { ' ' }
}

/// Returns the row of `selected` in `items`; the screen hands out a reference into them.
fn position<T>(items: &[T], selected: &T) -> Option<usize> {
    items.iter().position(|item| std::ptr::eq(item, selected))
}

/// Returns the list of `items` in `block`, the selected row in `style`. A row starts a cell
/// away from the frame; the selected row's background takes that cell too.
fn list<'a>(
    items: impl IntoIterator<Item = ListItem<'a>>,
    block: Block<'a>,
    style: Style,
) -> List<'a> {
    List::new(items)
        .block(block)
        .highlight_style(style)
        .highlight_symbol(" ")
        .highlight_spacing(HighlightSpacing::Always)
}

/// Returns the frame of a column titled `title`; the focused one stands out.
fn column(title: &str, focused: bool) -> Block<'_> {
    let block = Block::bordered().title(title);

    if focused {
        block.border_style(Style::new().fg(ACCENT))
    } else {
        block
    }
}

/// Returns the style of the selected row: reversed in the focused list, bold in the others.
fn highlight(focused: bool) -> Style {
    if focused {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new().add_modifier(Modifier::BOLD)
    }
}

/// Returns the letter of `status`, as git shows it where it can.
fn status_letter(status: Status) -> char {
    match status {
        Status::Added => 'A',
        Status::Modified => 'M',
        Status::Deleted => 'D',
        Status::Ignored => 'I',
        Status::Unignored => 'U',
    }
}
