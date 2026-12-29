//! Starting another process in the ways the tests need and the standard
//! library has no way to ask for: without an administrator's rights, or in
//! a process group of its own so that it can be sent Ctrl-Break.
//!
//! Tests only. The daemon starts no process this way.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::{GENERIC_WRITE, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::{
    CreateRestrictedToken, CreateWellKnownSid, DISABLE_MAX_PRIVILEGE, SECURITY_ATTRIBUTES,
    SID_AND_ATTRIBUTES, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
    WinBuiltinAdministratorsSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, CreateProcessW,
    GetExitCodeProcess, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess,
    WaitForSingleObject,
};

use super::{Handle, identity, wide};

/// Whose rights the new process gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum As {
    /// This process's own.
    Itself,
    /// This user's, with the Administrators group turned into one that can
    /// only deny, and every privilege that can be given up given up: what
    /// Windows calls a restricted token. The pipe and the access lists see
    /// an ordinary user.
    OrdinaryUser,
}

/// A process this test started. Killed when dropped, if it is still there.
pub(crate) struct Child {
    process: Handle,
    pub(crate) id: u32,
    /// Where its standard output and error went.
    pub(crate) output: PathBuf,
}

impl Child {
    /// Waits for it to end, and gives its exit status; `None` if it has not
    /// ended within `limit`.
    #[allow(unsafe_code)]
    pub(crate) fn wait(&self, limit: Duration) -> std::io::Result<Option<u32>> {
        let mut code = 0;
        // SAFETY: the process handle is open and owned by `self`; `code` is
        // a live u32.
        unsafe {
            match WaitForSingleObject(self.process.raw(), limit.as_millis() as u32) {
                WAIT_OBJECT_0 => {}
                WAIT_TIMEOUT => return Ok(None),
                _ => return Err(std::io::Error::last_os_error()),
            }
            if GetExitCodeProcess(self.process.raw(), &mut code) == 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(Some(code))
    }

    /// Ends it at once, with no chance to tidy up.
    #[allow(unsafe_code)]
    pub(crate) fn kill(&self) {
        // SAFETY: the process handle is open and owned by `self`. Ending a
        // process that has already ended fails, which is fine.
        unsafe {
            TerminateProcess(self.process.raw(), 1);
        }
    }

    /// Sends it Ctrl-Break, which reaches it only if it was started in a
    /// group of its own and shares this process's console.
    #[allow(unsafe_code)]
    pub(crate) fn send_break(&self) -> std::io::Result<()> {
        // SAFETY: no pointers; the group's id is the child's process id.
        if unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, self.id) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// What it has written so far.
    pub(crate) fn said(&self) -> String {
        String::from_utf8_lossy(&std::fs::read(&self.output).unwrap_or_default()).into_owned()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.kill();
        let _ = self.wait(Duration::from_secs(10));
        let _ = std::fs::remove_file(&self.output);
    }
}

/// This process's token without the Administrators group or its privileges.
#[allow(unsafe_code)]
fn ordinary_token() -> std::io::Result<Handle> {
    let own = identity::process_token_for(
        TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
    )?;
    // Bytes enough for any SID, aligned for one.
    let mut administrators = [0u64; 9];
    let mut size = std::mem::size_of_val(&administrators) as u32;
    let mut restricted: HANDLE = std::ptr::null_mut();
    // SAFETY: `administrators` is writable for `size` bytes and large enough
    // for any SID; the one-element array that points at it is alive for the
    // call; `restricted` receives a handle that `Handle` then owns.
    unsafe {
        if CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            std::ptr::null_mut(),
            administrators.as_mut_ptr().cast(),
            &mut size,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let disable = [SID_AND_ATTRIBUTES {
            Sid: administrators.as_mut_ptr().cast(),
            Attributes: 0,
        }];
        if CreateRestrictedToken(
            own.raw(),
            DISABLE_MAX_PRIVILEGE,
            1,
            disable.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            &mut restricted,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Handle::owned(restricted)
    }
}

/// This process's environment with `extra` added or replaced, as the block
/// `CreateProcess` takes: `NAME=value` strings, each ending in a NUL, sorted
/// by name without regard to case, and one more NUL after the last.
fn environment(extra: &[(&str, &str)]) -> Vec<u16> {
    let mut variables: Vec<(String, String)> = std::env::vars_os()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .filter(|(name, _)| !extra.iter().any(|(new, _)| new.eq_ignore_ascii_case(name)))
        .collect();
    variables.extend(
        extra
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string())),
    );
    variables.sort_by_key(|(name, _)| name.to_uppercase());
    let mut block = Vec::new();
    for (name, value) in variables {
        block.extend(format!("{name}={value}").encode_utf16());
        block.push(0);
    }
    block.push(0);
    block
}

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A file the child writes its output to, opened so that the child
/// inherits the handle.
#[allow(unsafe_code)]
fn output_file() -> std::io::Result<(Handle, PathBuf)> {
    let path = std::env::temp_dir().join(format!(
        "desk-gate-child-{}-{}.txt",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let name = wide(&path.to_string_lossy());
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    // SAFETY: `name` is NUL-terminated, and it and the attributes are alive
    // for the call; no template file.
    let handle = Handle::owned(unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &attributes,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    })?;
    Ok((handle, path))
}

/// Starts `program` with `arguments`, which must need no quoting, and
/// `extra` in its environment. Its output goes to a file. With `own_group`
/// it is the head of a new process group, so that
/// [`send_break`](Child::send_break) reaches it and nothing else.
#[allow(unsafe_code)]
pub(crate) fn spawn(
    program: &Path,
    arguments: &[&str],
    extra: &[(&str, &str)],
    who: As,
    own_group: bool,
) -> std::io::Result<Child> {
    assert!(
        arguments
            .iter()
            .all(|argument| !argument.contains([' ', '\t', '"'])),
        "{arguments:?} would need quoting"
    );
    let mut line = format!("\"{}\"", program.display());
    for argument in arguments {
        line.push(' ');
        line.push_str(argument);
    }
    let mut line = wide(&line);
    let block = environment(extra);
    let (output, output_path) = output_file()?;
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESTDHANDLES,
        hStdInput: std::ptr::null_mut(),
        hStdOutput: output.raw(),
        hStdError: output.raw(),
        ..STARTUPINFOW::default()
    };
    let flags = CREATE_UNICODE_ENVIRONMENT
        | if own_group {
            CREATE_NEW_PROCESS_GROUP
        } else {
            0
        };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: the command line is NUL-terminated and writable, as the
    // function requires; the environment block ends in two NULs; the
    // startup information and the handles in it are alive for the call;
    // `made` receives two handles, which `Handle` then owns. Handles are
    // inherited so that the child gets the output file.
    let started = unsafe {
        match who {
            As::Itself => CreateProcessW(
                std::ptr::null(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                flags,
                block.as_ptr().cast(),
                std::ptr::null(),
                &startup,
                &mut made,
            ),
            As::OrdinaryUser => {
                let token = ordinary_token()?;
                CreateProcessAsUserW(
                    token.raw(),
                    std::ptr::null(),
                    line.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                    flags,
                    block.as_ptr().cast(),
                    std::ptr::null(),
                    &startup,
                    &mut made,
                )
            }
        }
    };
    if started == 0 {
        let error = std::io::Error::last_os_error();
        let _ = std::fs::remove_file(&output_path);
        return Err(error);
    }
    let _thread = Handle::owned(made.hThread);
    Ok(Child {
        process: Handle::owned(made.hProcess)?,
        id: made.dwProcessId,
        output: output_path,
    })
}

/// Runs one ignored test of this test program in a process without an
/// administrator's rights, shows what it printed, and gives its exit
/// status: 0 when the test passed.
pub(crate) fn run_test_as_an_ordinary_user(
    test: &str,
    extra: &[(&str, &str)],
) -> std::io::Result<u32> {
    let child = spawn(
        &std::env::current_exe()?,
        &["--ignored", "--exact", test, "--nocapture"],
        extra,
        As::OrdinaryUser,
        false,
    )?;
    let code = child.wait(Duration::from_secs(120))?;
    eprintln!(
        "NOTE as an ordinary user, {test} ended with {code:?} and said:\n{}",
        child.said()
    );
    code.ok_or_else(|| std::io::Error::other("the child did not end"))
}

/// The `desk-gate` program built alongside this test program. Cargo builds
/// it for the tests in `tests/`, before any test runs. How far above the test
/// program it is depends on cargo: two levels up to 1.100, more from 1.101.
pub(crate) fn program() -> std::io::Result<PathBuf> {
    let tests = std::env::current_exe()?;
    tests
        .ancestors()
        .skip(1)
        .map(|above| above.join("desk-gate.exe"))
        .find(|program| program.is_file())
        .ok_or_else(|| std::io::Error::other("desk-gate.exe is not above the tests"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_block_is_sorted_and_ends_in_two_nuls() {
        let block = environment(&[("ZZ_DESK_GATE", "1"), ("aa_desk_gate", "2")]);
        let text = String::from_utf16_lossy(&block);
        assert!(text.ends_with("\0\0"));
        let names: Vec<String> = text
            .split('\0')
            .filter(|variable| !variable.is_empty())
            .map(|variable| {
                // A name may start with `=` (the per-drive directories).
                let end = variable[1..].find('=').map_or(variable.len(), |at| at + 1);
                variable[..end].to_uppercase()
            })
            .collect();
        assert!(names.is_sorted(), "{names:?}");
        assert!(text.contains("ZZ_DESK_GATE=1\0"));
        assert!(text.contains("aa_desk_gate=2\0"));
    }

    /// Not a test of its own: what the next one runs.
    #[test]
    #[ignore = "run by a_child_started_as_an_ordinary_user_is_one"]
    fn child_says_whether_it_is_elevated() {
        if std::env::var_os("DESK_GATE_TEST_CHILD").is_none() {
            return;
        }
        println!("child elevated: {:?}", identity::elevated());
        assert!(!identity::elevated().unwrap());
        // It is still the same account.
        let who = identity::own_who().unwrap();
        assert_eq!(who.uid(), who.number);
        assert_ne!(who.number, identity::ADMINISTRATOR);
    }

    #[test]
    fn a_child_started_as_an_ordinary_user_is_one() {
        if !identity::elevated().unwrap() {
            // Not elevated, there is nothing to give up, and the other
            // tests that need this say that they were skipped.
            return;
        }
        let code = run_test_as_an_ordinary_user(
            "platform::windows::process::tests::child_says_whether_it_is_elevated",
            &[("DESK_GATE_TEST_CHILD", "1")],
        )
        .unwrap();
        assert_eq!(code, 0);
    }
}
