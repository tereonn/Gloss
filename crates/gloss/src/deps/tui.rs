//! How the interface is drawn: ratatui and crossterm, the raw mode, the layout of the columns,
//! the colours, reading the keys. How lines of code look is `code`'s, how text is cut to the
//! width is `fit`'s, the tree of the manager is `manage`'s.

mod code;
mod fit;
mod manage;

use std::io;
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

use self::code::{LinesScroll, draw_lines, modal_code};
use self::fit::{cells, end_of_path, short_name, spaced, wrapped};
use super::tints::Tints;
use crate::carry::Change;
use crate::deps::storage::{
    self, About, Author, ClosedIteration, DialogState, DiffOf, IterationId, Message,
};
use crate::manager;
use crate::path::RelPath;
use crate::record::Status;
use crate::review::edits::Edits;
use crate::review::placed::{Origin, Placed};
use crate::review::screen::{Entry, Focus, HELP, Key, Panel, Question, Quit, Screen};
use crate::review::service::Doing;
use crate::review::tours::Walk;
use crate::target::Target;
use crate::text;

/// Is the width of each side column, in cells.
const SIDE_WIDTH: u16 = 32;

// Every colour is one of the 16 the terminal's theme defines: the interface looks as the
// reviewer set their terminal up, in a dark theme and in a light one. Only the background of
// changed lines is not: no theme has one pale enough to read code on, so `tints` mixes it.

/// Is the colour of what stands out: the focused column, the open window, open dialogs, the
/// reviewer's name.
const ACCENT: Color = Color::Yellow;

/// Is the colour that marks the selected dialog: the background of its row in the list out of
/// focus, and the thin line left of its messages on the place the window is open on. In the
/// diff its lines have a thick bar instead: a background would hide the colours there.
const SELECTED_DIALOG: Color = Color::DarkGray;

/// Is the background of what the reviewer selects: lines for a new dialog, a range of
/// iterations.
const SELECTION: Color = Color::Blue;

