//! One game at a time, as stable: a launch while osmium runs hands its file to the running game (opened as a drop) and exits; a
//! launch without one just exits (stable's wake-up only brings a game back from the tray). The first game listens on a local socket.
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) => PathBuf::from(d).join("osmium.sock"),
        None => std::env::temp_dir().join(format!("osmium-{}.sock", unsafe { libc::getuid() })),
    }
}

/// Hands `file` to a running game and exits, else claims the socket for this one (None: it couldn't, the game runs anyway).
pub fn claim(file: Option<&str>) -> Option<UnixListener> {
    let path = socket_path();
    if let Ok(mut s) = UnixStream::connect(&path) {
        // the running game has another working directory
        let file = file.map(|f| {
            std::path::absolute(f)
                .map_or_else(|_| f.to_string(), |p| p.to_string_lossy().into_owned())
        });
        let _ = s.write_all(file.unwrap_or_default().as_bytes());
        std::process::exit(0)
    }
    // nobody answers: a socket left by a game that didn't exit cleanly
    let _ = std::fs::remove_file(&path);
    UnixListener::bind(&path)
        .map_err(|e| {
            eprintln!(
                "osmium: no single-instance socket at {} ({e})",
                path.display()
            )
        })
        .ok()
}

/// Passes what later launches send to `open` (an empty message is a launch without a file).
pub fn serve(l: UnixListener, open: impl Fn(PathBuf) + Send + 'static) {
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut msg = String::new();
            if (&s).read_to_string(&mut msg).is_ok() && !msg.is_empty() {
                open(PathBuf::from(msg))
            }
        }
    });
}
