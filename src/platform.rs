//! Operating-system primitives whose semantics differ between Unix and
//! Windows. Unix entry points intentionally keep the libc behavior used by
//! the original port; Windows entry points follow the corresponding kwsys
//! and cmSystemTools implementations.

use std::fs::Metadata;
use std::io;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

pub const ACCESS_READ: i32 = 4;
pub const ACCESS_WRITE: i32 = 2;
pub const ACCESS_EXECUTE: i32 = 1;

#[cfg(windows)]
pub(crate) fn wide_os(value: &str, nul: bool) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    let os = crate::bytes::encode_os(value);
    let mut wide: Vec<u16> = os.encode_wide().collect();
    if nul {
        wide.push(0);
    }
    wide
}

/// `cmsys::Encoding::ToWindowsExtendedPath` as a NUL-terminated wide string.
#[cfg(windows)]
pub(crate) fn wide_extended_path(value: &str) -> Vec<u16> {
    use windows_sys::Win32::Storage::FileSystem::GetFullPathNameW;

    let input = wide_os(value, true);
    // The +3 is a workaround for a GetFullPathNameW sizing bug, as in kwsys.
    let needed = unsafe {
        GetFullPathNameW(
            input.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } as usize
        + 3;
    let mut full = vec![0u16; needed.max(1)];
    let written = unsafe {
        GetFullPathNameW(
            input.as_ptr(),
            full.len() as u32,
            full.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    } as usize;
    if written == 0 || written >= full.len() {
        return input;
    }
    full.truncate(written);

    fn alpha(unit: u16) -> bool {
        (65..=90).contains(&unit) || (97..=122).contains(&unit)
    }
    fn push_str(out: &mut Vec<u16>, text: &str) {
        out.extend(text.encode_utf16());
    }

    let len = full.len();
    let mut out = Vec::new();
    if len >= 2 && alpha(full[0]) && full[1] == b':' as u16 {
        push_str(&mut out, "\\\\?\\");
        out.extend_from_slice(&full);
    } else if len >= 2 && full[0] == b'\\' as u16 && full[1] == b'\\' as u16 {
        if len >= 4 && full[2] == b'?' as u16 && full[3] == b'\\' as u16 {
            if len >= 8
                && full[4] == b'U' as u16
                && full[5] == b'N' as u16
                && full[6] == b'C' as u16
                && full[7] == b'\\' as u16
            {
                out.extend_from_slice(&full);
            } else if len >= 6 && alpha(full[4]) && full[5] == b':' as u16 {
                out.extend_from_slice(&full);
            } else if len >= 5 {
                push_str(&mut out, "\\\\?\\UNC\\");
                out.extend_from_slice(&full[4..]);
            }
        } else if len >= 4 && full[2] == b'.' as u16 && full[3] == b'\\' as u16 {
            if len >= 6 && alpha(full[4]) && full[5] == b':' as u16 {
                push_str(&mut out, "\\\\?\\");
                out.extend_from_slice(&full[4..]);
            } else if len >= 5 {
                out.extend_from_slice(&full);
            }
        } else if len >= 3 {
            push_str(&mut out, "\\\\?\\UNC\\");
            out.extend_from_slice(&full[2..]);
        }
    }
    if out.is_empty() {
        out = full;
    }
    out.push(0);
    out
}

/// kwsys Windows `Realpath`: `GetFullPathNameW` with the fixed MAX_PATH
/// buffer used upstream. On failure or overflow the input is returned when no
/// error string is requested, exactly as upstream callers observe it.
#[cfg(windows)]
pub(crate) fn full_path_name(path: &str) -> String {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Storage::FileSystem::GetFullPathNameW;

    const MAX_PATH: usize = 260;
    let input = wide_os(path, true);
    let mut buffer = vec![0u16; MAX_PATH];
    // SAFETY: input is NUL-terminated and buffer is valid for MAX_PATH units.
    let written = unsafe {
        GetFullPathNameW(
            input.as_ptr(),
            MAX_PATH as u32,
            buffer.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    } as usize;
    if written == 0 || written >= MAX_PATH {
        return path.to_owned();
    }
    let os = std::ffi::OsString::from_wide(&buffer[..written]);
    crate::bytes::decode_os(&os).replace('\\', "/")
}

/// `cmsys::SystemTools::TestFileAccess`.
pub fn access(path: &str, mode: i32) -> bool {
    if path.is_empty() {
        return false;
    }
    access_impl(path, mode)
}

#[cfg(unix)]
fn access_impl(path: &str, mode: i32) -> bool {
    let bytes = crate::bytes::encode(path);
    let Ok(path) = std::ffi::CString::new(bytes.as_ref()) else {
        return false;
    };
    // SAFETY: path is a valid NUL-terminated string for the access call.
    unsafe { libc::access(path.as_ptr(), mode) == 0 }
}

#[cfg(windows)]
fn access_impl(path: &str, mut mode: i32) -> bool {
    unsafe extern "C" {
        #[link_name = "_waccess"]
        fn waccess(path: *const u16, mode: i32) -> i32;
    }
    // The CRT rejects an execute bit. kwsys maps it to read because every
    // readable non-directory file is executable in Windows' model.
    if mode & ACCESS_EXECUTE != 0 {
        mode &= !ACCESS_EXECUTE;
        mode |= ACCESS_READ;
    }
    let wide = wide_extended_path(path);
    // SAFETY: wide is NUL-terminated and lives for the call.
    unsafe { waccess(wide.as_ptr(), mode) == 0 }
}

/// `cmsys::SystemTools::FileIsExecutable`.
pub fn file_is_executable(path: &str) -> bool {
    #[cfg(unix)]
    {
        !std::path::Path::new(path).is_dir() && access(path, ACCESS_EXECUTE)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
        };
        if path.is_empty() {
            return false;
        }
        // kwsys removes trailing slashes before querying the attributes.
        let trimmed = path.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            return false;
        }
        let wide = wide_extended_path(trimmed);
        // SAFETY: wide is NUL-terminated and lives for the call.
        let attr = unsafe { GetFileAttributesW(wide.as_ptr()) };
        attr != INVALID_FILE_ATTRIBUTES && attr & FILE_ATTRIBUTE_DIRECTORY == 0
    }
}

/// POSIX-style mode bits exposed by existing metadata users.
pub fn metadata_mode(meta: &Metadata) -> u32 {
    #[cfg(unix)]
    {
        meta.mode()
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
        };
        // std::fs::Metadata exposes only the readonly bit stably on Windows.
        // Reconstruct the mode kwsys synthesizes from file attributes. The
        // executable extension bits require the path and are added by
        // get_permissions; metadata-only consumers need the permission bits.
        let readonly = meta.permissions().readonly();
        let mut mode = if readonly { 0o444 } else { 0o666 };
        // std Metadata does not expose attributes stably, but file_type is
        // enough for the kwsys directory/regular distinction.
        if meta.is_dir() {
            mode |= 0o40777;
        } else {
            mode |= 0o100000;
        }
        let _ = (FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY);
        mode
    }
}