/// Is the terminal taken by the review.
pub struct Tui {
    /// Is the terminal in the full-screen mode.
    terminal: DefaultTerminal,
    /// Is where the lines of the selected file are scrolled to.
    lines_scroll: LinesScroll,
    /// Is the backgrounds of the changed lines; `None` when the terminal does not tell its own.
    tints: Option<Tints>,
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
        let tints = Tints::of_terminal();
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
            tints,
            enhanced_keys,
        })
    }

    /// Draws `screen`: iterations and files on the left, the diff in the middle, the messages
    /// on the right. Returns how many rows the open window, of a dialog or of the agent's
    /// question, can be scrolled by, for [`Screen::limit_scroll`].
    ///
    /// # Errors
    ///
    /// Returns the error of the terminal.
    pub fn draw(&mut self, screen: &Screen) -> io::Result<usize> {
        let lines_scroll = &mut self.lines_scroll;
        let tints = self.tints;
        let mut window_scroll = 0;
        self.terminal
            .draw(|frame| window_scroll = draw(frame, screen, lines_scroll, tints))?;

        Ok(window_scroll)
    }

    /// Draws `screen` of the manager; while something is deleted, `deleting` is how many files
    /// are done and how many there are.
    ///
    /// # Errors
    ///
    /// Returns the error of the terminal.
    pub fn draw_manager(
        &mut self,
        screen: &manager::screen::Screen,
        deleting: Option<(usize, usize)>,
    ) -> io::Result<()> {
        self.terminal
            .draw(|frame| manage::draw_manager(frame, screen, deleting))?;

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
            KeyCode::Left => Some(Key::Left),
            KeyCode::Right => Some(Key::Right),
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
/// scrolled to, moved so that the cursor stays in sight; `tints` is the backgrounds of changed
/// lines. Returns what [`draw_modal`] or [`draw_permission`] does, whichever window is open.
fn draw(
    frame: &mut Frame,
    screen: &Screen,
    lines_scroll: &mut LinesScroll,
    tints: Option<Tints>,
) -> usize {
    /// Is how many rows a question or a notice takes at most.
    const ROWS: usize = 6;
    // A question or a notice is shown whole: it takes the rows it needs.
    let width = usize::from(frame.area().width).saturating_sub(2);
    let mut words = status_words(screen).map_or_else(Vec::new, |words| wrapped(&words, width));
    words.truncate(ROWS);
    let rows = u16::try_from(words.len().max(1)).unwrap_or(1);
    let [columns, status] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(rows)]).areas(frame.area());
    let [left, center, right] = Layout::horizontal([
        Constraint::Length(SIDE_WIDTH),
        Constraint::Min(20),
        Constraint::Length(SIDE_WIDTH),
    ])
    .areas(columns);
    draw_status(frame, status, screen, words);
    let [iterations_area, files_area] =
        Layout::vertical([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(left);

    draw_iterations(frame, iterations_area, screen);
    draw_files(frame, files_area, screen);
    draw_lines(frame, center, screen, lines_scroll, tints);
    draw_dialogs(frame, right, screen);
    let dialog = draw_modal(frame, center, screen, tints);
    draw_sessions(frame, center, screen);
    draw_help(frame, columns, screen);
    let question = draw_permission(frame, columns, screen);

    // A window that is not open is scrolled by nothing, and the two are never open at once.
    dialog.max(question)
}

/// Draws the open window of the agent's question over `area`: what it is about to do, as far as
/// it is scrolled, then the answers, whole, with one selected. Rows out of sight below are
/// counted, so that the reviewer knows they have not seen all of it. Returns how many rows the
/// question can be scrolled by until its end is in sight. Nothing is drawn when the window is
/// not open.
fn draw_permission(frame: &mut Frame, area: Rect, screen: &Screen) -> usize {
    let Some((permission, selected)) = screen.choosing() else {
        return 0;
    };
    let area = area.inner(Margin::new(2, 1));
    let block = Block::bordered()
        .title("The agent asks")
        .title_bottom("↑↓ choose · Enter answer · Ctrl-D Ctrl-U scroll · Esc later")
        .border_style(Style::new().fg(ACCENT));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);

    // The end of an answer says what it allows for good: it is never cut.
    let answers: Vec<Vec<String>> = permission
        .choices
        .iter()
        .map(|choice| wrapped(&choice.name, usize::from(inner.width).saturating_sub(2)))
        .collect();
    let answer_rows = answers.iter().map(Vec::len).sum::<usize>();
    let [what, rest, choices] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(u16::try_from(answer_rows).unwrap_or(u16::MAX)),
    ])
    .areas(inner);

    let mut lines: Vec<Line> = permission
        .title
        .lines()
        .map(|line| Line::from(spaced(line).bold()))
        .collect();
    if !permission.details.is_empty() {
        lines.push(Line::raw(""));
        lines.extend(
            permission
                .details
                .iter()
                .map(|line| Line::raw(spaced(line))),
        );
    }
    let what_is_asked = Paragraph::new(lines).wrap(Wrap { trim: false });
    let hidden = what_is_asked
        .line_count(what.width)
        .saturating_sub(usize::from(what.height));
    let scroll = screen.question_scroll().min(hidden);
    let first = u16::try_from(scroll).unwrap_or(u16::MAX);
    frame.render_widget(what_is_asked.scroll((first, 0)), what);
    if hidden > scroll {
        let more = format!("… {} more rows — Ctrl-D", hidden - scroll);
        frame.render_widget(Paragraph::new(more.fg(ACCENT).bold()), rest);
    }

    let items = answers
        .into_iter()
        .map(|rows| ListItem::new(rows.into_iter().map(Line::from).collect::<Vec<_>>()));
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(
        list(items, Block::new(), highlight(true)),
        choices,
        &mut state,
    );

    hidden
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
            let since = match screen.iterations().number(session.mark) {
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

/// Draws the open window of a dialog over the middle of `area`: the lines the message is about,
/// as the diff shows them, with the backgrounds of `tints`; the messages, each under the name
/// of who wrote it, as far as they are scrolled; and the field with the message being written.
/// Returns how many rows the messages can be scrolled by until the first is in sight. Nothing is
/// drawn when no window is open.
fn draw_modal(frame: &mut Frame, area: Rect, screen: &Screen, tints: Option<Tints>) -> usize {
    let Some(modal) = screen.modal() else {
        return 0;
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
        "Enter save · emptied, Enter deletes · Tab another · Esc drop the change"
    } else if screen.modal_taken() {
        "the agent is on this dialog · Enter send · Shift-Enter new line · Esc close"
    } else {
        "Enter send · Shift-Enter new line · Tab edit yours · Esc close"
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
    let entries = screen.modal_feed();
    // The code stands between the title and the messages: a third of the window, or all the
    // messages leave of it when there are none.
    let left = inner.height.saturating_sub(input_height);
    let code_height = if entries.is_empty() {
        left.saturating_sub(1)
    } else {
        left.min(inner.height / 3)
    };
    let code = modal_code(screen, inner.width, code_height, tints);
    let [code_area, feed_area, input_area] = Layout::vertical([
        Constraint::Length(u16::try_from(code.len()).unwrap_or(u16::MAX)),
        Constraint::Min(1),
        Constraint::Length(input_height),
    ])
    .areas(inner);
    frame.render_widget(Paragraph::new(code), code_area);

    let mut feed: Vec<(Line, bool)> = Vec::new();
    for entry in entries {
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
    let hidden = draw_feed(frame, feed_area, feed, modal.scroll());

    let input_title = match (modal.confirming(), modal.editing()) {
        (Some(true), _) => "Delete the message and its whole dialog? y/n"
            .fg(ACCENT)
            .bold(),
        (Some(false), _) => "Delete the message? y/n".fg(ACCENT).bold(),
        (None, Some(_)) => "Editing your message".into(),
        (None, None) => "Message".into(),
    };
    let mut input_block = Block::bordered().title(input_title);
    // Right under the messages: the reviewer sees that these are not all of them.
    if hidden > 0 {
        input_block = input_block.title(Line::from("↑↓ Ctrl-U Ctrl-D scroll").right_aligned());
    }
    let input = scrolled_to_end(
        input,
        input_area.width.saturating_sub(2),
        input_area.height.saturating_sub(2),
    )
    .block(input_block);
    frame.render_widget(input, input_area);

    hidden
}

/// Draws the messages of a dialog window in `area`, a line each of `feed` wrapped, `up` rows
/// above the newest. A line marked in `feed` has a thin line on its left, down all its rows.
/// Returns how many rows do not fit: as far up the messages can be scrolled.
fn draw_feed(frame: &mut Frame, area: Rect, feed: Vec<(Line<'_>, bool)>, up: usize) -> usize {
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
    let first = hidden.saturating_sub(up);
    let scroll = (u16::try_from(first).unwrap_or(u16::MAX), 0);

    frame.render_widget(Paragraph::new(bars).scroll(scroll), bar_area);
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll(scroll),
        text_area,
    );

    hidden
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
    match screen.iterations().number(iteration) {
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
    let title = if screen.dialogs().show_closed() {
        "Messages (all)"
    } else {
        "Messages (open)"
    };
    let block = column(title, focused);
    let dialogs = screen.dialogs().list();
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
        .map(|placed| dialog_item(screen, placed))
        .collect();
    // Out of focus the selected dialog keeps a quiet background.
    let style = if focused {
        highlight(true)
    } else {
        Style::new().bg(SELECTED_DIALOG)
    };
    let list = list(items, block, style);
    let mut state = ListState::default().with_selected(screen.dialogs().selected_row());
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
    let mut rows = vec![tour_head(screen, tour, width)];
    let selected = tours.stop_index(walk).map_or(0, |index| index + 1);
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
        rows.push(lines);
    }
    let height = usize::from(block.inner(area).height);
    let (rows, selected) = with_next(rows, selected, height);
    let items = rows.into_iter().map(ListItem::new);
    let list = list(items, block, highlight(focused));
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(list, area, &mut state);
}

/// Returns the rows of `rows` to show in `height` lines, and where the `selected` one is among
/// them: it and the start of the one after it, so that the reviewer sees there is more to go,
/// then as many as fit before it, and after it in what is left. The last row is cut to the lines
/// left for it: ratatui draws a row whole or not at all, and an empty place would look as the
/// end of the list.
fn with_next(
    mut rows: Vec<Vec<Line<'_>>>,
    selected: usize,
    height: usize,
) -> (Vec<Vec<Line<'_>>>, usize) {
    // The place of the next stop and the first line of its note.
    let next = rows.get(selected + 1).map_or(0, |row| row.len().min(2));
    let mut taken = rows[selected].len() + next;
    let before = rows[..selected]
        .iter()
        .rev()
        .take_while(|row| {
            taken += row.len();
            taken <= height
        })
        .count();
    rows.drain(..selected - before);

    let mut left = height;
    for row in &mut rows {
        row.truncate(left);
        left -= row.len();
    }
    rows.retain(|row| !row.is_empty());

    (rows, before)
}

/// Returns the head of `tour` in a column `width` wide: `new` while the reviewer has not opened
/// it, its iteration and its question, which wraps under its own start.
fn tour_head<'a>(screen: &Screen, tour: &'a storage::Tour, width: usize) -> Vec<Line<'a>> {
    let mut head = Vec::new();
    if !tour.opened {
        head.push("new ".fg(ACCENT));
    }
    if let Some(number) = screen.iterations().number(tour.iteration) {
        head.push(format!("#{number} ").dim());
    }
    let indent = head.iter().map(Span::width).sum::<usize>();
    let mut question = wrapped(&tour.question, width.saturating_sub(indent)).into_iter();
    head.push(question.next().unwrap_or_default().bold());
    let mut lines = vec![Line::from(head)];
    lines.extend(question.map(|rest| Line::from(format!("{:indent$}{rest}", "").bold())));

    lines
}

/// Returns the row of the dialog `placed` in the list of dialogs of `screen`; a dialog carried
/// from an earlier iteration says from which and what happened to its lines.
fn dialog_item<'a>(screen: &Screen, placed: &'a Placed) -> ListItem<'a> {
    let dialog = &placed.dialog;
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

    let mut lines = vec![Line::from(format!("{icon} {}  ({count})", placed.target))];
    // On a line of its own: the column is narrow.
    let from =
        span_label(screen, dialog.data.span()).unwrap_or_else(|| "another iteration".to_owned());
    match &placed.origin {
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
    let first = screen.iterations().number(span.first)?;
    let last = screen.iterations().number(span.last)?;

    Some(if first == last {
        format!("#{last}")
    } else {
        format!("#{first}..#{last}")
    })
}

