//! The daemon as a Windows service: registering it with the service control
//! manager, starting and stopping it, and the service's own side, which
//! tells the manager how far it has got and hears from it when to stop and
//! when a session changes.
//!
//! The service runs as the local system account. Adding filters needs the
//! Administrators group or one of the system's own network services (the
//! filtering platform's default access list names nobody else), and handing
//! a process to a user's session needs the system account itself. What it
//! does not need is given up: the service is registered with the short list
//! of privileges in [`PRIVILEGES`], and Windows starts it with only those.
//!
//! This is the calls themselves over `windows-sys`, not the
//! `windows-service` crate: there are a dozen of them, the crate would be
//! the daemon's first dependency that is not needed on Linux too, and it
//! is written against the standard library's Windows-only types, which the
//! rest of this backend avoids so that it can be type-checked on Linux.

use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_CALL_NOT_IMPLEMENTED, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_EXISTS, ERROR_SERVICE_MARKED_FOR_DELETE, ERROR_SERVICE_NOT_ACTIVE,
    ERROR_SERVICE_SPECIFIC_ERROR, NO_ERROR,
};
use windows_sys::Win32::Storage::FileSystem::DELETE;
use windows_sys::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
    CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx,
    RegisterServiceCtrlHandlerExW, SC_ACTION, SC_ACTION_RESTART, SC_HANDLE, SC_MANAGER_CONNECT,
    SC_MANAGER_CREATE_SERVICE, SC_STATUS_PROCESS_INFO, SERVICE_ACCEPT_SESSIONCHANGE,
    SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START,
    SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS,
    SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SESSIONCHANGE, SERVICE_CONTROL_SHUTDOWN,
    SERVICE_CONTROL_STOP, SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONS_FLAG,
    SERVICE_FAILURE_ACTIONSW, SERVICE_QUERY_STATUS, SERVICE_REQUIRED_PRIVILEGES_INFOW,
    SERVICE_RUNNING, SERVICE_START, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_PROCESS,
    SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW,
    SERVICE_WIN32_OWN_PROCESS, SetServiceStatus, StartServiceCtrlDispatcherW, StartServiceW,
};
use windows_sys::core::PWSTR;

use super::wide;

/// The service's name, which is also what other services would depend on.
pub const NAME: &str = "desk-gate";

const DESCRIPTION: &str = "Keeps automated clients off this machine's GPU services while someone is using the desktop. While it is stopped, the clients are blocked.";

/// The service must not start before the Base Filtering Engine, which holds
/// the filters.
const DEPENDS_ON: &str = "BFE";

/// The privileges the service keeps; Windows removes every other one from
/// its process. Walking past directories it may not list, taking a pipe
/// client's identity, and starting the agent in a user's session, which
/// takes the last three.
pub const PRIVILEGES: [&str; 5] = [
    "SeChangeNotifyPrivilege",
    "SeImpersonatePrivilege",
    "SeTcbPrivilege",
    "SeAssignPrimaryTokenPrivilege",
    "SeIncreaseQuotaPrivilege",
];

/// How long after a failure Windows starts the service again: twice soon,
/// and from then on every half minute. Meanwhile the clients are blocked.
const RESTART_AFTER_MS: [u32; 3] = [5_000, 5_000, 30_000];

/// A day without a failure and the count starts again.
const FAILURES_FORGOTTEN_AFTER_S: u32 = 86_400;

/// A handle to the service control manager or to a service.
struct Sc(SC_HANDLE);

impl Drop for Sc {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came open from the manager, this is its only
        // owner, and nothing uses it after the drop.
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}

fn code_of(error: &std::io::Error) -> u32 {
    error.raw_os_error().unwrap_or(0) as u32
}

#[allow(unsafe_code)]
fn manager(access: u32) -> std::io::Result<Sc> {
    // SAFETY: null names mean this machine and its active database.
    let handle = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), access) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Sc(handle))
}

/// The service, opened for `access`; `None` when it is not registered.
#[allow(unsafe_code)]
fn open(access: u32) -> std::io::Result<Option<Sc>> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    let name = wide(NAME);
    // SAFETY: the manager's handle is open and `name` is NUL-terminated and
    // alive for the call.
    let handle = unsafe { OpenServiceW(manager.0, name.as_ptr(), access) };
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        return if code_of(&error) == ERROR_SERVICE_DOES_NOT_EXIST {
            Ok(None)
        } else {
            Err(error)
        };
    }
    Ok(Some(Sc(handle)))
}

fn not_installed() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "the desk-gate service is not installed (desk-gate service install)",
    )
}

