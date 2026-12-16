//! What background the changed lines of a diff have.
//!
//! Hides how it fits the terminal: how the background of the terminal is asked for, which
//! colours the terminal can show, and how red and green are mixed into its background.

use std::env;

use ratatui::style::Color;
use terminal_colorsaurus::{QueryOptions, background_color};

/// Is the red and the green mixed into the background of the terminal.
const RED: (u8, u8, u8) = (220, 50, 47);
const GREEN: (u8, u8, u8) = (64, 160, 43);

/// Is how much of the colour a changed line has, and how much its changed words have, in
/// hundredths.
const LINE: u16 = 17;
const WORDS: u16 = 40;

/// Is the backgrounds of a changed line.
#[derive(Clone, Copy)]
pub struct Tint {
    /// Is that of the line.
    pub line: Color,
    /// Is that of the words that changed in it.
    pub words: Color,
}

/// Is the backgrounds of the changed lines of a diff.
#[derive(Clone, Copy)]
pub struct Tints {
    /// Is those of a removed line.
    pub removed: Tint,
    /// Is those of an added line.
    pub added: Tint,
}

impl Tints {
    /// Returns the backgrounds that fit the terminal; `None` when it does not tell its own: on
    /// a background made for another theme the text could not be read.
    ///
    /// It asks the terminal and reads the answer, so it is done before the keys are read.
    pub fn of_terminal() -> Option<Tints> {
        let background = background_color(QueryOptions::default()).ok()?;
        if shows_any_colour() {
            let background = background.scale_to_8bit();
            let tint = |colour| Tint {
                line: mixed(background, colour, LINE),
                words: mixed(background, colour, WORDS),
            };
            return Some(Tints {
                removed: tint(RED),
                added: tint(GREEN),
            });
        }

        // Of the 256 colours every terminal has.
        let tint = |line, words| Tint {
            line: Color::Indexed(line),
            words: Color::Indexed(words),
        };
        Some(if background.perceived_lightness() < 0.5 {
            Tints {
                removed: tint(52, 88),
                added: tint(22, 28),
            }
        } else {
            Tints {
                removed: tint(224, 217),
                added: tint(194, 157),
            }
        })
    }
}

/// Returns whether the terminal shows any colour, not only the 256 ones; Windows Terminal does
/// and does not say it as others do.
fn shows_any_colour() -> bool {
    env::var("COLORTERM").is_ok_and(|value| value == "truecolor" || value == "24bit")
        || env::var_os("WT_SESSION").is_some()
}

/// Returns `background` with `percent` hundredths of `colour` in it.
fn mixed(background: (u8, u8, u8), colour: (u8, u8, u8), percent: u16) -> Color {
    let mix = |background: u8, colour: u8| {
        let sum = u16::from(background) * (100 - percent) + u16::from(colour) * percent;
        u8::try_from(sum / 100).unwrap_or(u8::MAX)
    };

    Color::Rgb(
        mix(background.0, colour.0),
        mix(background.1, colour.1),
        mix(background.2, colour.2),
    )
}
