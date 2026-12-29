//! Starting a program with an administrator's rights, after Windows has asked
//! the person (User Account Control). For the tray app, which has none.

use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_CANCELLED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

use super::{Handle, wide};

/// What came of asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevated {
    /// The person said no, or closed the prompt.
    Dismissed,
    /// It ran, and ended with this status.
    Ended(u32),
}

/// Runs `program` with `args` as an administrator, out of sight, and waits
/// for it to end.
#[allow(unsafe_code)]
pub fn run(program: &Path, args: &[String]) -> std::io::Result<Elevated> {
    let verb = wide("runas");
    let file = wide(&program.to_string_lossy());
    let parameters = wide(&command_line(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    // SAFETY: `info` is a live structure of the size it says, and the three
    // strings it points to end in a NUL and outlive the call.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let error = std::io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            Ok(Elevated::Dismissed)
        } else {
            Err(error)
        };
    }
    let process = Handle::owned(info.hProcess)?;
    let mut code = 0;
    // SAFETY: the process handle is open and owned by `process`; `code` is a
    // live u32.
    unsafe {
        if WaitForSingleObject(process.raw(), INFINITE) != WAIT_OBJECT_0
            || GetExitCodeProcess(process.raw(), &mut code) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(Elevated::Ended(code))
}

/// `args` as one string that a Windows program splits back into the same
/// words.
fn command_line(args: &[String]) -> String {
    args.iter()
        .map(|arg| quoted(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Backslashes count as themselves except before a quote, where each is
/// doubled; a quote is escaped with one more.
fn quoted(arg: &str) -> String {
    let mut text = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                text.extend(std::iter::repeat_n('\\', backslashes + 1));
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
        text.push(c);
    }
    text.extend(std::iter::repeat_n('\\', backslashes));
    text.push('"');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_argument_stays_one_word_whatever_is_in_it() {
        assert_eq!(quoted("192.0.2.10"), r#""192.0.2.10""#);
        assert_eq!(quoted(r"PC\build user"), r#""PC\build user""#);
        assert_eq!(quoted(r#"a" b"#), r#""a\" b""#);
        assert_eq!(quoted(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(quoted(r"ends\"), r#""ends\\""#);
        assert_eq!(command_line(&["set".into(), "x".into()]), r#""set" "x""#);
    }
}
