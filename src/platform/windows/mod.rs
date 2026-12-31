//! The Windows backends: the Windows Filtering Platform, Remote Desktop
//! Services' session list, the system's memory status, and for whoever talks
//! to the daemon a named pipe.
//!
//! Everything here calls the Win32 API through `windows-sys`, which is
//! declarations only: no C library is built or linked. Each call sits in a
//! small function that says why it is sound.

pub mod agents;
pub mod console;
pub mod identity;
pub mod idle;
pub mod neighbours;
pub mod pipe;
#[cfg(test)]
pub(crate) mod process;
pub mod secure;
pub mod service;
pub mod sessions;
pub mod tcp;
pub mod wfp;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::PSECURITY_DESCRIPTOR;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::platform::{BackendError, GpuFaultProbe, MemoryProbe, Result};

/// Where the daemon keeps its settings and its state: `desk-gate` under the
/// machine-wide application data directory, which is `C:\ProgramData`
/// unless the machine says otherwise.
pub fn data_dir() -> std::path::PathBuf {
    std::env::var_os("ProgramData")
        .map_or_else(
            || std::path::PathBuf::from(r"C:\ProgramData"),
            std::path::PathBuf::from,
        )
        .join("desk-gate")
}

/// The runtime directory: the state file and the override.
pub fn default_run_dir() -> std::path::PathBuf {
    data_dir().join("run")
}

/// What the daemon says when it runs as a service, where nobody is
/// watching its output.
pub fn log_path() -> std::path::PathBuf {
    data_dir().join("desk-gate.log")
}

/// `text` as the NUL-terminated UTF-16 the `W` functions take.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// What a Win32 error code or an `HRESULT` means, with the number, which is
/// what a search finds.
pub(crate) fn describe(code: u32) -> String {
    // The cast keeps the bits: an HRESULT is the same 32 bits read as signed.
    let text = std::io::Error::from_raw_os_error(code as i32).to_string();
    format!("{text} [0x{code:08x}]")
}

/// A kernel handle this process owns, closed when dropped.
pub(crate) struct Handle(HANDLE);

impl Handle {
    /// Takes ownership of `raw`, or says why there is none: the calls that
    /// make handles return null or `INVALID_HANDLE_VALUE` and set the
    /// thread's last error.
    pub(crate) fn owned(raw: HANDLE) -> std::io::Result<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }

    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came from a call that returned it open, this is
        // its only owner, and nothing uses it after the drop.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

// SAFETY: a kernel handle is an index into the process's handle table, not a
// pointer into this thread's memory. Any thread may use it, and the kernel
// serialises what is done through it.
#[allow(unsafe_code)]
unsafe impl Send for Handle {}
#[allow(unsafe_code)]
unsafe impl Sync for Handle {}

/// A security descriptor the system allocated, freed when dropped.
pub(crate) struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is a block of memory this value owns. Nothing
// writes to it after it is made, and it is freed once, on drop.
#[allow(unsafe_code)]
unsafe impl Send for SecurityDescriptor {}
#[allow(unsafe_code)]
unsafe impl Sync for SecurityDescriptor {}

impl SecurityDescriptor {
    /// The descriptor that `sddl` describes, in the security descriptor
    /// definition language.
    #[allow(unsafe_code)]
    pub(crate) fn parse(sddl: &str) -> std::io::Result<Self> {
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

    pub(crate) fn raw(&self) -> PSECURITY_DESCRIPTOR {
        self.0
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

/// Physical memory from `GlobalMemoryStatusEx`. What it calls available can
/// be handed out without paging anything to disk, which is what
/// `MemAvailable` means on Linux.
pub struct GlobalMemory;

impl GlobalMemory {
    #[allow(unsafe_code)]
    fn status() -> Result<MEMORYSTATUSEX> {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..MEMORYSTATUSEX::default()
        };
        // SAFETY: `status` is a live MEMORYSTATUSEX with its length set, as
        // the function requires, and is only written within that length.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return Err(BackendError::new(format!(
                "can't read the memory status: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(status)
    }
}

impl MemoryProbe for GlobalMemory {
    fn available_mib(&mut self) -> Result<u64> {
        Ok(Self::status()?.ullAvailPhys / (1024 * 1024))
    }

    fn installed_mib(&mut self) -> Result<u64> {
        Ok(Self::status()?.ullTotalPhys / (1024 * 1024))
    }
}

/// No GPU faults are watched for on Windows: the hang this guards against on
/// Linux is the amdgpu driver's, read from the kernel log.
pub struct NoGpuFaults;

impl GpuFaultProbe for NoGpuFaults {
    fn last_fault(&mut self) -> Result<Option<f64>> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings_end_in_a_nul() {
        assert_eq!(wide("ab"), [0x61, 0x62, 0]);
        assert_eq!(wide(""), [0]);
    }

    #[test]
    fn this_machine_has_some_memory_available() {
        let mib = GlobalMemory.available_mib().unwrap();
        assert!(mib > 0, "{mib}");
        // More than a petabyte would be a misread field.
        assert!(mib < 1 << 30, "{mib}");
        let installed = GlobalMemory.installed_mib().unwrap();
        assert!((mib..1 << 30).contains(&installed), "{installed}");
    }
}
