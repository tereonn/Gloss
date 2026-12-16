//! Splits the text of a file into pieces by the kind of code: keywords, types, strings,
//! constants, comments.
//!
//! Hides how: syntect and the grammars it reads, those of `bat` and gloss's own, how the language
//! of a file is found, and how the scopes of the grammars come down to a few kinds.

use std::sync::OnceLock;
use std::vec;

use syntect::dumps;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};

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

/// Is a piece of a line of code; each starts where the one before it ends.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    /// Is its kind; `None` for code of no kind gloss tells apart.
    pub kind: Option<Kind>,
    /// Is how many bytes of the line it takes, the line break with them when it ends the line.
    pub len: usize,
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

/// Is how many bytes a line may have to be split, a few microseconds each: a longer one is of a
/// file made by a program, with all of it on one line.
const LONG: usize = 5_000;

/// Is the lines of a file being split into pieces, one at a time from the first one: a line
/// inside a comment or a string of several lines is of that kind, which only the lines above
/// it tell. It is slow: some tens of microseconds a line.
pub struct Reader {
    /// Is the lines not split yet.
    lines: vec::IntoIter<String>,
    /// Is what the grammar keeps from the lines above.
    state: ParseState,
    /// Is the scopes the next line starts in.
    stack: ScopeStack,
}

impl Reader {
    /// Returns `lines` of the file at `path`, with their line breaks, to be split; `None` when
    /// the language of the file is not known.
    pub fn new(path: &RelPath, lines: Vec<String>) -> Option<Reader> {
        let syntaxes = syntaxes();
        let first = lines.first().map_or("", |line| line.trim_end());
        let syntax = path
            .extension()
            .and_then(|extension| syntaxes.find_syntax_by_extension(extension))
            .or_else(|| syntaxes.find_syntax_by_first_line(first))?;

        Some(Reader {
            lines: lines.into_iter(),
            state: ParseState::new(syntax),
            stack: ScopeStack::new(),
        })
    }
}

/// Gives the pieces of the next line; nothing after the last one, or once the grammar fails: the
/// rest of the file goes without colours then. A line over [`LONG`] has no pieces, and those
/// under it are split as if it were not there.
impl Iterator for Reader {
    type Item = Vec<Piece>;

    fn next(&mut self) -> Option<Vec<Piece>> {
        let line = self.lines.next()?;
        if line.len() > LONG {
            return Some(Vec::new());
        }

        let operations = self.state.parse_line(&line, syntaxes()).ok()?;
        let mut pieces = Vec::new();
        let mut start = 0;
        for (at, operation) in operations {
            if at > start {
                pieces.push(piece(at - start, &self.stack));
                start = at;
            }
            self.stack.apply(&operation).ok()?;
        }
        if start < line.len() {
            pieces.push(piece(line.len() - start, &self.stack));
        }

        Some(pieces)
    }
}

/// Returns a piece `len` bytes long of the kind of the innermost scope of `stack` that has one.
fn piece(len: usize, stack: &ScopeStack) -> Piece {
    let kinds = kinds();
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

    Piece { kind, len }
}

/// Returns the grammars built in, read once; `build.rs` puts them together.
fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(|| {
        dumps::from_uncompressed_data(include_bytes!(concat!(env!("OUT_DIR"), "/grammars.bin")))
            .expect("the grammars are written by the build of gloss")
    })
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
