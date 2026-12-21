//! Shows the review and the manager of gloss in a window.
//!
//! Hides Tauri: how the page and Rust call each other. The main thread belongs to Tauri and only
//! puts messages into a queue; everything else is done in the thread of [`work`].

#[cfg(feature = "stand")]
mod stand;
mod view;
mod work;

use std::env;
use std::ffi::OsStr;
use std::process::ExitCode;
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use tauri::ipc::Channel;
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{App, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
#[cfg(target_os = "macos")]
use tauri::{AppHandle, Manager};

/// Is the label of the only window.
const WINDOW: &str = "main";

/// Is how long the program waits for the work to end when the system ends it.
const END_WAIT: Duration = Duration::from_secs(10);

/// Is what the thread of the work is told.
enum Message {
    /// Is the page having loaded: the pictures go to this channel from now on.
    Page(Channel<Value>),
    /// Is what the person did on the page.
    Act(Value),
    /// Is the person closing the window.
    Close,
    /// Is the program ending; the work tells when it is over.
    End(mpsc::Sender<()>),
    /// Is a test asking the work to break.
    #[cfg(feature = "stand")]
    Panic,
}

/// Is the queue to the thread of the work, as the commands of the page take it.
struct Queue(Mutex<mpsc::Sender<Message>>);

impl Queue {
    /// Puts `message` into the queue.
    ///
    /// # Errors
    ///
    /// Returns an error when the work is over: nobody takes messages any more.
    fn put(&self, message: Message) -> Result<(), String> {
        let sender = self.0.lock().unwrap_or_else(PoisonError::into_inner);

        sender.send(message).map_err(|error| error.to_string())
    }
}

/// Takes the page that has loaded: the pictures go to `pictures`.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri gives the arguments of a command by value.
fn start(pictures: Channel<Value>, queue: State<Queue>) -> Result<(), String> {
    let started = queue.put(Message::Page(pictures));
    #[cfg(feature = "stand")]
    stand::page_came();

    started
}

/// Takes `action`, what the person did. It answers before it is done: the number of the last
/// done one comes with a picture.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri gives the arguments of a command by value.
fn act(action: Value, queue: State<Queue>) -> Result<(), String> {
    queue.put(Message::Act(action))
}

/// Opens the window over the project in the folder of the command line, or in the current one;
/// with `--version`, only names the version; with `--check`, only says whether it can open here.
fn main() -> ExitCode {
    let mut words = env::args_os().skip(1);
    let named = words.next();
    if words.next().is_some() {
        eprintln!("Usage: gloss-gui [folder]");
        return ExitCode::from(2);
    }
    // Before Tauri: by this line `gloss gui` tells the version of the window, which opens nothing.
    if named.as_deref() == Some(OsStr::new("--version")) {
        println!("{}", gloss::gui::version_line());
        return ExitCode::SUCCESS;
    }
    // Tauri would panic without words of advice.
    let cannot = fit();
    // So `gloss gui` learns it before it starts the window apart: then the window could no
    // longer say it in the terminal.
    if named.as_deref() == Some(OsStr::new("--check")) {
        return match cannot {
            Some(why) => {
                eprintln!("{why}");
                ExitCode::FAILURE
            }
            None => ExitCode::SUCCESS,
        };
    }
    if let Some(why) = cannot {
        eprintln!("gloss-gui: {why}");
        return ExitCode::FAILURE;
    }
    let mut folder = env::current_dir().unwrap_or_default();
    if let Some(named) = named {
        folder.push(named);
    }

    let (queue, messages) = mpsc::channel();
    let builder = tauri::Builder::default()
        .manage(Queue(Mutex::new(queue.clone())))
        .setup(move |app| {
            open_window(app)?;
            let app = app.handle().clone();
            thread::spawn(move || work::run(folder, &messages, &app));

            Ok(())
        });
    #[cfg(target_os = "macos")]
    let builder = builder.menu(menu).on_menu_event(|app, event| {
        let asked = event.id() == CLOSE || event.id() == QUIT;
        // When the work is over, there is nothing to ask about.
        if asked && app.state::<Queue>().put(Message::Close).is_err() {
            app.exit(0);
        }
    });
    #[cfg(not(feature = "stand"))]
    let builder = builder.invoke_handler(tauri::generate_handler![start, act]);
    #[cfg(feature = "stand")]
    let builder = stand::prepare(builder.invoke_handler(tauri::generate_handler![
        start,
        act,
        stand::stand_answer
    ]));

    #[cfg_attr(not(feature = "stand"), allow(unused_mut))]
    let mut app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("gloss-gui: {error}");
            return ExitCode::FAILURE;
        }
    };
    #[cfg(feature = "stand")]
    stand::start(&mut app);

    let code = app.run_return(move |_, event| match event {
        RunEvent::WindowEvent {
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } => {
            // The work decides whether to close; when it is over, the window just closes.
            if queue.send(Message::Close).is_ok() {
                api.prevent_close();
            }
        }
        RunEvent::Exit => {
            let (ended, end) = mpsc::channel();
            if queue.send(Message::End(ended)).is_ok() {
                let _ = end.recv_timeout(END_WAIT);
            }
        }
        _ => {}
    });

    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Returns, in words, why the window cannot open here: what the system lacks; only whether it is