/// `cmsys::SystemTools::GetPermissions` for a path.
pub fn get_permissions(path: &str) -> io::Result<u32> {
    #[cfg(unix)]
    {
        Ok(metadata_mode(&std::fs::metadata(path)?))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY, GetFileAttributesW,
            INVALID_FILE_ATTRIBUTES,
        };
        let wide = wide_extended_path(path);
        // SAFETY: wide is NUL-terminated and lives for the call.
        let attr = unsafe { GetFileAttributesW(wide.as_ptr()) };
        if attr == INVALID_FILE_ATTRIBUTES {
            return Err(io::Error::last_os_error());
        }
        let mut mode = if attr & FILE_ATTRIBUTE_READONLY != 0 {
            0o444
        } else {
            0o666
        };
        if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
            mode |= 0o40000 | 0o111;
        } else {
            mode |= 0o100000;
        }
        if let Some(ext) = path
            .rsplit(['/', '\\', '.'])
            .next()
            .and_then(|_| path.rsplit_once('.').map(|(_, ext)| ext))
            && matches!(
                ext.to_ascii_lowercase().as_str(),
                "exe" | "com" | "cmd" | "bat"
            )
        {
            mode |= 0o111;
        }
        Ok(mode)
    }
}

/// Set POSIX-style permission bits. On Windows this is `_wchmod`, whose
/// meaningful bit is the write bit; kwsys passes the full mode through.
pub fn set_permissions(path: &str, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(windows)]
    {
        let wide = wide_extended_path(path);
        // SAFETY: wide is NUL-terminated and lives for the call.
        if unsafe { libc::wchmod(wide.as_ptr(), mode as i32) } == 0 {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cannot change file permissions",
            ))
        }
    }
}

