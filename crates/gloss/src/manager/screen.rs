//! What the manager shows and what its keys mean.

use std::io;

use super::tree::Tree;
use crate::path::RelPath;
use crate::review::screen::{self, Key};
use crate::rules::Rules;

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

/// Is what a key asks of the one who runs the screen.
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
        let key = screen::command(key);
        if matches!(key, Key::Interrupt) {
            return Ok(Outcome::Leave);
        }
        let Some(selected) = self.selected else {
            return Ok(match key {
                Key::Escape | Key::Char('q') => Outcome::Leave,
                _ => Outcome::Nothing,
            });
        };
        if let Some(button) = self.warning {
            return Ok(self.answer(key, button, selected));
        }

        match key {
            Key::Escape | Key::Char('q') => return Ok(Outcome::Leave),
            Key::Up | Key::Char('k') => self.step(1, false),
            Key::Down | Key::Char('j') => self.step(1, true),
            Key::Ctrl('u') => self.step(PAGE, false),
            Key::Ctrl('d') => self.step(PAGE, true),
            Key::Enter => self.tree.set_open(selected, !self.tree.node(selected).open),
            Key::Right | Key::Char('l') => self.tree.set_open(selected, true),
            Key::Left | Key::Char('h') => {
                if self.tree.node(selected).open {
                    self.tree.set_open(selected, false);
                } else {
                    self.selected = self.tree.parent(selected).or(self.selected);
                }
            }
            Key::Char(' ') => return self.toggle(selected),
            // `Enter` pressed without reading deletes nothing.
            Key::Char('d') if self.tree.node(selected).totals.kept > 0 => {
                self.warning = Some(Button::Keep);
            }
            _ => {}
        }

        Ok(Outcome::Nothing)
    }

    /// Does what `key` means in the warning about `node`, where `button` is selected, and
    /// returns what it asks for. A key that means nothing there leaves the warning shown.
    fn answer(&mut self, key: Key, button: Button, node: usize) -> Outcome {
        let pressed = match key {
            Key::Enter => button,
            Key::Char('y') => Button::Delete,
            Key::Escape | Key::Char('n' | 'q') => Button::Keep,
            Key::Left | Key::Right | Key::NextColumn | Key::PreviousColumn => {
                self.warning = Some(match button {
                    Button::Keep => Button::Delete,
                    Button::Delete => Button::Keep,
                });
                return Outcome::Nothing;
            }
            _ => return Outcome::Nothing,
        };
        self.warning = None;

        match pressed {
            Button::Keep => Outcome::Nothing,
            Button::Delete => Outcome::Delete(self.tree.kept_in(node)),
        }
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
