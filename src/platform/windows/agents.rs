//! The agent in each person's session, started by the service.
//!
//! Only a process inside a session can ask when that session last had
//! input, so every session with someone logged in needs an agent of its
//! own, running as that person. The service starts them: it is told of
//! every logon, it can ask Windows for a session's own token (which only
//! the local system account may), and a process started this way needs no
//! window, nothing in anyone's startup list and nothing set up per user.
//! Under User Account Control the token is the person's ordinary one, not
//! their elevated one.
//!
//! An agent that has ended is started again at the daemon's next look, and
//! one whose person logs off ends with the session.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::RemoteDesktop::WTSQueryUserToken;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, PROCESS_INFORMATION,
    STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};

use super::{Handle, sessions, wide};

/// The person's environment as Windows builds it at logon, freed when
/// dropped.
struct Environment(*mut core::ffi::c_void);

impl Drop for Environment {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the block came from CreateEnvironmentBlock, which says to
        // free it with this; this is its only owner.
        unsafe {
            DestroyEnvironmentBlock(self.0);
        }
    }
}

/// The agents the service has started, by session.
pub struct Agents {
    program: PathBuf,
    running: HashMap<u32, Handle>,
    /// Sessions whose agent could not be started, so that it is said once.
    failed: HashSet<u32>,
}

impl Agents {
    /// `program` is desk-gate itself, which is run with `agent`.
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            running: HashMap::new(),
            failed: HashSet::new(),
        }
    }

    /// Starts `desk-gate agent --service` in session `id`, as the person
    /// logged in to it, on the desktop they see, with no window. Started
    /// that way it ends when this daemon goes away, however that happens,
    /// so a daemon that is started again finds no agent of the last one.
    #[allow(unsafe_code)]
    fn start(&self, id: u32) -> std::io::Result<Handle> {
        let mut line = wide(&format!("\"{}\" agent --service", self.program.display()));
        let mut desktop = wide("winsta0\\default");
        let startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop.as_mut_ptr(),
            ..STARTUPINFOW::default()
        };
        let mut made = PROCESS_INFORMATION::default();
        // SAFETY: `token` receives a handle that `Handle` then owns, and
        // `block` memory that `Environment` then owns. The command line and
        // the desktop's name are NUL-terminated and writable, as the
        // function requires, and they, the block and the startup
        // information are alive for the call. No handle is inherited.
        // `made` receives two handles, which `Handle` then owns.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if WTSQueryUserToken(id, &mut token) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let token = Handle::owned(token)?;
            let mut block = std::ptr::null_mut();
            if CreateEnvironmentBlock(&mut block, token.raw(), 0) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let block = Environment(block);
            if CreateProcessAsUserW(
                token.raw(),
                std::ptr::null(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                block.0,
                std::ptr::null(),
                &startup,
                &mut made,
            ) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            let _thread = Handle::owned(made.hThread);
            Handle::owned(made.hProcess)
        }
    }

    /// Whether the process behind `agent` is still there.
    #[allow(unsafe_code)]
    fn alive(agent: &Handle) -> bool {
        // SAFETY: the handle is open and owned by the caller's map; a wait
        // of no time only asks.
        unsafe { WaitForSingleObject(agent.raw(), 0) == WAIT_TIMEOUT }
    }

    /// Sees that every session with someone logged in has an agent, and
    /// forgets the agents of sessions that are gone. `say` hears of each
    /// start, and of a session whose agent can't be started, once.
    pub fn tend(&mut self, say: &dyn Fn(&str)) {
        let Ok(sessions) = sessions::sessions() else {
            // The daemon's own look at the sessions says so, and blocks.
            return;
        };
        let wanted: HashSet<u32> = sessions
            .iter()
            .filter(|session| session.user.is_some())
            .map(|session| session.id)
            .collect();
        self.running
            .retain(|id, agent| wanted.contains(id) && Self::alive(agent));
        self.failed.retain(|id| wanted.contains(id));
        for id in wanted {
            if self.running.contains_key(&id) {
                continue;
            }
            match self.start(id) {
                Ok(agent) => {
                    self.failed.remove(&id);
                    self.running.insert(id, agent);
                    say(&format!("started the agent in session {id}"));
                }
                Err(e) => {
                    if self.failed.insert(id) {
                        say(&format!(
                            "warning: can't start the agent in session {id} ({e}); until it runs, that session counts as in use whenever it is unlocked"
                        ));
                    }
                }
            }
        }
    }

    /// Ends every agent this service started.
    #[allow(unsafe_code)]
    pub fn stop(&mut self) {
        for (_, agent) in self.running.drain() {
            // SAFETY: the handle is open and owned here; ending a process
            // that has already ended fails, which is fine.
            unsafe {
                TerminateProcess(agent.raw(), 0);
            }
        }
    }
}

impl Drop for Agents {
    fn drop(&mut self) {
        self.stop();
    }
}
