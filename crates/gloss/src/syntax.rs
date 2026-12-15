//! Splits the text of a file into pieces by the kind of code: keywords, types, strings,
//! constants, comments.
//!
//! Hides how: the grammars of syntect, how the language of a file is found, and how the scopes
//! of the grammars come down to a few kinds.

use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::path::RelPath;

/// Is a kind of code.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Is a word of the language: `fn`, `if`, `return`.
    Keyword,
    /// Is the name of a type.
    Type,
    /// Is a string or a character.
    String,
    /// Is a number or a constant of the language: `true`, `None`.
    Constant,
    /// Is a comment.
    Comment,
}

/// Is a piece of a line of code.
#[derive(Clone, Debug)]
pub struct Piece {
    /// Is its kind; `None` for code of no kind gloss tells apart.
    pub kind: Option<Kind>,
    /// Is its text, with the line break when the piece ends the line.
    pub text: String,
}

/// Is the scopes of the grammars and the kind of each, the more precise ones first: a scope
/// takes the kind of the first one it starts with. An operator is of no kind: coloured, it is
/// only noise between the words.
const KINDS: [(&str, Option<Kind>); 13] = [
    ("comment", Some(Kind::Comment)),
    ("string", Some(Kind::String)),
    ("constant.character", Some(Kind::String)),
    ("constant", Some(Kind::Constant)),
    ("keyword.operator", None),
    ("keyword", Some(Kind::Keyword)),
    ("storage.type", Some(Kind::Keyword)),
    ("storage.modifier", Some(Kind::Keyword)),
    ("entity.name.type", Some(Kind::Type)),
    ("entity.name.struct", Some(Kind::Type)),
    ("entity.name.enum", Some(Kind::Type)),
    ("entity.name.class", Some(Kind::Type)),
    ("support.type", Some(Kind::Type)),
];

/// Returns the lines of `text` of the file at `path` split into pieces, a line each in the
/// order of the text; none when the language of the file is not known.
///
/// The whole text is read at once: a line inside a comment or a string of several lines is of
/// that kind.
pub fn lines(path: &RelPath, text: &str) -> Vec<Vec<Piece>> {
    let syntaxes = syntaxes();
    let extension = path.extension();
    let first = text.lines().next().unwrap_or_default();
    let Some(syntax) = extension
        .and_then(|extension| syntaxes.find_syntax_by_extension(extension))
        .or_else(|| syntaxes.find_syntax_by_first_line(first))
    else {
        return Vec::new();
    };

    let kinds = kinds();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut lines = Vec::new();
    for line in LinesWithEndings::from(text) {
        // A grammar that fails is no reason to show the file otherwise: it goes without colours.
        let Ok(operations) = state.parse_line(line, syntaxes) else {
            return Vec::new();
        };
        let mut pieces = Vec::new();
        let mut start = 0;
        for (at, operation) in operations {
            if at > start {
                pieces.push(piece(&line[start..at], &stack, kinds));
                start = at;
            }
            if stack.apply(&operation).is_err() {
                return Vec::new();
            }
        }
        if start < line.len() {
            pieces.push(piece(&line[start..], &stack, kinds));
        }
        lines.push(pieces);
    }

    lines
}

/// Returns `text` as a piece of the kind of the innermost scope of `stack` that has one.
fn piece(text: &str, stack: &ScopeStack, kinds: &[(Scope, Option<Kind>)]) -> Piece {
    let kind = stack
        .as_slice()
        .iter()
        .rev()
        .find_map(|scope| {
            kinds
                .iter()
                .find(|(prefix, _)| prefix.is_prefix_of(*scope))
                .map(|(_, kind)| *kind)
        })
        .flatten();

    Piece {
        kind,
        text: text.to_owned(),
    }
}

/// Returns the grammars built in, read once.
fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// Returns [`KINDS`] with the scopes parsed, once.
fn kinds() -> &'static [(Scope, Option<Kind>)] {
    static KINDS_PARSED: OnceLock<Vec<(Scope, Option<Kind>)>> = OnceLock::new();
    KINDS_PARSED.get_or_init(|| {
        KINDS
            .iter()
            .filter_map(|(scope, kind)| Scope::new(scope).ok().map(|scope| (scope, *kind)))
            .collect()
    })
}
