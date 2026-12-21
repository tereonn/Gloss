//! Lets tests do in the window what a person does, and see what is on the page: commands come by
//! the standard input, a line each, and every one is answered by a line of JSON. It is built with
//! the feature `stand` only.
//!
//! Hides how JS is run in the page and answers, and how events of the system are made. The window
//! stays hidden: nothing here touches the mouse, the keyboard or the clipboard of the person.

use std::env;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tauri::{
    App, AppHandle, LogicalSize, Manager, Theme, WebviewWindow, WebviewWindowBuilder, Wry,
};

use crate::{Message, Queue, WINDOW};

/// Is how long a command waits for the page.
const WAIT: Duration = Duration::from_secs(30);

/// Is the variable with the name of a lasting store of the browser, 32 hexadecimal digits: what
/// the page remembers is there for the next run with the same name.
const STORE: &str = "GLOSS_STAND_STORE";

/// Is what came from the page.
struct Seen {
    /// Is how many times it loaded.
    pages: u64,
    /// Is the answer to the last JS, until it is taken.
    answer: Option<String>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen {
    pages: 0,
    answer: None,
});

/// Is told each time [`SEEN`] changes.
static CAME: Condvar = Condvar::new();

/// Returns what came from the page.
fn seen() -> MutexGuard<'static, Seen> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes that the page loaded.
pub fn page_came() {
    seen().pages += 1;
    CAME.notify_all();
}

/// Takes the answer of the page to JS.
#[tauri::command]
pub fn stand_answer(text: String) {
    seen().answer = Some(text);
    CAME.notify_all();
}

/// Keeps the program from coming to the front as it starts.
pub fn prepare(builder: tauri::Builder<Wry>) -> tauri::Builder<Wry> {
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(false);

    builder
}

/// Makes `window` a hidden one. It keeps nothing on the disk, unless [`STORE`] names where.
pub fn hidden<'a>(
    window: WebviewWindowBuilder<'a, Wry, App>,
) -> WebviewWindowBuilder<'a, Wry, App> {
    let window = window.visible(false).focused(false);
    let store = env::var(STORE).ok();

    match store.and_then(|name| u128::from_str_radix(&name, 16).ok()) {
        Some(name) => window.profile_identifier(name.to_be_bytes()),
        None => window.incognito(true),
    }
}

/// Starts to listen to the commands.
pub fn start(app: &mut App) {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    let app = app.handle().clone();
    thread::spawn(move || listen(&app));
}

/// Does the commands of the standard input one by one, from when the page loaded first. Ends the
/// program when there are no more.
fn listen(app: &AppHandle) {
    let _ = wait_for(None, |seen| (seen.pages > 0).then_some(()));

    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let answer = match command(app, &line) {
            Ok(value) => json!({ "ok": value }),
            Err(error) => json!({ "error": error }),
        };
        let mut out = io::stdout().lock();
        // A test that went away reads nothing.
        let _ = writeln!(out, "{answer}").and_then(|()| out.flush());
    }

    app.exit(0);
}

/// Waits until `found` finds what it looks for in what came from the page, and returns it; `None`
/// when it does not in `wait`.
fn wait_for<T>(wait: Option<Duration>, found: impl Fn(&mut Seen) -> Option<T>) -> Option<T> {
    let mut seen = seen();
    loop {
        if let Some(found) = found(&mut seen) {
            return Some(found);
        }
        seen = match wait {
            None => CAME.wait(seen).unwrap_or_else(PoisonError::into_inner),
            Some(wait) => {
                let (seen, waited) = CAME
                    .wait_timeout(seen, wait)
                    .unwrap_or_else(PoisonError::into_inner);
                if waited.timed_out() {
                    return None;
                }
                seen
            }
        };
    }
}

