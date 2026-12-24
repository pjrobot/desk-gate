use std::process::ExitCode;

#[cfg(any(target_os = "linux", windows))]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    desk_gate::cli::main(&args)
}

// The decision, the daemon's logic and the formats build everywhere; the
// program needs a backend for the operating system.
#[cfg(not(any(target_os = "linux", windows)))]
fn main() -> ExitCode {
    eprintln!("desk-gate: this operating system is not supported yet");
    ExitCode::FAILURE
}
