//! How a tool call the agent asks about is shown to the reviewer. They allow what they read here,
//! so nothing is left out, and a character a terminal would hide is written out.

use serde_json::Value;

use super::list;
use crate::{diff, text};

/// Returns what the tool call `call` is, in a few words.
pub fn title(call: &Value) -> String {
    match call["title"].as_str() {
        Some(title) => visible(title),
        None => text::unnamed_call(call["kind"].as_str()),
    }
}

/// Returns everything the tool call `call` is about to do beyond its title, by lines: its
/// command, its text and the changed lines of each file, the files it touches, then every other
/// field of its input. What is shown already is left out; a call that says nothing of itself is
/// told of as such.
pub fn details(call: &Value) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut add = |text: &str| lines.extend(text.split('\n').map(visible));
    let text_of = |value: &Value| value.as_str().unwrap_or_default().to_owned();

    // Often the title is the command itself, and the input repeats the content.
    let mut shown = vec![text_of(&call["title"])];
    let input = &call["rawInput"];
    if let Some(command) = input["command"].as_str()
        && !shown.iter().any(|text| text == command)
    {
        add(command);
        shown.push(command.to_owned());
    }
    for content in list(&call["content"]) {
        if let Some(text) = content["content"]["text"].as_str() {
            add(text);
            shown.push(text.to_owned());
        } else if content["type"] == "diff" {
            let path = text_of(&content["path"]);
            let before = text_of(&content["oldText"]);
            let after = text_of(&content["newText"]);
            add(&path);
            add(diff::changed(&before, &after).trim_end_matches('\n'));
            shown.extend([path, before, after]);
        } else {
            add(&content.to_string());
        }
    }
    for location in list(&call["locations"]) {
        let path = text_of(&location["path"]);
        if !shown.contains(&path) {
            add(&path);
            shown.push(path);
        }
    }
    match input {
        Value::Null => {}
        Value::Object(fields) => {
            for (name, value) in fields {
                match value.as_str() {
                    Some(text) if shown.iter().any(|shown| shown == text) => {}
                    Some(text) => add(&format!("{name}: {text}")),
                    None => add(&format!("{name}: {value}")),
                }
            }
        }
        other => add(&other.to_string()),
    }

    // A command that is the title itself is all there is to say.
    if lines.is_empty() && input["command"].is_null() {
        lines.push(text::undescribed_call());
    }

    lines
}

/// Returns `text` with every character a terminal would not show written out, but the tab and
/// the line break: the control ones, and those that only format, such as the one that turns
/// the direction of the text around.
pub fn visible(text: &str) -> String {
    let mut visible = String::new();
    for c in text.chars() {
        let formats = matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        );
        if formats || (c.is_control() && !matches!(c, '\t' | '\n')) {
            visible.extend(c.escape_default());
        } else {
            visible.push(c);
        }
    }

    visible
}
