//! The daemon's named pipe, which stands where the Unix socket does on
//! Linux: lines of JSON in both directions, and who the peer is taken from
//! the pipe itself.
//!
//! Anyone logged in to the machine may connect and read and write (the
//! socket's mode 0666), but only the daemon can make the pipe: it is created
//! refusing to be a second instance of an existing name, and its access list
//! withholds the right to add instances from everyone else. Clients on other
//! machines are refused.
//!
//! The pipe is opened for overlapped I/O, so that a read or a write can be
//! given up after a time: a peer that says nothing does not hold a thread
//! for ever.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    PSECURITY_DESCRIPTOR, RevertToSelf, SECURITY_ATTRIBUTES, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, ImpersonateNamedPipeClient, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, INFINITE, OpenThreadToken, WaitForSingleObject,
};

use super::{Handle, identity, wide};

/// Connections the pipe serves at once, over all users. Windows turns away
/// the next one as busy, and the client waits and tries again.
const INSTANCES: u32 = 64;

/// Who may do what with the pipe, in the security descriptor language:
/// everything for the system, for administrators and for whoever made it
/// (the daemon, whichever account it runs as); for any other logged-in user,
/// reading and writing but not `FILE_CREATE_PIPE_INSTANCE`, which would let
/// them answer in the daemon's place. `0x12019b` is generic read and write
/// without that one bit.
const ACCESS: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x12019b;;;AU)";

/// How long a client waits for a free instance before giving up.
const BUSY_WAIT: Duration = Duration::from_secs(10);

/// A security descriptor the system allocated, freed when dropped.
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is a block of memory this value owns. Nothing
// writes to it after it is made, and it is freed once, on drop.
#[allow(unsafe_code)]
unsafe impl Send for SecurityDescriptor {}
#[allow(unsafe_code)]
unsafe impl Sync for SecurityDescriptor {}

impl SecurityDescriptor {
    #[allow(unsafe_code)]
    fn parse(sddl: &str) -> std::io::Result<Self> {
        let sddl = wide(sddl);
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated and alive for the call;
        // `descriptor` receives memory this value then owns.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if made == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the pointer came from the conversion above, which says to
        // free it with LocalFree; this is its only owner.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// An event for one overlapped operation at a time.
#[allow(unsafe_code)]
fn event() -> std::io::Result<Handle> {
    // SAFETY: no attributes and no name; manual reset, not signalled.
    Handle::owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })
}

fn last_error() -> u32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
}

fn milliseconds(timeout: Option<Duration>) -> u32 {
    match timeout {
        // INFINITE is the largest value: stay under it.
        Some(timeout) => timeout.as_millis().min(u128::from(INFINITE - 1)) as u32,
        None => INFINITE,
    }
}

/// Waits for the overlapped operation `started` on `handle` and returns how
/// many bytes it moved. Past `timeout` the operation is cancelled, and the
/// wait is then for the cancellation, so that when this returns the system
/// no longer uses the buffer or the OVERLAPPED the operation was given.
#[allow(unsafe_code)]
fn finish(
    handle: &Handle,
    overlapped: &mut OVERLAPPED,
    started: bool,
    timeout: Option<Duration>,
) -> std::io::Result<usize> {
    if !started {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error().map(|code| code as u32) != Some(ERROR_IO_PENDING) {
            // It never began: the system holds nothing of ours.
            return Err(error);
        }
    }
    let mut moved = 0;
    // SAFETY: `handle` is open and `overlapped` is the structure the
    // operation was started with, alive for all of this. The event in it is
    // signalled when the operation ends. Every path out of here has either
    // seen the operation end or cancelled it and waited for that to end.
    unsafe {
        let mut timed_out = false;
        if WaitForSingleObject(overlapped.hEvent, milliseconds(timeout)) != WAIT_OBJECT_0 {
            timed_out = true;
            CancelIoEx(handle.raw(), overlapped);
        }
        if GetOverlappedResult(handle.raw(), overlapped, &mut moved, 1) == 0 {
            return Err(if timed_out {
                std::io::ErrorKind::TimedOut.into()
            } else {
                std::io::Error::last_os_error()
            });
        }
    }
    // An operation that finished in the instant it was being cancelled did
    // its work: report that, not the timeout.
    Ok(moved as usize)
}

