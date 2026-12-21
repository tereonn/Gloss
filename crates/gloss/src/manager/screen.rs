//! What the manager shows, what the person can do there, and what its keys mean.

use std::io;

use super::tree::{Node, Tree};
use crate::path::RelPath;
use crate::review::screen::{self, Key};
use crate::rules::Rules;
use crate::text;

/// Is how many rows `Ctrl-D` and `Ctrl-U` go.
const PAGE: usize = 10;

/// Is the state of the manager.
pub struct Screen {
    /// Is the files of the project.
    tree: Tree,
    /// Is gloss's own ignore rules, as they are on disk but for what [`Outcome::Save`] asks.
    rules: Rules,
    /// Is the selected node; `None` when there are no files.
    selected: Option<usize>,
    /// Is the selected button of the warning before what the history keeps of the selected node
    /// is deleted; `None` when the warning is not shown.
    warning: Option<Button>,
}

/// Is a button of the warning before something is deleted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Leaves the history as it is.
    Keep,
    /// Deletes.
    Delete,
}

/// Is whether gloss follows the files of a node.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Is that it follows none.
    Out,
    /// Is that it follows a part of them.
    Part,
    /// Is that it follows all of them.
    Followed,
}

/// Is what the person can do. Nodes are named by their index in the tree.
pub enum Action {
    /// Is nothing.
    Nothing,
    /// Is to leave.
    Leave,
    /// Is to select a node.
    Select(usize),
    /// Is to select the node `by` rows below the selected one, or above it when not `down`.
    Step { by: usize, down: bool },
    /// Is to open a directory, or to close it.
    SetOpen(usize, bool),
    /// Is to leave a node out, or to bring it back when nothing of it is followed.
    Toggle(usize),
    /// Is to show the warning before what the history keeps of a node is deleted.
    Warn(usize),
    /// Is to select a button of the warning.
    Point(Button),
    /// Is to press a button of the warning.
    Press(Button),
}

/// Is what an action asks of the one who runs the screen.
pub enum Outcome {
    /// Is nothing.
    Nothing,
    /// Is to write the rules.
    Save,
    /// Is to delete from the history what it keeps of these files, and then to call
    /// [`Screen::deleted`].
    Delete(Vec<RelPath>),
    /// Is to leave.
    Leave,
}

impl Screen {
    /// Returns the screen of `tree`, to which `rules` are applied, on its first row.
    pub fn new(tree: Tree, rules: Rules) -> Screen {
        let selected = tree.rows().first().map(|row| row.node);

        Screen {
            tree,
            rules,
            selected,
            warning: None,
        }
    }

    /// Returns the files of the project.
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// Returns the rules.
    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// Returns the selected node.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Returns the node the warning is about, with the selected button; `None` when it is not
    /// shown.
    pub fn warning(&self) -> Option<(usize, Button)> {
        self.selected.zip(self.warning)
    }

    /// Does what `key` means here, and returns what it asks for.
    ///
    /// # Errors
    ///
    /// Returns an error when a rule could not be made.
    pub fn handle(&mut self, key: Key) -> io::Result<Outcome> {
        self.act(self.action(key))
    }

    /// Returns what `key` means here.
    fn action(&self, key: Key) -> Action {
        let key = screen::command(key);
        if matches!(key, Key::Interrupt) {
            return Action::Leave;
        }
        let Some(selected) = self.selected else {
            return match key {
                Key::Escape | Key::Char('q') => Action::Leave,
                _ => Action::Nothing,
            };
        };
        if let Some(button) = self.warning {
            return warning_action(key, button);
        }

        let open = self.tree.node(selected).open;
        match key {
            Key::Escape | Key::Char('q') => Action::Leave,
            Key::Up | Key::Char('k') => Action::Step { by: 1, down: false },
            Key::Down | Key::Char('j') => Action::Step { by: 1, down: true },
            Key::Ctrl('u') => Action::Step {
                by: PAGE,
                down: false,
            },
            Key::Ctrl('d') => Action::Step {
                by: PAGE,
                down: true,
            },
            Key::Enter => Action::SetOpen(selected, !open),
            Key::Right | Key::Char('l') => Action::SetOpen(selected, true),
            Key::Left | Key::Char('h') if open => Action::SetOpen(selected, false),
            Key::Left | Key::Char('h') => self
                .tree
                .parent(selected)
                .map_or(Action::Nothing, Action::Select),
            Key::Char(' ') => Action::Toggle(selected),
            Key::Char('d') => Action::Warn(selected),
            _ => Action::Nothing,
        }
    }

    /// Does `action`, and returns what it asks for. One on a node that has no row, or on a
    /// warning that is not shown, does nothing; while the warning is shown, the tree stays as it
    /// is.
    ///
    /// # Errors
    ///
    /// Returns an error when a rule could not be made.
    pub fn act(&mut self, action: Action) -> io::Result<Outcome> {
        if matches!(action, Action::Leave) {
            return Ok(Outcome::Leave);
        }
        if let Some((node, _)) = self.warning() {
            return Ok(self.answer(&action, node));
        }

        let node = match action {
            Action::Select(node)
            | Action::SetOpen(node, _)
            | Action::Toggle(node)
            | Action::Warn(node) => node,
            Action::Step { by, down } => {
                self.step(by, down);
                return Ok(Outcome::Nothing);
            }
            Action::Nothing | Action::Leave | Action::Point(_) | Action::Press(_) => {
                return Ok(Outcome::Nothing);
            }
        };
        if !self.tree.rows().iter().any(|row| row.node == node) {
            return Ok(Outcome::Nothing);
        }
        self.selected = Some(node);
        match action {
            Action::SetOpen(_, open) => self.tree.set_open(node, open),
            Action::Toggle(_) => return self.toggle(node),
            // `Enter` pressed without reading deletes nothing.
            Action::Warn(_) if self.tree.node(node).totals.kept > 0 => {
                self.warning = Some(Button::Keep);
            }
            _ => {}
        }

        Ok(Outcome::Nothing)
    }

