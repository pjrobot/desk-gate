// No console window beside the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Answered before anything of the desktop's is touched, so that it works
    // without one.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("desk-gate-tray {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    desk_gate_tray::run();
}
