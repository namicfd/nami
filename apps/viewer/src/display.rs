//! The Wayland display that `viewer open` needs, checked before gpui connects to it.
//!
//! gpui panics when it cannot connect, so [`check`] looks first, and says what is missing and
//! which commands need no display. It takes the environment as values and reads none itself.

use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use gpui::GraphicalEnvironment;

/// What to do without a Wayland display, which ends every refusal.
const WITHOUT: &str = "`viewer open` needs a Wayland display (X11 is not supported); \
                       `viewer render` and `viewer run` need no display";

/// Checks that something answers on the socket of the Wayland display that `environment` names.
///
/// # Errors
///
/// The environment names no Wayland display, or no directory to find its socket in, or nothing
/// answers on that socket. The message names the variable or the socket.
pub fn check(environment: &GraphicalEnvironment) -> Result<()> {
    let socket = socket(environment)?;
    let connected = UnixStream::connect(&socket);
    drop(connected.with_context(|| {
        format!("nothing answers on the Wayland socket {}; {WITHOUT}", socket.display())
    })?);
    Ok(())
}

/// The path of the socket that `WAYLAND_DISPLAY` names, found as gpui finds it: an absolute path
/// as it is, and a name below `XDG_RUNTIME_DIR`.
///
/// # Errors
///
/// A variable that it needs is unset or empty.
fn socket(environment: &GraphicalEnvironment) -> Result<PathBuf> {
    let display = environment.wayland_display.as_ref().filter(|name| !name.is_empty());
    let name = display.with_context(|| format!("WAYLAND_DISPLAY is not set; {WITHOUT}"))?;
    let path = PathBuf::from(name);
    if path.is_absolute() {
        return Ok(path);
    }
    let runtime = environment.xdg_runtime_dir.as_ref().filter(|directory| !directory.is_empty());
    let directory = runtime.with_context(|| {
        format!("XDG_RUNTIME_DIR is not set, so {} has no socket; {WITHOUT}", path.display())
    })?;
    Ok(PathBuf::from(directory).join(path))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs::{self, File};
    use std::os::fd::AsRawFd as _;
    use std::os::unix::net::UnixListener;
    use std::{env, process};

    use gpui::GraphicalEnvironment;

    use super::check;

    /// An environment with an X11 display, and with these values of `WAYLAND_DISPLAY` and
    /// `XDG_RUNTIME_DIR`.
    fn environment(display: Option<&str>, runtime: Option<&str>) -> GraphicalEnvironment {
        GraphicalEnvironment {
            wayland_display: display.map(OsString::from),
            x11_display: Some(OsString::from(":0")),
            xdg_runtime_dir: runtime.map(OsString::from),
            ..GraphicalEnvironment::default()
        }
    }

    /// The message with which `check` refuses `given`, once it is seen to say what to do instead.
    fn refusal(given: &GraphicalEnvironment) -> String {
        let message = format!("{:#}", check(given).expect_err("no display answers"));
        for part in ["X11 is not supported", "`viewer render`", "`viewer run`"] {
            assert!(message.contains(part), "{part}: {message}");
        }
        message
    }

    // Goal: without a Wayland display the check names the variable to set, whether it is unset
    // or empty, and an X11 display does not stand in for it. A display named without the
    // directory that holds its socket is refused by that directory's variable.
    #[test]
    fn a_missing_wayland_display_is_refused_by_name() {
        for display in [None, Some("")] {
            let message = refusal(&environment(display, Some("/run/user/1000")));
            assert!(message.starts_with("WAYLAND_DISPLAY is not set"), "{display:?}: {message}");
        }
        for runtime in [None, Some("")] {
            let message = refusal(&environment(Some("wayland-0"), runtime));
            assert!(message.starts_with("XDG_RUNTIME_DIR is not set"), "{runtime:?}: {message}");
        }
    }

    // Goal: a display on whose socket nothing answers is refused by the socket's path, so that
    // gpui, which would panic, never tries it. Method: name a socket that a listener holds, by
    // its path and by its name in the runtime directory, which passes; then drop the listener,
    // which leaves the socket's file with nobody behind it; then remove the file. A socket's path
    // holds at most 107 bytes, fewer than the test's directory may have under Bazel, so the paths
    // reach that directory through its descriptor in `/proc`.
    #[test]
    fn a_display_that_does_not_answer_is_refused_by_its_socket() {
        let directory = env::temp_dir().join(format!("viewer-display-{}", process::id()));
        fs::create_dir_all(&directory).expect("a directory for the test");
        let held = File::open(&directory).expect("the test's directory opens");
        let runtime = format!("/proc/self/fd/{}", held.as_raw_fd());
        let socket = format!("{runtime}/wayland-test");
        let named =
            [environment(Some("wayland-test"), Some(&runtime)), environment(Some(&socket), None)];

        let listener = UnixListener::bind(&socket).expect("a socket to listen on");
        let answered = named.each_ref().map(|given| check(given).is_ok());
        drop(listener);
        let abandoned = named.each_ref().map(refusal);
        fs::remove_file(directory.join("wayland-test")).expect("the socket's file is there");
        let missing = named.each_ref().map(refusal);
        fs::remove_dir_all(&directory).expect("the test's directory is removed");

        assert_eq!(answered, [true, true], "a socket that somebody listens on passes");
        let expected = format!("nothing answers on the Wayland socket {socket}; ");
        for message in abandoned.iter().chain(&missing) {
            assert!(message.starts_with(&expected), "{message}");
        }
    }
}
