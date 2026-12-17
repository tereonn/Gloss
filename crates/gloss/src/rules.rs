//! Gloss's own ignore rules: which files it leaves out on top of those git ignores.
//!
//! Hides the syntax of the file they are kept in, that of `.gitignore` with paths from the
//! project root, and how a rule is written so that one path is left out or brought back.

use std::io;
use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::path::RelPath;

/// Is the rules, a line each, as a person may have written them too.
pub struct Rules {
    /// Is the lines of the file; of those that match a path the last one decides.
    lines: Vec<String>,
    /// Is what tells whether the lines match a path.
    matcher: Gitignore,
}

impl Rules {
    /// Returns the rules of `text`, the content of the file; an empty one has none.
    ///
    /// # Errors
    ///
    /// Returns an error that names the first line that is not a valid rule.
    pub fn parse(text: &str) -> io::Result<Rules> {
        let text = text.trim_start_matches('\u{feff}');
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();

        Ok(Rules {
            matcher: matcher(&lines)?,
            lines,
        })
    }

    /// Returns the content of the file with these rules.
    pub fn text(&self) -> String {
        self.lines.iter().map(|line| format!("{line}\n")).collect()
    }

    /// Returns whether the rules leave out `path`, taken from the project root, a directory
    /// when `is_dir`. Only `path` itself is looked at: what lies in a directory that is left
    /// out is left out too, whatever the rules say of it.
    pub fn ignores(&self, path: &Path, is_dir: bool) -> bool {
        // The root itself is no path of the project.
        !path.as_os_str().is_empty() && self.matcher.matched(path, is_dir).is_ignore()
    }

    /// Leaves out `path`, a directory with everything in it when `is_dir`.
    ///
    /// # Errors
    ///
    /// Returns an error when the rule could not be made.
    pub fn leave_out(&mut self, path: &RelPath, is_dir: bool) -> io::Result<()> {
        self.drop_rules_of(path)?;
        if !self.ignores_itself(path, is_dir) {
            self.add(rule("/", path, is_dir))?;
        }

        Ok(())
    }

    /// Brings back `path`, a directory with everything in it when `is_dir`, but what a rule
    /// without a path, such as `*.log`, leaves out in it. Of the directories above that are
    /// left out only the way to `path` is opened.
    ///
    /// # Errors
    ///
    /// Returns an error when a rule could not be made.
    pub fn bring_back(&mut self, path: &RelPath, is_dir: bool) -> io::Result<()> {
        for dir in path.dirs() {
            if self.ignores_itself(&dir, true) {
                self.drop_rules_of(&dir)?;
                if self.ignores_itself(&dir, true) {
                    self.add(rule("!/", &dir, true))?;
                }
                self.add(format!("/{}/*", pattern(&dir)))?;
            }
        }

        self.drop_rules_of(path)?;
        if self.ignores_itself(path, is_dir) {
            self.add(rule("!/", path, is_dir))?;
        }

        Ok(())
    }

    /// Returns what [`Rules::ignores`] does, of a path as gloss records it.
    fn ignores_itself(&self, path: &RelPath, is_dir: bool) -> bool {
        self.ignores(&path.to_abs(Path::new("")), is_dir)
    }

    /// Removes the rules of `path` and of what lies in it: the one that comes decides for all
    /// of it.
    ///
    /// # Errors
    ///
    /// Returns an error when the rules left are not valid.
    fn drop_rules_of(&mut self, path: &RelPath) -> io::Result<()> {
        let pattern = pattern(path);
        self.lines.retain(|line| {
            let rest = anchored(line).and_then(|rule| rule.strip_prefix(&pattern));
            !rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        self.matcher = matcher(&self.lines)?;

        Ok(())
    }

    /// Adds the rule `line` after the others: it decides over them.
    ///
    /// # Errors
    ///
    /// Returns an error when the rule is not valid.
    fn add(&mut self, line: String) -> io::Result<()> {
        self.lines.push(line);
        self.matcher = matcher(&self.lines)?;

        Ok(())
    }
}

/// Returns what tells whether the rules `lines` match a path.
///
/// # Errors
///
/// Returns an error that names the first line that is not a valid rule.
fn matcher(lines: &[String]) -> io::Result<Gitignore> {
    let mut builder = GitignoreBuilder::new("");
    for (index, line) in lines.iter().enumerate() {
        builder
            .add_line(None, line)
            .map_err(|error| io::Error::other(format!("line {}: {error}", index + 1)))?;
    }

    builder.build().map_err(io::Error::other)
}

/// Returns the path of the rule `line` without the `/` before it; `None` for a rule without a
/// path, which matches a name wherever it is, and for a comment.
fn anchored(line: &str) -> Option<&str> {
    line.strip_prefix('!').unwrap_or(line).strip_prefix('/')
}

/// Returns the rule of `path` that starts with `start`; of a directory when `is_dir`.
fn rule(start: &str, path: &RelPath, is_dir: bool) -> String {
    let end = if is_dir { "/" } else { "" };

    format!("{start}{}{end}", pattern(path))
}

/// Returns the pattern that matches `path`: what has a meaning in the syntax is escaped. What a
/// line of text cannot hold is matched by `?`, as any other byte there would be.
fn pattern(path: &RelPath) -> String {
    let mut pattern = String::new();
    for chunk in path.as_bytes().utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                // Before the `/` at the end of a rule a `\` would be taken for an escape.
                '\n' | '\r' | '\\' => pattern.push('?'),
                // A space at the end of a rule is dropped unless it is escaped.
                '*' | '?' | '[' | ']' | '{' | '}' | ' ' => pattern.extend(['\\', c]),
                _ => pattern.push(c),
            }
        }
        pattern.extend(chunk.invalid().iter().map(|_| '?'));
    }

    pattern
}