/// there is checked, and nothing is opened.
#[cfg(target_os = "linux")]
fn fit() -> Option<&'static str> {
    // Without it tao panics: "Failed to initialize gtk backend!".
    let set = |name: &str| env::var_os(name).is_some_and(|value| !value.is_empty());
    (!set("DISPLAY") && !set("WAYLAND_DISPLAY")).then(gloss::text::no_display)
}

/// Returns, in words, why the window cannot open here: what the system lacks; only whether it is
/// there is checked, and nothing is opened.
#[cfg(windows)]
fn fit() -> Option<&'static str> {
    // Without it Tauri panics: "Failed to setup app". The loader of WebView2 is built in, so this
    // asks the system even where WebView2 is not installed.
    tauri::webview_version()
        .is_err()
        .then(gloss::text::no_webview)
}

/// Returns, in words, why the window cannot open here: on macOS, nothing stops it.
#[cfg(not(any(target_os = "linux", windows)))]
fn fit() -> Option<&'static str> {
    None
}

/// Opens the window of the program.
///
/// # Errors
///
/// Returns the error of Tauri.
fn open_window(app: &App) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::default())
        .title("gloss")
        .inner_size(1280.0, 800.0)
        .min_inner_size(1000.0, 600.0)
        // The agent works on while the window is hidden, and the page shows it.
        .background_throttling(BackgroundThrottlingPolicy::Disabled);
    // The page is drawn under the title of the window, and its top bar is the title: the buttons
    // of the window stand in the middle of it, 46 px high.
    #[cfg(target_os = "macos")]
    let window = window
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(TRAFFIC_X, TRAFFIC_Y));
    #[cfg(feature = "stand")]
    let window = stand::hidden(window);

    window.build().map(drop)
}

/// Is how far the buttons of the window stand from the left edge, in points.
#[cfg(target_os = "macos")]
const TRAFFIC_X: f64 = 16.0;

/// Is how far they stand from the top: in the middle of the top bar of the page, 46 points high.
#[cfg(target_os = "macos")]
const TRAFFIC_Y: f64 = 17.0;

/// Is the item of the menu that closes the window.
#[cfg(target_os = "macos")]
const CLOSE: &str = "close";

/// Is the item of the menu that quits: the ready one of macOS ends the program without asking.
#[cfg(target_os = "macos")]
const QUIT: &str = "quit";

/// Returns the menu of the program.
///
/// # Errors
///
/// Returns the error of Tauri.
#[cfg(target_os = "macos")]
fn menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};

    let quit = MenuItemBuilder::with_id(QUIT, "Quit gloss")
        .accelerator("Cmd+Q")
        .build(app)?;
    let close = MenuItemBuilder::with_id(CLOSE, "Close Window")
        .accelerator("Cmd+W")
        .build(app)?;
    let gloss = SubmenuBuilder::new(app, "gloss")
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .item(&quit)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .fullscreen()
        .separator()
        .item(&close)
        .build()?;

    MenuBuilder::new(app)
        .items(&[&gloss, &edit, &window])
        .build()
}