/// Does the command `line` and returns what it answers.
///
/// # Errors
///
/// Returns in words what went wrong.
fn command(app: &AppHandle, line: &str) -> Result<Value, String> {
    let window = app.get_webview_window(WINDOW).ok_or("there is no window")?;
    let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
    let words: Vec<&str> = rest.split_whitespace().collect();
    let number = |word: &str| word.parse::<f64>().map_err(|error| error.to_string());
    let done = |done: tauri::Result<()>| done.map(|()| Value::Null).map_err(|e| e.to_string());

    match (name, words.as_slice()) {
        ("js", _) => run_js(&window, rest),
        ("close", []) => done(window.close()),
        ("end", []) => {
            app.exit(0);
            Ok(Value::Null)
        }
        ("reload", []) => {
            let pages = seen().pages;
            done(window.reload())?;
            wait_for(Some(WAIT), |seen| {
                (seen.pages > pages).then_some(Value::Null)
            })
            .ok_or_else(|| "the page did not load".to_owned())
        }
        ("theme", [theme @ ("light" | "dark")]) => done(window.set_theme(Some(match *theme {
            "light" => Theme::Light,
            _ => Theme::Dark,
        }))),
        ("size", [width, height]) => {
            done(window.set_size(LogicalSize::new(number(width)?, number(height)?)))
        }
        ("snapshot", _) if !rest.is_empty() => mac::snapshot(&window, Path::new(rest)),
        ("key", [code, sign, held @ ..]) => {
            let code = code.parse().map_err(|_| "the code of a key is a number")?;
            let sign = match *sign {
                "Enter" => "\r",
                "Tab" => "\t",
                "Esc" => "\u{1b}",
                "Backspace" => "\u{7f}",
                "Space" => " ",
                sign => sign,
            };
            mac::key(&window, code, sign, held)
        }
        ("mouse", [side @ ("down" | "up"), x, y, more @ ..]) => {
            let (shift, clicks) = match more {
                ["shift", more @ ..] => (true, more),
                more => (false, more),
            };
            let clicks = clicks.first().map_or(Ok(1), |word| word.parse());
            let clicks = clicks.map_err(|_| "the number of clicks is a number")?;
            let place = (number(x)?, number(y)?);
            mac::mouse(&window, *side == "down", place, shift, clicks)
        }
        ("panic", []) => app
            .state::<Queue>()
            .put(Message::Panic)
            .map(|()| Value::Null),
        _ => Err(format!("no such command: {line}")),
    }
}

/// Runs `code` in the page as the body of an async function and returns what it returns.
///
/// # Errors
///
/// Returns the error it broke with; that there is no answer when it could not be run at all.
fn run_js(window: &WebviewWindow, code: &str) -> Result<Value, String> {
    seen().answer = None;
    window
        .eval(format!(
            "(async () => {{
                const answer = (text) => window.__TAURI__.core.invoke('stand_answer', {{ text }});
                try {{
                    const value = await (async () => {{ {code}
                    }})();
                    await answer(JSON.stringify({{ ok: value === undefined ? null : value }}));
                }} catch (error) {{
                    await answer(JSON.stringify({{ error: String(error) }}));
                }}
            }})();"
        ))
        .map_err(|error| error.to_string())?;

    let answer = wait_for(Some(WAIT), |seen| seen.answer.take())
        .ok_or("the page did not answer: is the code right?")?;
    let mut answer: Value = serde_json::from_str(&answer).map_err(|error| error.to_string())?;
    match answer["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(answer["ok"].take()),
    }
}

/// Runs `work`, which needs the main thread, there and returns what it gives to its sender.
///
/// # Errors
///
/// Returns its error, or that it did not answer.
#[cfg(target_os = "macos")]
fn in_webview(
    window: &WebviewWindow,
    work: impl FnOnce(&tauri::webview::PlatformWebview, mpsc::Sender<Result<Value, String>>)
    + Send
    + 'static,
) -> Result<Value, String> {
    let (sender, answer) = mpsc::channel();
    window
        .with_webview(move |webview| work(&webview, sender))
        .map_err(|error| error.to_string())?;

    answer
        .recv_timeout(WAIT)
        .unwrap_or_else(|error| Err(error.to_string()))
}