/// `cmSystemTools::SameFile` as used by this port (device + file identity).
pub fn same_file(a: &str, b: &str) -> bool {
    same_file_impl(a, b)
}

#[cfg(unix)]
fn same_file_impl(a: &str, b: &str) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(windows)]
fn same_file_impl(a: &str, b: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ,
        GetFileInformationByHandle, OPEN_EXISTING,
    };

    unsafe fn open(path: &str) -> *mut core::ffi::c_void {
        let wide = wide_os(path, true);
        // SAFETY: wide is NUL-terminated and lives for the call.
        unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        }
    }

    unsafe {
        let one = open(a);
        let two = open(b);
        if one == INVALID_HANDLE_VALUE || two == INVALID_HANDLE_VALUE {
            if one != INVALID_HANDLE_VALUE {
                CloseHandle(one);
            }
            if two != INVALID_HANDLE_VALUE {
                CloseHandle(two);
            }
            return false;
        }
        let mut ia: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let mut ib: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let result = GetFileInformationByHandle(one, &mut ia) != 0
            && GetFileInformationByHandle(two, &mut ib) != 0
            && ia.dwVolumeSerialNumber == ib.dwVolumeSerialNumber
            && ia.nFileIndexHigh == ib.nFileIndexHigh
            && ia.nFileIndexLow == ib.nFileIndexLow;
        CloseHandle(one);
        CloseHandle(two);
        result
    }
}

#[cfg(windows)]
fn system_time_parts(time: std::time::SystemTime) -> (i64, i64) {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => (duration.as_secs() as i64, duration.subsec_nanos().into()),
        Err(error) => {
            let duration = error.duration();
            let secs = -(duration.as_secs() as i64);
            let nanos = duration.subsec_nanos() as i64;
            if nanos == 0 {
                (secs, 0)
            } else {
                (secs - 1, 1_000_000_000 - nanos)
            }
        }
    }
}

/// `(seconds, nanoseconds)` of the last modification time.
pub fn mtime(meta: &Metadata) -> (i64, i64) {
    #[cfg(unix)]
    {
        (meta.mtime(), meta.mtime_nsec())
    }
    #[cfg(windows)]
    {
        meta.modified().map_or((0, 0), system_time_parts)
    }
}

/// `(seconds, nanoseconds)` of the last access time.
pub fn atime(meta: &Metadata) -> (i64, i64) {
    #[cfg(unix)]
    {
        (meta.atime(), meta.atime_nsec())
    }
    #[cfg(windows)]
    {
        meta.accessed().map_or((0, 0), system_time_parts)
    }
}

/// Set both file times to the current time (`utimensat`/`cmSystemTools::Touch`).
pub fn touch_now(path: &str) -> io::Result<()> {
    #[cfg(unix)]
    {
        let bytes = crate::bytes::encode(path);
        let path = std::ffi::CString::new(bytes.as_ref())?;
        // A null times argument asks the kernel to set both timestamps to now.
        let status = unsafe { libc::utimensat(libc::AT_FDCWD, path.as_ptr(), std::ptr::null(), 0) };
        if status == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES, OPEN_EXISTING,
            SetFileTime,
        };
        use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

        let wide = wide_extended_path(path);
        // SAFETY: wide is NUL-terminated and lives for the call.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_WRITE_ATTRIBUTES,
                windows_sys::Win32::Storage::FileSystem::FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut now = unsafe { std::mem::zeroed() };
        unsafe { GetSystemTimeAsFileTime(&mut now) };
        // SAFETY: handle is open and now points to a valid FILETIME.
        let ok = unsafe { SetFileTime(handle, std::ptr::null(), std::ptr::null(), &now) } != 0;
        let error = io::Error::last_os_error();
        unsafe { CloseHandle(handle) };
        if ok { Ok(()) } else { Err(error) }
    }
}

