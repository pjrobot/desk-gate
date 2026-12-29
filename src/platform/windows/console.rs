//! Ctrl-C, Ctrl-Break and a closed console window, for the daemon when it
//! runs in the foreground: what `SIGINT` and `SIGTERM` are on Linux.
//!
//! Windows runs the handler on a thread it starts for the purpose. For a
//! closed window, a logoff or a shutdown it ends the process as soon as the
//! handler returns, or after about five seconds if it has not, so for those
//! the handler waits until the daemon says it has finished. If the process
//! is ended first, the gate shuts all the same: the filters that hold it
//! open go with the process.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
    SetConsoleCtrlHandler,
};
use windows_sys::core::BOOL;

/// Where the handler sends word. `Sender` is `Sync`, so no lock is taken on
/// the handler's thread.
static ASKED: OnceLock<mpsc::Sender<()>> = OnceLock::new();
static FINISHED: AtomicBool = AtomicBool::new(false);

/// A little less than Windows allows a handler for a closed window.
const LAST_WORDS: Duration = Duration::from_secs(4);

extern "system" fn handler(kind: u32) -> BOOL {
    match kind {
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
        | CTRL_SHUTDOWN_EVENT => {
            if let Some(asked) = ASKED.get() {
                let _ = asked.send(());
            }
            if kind != CTRL_C_EVENT && kind != CTRL_BREAK_EVENT {
                let since = Instant::now();
                while !FINISHED.load(Ordering::Relaxed) && since.elapsed() < LAST_WORDS {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            1
        }
        _ => 0,
    }
}

/// Takes over the console's control signals for this process. Each one
/// sends a unit down the channel returned; the process is no longer ended
/// by Ctrl-C. Once only: a second call fails.
#[allow(unsafe_code)]
pub fn stop_requests() -> std::io::Result<mpsc::Receiver<()>> {
    let (asked, requests) = mpsc::channel();
    ASKED
        .set(asked)
        .map_err(|_| std::io::Error::other("the console's signals are already taken"))?;
    let routine: unsafe extern "system" fn(u32) -> BOOL = handler;
    // SAFETY: `handler` is a function of the signature the console calls,
    // it lives as long as the program, and it touches only statics that are
    // safe to use from any thread.
    if unsafe { SetConsoleCtrlHandler(Some(routine), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(requests)
}

/// Says the daemon has shut the gate and written its state, so a handler
/// that is holding the process open for it can let go.
pub fn finished() {
    FINISHED.store(true, Ordering::Relaxed);
}
