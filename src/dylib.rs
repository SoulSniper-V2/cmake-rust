//! Small runtime-library loader used for optional C ABIs.

use std::ffi::{CStr, c_void};

pub struct Library {
    handle: *mut c_void,
}

// SAFETY: the handle is only used to look up process-wide symbols. Loaded
// libraries are intentionally never unloaded, so the resulting function
// pointers remain valid for the life of the process.
unsafe impl Send for Library {}
unsafe impl Sync for Library {}

#[cfg(unix)]
pub fn load(names: &[&CStr]) -> Result<Library, String> {
    let mut handle = std::ptr::null_mut();
    let mut reason = String::new();
    for name in names {
        // SAFETY: each name is a valid NUL-terminated library path.
        handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if !handle.is_null() {
            break;
        }
        // SAFETY: dlerror returns a thread-local message or null.
        let message = unsafe { libc::dlerror() };
        if !message.is_null() && reason.is_empty() {
            // SAFETY: a non-null dlerror result is a C string.
            reason = unsafe { CStr::from_ptr(message) }
                .to_string_lossy()
                .into_owned();
        }
    }
    if handle.is_null() {
        Err(reason)
    } else {
        Ok(Library { handle })
    }
}

#[cfg(unix)]
impl Library {
    /// Look up a NUL-terminated symbol name, returning its raw address.
    ///
    /// # Safety
    /// The caller must transmute the address only to the symbol's actual C
    /// signature.
    pub unsafe fn sym(&self, name: &CStr) -> Option<*mut c_void> {
        // SAFETY: the handle is a loaded library and the name is NUL-terminated.
        let symbol = unsafe { libc::dlsym(self.handle, name.as_ptr()) };
        (!symbol.is_null()).then_some(symbol)
    }
}

#[cfg(windows)]
pub fn load(names: &[&CStr]) -> Result<Library, String> {
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryA;

    let mut reason = String::new();
    for name in names {
        // SAFETY: each name is a valid NUL-terminated library path.
        let handle = unsafe { LoadLibraryA(name.as_ptr().cast()) };
        if !handle.is_null() {
            return Ok(Library {
                handle: handle.cast(),
            });
        }
        if reason.is_empty() {
            let error = std::io::Error::last_os_error();
            reason = crate::fsutil::strerror(&error);
        }
    }
    Err(reason)
}

#[cfg(windows)]
impl Library {
    /// Look up a NUL-terminated symbol name, returning its raw address.
    ///
    /// # Safety
    /// The caller must transmute the address only to the symbol's actual C
    /// signature.
    pub unsafe fn sym(&self, name: &CStr) -> Option<*mut c_void> {
        use windows_sys::Win32::System::LibraryLoader::GetProcAddress;

        // SAFETY: the handle is a loaded module and the name is NUL-terminated.
        let symbol = unsafe { GetProcAddress(self.handle.cast(), name.as_ptr().cast()) };
        symbol.map(|function| function as *mut c_void)
    }
}