/// Set access and modification times with second precision (`utime`).
pub fn set_file_times(path: &str, actime: i64, modtime: i64) -> io::Result<()> {
    #[cfg(unix)]
    {
        let bytes = crate::bytes::encode(path);
        let path = std::ffi::CString::new(bytes.as_ref())?;
        let time = libc::utimbuf { actime, modtime };
        // cmFileTimes stores Unix timestamps with second precision using utime.
        let status = unsafe { libc::utime(path.as_ptr(), &time) };
        if status == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        let wide = wide_extended_path(path);
        let mut time = libc::utimbuf { actime, modtime };
        // SAFETY: wide and time are valid for the duration of the CRT call.
        if unsafe { libc::wutime(wide.as_ptr(), &mut time) } == 0 {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::Other,
                "cannot set file times",
            ))
        }
    }
}

/// `cmsys::SystemTools::CreateSymlink`.
pub fn create_symlink(original: &str, link: &str) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(original, link)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            CreateSymbolicLinkW, SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE,
            SYMBOLIC_LINK_FLAG_DIRECTORY,
        };
        let mut flags = 0;
        if std::fs::metadata(original).is_ok_and(|meta| meta.is_dir()) {
            flags |= SYMBOLIC_LINK_FLAG_DIRECTORY;
        }
        // libuv (used by cmSystemTools) passes the target string through
        // unchanged, preserving relative symlink targets. Only the link
        // location receives the extended-path conversion needed by Windows.
        let original_wide = wide_os(original, true);
        let link_wide = wide_extended_path(link);
        // SAFETY: both strings are NUL-terminated and live for the calls.
        let mut ok = unsafe {
            CreateSymbolicLinkW(
                link_wide.as_ptr(),
                original_wide.as_ptr(),
                flags | SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE,
            ) != 0
        };
        if !ok && io::Error::last_os_error().raw_os_error() == Some(87) {
            // ERROR_INVALID_PARAMETER: older Windows versions do not know
            // SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE.
            ok = unsafe { CreateSymbolicLinkW(link_wide.as_ptr(), original_wide.as_ptr(), flags) }
                != 0;
        }
        if ok {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// Home directory of the current user following upstream Windows order
/// (`USERPROFILE`, then `HOME`). On POSIX `HOME` is the portable input used
/// by the tilde expansion call sites.
pub fn current_home() -> Option<String> {
    #[cfg(windows)]
    {
        std::env::var("USERPROFILE")
            .ok()
            .filter(|value| !value.is_empty())
            .or_else(|| std::env::var("HOME").ok())
    }
    #[cfg(unix)]
    {
        std::env::var("HOME").ok()
    }
}

/// POSIX `getpwnam(user)->pw_dir`. Windows has no per-user account database
/// lookup in upstream's tilde expansion, so named-user expansion is absent.
pub fn home_of_user(user: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let _ = user;
        None
    }
    #[cfg(unix)]
    {
        let user = std::ffi::CString::new(user).ok()?;
        // SAFETY: getpwnam with a valid C string; fields read immediately.
        let pw = unsafe { libc::getpwnam(user.as_ptr()) };
        if pw.is_null() {
            return None;
        }
        // SAFETY: pw is non-null.
        let dir = unsafe { (*pw).pw_dir };
        if dir.is_null() {
            return None;
        }
        // SAFETY: non-null C string.
        Some(
            unsafe { std::ffi::CStr::from_ptr(dir) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}