    /// Does `action` in the warning about `node`, and returns what it asks for. One that means
    /// nothing there leaves the warning shown.
    fn answer(&mut self, action: &Action, node: usize) -> Outcome {
        match action {
            Action::Point(button) => self.warning = Some(*button),
            Action::Press(button) => {
                self.warning = None;
                if *button == Button::Delete {
                    return Outcome::Delete(self.tree.kept_in(node));
                }
            }
            _ => {}
        }

        Outcome::Nothing
    }

    /// Returns how many of the files gloss follows, in words.
    pub fn title(&self) -> String {
        let totals = self.tree.totals();

        format!(
            "gloss follows {} of {} files",
            text::grouped(totals.followed),
            text::grouped(totals.files)
        )
    }

    /// Returns whether gloss follows `node`.
    pub fn mark(&self, node: usize) -> Mark {
        let totals = self.tree.node(node).totals;
        if totals.followed == 0 {
            Mark::Out
        } else if totals.followed == totals.files {
            Mark::Followed
        } else {
            Mark::Part
        }
    }

    /// Returns how many files the directory `node` has, and how many of them gloss follows when
    /// it is a part; nothing for a file.
    pub fn files_label(&self, node: usize) -> String {
        let Node { is_dir, totals, .. } = self.tree.node(node);
        if !is_dir {
            return String::new();
        }

        let files = text::grouped(totals.files);
        match self.mark(node) {
            Mark::Out | Mark::Followed => files,
            Mark::Part => format!("{} of {files}", text::grouped(totals.followed)),
        }
    }

    /// Returns how much the history keeps of `node`; nothing when it keeps nothing.
    pub fn kept_label(&self, node: usize) -> String {
        let totals = self.tree.node(node).totals;
        if totals.kept == 0 {
            String::new()
        } else {
            text::bytes(totals.bytes)
        }
    }

    /// Returns the words of the warning, the question in the first line; `None` when it is not
    /// shown.
    pub fn warning_words(&self) -> Option<String> {
        let (node, _) = self.warning()?;
        let Node { path, totals, .. } = self.tree.node(node);

        Some(text::forget_question(
            path,
            totals.kept,
            totals.bytes,
            totals.dialogs,
            totals.followed > 0,
        ))
    }

    /// Notes that what the history kept of the selected node is deleted. When nothing of the
    /// node is left to show, the row above is selected.
    pub fn deleted(&mut self) {
        let Some(selected) = self.selected else {
            return;
        };
        let row = self.row_of(selected);
        self.tree.forget(selected);

        let rows = self.tree.rows();
        if !rows.iter().any(|row| row.node == selected) {
            let above = rows.get(row.saturating_sub(1));
            self.selected = above.or(rows.first()).map(|row| row.node);
        }
    }

    /// Leaves `node` out, or brings it back when nothing of it is followed.
    ///
    /// # Errors
    ///
    /// Returns an error when a rule could not be made.
    fn toggle(&mut self, node: usize) -> io::Result<Outcome> {
        let node = self.tree.node(node);
        if node.totals.followed == 0 {
            self.rules.bring_back(&node.path, node.is_dir)?;
        } else {
            self.rules.leave_out(&node.path, node.is_dir)?;
        }
        self.tree.apply(&self.rules);

        Ok(Outcome::Save)
    }

    /// Selects the node `by` rows below the selected one, or above it when not `down`, or the
    /// last one that way.
    fn step(&mut self, by: usize, down: bool) {
        let Some(selected) = self.selected else {
            return;
        };
        let rows = self.tree.rows();
        let row = self.row_of(selected);
        let row = if down {
            (row + by).min(rows.len().saturating_sub(1))
        } else {
            row.saturating_sub(by)
        };
        self.selected = rows.get(row).map(|row| row.node);
    }

    /// Returns which row `node` is, counted from 0.
    fn row_of(&self, node: usize) -> usize {
        self.tree
            .rows()
            .iter()
            .position(|row| row.node == node)
            .unwrap_or(0)
    }
}

/// Returns what `key` means in the warning, where `button` is selected.
fn warning_action(key: Key, button: Button) -> Action {
    match key {
        Key::Enter => Action::Press(button),
        Key::Char('y') => Action::Press(Button::Delete),
        Key::Escape | Key::Char('n' | 'q') => Action::Press(Button::Keep),
        Key::Left | Key::Right | Key::NextColumn | Key::PreviousColumn => {
            Action::Point(match button {
                Button::Keep => Button::Delete,
                Button::Delete => Button::Keep,
            })
        }
        _ => Action::Nothing,
    }
}