/// Is what only macOS does: pictures of the page, events of the system.
#[cfg(target_os = "macos")]
mod mac {
    use std::fs;
    use std::path::Path;

    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSImage, NSWindow,
    };
    use objc2_foundation::{NSError, NSPoint, NSProcessInfo, NSString};
    use objc2_web_kit::WKWebView;
    use serde_json::Value;
    use tauri::WebviewWindow;

    use super::in_webview;

    /// Writes a picture of the page into `file`, in TIFF.
    ///
    /// # Errors
    ///
    /// Returns in words why there is none.
    pub fn snapshot(window: &WebviewWindow, file: &Path) -> Result<Value, String> {
        let file = file.to_owned();

        in_webview(window, move |webview, answer| {
            let taken = RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
                // SAFETY: WebKit gives an image or null.
                let image = unsafe { image.as_ref() }.and_then(NSImage::TIFFRepresentation);
                let written = match image {
                    Some(image) => fs::write(&file, image.to_vec()).map_err(|e| e.to_string()),
                    None => Err("WebKit gave no picture".to_owned()),
                };
                // The command may have stopped waiting.
                let _ = answer.send(written.map(|()| Value::Bool(true)));
            });
            // SAFETY: the view is alive: the window has it.
            let view = unsafe { &*webview.inner().cast::<WKWebView>() };
            // SAFETY: this is the main thread.
            unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &taken) };
        })
    }

    /// Presses and lets go the key with `code`, which types `sign`. `held` is the keys held with
    /// it, `cmd`, `shift`, `ctrl` and `alt`, and `repeat` when it is held itself and not let go.
    ///
    /// # Errors
    ///
    /// Returns in words why it did not.
    pub fn key(
        window: &WebviewWindow,
        code: u16,
        sign: &str,
        held: &[&str],
    ) -> Result<Value, String> {
        let mut flags = NSEventModifierFlags::empty();
        let mut repeat = false;
        for word in held {
            match *word {
                "cmd" => flags |= NSEventModifierFlags::Command,
                "shift" => flags |= NSEventModifierFlags::Shift,
                "ctrl" => flags |= NSEventModifierFlags::Control,
                "alt" => flags |= NSEventModifierFlags::Option,
                "repeat" => repeat = true,
                _ => return Err(format!("no such key to hold: {word}")),
            }
        }
        let sign = sign.to_owned();

        in_webview(window, move |webview, answer| {
            // SAFETY: both are alive while the window is.
            let (window, view) = unsafe {
                (
                    &*webview.ns_window().cast::<NSWindow>(),
                    &*webview.inner().cast::<WKWebView>(),
                )
            };
            // Nobody has clicked the page of a hidden window, so it does not take the keys yet.
            window.makeFirstResponder(Some(view));
            let sign = NSString::from_str(&sign);
            let kinds = [NSEventType::KeyDown, NSEventType::KeyUp];
            for kind in kinds.into_iter().take(if repeat { 1 } else { 2 }) {
                let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    kind,
                    NSPoint::ZERO,
                    flags,
                    NSProcessInfo::processInfo().systemUptime(),
                    window.windowNumber(),
                    None,
                    &sign,
                    &sign,
                    repeat,
                    code,
                );
                let Some(event) = event else { continue };
                // The system offers what is pressed with Cmd to the menu first.
                let menu = MainThreadMarker::new()
                    .filter(|_| flags.contains(NSEventModifierFlags::Command))
                    .and_then(|main| NSApplication::sharedApplication(main).mainMenu());
                if !menu.is_some_and(|menu| menu.performKeyEquivalent(&event)) {
                    window.sendEvent(&event);
                }
            }
            let _ = answer.send(Ok(Value::Null));
        })
    }

    /// Presses the button of the mouse when `down`, lets it go otherwise, at the place `x`, `y` of
    /// the page, with Shift or not; `clicks` is which click in a row it is.
    ///
    /// # Errors
    ///
    /// Returns in words why it did not.
    pub fn mouse(
        window: &WebviewWindow,
        down: bool,
        (x, y): (f64, f64),
        shift: bool,
        clicks: isize,
    ) -> Result<Value, String> {
        in_webview(window, move |webview, answer| {
            // SAFETY: both are alive while the window is.
            let (window, view) = unsafe {
                (
                    &*webview.ns_window().cast::<NSWindow>(),
                    &*webview.inner().cast::<WKWebView>(),
                )
            };
            // The title of the window lies over the top of the page, which begins at the top of the
            // view: the view says it has the title above, but the page is not moved below it.
            let place = NSPoint::new(x, y);
            let place = view.convertPoint_toView(place, None);
            let flags = if shift {
                NSEventModifierFlags::Shift
            } else {
                NSEventModifierFlags::empty()
            };

            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                if down { NSEventType::LeftMouseDown } else { NSEventType::LeftMouseUp },
                place,
                flags,
                NSProcessInfo::processInfo().systemUptime(),
                window.windowNumber(),
                None,
                0,
                clicks,
                if down { 1.0 } else { 0.0 },
            );
            match event {
                Some(event) if down => view.mouseDown(&event),
                Some(event) => view.mouseUp(&event),
                None => {}
            }
            let _ = answer.send(Ok(Value::Null));
        })
    }
}

/// Is the same where it is not macOS: nothing.
#[cfg(not(target_os = "macos"))]
mod mac {
    use std::path::Path;

    use serde_json::Value;
    use tauri::WebviewWindow;

    /// Is why it does nothing.
    const ONLY: &str = "only macOS does that";

    pub fn snapshot(_: &WebviewWindow, _: &Path) -> Result<Value, String> {
        Err(ONLY.to_owned())
    }

    pub fn key(_: &WebviewWindow, _: u16, _: &str, _: &[&str]) -> Result<Value, String> {
        Err(ONLY.to_owned())
    }

    pub fn mouse(
        _: &WebviewWindow,
        _: bool,
        _: (f64, f64),
        _: bool,
        _: isize,
    ) -> Result<Value, String> {
        Err(ONLY.to_owned())
    }
}
