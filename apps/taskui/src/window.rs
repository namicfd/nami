//! The window on the desktop that shows a live board and takes the mouse's and the keyboard's
//! input.
//!
//! On Linux it needs a Wayland display. gpui panics when it cannot connect to one, so [`run`] looks
//! first and says what is missing. It also panics in a build without gpui's `wayland` feature,
//! which this package's manifest does not name: a build that shares gpui with the viewer has it.

use std::sync::mpsc;
#[cfg(target_os = "linux")]
use std::{os::unix::net::UnixStream, path::Path};

use anyhow::{Context as _, Result};
use gpui::{
    App, AppContext as _, Application, Bounds, QuitMode, SharedString, TitlebarOptions,
    WindowBounds, WindowHandle, WindowOptions, px, size,
};
#[cfg(target_os = "linux")]
use gpui::{GraphicalEnvironment, WindowingModes};

use crate::app::{State, WINDOW};
use crate::live::Source;
use crate::view::BoardView;

/// The window's title.
const TITLE: &str = "nami tasks";

/// Shows `state` in a window, in the desktop's theme, until the window is closed.
///
/// It reads the state's board from `source` again every [`PERIOD`](crate::live::PERIOD) and for a
/// key. On macOS it does not return: gpui ends the process itself then.
///
/// Call it on the main thread only. If gpui cannot make the window, as without a graphics driver,
/// it panics with the reason: gpui is running by then, and passes no error on.
///
/// # Errors
///
/// When there is no display to open a window on, or the app ends before its window is closed, as
/// when the compositor goes away.
pub fn run(state: State, source: Source) -> Result<()> {
    #[cfg(target_os = "linux")]
    check(&GraphicalEnvironment::detect())?;
    let application = application().with_quit_mode(QuitMode::LastWindowClosed);
    let (sender, closed) = mpsc::channel();
    application.run(move |app| {
        app.on_window_closed(move |_, _| {
            sender.send(()).expect("the receiver lives until the app ends");
        })
        .detach();
        let _: WindowHandle<BoardView> = open(state, source, app).expect("gpui opens the window");
        app.activate(true);
    });
    closed.try_recv().context("the app ended before its window was closed")
}

/// The gpui application on this desktop, which has not started yet. Without a display that
/// [`check`] accepts, it panics when it starts.
#[cfg(target_os = "linux")]
fn application() -> Application {
    gpui_platform::linux(WindowingModes::WAYLAND)
}

/// The gpui application on this desktop, which has not started yet.
#[cfg(not(target_os = "linux"))]
fn application() -> Application {
    gpui_platform::application()
}

/// Checks that something answers on the socket of the Wayland display that `environment` names,
/// which is found as gpui finds it: a relative path lies in `XDG_RUNTIME_DIR`.
///
/// # Errors
///
/// When a variable is missing or nothing answers; the message says which command needs no
/// display.
#[cfg(target_os = "linux")]
fn check(environment: &GraphicalEnvironment) -> Result<()> {
    const WITHOUT: &str = "`taskui open` needs a Wayland display; `taskui shot` needs none";
    let set = |name: &str| format!("{name} is not set; {WITHOUT}");
    let display = environment.wayland_display.as_ref().filter(|name| !name.is_empty());
    let name = Path::new(display.with_context(|| set("WAYLAND_DISPLAY"))?);
    let socket = if name.is_absolute() {
        name.to_owned()
    } else {
        let runtime = environment.xdg_runtime_dir.as_ref().filter(|path| !path.is_empty());
        Path::new(runtime.with_context(|| set("XDG_RUNTIME_DIR"))?).join(name)
    };
    let connected = UnixStream::connect(&socket);
    drop(connected.with_context(|| {
        format!("nothing answers on the Wayland socket {}; {WITHOUT}", socket.display())
    })?);
    Ok(())
}

/// Opens the window of `state`, live from `source`, in `app`.
///
/// # Errors
///
/// A window that gpui cannot make.
fn open(state: State, source: Source, app: &mut App) -> Result<WindowHandle<BoardView>> {
    let full = size(px(f32::from(WINDOW.width)), px(f32::from(WINDOW.height)));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, full, app))),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(TITLE)),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    };
    let opened = app.open_window(options, |window, windows_app| {
        windows_app.new(|context| {
            context
                .observe_window_appearance(window, |view: &mut BoardView, changed, updates| {
                    view.follow(changed.appearance(), updates);
                })
                .detach();
            let mut view = BoardView::live(state, source, context);
            view.follow(window.appearance(), context);
            view
        })
    });
    opened.context("open a window")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::ffi::OsString;
    use std::fs::{self, File};
    use std::os::fd::AsRawFd as _;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::{env, process};

    use gpui::GraphicalEnvironment;

    use super::check;

    // Goal: a display is accepted only if something answers on its socket, whose name is absolute
    // or lies in the runtime directory, and a refusal says what is missing, so that gpui does not
    // panic. Method: a listening socket, and environments that name it.
    #[test]
    fn a_display_that_does_not_answer_is_refused() {
        let directory = env::temp_dir().join(format!("taskui-display-{}", process::id()));
        fs::create_dir_all(&directory).expect("a directory for the test");
        // A socket's path is at most 107 bytes, which the sandbox's directory may exceed; this
        // names the same directory in fewer.
        let opened = File::open(&directory).expect("the directory");
        let short = PathBuf::from(format!("/proc/self/fd/{}", opened.as_raw_fd()));
        let socket = short.join("way");
        let listener = UnixListener::bind(&socket).expect("a socket");
        let given = |display: Option<OsString>, runtime: Option<OsString>| {
            check(&GraphicalEnvironment {
                wayland_display: display,
                xdg_runtime_dir: runtime,
                ..GraphicalEnvironment::default()
            })
            .map_err(|error| error.to_string())
        };
        let runtime = || Some(OsString::from(&short));
        assert_eq!(given(Some("way".into()), runtime()), Ok(()), "in the runtime directory");
        assert_eq!(given(Some(socket.into()), None), Ok(()), "an absolute path");
        for (display, place, expected) in [
            (None, runtime(), "WAYLAND_DISPLAY is not set; "),
            (Some("".into()), runtime(), "WAYLAND_DISPLAY is not set; "),
            (Some("way".into()), None, "XDG_RUNTIME_DIR is not set; "),
            (Some("other".into()), runtime(), "nothing answers on the Wayland socket "),
        ] {
            let message = given(display, place).expect_err("no display");
            assert!(message.starts_with(expected), "{message}");
            assert!(message.ends_with("`taskui shot` needs none"), "{message}");
        }
        drop(listener);
        fs::remove_dir_all(&directory).expect("the test's directory is removed");
    }
}