/// The command the manager runs: the program, quoted, so that a space in
/// its path cannot make Windows run something else, and what tells it that
/// it is the service.
pub fn command_line(program: &Path) -> String {
    format!("\"{}\" service run", program.display())
}

/// `strings` as one NUL-separated list ending in two NULs.
fn multi(strings: &[&str]) -> Vec<u16> {
    let mut list: Vec<u16> = strings
        .iter()
        .flat_map(|string| string.encode_utf16().chain(std::iter::once(0)))
        .collect();
    list.push(0);
    list
}

/// Sets what `CreateService` has no argument for: the description, being
/// started again after a failure, and the privileges kept.
#[allow(unsafe_code)]
fn configure(service: &Sc) -> std::io::Result<()> {
    let mut description = wide(DESCRIPTION);
    let described = SERVICE_DESCRIPTIONW {
        lpDescription: description.as_mut_ptr(),
    };
    let mut actions = RESTART_AFTER_MS.map(|delay| SC_ACTION {
        Type: SC_ACTION_RESTART,
        Delay: delay,
    });
    let recovery = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: FAILURES_FORGOTTEN_AFTER_S,
        lpRebootMsg: std::ptr::null_mut(),
        lpCommand: std::ptr::null_mut(),
        cActions: actions.len() as u32,
        lpsaActions: actions.as_mut_ptr(),
    };
    // A stop with an error counts as a failure too, not only a crash.
    let on_any_failure = SERVICE_FAILURE_ACTIONS_FLAG {
        fFailureActionsOnNonCrashFailures: 1,
    };
    let mut privileges = multi(&PRIVILEGES);
    let kept = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: privileges.as_mut_ptr(),
    };
    let settings: [(u32, *const core::ffi::c_void); 4] = [
        (SERVICE_CONFIG_DESCRIPTION, (&raw const described).cast()),
        (SERVICE_CONFIG_FAILURE_ACTIONS, (&raw const recovery).cast()),
        (
            SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
            (&raw const on_any_failure).cast(),
        ),
        (
            SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
            (&raw const kept).cast(),
        ),
    ];
    for (level, setting) in settings {
        // SAFETY: the service's handle is open with the right to change its
        // configuration; `setting` points at the structure `level` names,
        // and it and the strings and the array it points at are alive for
        // the call.
        if unsafe { ChangeServiceConfig2W(service.0, level, setting) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Registers the service, to run `program` as the local system account at
/// every start of the machine, or brings an existing registration up to
/// date. It is not started. True when it was not registered before.
#[allow(unsafe_code)]
pub fn install(program: &Path) -> std::io::Result<bool> {
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let name = wide(NAME);
    let command = wide(&command_line(program));
    let depends_on = multi(&[DEPENDS_ON]);
    // SAFETY: the manager's handle is open; every string is NUL-terminated
    // (the dependencies doubly) and alive for the call; null for the group,
    // the tag, the account and the password means none, none, the local
    // system account and no password.
    let created = unsafe {
        CreateServiceW(
            manager.0,
            name.as_ptr(),
            name.as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            command.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            depends_on.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if !created.is_null() {
        let service = Sc(created);
        configure(&service)?;
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if code_of(&error) != ERROR_SERVICE_EXISTS {
        return Err(error);
    }
    let service = open(SERVICE_CHANGE_CONFIG | SERVICE_START)?.ok_or(error)?;
    // SAFETY: as for CreateServiceW above, on the open service; the display
    // name is the service's name again.
    let changed = unsafe {
        ChangeServiceConfigW(
            service.0,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            command.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            depends_on.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            name.as_ptr(),
        )
    };
    if changed == 0 {
        return Err(std::io::Error::last_os_error());
    }
    configure(&service)?;
    Ok(false)
}

/// What the manager says of the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    /// `SERVICE_RUNNING` and the like.
    pub state: u32,
    /// Its process, or 0 when it has none.
    pub process: u32,
    /// What it stopped with: 0 for a stop that was asked for.
    pub exit: u32,
}

impl Report {
    pub fn running(&self) -> bool {
        self.state == SERVICE_RUNNING
    }

    pub fn stopped(&self) -> bool {
        self.state == SERVICE_STOPPED
    }

    /// The state in words.
    pub fn words(&self) -> &'static str {
        match self.state {
            SERVICE_STOPPED => "stopped",
            SERVICE_START_PENDING => "starting",
            SERVICE_STOP_PENDING => "stopping",
            SERVICE_RUNNING => "running",
            _ => "in a state desk-gate does not use",
        }
    }
}

#[allow(unsafe_code)]
fn query(service: &Sc) -> std::io::Result<Report> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0;
    // SAFETY: the handle is open with the right to query; `status` is a
    // live SERVICE_STATUS_PROCESS, which is what this level writes, and the
    // size given is its size.
    let asked = unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&raw mut status).cast(),
            std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    };
    if asked == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Report {
        state: status.dwCurrentState,
        process: status.dwProcessId,
        exit: if status.dwWin32ExitCode == ERROR_SERVICE_SPECIFIC_ERROR {
            status.dwServiceSpecificExitCode
        } else {
            status.dwWin32ExitCode
        },
    })
}