/// One end of a connection over the pipe.
pub struct PipeStream {
    handle: Handle,
    // One operation in each direction at a time; each has its own event.
    reading: Mutex<Handle>,
    writing: Mutex<Handle>,
    timeout: Mutex<Option<Duration>>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl PipeStream {
    fn new(handle: Handle) -> std::io::Result<Self> {
        Ok(Self {
            handle,
            reading: Mutex::new(event()?),
            writing: Mutex::new(event()?),
            timeout: Mutex::new(None),
        })
    }

    /// Connects to the pipe called `name` (`\\.\pipe\...`) as a client. The
    /// server is allowed to learn who this is and nothing more: it cannot
    /// act as this user.
    #[allow(unsafe_code)]
    pub fn connect(name: &str) -> std::io::Result<Self> {
        let name = wide(name);
        let started = Instant::now();
        loop {
            // SAFETY: `name` is NUL-terminated and alive for the call; no
            // security attributes and no template are given.
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    std::ptr::null_mut(),
                )
            };
            match Handle::owned(handle) {
                Ok(handle) => return Self::new(handle),
                Err(e)
                    if e.raw_os_error().map(|code| code as u32) == Some(ERROR_PIPE_BUSY)
                        && started.elapsed() < BUSY_WAIT =>
                {
                    // Every instance is taken: wait for one, then try again.
                    // SAFETY: `name` as above.
                    unsafe {
                        WaitNamedPipeW(name.as_ptr(), 1000);
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// How long a read or a write may take before it fails with `TimedOut`.
    pub fn set_timeout(&self, timeout: Option<Duration>) {
        *locked(&self.timeout) = timeout;
    }

    /// Who is at the other end, as the system knows them, for the server's
    /// end only. Windows answers once something has been read from the
    /// client, so this is asked after the first request has arrived and
    /// before it is acted on.
    #[allow(unsafe_code)]
    pub fn peer(&self) -> std::io::Result<u32> {
        // SAFETY: the handle is the server's end of a connected pipe. While
        // impersonating, this thread only opens its own token; it goes back
        // to being the daemon before anything else happens, and if it can't,
        // the error ends the connection's thread, which is the only thing
        // that was impersonating.
        let token = unsafe {
            if ImpersonateNamedPipeClient(self.handle.raw()) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut token: HANDLE = std::ptr::null_mut();
            let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token);
            let open_error = std::io::Error::last_os_error();
            if RevertToSelf() == 0 {
                return Err(std::io::Error::last_os_error());
            }
            if opened == 0 {
                return Err(open_error);
            }
            Handle::owned(token)?
        };
        identity::of_impersonation_token(&token)
    }

    #[allow(unsafe_code)]
    fn read_some(&self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let event = locked(&self.reading);
        let timeout = *locked(&self.timeout);
        let mut overlapped = OVERLAPPED {
            hEvent: event.raw(),
            ..OVERLAPPED::default()
        };
        let length = buffer.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buffer` is writable for `length` bytes, and it and
        // `overlapped` outlive the operation: `finish` returns only when it
        // has ended.
        let started = unsafe {
            ReadFile(
                self.handle.raw(),
                buffer.as_mut_ptr(),
                length,
                std::ptr::null_mut(),
                &mut overlapped,
            ) != 0
        };
        match finish(&self.handle, &mut overlapped, started, timeout) {
            // The other end closed: the end of the stream, as a socket has it.
            Err(e)
                if matches!(
                    e.raw_os_error().map(|code| code as u32),
                    Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA)
                ) =>
            {
                Ok(0)
            }
            other => other,
        }
    }

    #[allow(unsafe_code)]
    fn write_some(&self, buffer: &[u8]) -> std::io::Result<usize> {
        let event = locked(&self.writing);
        let timeout = *locked(&self.timeout);
        let mut overlapped = OVERLAPPED {
            hEvent: event.raw(),
            ..OVERLAPPED::default()
        };
        let length = buffer.len().min(u32::MAX as usize) as u32;
        // SAFETY: `buffer` is readable for `length` bytes, and it and
        // `overlapped` outlive the operation: `finish` returns only when it
        // has ended.
        let started = unsafe {
            WriteFile(
                self.handle.raw(),
                buffer.as_ptr(),
                length,
                std::ptr::null_mut(),
                &mut overlapped,
            ) != 0
        };
        finish(&self.handle, &mut overlapped, started, timeout)
    }
}

impl Read for PipeStream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.read_some(buffer)
    }
}

impl Read for &PipeStream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.read_some(buffer)
    }
}

impl Write for &PipeStream {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.write_some(buffer)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        // A write to a pipe is with the reader as soon as it returns.
        Ok(())
    }
}

/// The daemon's end: the pipe's name, held, and connections accepted on it.
pub struct PipeListener {
    name: Vec<u16>,
    access: SecurityDescriptor,
    /// The instance the next client will connect to. There is always one,
    /// so the name never goes away while the daemon lives.
    waiting: Mutex<Option<Handle>>,
    connecting: Handle,
}

impl PipeListener {
    /// Creates the pipe called `name`. Fails if there is one already: a
    /// daemon is running, or something else has taken the name.
    pub fn bind(name: &str) -> std::io::Result<Self> {
        let listener = Self {
            name: wide(name),
            access: SecurityDescriptor::parse(ACCESS)?,
            waiting: Mutex::new(None),
            connecting: event()?,
        };
        let first = listener.instance(true)?;
        *locked(&listener.waiting) = Some(first);
        Ok(listener)
    }

    #[allow(unsafe_code)]
    fn instance(&self, first: bool) -> std::io::Result<Handle> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.access.0,
            bInheritHandle: 0,
        };
        let only = if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        // SAFETY: the name is NUL-terminated, and it, the attributes and
        // the descriptor they point at are alive for the call.
        Handle::owned(unsafe {
            CreateNamedPipeW(
                self.name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | only,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                INSTANCES,
                4096,
                4096,
                0,
                &attributes,
            )
        })
    }

    /// Waits for the next client.
    #[allow(unsafe_code)]
    pub fn accept(&self) -> std::io::Result<PipeStream> {
        let instance = match locked(&self.waiting).take() {
            Some(instance) => instance,
            None => self.instance(false)?,
        };
        let mut overlapped = OVERLAPPED {
            hEvent: self.connecting.raw(),
            ..OVERLAPPED::default()
        };
        // SAFETY: `instance` is an unconnected server end opened for
        // overlapped I/O, and `overlapped` outlives the operation: `finish`
        // returns only when it has ended.
        let started = unsafe { ConnectNamedPipe(instance.raw(), &mut overlapped) != 0 };
        // A client that connected before this call is reported as an error
        // that means "already connected".
        let connected = !started && last_error() == ERROR_PIPE_CONNECTED;
        let result = if connected {
            Ok(())
        } else {
            finish(&instance, &mut overlapped, started, None).map(|_| ())
        };
        // The next instance exists before this one is handed over, whether
        // or not this one connected.
        let next = self.instance(false);
        if let Ok(next) = next {
            *locked(&self.waiting) = Some(next);
        }
        result?;
        PipeStream::new(instance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn name() -> String {
        format!(
            r"\\.\pipe\desk-gate-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }

    #[test]
    fn a_line_goes_each_way_and_the_peer_is_who_the_system_says() {
        let name = name();
        let listener = PipeListener::bind(&name).unwrap();
        let server = std::thread::spawn(move || {
            let stream = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let peer = stream.peer().unwrap();
            (&stream).write_all(b"pong\n").unwrap();
            (line, peer)
        });
        let client = PipeStream::connect(&name).unwrap();
        // The request says nothing of who sent it, and could not: the
        // answer to "who" comes from the pipe.
        (&client).write_all(b"ping\n").unwrap();
        let mut answer = String::new();
        BufReader::new(&client).read_line(&mut answer).unwrap();
        let (line, peer) = server.join().unwrap();
        assert_eq!(line, "ping\n");
        assert_eq!(answer, "pong\n");
        // The client is this very process.
        assert_eq!(peer, identity::own().unwrap());
    }

    #[test]
    fn a_name_that_is_taken_cannot_be_bound_again() {
        let name = name();
        let _first = PipeListener::bind(&name).unwrap();
        assert!(PipeListener::bind(&name).is_err());
    }

    #[test]
    fn no_pipe_is_not_found_and_a_closed_peer_is_the_end_of_the_stream() {
        let name = name();
        let error = PipeStream::connect(&name).err().unwrap();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");

        let listener = PipeListener::bind(&name).unwrap();
        let client = PipeStream::connect(&name).unwrap();
        let served = listener.accept().unwrap();
        drop(client);
        let mut buffer = [0; 8];
        assert_eq!((&served).read(&mut buffer).unwrap(), 0);
    }

    #[test]
    fn a_peer_that_says_nothing_times_out_and_one_that_then_speaks_is_heard() {
        let name = name();
        let listener = PipeListener::bind(&name).unwrap();
        let client = PipeStream::connect(&name).unwrap();
        let served = listener.accept().unwrap();
        served.set_timeout(Some(Duration::from_millis(200)));
        let mut buffer = [0; 8];
        let error = (&served).read(&mut buffer).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut, "{error}");
        // The cancelled read took nothing with it.
        (&client).write_all(b"late").unwrap();
        assert_eq!((&served).read(&mut buffer).unwrap(), 4);
        assert_eq!(&buffer[..4], b"late");
    }

    #[test]
    fn several_clients_are_served_one_after_another_and_at_once() {
        let name = name();
        let listener = PipeListener::bind(&name).unwrap();
        let first = PipeStream::connect(&name).unwrap();
        let first_served = listener.accept().unwrap();
        let second = PipeStream::connect(&name).unwrap();
        let second_served = listener.accept().unwrap();
        (&second).write_all(b"2").unwrap();
        (&first).write_all(b"1").unwrap();
        let mut buffer = [0; 1];
        (&first_served).read_exact(&mut buffer).unwrap();
        assert_eq!(&buffer, b"1");
        (&second_served).read_exact(&mut buffer).unwrap();
        assert_eq!(&buffer, b"2");
    }
}