/// Returns how the reviewer sees `iteration`: its number, or a word when it is not shown.
fn number_label(screen: &Screen, iteration: IterationId) -> String {
    screen.iterations().number(iteration).map_or_else(
        || "another iteration".to_owned(),
        |number| format!("#{number}"),
    )
}

/// Draws the list of iterations in `area`: a row each, with its number, how many of the files
/// it changed are reviewed, a check when all are, and how many of its dialogs are open, each
/// one under another.
fn draw_iterations(frame: &mut Frame, area: Rect, screen: &Screen) {
    /// Is how many cells the files take at most to keep the dialogs in line: with more, those of
    /// every row would be cut off at the frame. A longer row moves only its own.
    const FILES_WIDTH: usize = 13;
    /// Is how many digits a number has room for at least: a short list does not shift with
    /// every tenth iteration.
    const DIGITS: usize = 3;
    let files_words = |iteration: &ClosedIteration| {
        let noun = if iteration.files == 1 {
            "file"
        } else {
            "files"
        };
        format!("{}/{} {noun}", iteration.reviewed, iteration.files)
    };

    // The rows of a selected range are marked as the selected lines are: they make one diff.
    let iterations = screen.iterations();
    let range = iterations.rows().filter(|rows| rows.start() != rows.end());
    let files_width = iterations
        .list()
        .iter()
        .map(|iteration| files_words(iteration).len())
        .max()
        .unwrap_or(0)
        .min(FILES_WIDTH);
    let digits = iterations
        .list()
        .iter()
        .map(|iteration| iteration.number.to_string().len())
        .max()
        .unwrap_or(0)
        .max(DIGITS);
    // Above the iterations, where the next one comes: a row nothing selects.
    let agent = agent_row(screen, digits);
    let head = usize::from(agent.is_some());
    let items: Vec<ListItem> = agent
        .into_iter()
        .chain(
            iterations
                .list()
                .iter()
                .enumerate()
                .map(|(index, iteration)| {
                    let check = reviewed_mark(iteration.reviewed == iteration.files);
                    let item = ListItem::new(format!(
                        "#{:<digits$} {check} {:<files_width$}  {} open",
                        iteration.number,
                        files_words(iteration),
                        iteration.open_dialogs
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
    if iterations.list().is_empty() {
        let empty = items
            .into_iter()
            .chain([ListItem::new("no iterations yet".dim())]);
        frame.render_widget(list(empty, block, Style::new()), area);
        return;
    }

    let selected = iterations.selected_row().map(|index| index + head);
    let list = list(items, block, highlight(focused));
    let mut state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(list, area, &mut state);
}

/// Returns what takes the place of the status line: the question that stands, otherwise the
/// notice the reviewer has not put away.
fn status_words(screen: &Screen) -> Option<String> {
    screen
        .question()
        .and_then(|question| question_words(screen, question))
        .or_else(|| screen.notice().map(|notice| format!("{notice} · Esc")))
}

/// Returns the words of `question`; `None` when what it is about is gone.
fn question_words(screen: &Screen, question: Question) -> Option<String> {
    Some(match question {
        Question::Leave(key) => {
            let key = match key {
                Quit::Q => "q",
                Quit::Escape => "Esc",
            };
            let agent = if screen.service() == Doing::Nothing {
                ""
            } else {
                " The agent at work is stopped then."
            };
            format!("Leave the review?{agent} {key} again to leave, any other key to stay")
        }
        Question::DeleteTour(tour) => format!(
            "Delete the tour \"{}\"? y to delete, any other key to keep",
            screen.tours().get(tour)?.question
        ),
        Question::StopAgent if screen.service() == Doing::Stopping => {
            "The agent is stopping. End it without waiting? y to end, any other key to wait"
                .to_owned()
        }
        Question::StopAgent => "Stop the agent? y to stop, any other key to let it work".to_owned(),
        Question::Abandon => {
            "An agent has not ended its turn. If it was interrupted, y closes its iteration \
             and sends the dialogs; if it is at work, any other key and wait"
                .to_owned()
        }
    })
}

/// Draws the status line in `area`: `words`, a question or a notice by rows, when there are
/// any. Otherwise that the agent asks something or that dialogs wait for it, the new tours, how
/// much the history holds, as "1 234 files · 12 ignored · db 64 KB", empty before the first
/// look at the database, then the later version of gloss when one is out, and on the right the
/// key of the help while it is not shown.
fn draw_status(frame: &mut Frame, area: Rect, screen: &Screen, words: Vec<String>) {
    if !words.is_empty() {
        let rows: Vec<Line> = words
            .into_iter()
            .map(|row| Line::from(format!(" {row}").fg(ACCENT)))
            .collect();
        frame.render_widget(Paragraph::new(rows), area);
        return;
    }
    let mut spans = Vec::new();
    if screen.permission().is_some() {
        spans.push(" The agent asks whether it may do something — a ·".fg(ACCENT));
    } else if screen.service() == Doing::Nothing && !screen.waiting().is_empty() {
        let wait = text::dialogs_wait(screen.waiting().len());
        spans.push(format!(" {wait} — a sends to the agent ·").fg(ACCENT));
    }
    let new = screen.tours().unopened();
    if new > 0 {
        let tours = if new == 1 { "tour" } else { "tours" };
        spans.push(format!(" ▶ {new} new {tours} — T ·").fg(ACCENT));
    }
    if let Some(footprint) = screen.footprint() {
        spans.push(
            format!(
                " {} files · {} ignored · db {}",
                text::grouped(footprint.tracked),
                text::grouped(footprint.ignored),
                text::bytes(footprint.bytes)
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

/// Returns the row of the agent's state: working, or on the dialog it took, and of the agent
/// gloss started, that it starts, asks something or stops, with a spinner that steps with each
/// look at the database; `None` when no agent is in its turn. The words say no more than is
/// known. It is laid out as the row of the iteration it becomes: the spinner in place of the
/// number, which takes `digits`, the words where the files are.
fn agent_row(screen: &Screen, digits: usize) -> Option<ListItem<'static>> {
    const FRAMES: [&str; 4] = ["⠋", "⠙", "⠹", "⠸"];
    let words = match (screen.service(), screen.taken()) {
        (Doing::Stopping, _) => "agent stopping".to_owned(),
        (Doing::Working, _) if screen.permission().is_some() => "agent asks — a".to_owned(),
        (Doing::Working, _) if !screen.working() => "agent starting".to_owned(),
        (Doing::Nothing, _) if !screen.working() => return None,
        (_, Some(dialog)) => format!("agent on dialog {dialog}"),
        (_, None) => "agent working".to_owned(),
    };
    let spinner = FRAMES[screen.looks() % FRAMES.len()];

    // The spinner stands under the `#` and the number; the check of an iteration stays empty.
    let number_width = 1 + digits;

    Some(ListItem::new(
        format!("{spinner:<number_width$}   {words}").fg(ACCENT),
    ))
}

/// Draws the list of files of the selected iteration in `area`: two rows each. The first has the
/// name and then, dim, as much of the end of its directory as fits; the directories stand one
/// under another, except that of a name over half the row. The second, dim under the name, tells
/// how many lines are added and removed, or has a dash when the file has no diff.
fn draw_files(frame: &mut Frame, area: Rect, screen: &Screen) {
    /// Is how many cells stand between the name and the directory.
    const GAP: usize = 2;
    /// Is how many cells are too few for a part of the directory to tell anything.
    const SCRAP: usize = 5;
    /// Is how many cells the mark and the letter take in front of the name.
    const MARKS: usize = 4;
    let focused = screen.focus() == Focus::Files;
    let selected = screen
        .selected_file()
        .and_then(|selected| position(screen.files(), selected));
    // The frame takes a column on each side, and the list one for the selected row.
    let width = usize::from(area.width).saturating_sub(2 + 1 + MARKS);
    let names: Vec<(String, String)> = screen
        .files()
        .iter()
        .map(|file| file.path.dir_and_name())
        .collect();
    let name_width = names
        .iter()
        .map(|(_, name)| cells(name))
        .filter(|cells| *cells <= width / 2)
        .max()
        .unwrap_or_default();
    let items: Vec<ListItem> = screen
        .files()
        .iter()
        .zip(&names)
        .enumerate()
        .map(|(index, (file, (dir, name)))| {
            let name = short_name(name, width);
            let gap = name_width.saturating_sub(cells(&name)) + GAP;
            let left = width.saturating_sub(cells(&name) + gap);
            let dir = if cells(dir) > left && left <= SCRAP {
                String::new()
            } else {
                end_of_path(dir, left)
            };
            let under_name = Span::raw(" ".repeat(MARKS));
            let mut count = match screen.count(index) {
                Some(count) => vec![
                    under_name,
                    format!("+{}", count.added).fg(Color::Green).dim(),
                    Span::raw(" "),
                    format!("-{}", count.removed).fg(Color::Red).dim(),
                ],
                None => vec![under_name, "—".dim()],
            };
            let mut name = vec![
                Span::raw(format!(
                    "{} {} {name}{}",
                    reviewed_mark(screen.is_reviewed(&file.path)),
                    status_letter(file.status),
                    " ".repeat(gap)
                )),
                dir.dim(),
            ];
            // A style of its own in a reversed row is a spot of another background.
            if focused && selected == Some(index) {
                for span in name.iter_mut().chain(&mut count) {
                    span.style = Style::new();
                }
            }
            ListItem::new(vec![Line::from(name), Line::from(count)])
        })
        .collect();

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