/// The service's state; `None` when it is not registered.
pub fn report() -> std::io::Result<Option<Report>> {
    match open(SERVICE_QUERY_STATUS)? {
        Some(service) => query(&service).map(Some),
        None => Ok(None),
    }
}

/// Waits until the service is `wanted`, looking every so often.
fn wait_for(
    service: &Sc,
    limit: Duration,
    mut wanted: impl FnMut(&Report) -> Option<std::io::Result<()>>,
) -> std::io::Result<()> {
    let since = Instant::now();
    loop {
        let report = query(service)?;
        if let Some(outcome) = wanted(&report) {
            return outcome;
        }
        if since.elapsed() > limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!(
                    "the service is still {} after {}s",
                    report.words(),
                    limit.as_secs()
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Starts the service and waits until it says it is running, which it does
/// only once the gate is in place. A service that is running already is
/// left as it is.
#[allow(unsafe_code)]
pub fn start(limit: Duration) -> std::io::Result<()> {
    let service = open(SERVICE_START | SERVICE_QUERY_STATUS)?.ok_or_else(not_installed)?;
    // SAFETY: the handle is open with the right to start; no arguments.
    if unsafe { StartServiceW(service.0, 0, std::ptr::null()) } == 0 {
        let error = std::io::Error::last_os_error();
        if code_of(&error) != ERROR_SERVICE_ALREADY_RUNNING {
            return Err(error);
        }
    }
    wait_for(&service, limit, |report| {
        if report.running() {
            Some(Ok(()))
        } else if report.stopped() {
            Some(Err(std::io::Error::other(format!(
                "the service stopped as it started (exit code {})",
                report.exit
            ))))
        } else {
            None
        }
    })
}

/// Asks the service to stop and waits until it has. False when it was not
/// running.
#[allow(unsafe_code)]
fn stop_open(service: &Sc, limit: Duration) -> std::io::Result<bool> {
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the handle is open with the right to stop; `status` is a live
    // SERVICE_STATUS for the answer.
    if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } == 0 {
        let error = std::io::Error::last_os_error();
        if code_of(&error) == ERROR_SERVICE_NOT_ACTIVE {
            return Ok(false);
        }
        // Anything else may be a service that is on its way already: the
        // wait below finds out.
        if query(service)?.stopped() {
            return Ok(false);
        }
    }
    wait_for(service, limit, |report| report.stopped().then_some(Ok(())))?;
    Ok(true)
}

/// Stops the service and waits until it has stopped. False when it was not
/// running.
pub fn stop(limit: Duration) -> std::io::Result<bool> {
    let service = open(SERVICE_STOP | SERVICE_QUERY_STATUS)?.ok_or_else(not_installed)?;
    stop_open(&service, limit)
}

/// Stops the service if it is running and removes its registration. False
/// when there was none.
#[allow(unsafe_code)]
pub fn uninstall(limit: Duration) -> std::io::Result<bool> {
    let Some(service) = open(SERVICE_STOP | SERVICE_QUERY_STATUS | DELETE)? else {
        return Ok(false);
    };
    stop_open(&service, limit)?;
    // SAFETY: the handle is open with the right to delete.
    if unsafe { DeleteService(service.0) } == 0 {
        let error = std::io::Error::last_os_error();
        if code_of(&error) != ERROR_SERVICE_MARKED_FOR_DELETE {
            return Err(error);
        }
    }
    Ok(true)
}

/// What the manager tells the running service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Stop, or the machine is shutting down.
    Stop,
    /// A session changed: a logon or a logoff, a lock or an unlock, the
    /// console or a remote desktop connecting or disconnecting. The number
    /// is Windows's for which (`WTS_SESSION_LOCK` and the like).
    Session(u32),
}

type Body = Box<dyn FnOnce(&Status, mpsc::Receiver<Event>) -> u32 + Send>;

/// What the service's main function runs, put here by [`run`].
static BODY: Mutex<Option<(Body, mpsc::Receiver<Event>)>> = Mutex::new(None);
/// Where the control handler sends what it hears. `Sender` is `Sync`, so
/// the handler takes no lock, as Windows asks of it.
static EVENTS: OnceLock<mpsc::Sender<Event>> = OnceLock::new();
/// The handle the service reports its state through; 0 before there is one.
static REPORTS: AtomicUsize = AtomicUsize::new(0);
static CHECKPOINT: AtomicU32 = AtomicU32::new(0);

/// How long the manager is told a start or a stop may take.
const PENDING_MS: u32 = 30_000;

/// The running service's line to the manager.
pub struct Status(());

impl Status {
    #[allow(unsafe_code)]
    fn set(state: u32, exit: u32) {
        let pending = state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING;
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            // Nothing is accepted until the daemon is up: a stop that
            // arrived mid-start would find nothing to stop.
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
            } else {
                0
            },
            dwWin32ExitCode: if exit == 0 {
                NO_ERROR
            } else {
                ERROR_SERVICE_SPECIFIC_ERROR
            },
            dwServiceSpecificExitCode: exit,
            dwCheckPoint: if pending {
                CHECKPOINT.fetch_add(1, Ordering::Relaxed) + 1
            } else {
                0
            },
            dwWaitHint: if pending { PENDING_MS } else { 0 },
        };
        let handle = REPORTS.load(Ordering::Relaxed);
        if handle == 0 {
            return;
        }
        // SAFETY: the handle is the one RegisterServiceCtrlHandlerExW gave
        // this process, which stays valid until the service has stopped and
        // is never closed; `status` is alive for the call.
        unsafe {
            SetServiceStatus(handle as *mut core::ffi::c_void, &status);
        }
    }

    /// Still starting: the manager is not to give up yet.
    pub fn starting(&self) {
        Self::set(SERVICE_START_PENDING, 0);
    }

    /// Up. The manager now says the service is running, starts whatever
    /// depends on it, and sends it stops and session changes.
    pub fn running(&self) {
        Self::set(SERVICE_RUNNING, 0);
    }
}

