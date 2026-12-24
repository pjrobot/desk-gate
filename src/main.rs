use std::process::ExitCode;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    desk_gate::cli::main(&args)
}

// The decision, the daemon's logic and the formats build everywhere; the
// program needs a backend for the operating system, and Linux's is the only
// one so far.
#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    eprintln!("desk-gate: this operating system is not supported yet");
    ExitCode::FAILURE
}
