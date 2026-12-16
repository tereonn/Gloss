//! How text is made to fit the width it has: what is wrapped, what is cut and where.

use ratatui::text::Span;

/// Returns how many cells `text` takes.
pub fn cells(text: &str) -> usize {
    Span::raw(text).width()
}

/// Returns `line` as it can be drawn: without its line break, tabs as four spaces.
pub fn spaced(line: &str) -> String {
    line.trim_end_matches(['\n', '\r']).replace('\t', "    ")
}

/// Returns `text` in lines of at most `width` characters, broken between words; a word longer
/// than a line is broken inside. Always at least one line.
pub fn wrapped(text: &str, width: usize) -> Vec<String> {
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

/// Returns `path` in at most `width` cells: whole, or its end after a `…`, for what is nearest to
/// the file tells more. It is cut between directories, and inside the last part only when
/// that alone does not fit; empty when nothing fits.
pub fn end_of_path(path: &str, width: usize) -> String {
    if cells(path) <= width {
        return path.to_owned();
    }

    let between = path.match_indices('/').map(|(at, _)| at);
    let inside = path.char_indices().map(|(at, _)| at);
    between
        .chain(inside)
        .filter_map(|at| path.get(at..))
        .find(|end| cells(end) < width)
        .map_or_else(String::new, |end| format!("…{end}"))
}

/// Returns `name` of a file in at most `width` cells: whole, or its start, a `…` and the
/// extension.
pub fn short_name(name: &str, width: usize) -> String {
    if cells(name) <= width {
        return name.to_owned();
    }

    // Without a start the name says nothing: the extension gives way to it.
    let extension = name
        .rfind('.')
        .and_then(|at| name.get(at..))
        .filter(|extension| cells(extension) + 2 <= width)
        .unwrap_or_default();
    let start = name
        .char_indices()
        .filter_map(|(at, _)| name.get(..at))
        .take_while(|start| cells(start) + 1 + cells(extension) <= width)
        .last()
        .unwrap_or_default();

    format!("{start}…{extension}")
}