extern "system" fn handler(
    control: u32,
    event: u32,
    _data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    let tell = |event| {
        if let Some(events) = EVENTS.get() {
            let _ = events.send(event);
        }
    };
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            Status::set(SERVICE_STOP_PENDING, 0);
            tell(Event::Stop);
            NO_ERROR
        }
        SERVICE_CONTROL_SESSIONCHANGE => {
            tell(Event::Session(event));
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

#[allow(unsafe_code)]
extern "system" fn service_main(_count: u32, _arguments: *mut PWSTR) {
    let name = wide(NAME);
    let routine: unsafe extern "system" fn(
        u32,
        u32,
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
    ) -> u32 = handler;
    // SAFETY: `name` is NUL-terminated and alive for the call; `handler`
    // has the signature the manager calls, lives as long as the program,
    // and uses only statics that are safe from any thread; no context.
    let handle =
        unsafe { RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(routine), std::ptr::null()) };
    if handle.is_null() {
        return;
    }
    REPORTS.store(handle as usize, Ordering::Relaxed);
    let status = Status(());
    status.starting();
    let body = BODY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    let exit = match body {
        Some((body, events)) => body(&status, events),
        None => 1,
    };
    Status::set(SERVICE_STOPPED, exit);
}

/// Runs `body` as the service, and returns when the service has stopped.
/// Only the service control manager can start a program this way: run from
/// a prompt it fails with `ERROR_FAILED_SERVICE_CONTROLLER_CONNECT`.
///
/// `body` is the daemon. It gets the line to the manager, to say when it is
/// up, and what the manager sends; what it returns is the service's exit
/// code, where anything but 0 is a failure, after which Windows starts the
/// service again.
#[allow(unsafe_code)]
pub fn run(
    body: impl FnOnce(&Status, mpsc::Receiver<Event>) -> u32 + Send + 'static,
) -> std::io::Result<()> {
    let (events, received) = mpsc::channel();
    EVENTS
        .set(events)
        .map_err(|_| std::io::Error::other("the service is already running in this process"))?;
    *BODY.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
        Some((Box::new(body), received));
    let mut name = wide(NAME);
    let main: unsafe extern "system" fn(u32, *mut PWSTR) = service_main;
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: std::ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    // SAFETY: the table ends with the null entry the dispatcher looks for,
    // and it and the name it points at are alive until the call returns,
    // which is when the service has stopped.
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_quoted_in_the_services_command() {
        assert_eq!(
            command_line(Path::new(r"C:\Program Files\desk-gate\desk-gate.exe")),
            r#""C:\Program Files\desk-gate\desk-gate.exe" service run"#
        );
    }

    #[test]
    fn a_list_of_strings_ends_in_two_nuls() {
        assert_eq!(multi(&["ab", "c"]), [0x61, 0x62, 0, 0x63, 0, 0]);
        assert_eq!(multi(&["BFE"]), [0x42, 0x46, 0x45, 0, 0]);
    }
}
