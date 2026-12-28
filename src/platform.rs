//! Operating-system primitives whose semantics differ between Unix and
//! Windows. Unix entry points intentionally keep the libc behavior used by
//! the original port; Windows entry points follow the corresponding kwsys
//! and cmSystemTools implementations.

use std::fs::Metadata;
use std::io;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;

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

/// A canonical executable path in CMake's external form. Windows real paths
/// are forward-slash DOS paths without the `\\?\` prefix; Unix paths are
/// unchanged path strings.
pub fn executable_path_string(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        get_real_path(&text, crate::cache::convert_to_unix_slashes)
    }
    #[cfg(not(windows))]
    {
        text.into_owned()
    }
}

/// `cmsys::SystemTools::GetShortPath`: resolve an existing Windows path to
/// its 8.3 form when the volume provides one. Other platforms return input.
pub fn short_path(path: &str) -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
        let unquoted = if path.len() > 1 && path.starts_with('"') && path.ends_with('"') {
            &path[1..path.len() - 1]
        } else {
            path
        };
        let wide = wide_os(unquoted, true);
        // SAFETY: null output queries the required buffer length.
        let needed = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) } as usize;
        if needed != 0 {
            let mut buffer = vec![0u16; needed];
            // SAFETY: buffer is writable for `needed` UTF-16 code units and
            // wide is a valid NUL-terminated input string.
            let written =
                unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), needed as u32) }
                    as usize;
            if written != 0 && written < buffer.len() {
                buffer.truncate(written);
                return crate::bytes::decode_os(std::ffi::OsString::from_wide(&buffer).as_os_str());
            }
        }
        unquoted.to_owned()
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

/// `cmSystemTools::GetSystemName` for the host platform.
pub fn system_name() -> &'static str {
    if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "Darwin"
    } else {
        "Linux"
    }
}

/// `cmSystemTools::GetWindowsVersion` formatted as `major.minor.build`.
#[cfg(windows)]
pub fn windows_version_string() -> String {
    use windows_sys::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOEXW};
    let mut info: OSVERSIONINFOEXW = unsafe { std::mem::zeroed() };
    info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOEXW>() as u32;
    // SAFETY: `info` is a valid version-info structure whose size field is set.
    unsafe { GetVersionExW((&raw mut info).cast()) };
    format!(
        "{}.{}.{}",
        info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
    )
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
            let unc = len >= 8
                && full[4] == b'U' as u16
                && full[5] == b'N' as u16
                && full[6] == b'C' as u16
                && full[7] == b'\\' as u16;
            if unc || (len >= 6 && alpha(full[4]) && full[5] == b':' as u16) {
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

/// `cmsys::SystemTools::FileExists`: `access(R_OK)` on POSIX; on Windows the
/// path's attributes can be read.
pub fn file_exists(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    #[cfg(unix)]
    {
        access(path, ACCESS_READ)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
        };
        let wide = wide_extended_path(path);
        // SAFETY: wide is NUL-terminated and lives for the call.
        unsafe { GetFileAttributesW(wide.as_ptr()) != INVALID_FILE_ATTRIBUTES }
    }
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
            Err(io::Error::other("cannot set file times"))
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

/// What upstream prints for `strerror(errno)` after a failed call.
///
/// On Unix this is the C library text Rust already reports. On Windows the
/// MSVC C runtime maps the Win32 error to `errno` (`_dosmaperr`) and prints
/// the UCRT `strerror` text, which differs from the Win32 message.
pub fn errno_text(error: &io::Error) -> String {
    #[cfg(windows)]
    if let Some(code) = error.raw_os_error() {
        return crt_strerror(dosmaperr(code as u32)).to_owned();
    }
    let text = error.to_string();
    match error.raw_os_error() {
        Some(code) => text
            .strip_suffix(&format!(" (os error {code})"))
            .unwrap_or(&text)
            .to_owned(),
        None => text,
    }
}

/// An error carrying the given C `errno` value. On Windows the error holds a
/// Win32 code that the C runtime maps back to that `errno`.
pub fn errno_error(errno: i32) -> io::Error {
    #[cfg(windows)]
    {
        let code: i32 = match errno {
            libc::ENOENT => 2,      // ERROR_FILE_NOT_FOUND
            libc::EACCES => 5,      // ERROR_ACCESS_DENIED
            libc::EEXIST => 183,    // ERROR_ALREADY_EXISTS
            libc::ENOTEMPTY => 145, // ERROR_DIR_NOT_EMPTY
            libc::EXDEV => 17,      // ERROR_NOT_SAME_DEVICE
            libc::ENOSPC => 112,    // ERROR_DISK_FULL
            _ => 87,                // ERROR_INVALID_PARAMETER -> EINVAL
        };
        io::Error::from_raw_os_error(code)
    }
    #[cfg(not(windows))]
    io::Error::from_raw_os_error(errno)
}

/// `cmsys::Status::GetString()`: for a Windows status, `FormatMessageW`
/// text exactly as returned (including its trailing CRLF); otherwise
/// [`errno_text`].
#[cfg_attr(not(windows), allow(dead_code))]
pub fn status_text(error: &io::Error) -> String {
    #[cfg(windows)]
    if let Some(code) = error.raw_os_error() {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
        };
        let mut buffer = [0u16; 1024];
        // SAFETY: the buffer is valid for its length; no inserts are used.
        let length = unsafe {
            FormatMessageW(
                FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
                std::ptr::null(),
                code as u32,
                0,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                std::ptr::null(),
            )
        };
        if length > 0 {
            return String::from_utf16_lossy(&buffer[..length as usize]);
        }
    }
    errno_text(error)
}

/// The UCRT `_dosmaperr` table: Win32 error code to `errno`.
#[cfg(windows)]
fn dosmaperr(code: u32) -> i32 {
    const EINVAL: i32 = 22;
    const ENOENT: i32 = 2;
    const EACCES: i32 = 13;
    const ENOMEM: i32 = 12;
    const EBADF: i32 = 9;
    const EAGAIN: i32 = 11;
    const ECHILD: i32 = 10;
    const ENOEXEC: i32 = 8;
    const EEXIST: i32 = 17;
    match code {
        1 => EINVAL,
        2 | 3 => ENOENT,
        4 => 24, // EMFILE
        5 => EACCES,
        6 => EBADF,
        7..=9 => ENOMEM,
        10 => 7, // E2BIG
        11 => ENOEXEC,
        12 | 13 => EINVAL,
        15 => ENOENT,
        16 => EACCES,
        17 => 18, // EXDEV
        18 => ENOENT,
        19..=36 => EACCES,
        53 => ENOENT,
        65 => EACCES,
        67 => ENOENT,
        80 => EEXIST,
        82 | 83 => EACCES,
        87 => EINVAL,
        89 => EAGAIN,
        108 => EACCES,
        109 => 32, // EPIPE
        112 => 28, // ENOSPC
        114 => EBADF,
        128 | 129 => ECHILD,
        130 => EBADF,
        131 => EINVAL,
        132 => EACCES,
        145 => 41, // ENOTEMPTY
        158 => EACCES,
        161 => ENOENT,
        164 => EAGAIN,
        167 => EACCES,
        183 => EEXIST,
        188..=202 => ENOEXEC,
        206 => ENOENT,
        215 => EAGAIN,
        1816 => ENOMEM,
        _ => EINVAL,
    }
}

/// The UCRT `strerror` messages.
#[cfg(windows)]
fn crt_strerror(errno: i32) -> &'static str {
    const MESSAGES: [&str; 43] = [
        "No error",
        "Operation not permitted",
        "No such file or directory",
        "No such process",
        "Interrupted function call",
        "Input/output error",
        "No such device or address",
        "Arg list too long",
        "Exec format error",
        "Bad file descriptor",
        "No child processes",
        "Resource temporarily unavailable",
        "Not enough space",
        "Permission denied",
        "Bad address",
        "Unknown error",
        "Resource device",
        "File exists",
        "Improper link",
        "No such device",
        "Not a directory",
        "Is a directory",
        "Invalid argument",
        "Too many open files in system",
        "Too many open files",
        "Inappropriate I/O control operation",
        "Unknown error",
        "File too large",
        "No space left on device",
        "Invalid seek",
        "Read-only file system",
        "Too many links",
        "Broken pipe",
        "Domain error",
        "Result too large",
        "Unknown error",
        "Resource deadlock avoided",
        "Unknown error",
        "Filename too long",
        "No locks available",
        "Function not implemented",
        "Directory not empty",
        "Illegal byte sequence",
    ];
    usize::try_from(errno)
        .ok()
        .and_then(|index| MESSAGES.get(index))
        .copied()
        .unwrap_or("Unknown error")
}

/// Why [`rename_file`] did not rename.
pub enum RenameFailure {
    /// `Replace::No` and the destination exists.
    NoReplace,
    /// Any other failure, with `cmsys::Status::GetString()` text.
    Failure(String),
}

/// `cmSystemTools::RenameFile(oldname, newname, replace, &err)`.
pub fn rename_file(old: &str, new: &str, replace: bool) -> Result<(), RenameFailure> {
    #[cfg(windows)]
    {
        windows_rename_file(old, new, replace)
    }
    #[cfg(not(windows))]
    {
        // On UNIX the OS creates `newname` atomically; with Replace::No
        // upstream only links (it leaves `oldname` in place).
        let result = if replace {
            std::fs::rename(old, new)
        } else {
            std::fs::hard_link(old, new)
        };
        result.map_err(|error| {
            if !replace && error.raw_os_error() == Some(libc::EEXIST) {
                RenameFailure::NoReplace
            } else {
                RenameFailure::Failure(errno_text(&error))
            }
        })
    }
}

/// `cmSystemTools::WindowsFileRetry` and its registry configuration
/// (`InitWindowsFileRetry`): HKCU then HKLM `Software\Kitware\CMake\Config`.
#[cfg(windows)]
#[derive(Clone, Copy)]
struct WindowsFileRetry {
    count: u32,
    delay: u32,
}

#[cfg(windows)]
fn init_windows_file_retry(values: [&str; 2], defaults: [u32; 2]) -> (bool, WindowsFileRetry) {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, REG_DWORD, RegCloseKey,
        RegOpenKeyExW, RegQueryValueExW,
    };
    let mut data = [0u32; 2];
    let subkey = wide_os("Software\\Kitware\\CMake\\Config", true);
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: valid NUL-terminated names and out pointers.
        if unsafe { RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) } != 0 {
            continue;
        }
        for (slot, name) in data.iter_mut().zip(values) {
            if *slot != 0 {
                continue;
            }
            let name = wide_os(name, true);
            let mut value: u32 = 0;
            let mut kind: u32 = 0;
            let mut size: u32 = 4;
            // SAFETY: the value buffer is 4 bytes, as `size` says.
            let status = unsafe {
                RegQueryValueExW(
                    key,
                    name.as_ptr(),
                    std::ptr::null(),
                    &mut kind,
                    (&mut value as *mut u32).cast(),
                    &mut size,
                )
            };
            if status == 0 && kind == REG_DWORD && size == 4 {
                *slot = value;
            }
        }
        // SAFETY: `key` was opened above.
        unsafe { RegCloseKey(key) };
    }
    (
        data[0] != 0 || data[1] != 0,
        WindowsFileRetry {
            count: if data[0] != 0 { data[0] } else { defaults[0] },
            delay: if data[1] != 0 { data[1] } else { defaults[1] },
        },
    )
}

#[cfg(windows)]
fn windows_file_retry() -> WindowsFileRetry {
    static RETRY: std::sync::OnceLock<WindowsFileRetry> = std::sync::OnceLock::new();
    *RETRY.get_or_init(|| {
        init_windows_file_retry(["FilesystemRetryCount", "FilesystemRetryDelay"], [5, 500]).1
    })
}

#[cfg(windows)]
fn windows_directory_retry() -> WindowsFileRetry {
    static RETRY: std::sync::OnceLock<WindowsFileRetry> = std::sync::OnceLock::new();
    *RETRY.get_or_init(|| {
        let (explicit, directory) = init_windows_file_retry(
            [
                "FilesystemDirectoryRetryCount",
                "FilesystemDirectoryRetryDelay",
            ],
            [120, 500],
        );
        if explicit {
            return directory;
        }
        let (file_explicit, file) =
            init_windows_file_retry(["FilesystemRetryCount", "FilesystemRetryDelay"], [5, 500]);
        if file_explicit { file } else { directory }
    })
}

#[cfg(windows)]
fn windows_rename_file(old: &str, new: &str, replace: bool) -> Result<(), RenameFailure> {
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SHARING_VIOLATION, GetLastError, NO_ERROR,
        SetLastError,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_READONLY,
        GetFileAttributesW, INVALID_FILE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING, MoveFileExW,
        SetFileAttributesW,
    };
    let old_wide = wide_extended_path(old);
    let new_wide = wide_extended_path(new);
    // SAFETY (all calls below): NUL-terminated wide paths.
    let mut retry = {
        let attrs = unsafe { GetFileAttributesW(old_wide.as_ptr()) };
        if attrs != INVALID_FILE_ATTRIBUTES && attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
            windows_directory_retry()
        } else {
            windows_file_retry()
        }
    };
    // SaveRestoreFileAttributes: block Microsoft Search indexing of the
    // source while it moves, and restore the attributes afterwards.
    let original = unsafe { GetFileAttributesW(old_wide.as_ptr()) };
    let saved = original != INVALID_FILE_ATTRIBUTES
        && original & FILE_ATTRIBUTE_NOT_CONTENT_INDEXED == 0
        && unsafe {
            SetFileAttributesW(
                old_wide.as_ptr(),
                original | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
            )
        } != 0;
    let move_file = || {
        unsafe { SetLastError(0) };
        let flags = if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
        unsafe { MoveFileExW(old_wide.as_ptr(), new_wide.as_ptr(), flags) != 0 }
    };
    let mut move_last_error = 0u32;
    let mut early: Option<Result<(), RenameFailure>> = None;
    loop {
        if move_file() {
            break;
        }
        retry.count -= 1;
        if retry.count == 0 {
            break;
        }
        move_last_error = unsafe { GetLastError() };
        if move_last_error == NO_ERROR {
            break;
        }
        if move_last_error != ERROR_ACCESS_DENIED && move_last_error != ERROR_SHARING_VIOLATION {
            early = Some(if !replace && move_last_error == ERROR_ALREADY_EXISTS {
                Err(RenameFailure::NoReplace)
            } else {
                Err(RenameFailure::Failure(status_text(
                    &io::Error::from_raw_os_error(move_last_error as i32),
                )))
            });
            break;
        }
        let attrs = unsafe { GetFileAttributesW(new_wide.as_ptr()) };
        if attrs != INVALID_FILE_ATTRIBUTES
            && attrs & FILE_ATTRIBUTE_READONLY != 0
            && attrs & FILE_ATTRIBUTE_DIRECTORY == 0
        {
            unsafe { SetFileAttributesW(new_wide.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY) };
        } else {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(retry.delay)));
        }
    }
    let succeeded = early.is_none() && retry.count > 0;
    if saved {
        let path = if succeeded { &new_wide } else { &old_wide };
        unsafe { SetFileAttributesW(path.as_ptr(), original) };
    }
    if let Some(result) = early {
        return result;
    }
    if succeeded {
        unsafe { SetLastError(0) };
        return Ok(());
    }
    unsafe { SetLastError(move_last_error) };
    let last = unsafe { GetLastError() };
    if !replace && last == ERROR_ALREADY_EXISTS {
        return Err(RenameFailure::NoReplace);
    }
    Err(RenameFailure::Failure(status_text(
        &io::Error::from_raw_os_error(last as i32),
    )))
}

/// libuv `uv_fs_realpath` on Windows (`fs__realpath`): the final path of the
/// opened file or directory, without the `\\?\` (or `\\?\UNC\`) prefix.
#[cfg(windows)]
fn uv_fs_realpath(path: &str) -> io::Result<String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_BACKUP_SEMANTICS, GetFinalPathNameByHandleW,
        OPEN_EXISTING, VOLUME_NAME_DOS,
    };
    let wide = wide_os(path, true);
    // SAFETY: NUL-terminated path; the handle is closed below.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let result = (|| {
        // SAFETY: valid handle; a null buffer queries the length.
        let length =
            unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, VOLUME_NAME_DOS) };
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0u16; length as usize + 1];
        // SAFETY: the buffer holds `length` characters plus a NUL.
        let written = unsafe {
            GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), length, VOLUME_NAME_DOS)
        };
        if written == 0 {
            return Err(io::Error::from_raw_os_error(6)); // ERROR_INVALID_HANDLE
        }
        let mut text: Vec<u16> = buffer[..written as usize].to_vec();
        let unc: Vec<u16> = "\\\\?\\UNC\\".encode_utf16().collect();
        let long: Vec<u16> = "\\\\?\\".encode_utf16().collect();
        if text.starts_with(&unc) {
            text.drain(..6);
            text[0] = u16::from(b'\\');
        } else if text.starts_with(&long) {
            text.drain(..4);
        } else {
            return Err(io::Error::from_raw_os_error(6));
        }
        Ok(crate::bytes::decode_os(&std::ffi::OsString::from_wide(
            &text,
        )))
    })();
    // SAFETY: the handle was opened above.
    unsafe { CloseHandle(handle) };
    result
}

/// `cmSystemTools::GetRealPathResolvingWindowsSubst` (no error message):
/// the libuv real path in forward slashes, or the input unchanged when it
/// cannot be resolved, with an upper-case drive letter.
#[cfg(windows)]
fn get_real_path_resolving_windows_subst(path: &str, unix_slashes: fn(&str) -> String) -> String {
    let mut resolved = match uv_fs_realpath(path) {
        Ok(real) => unix_slashes(&real),
        Err(_) => path.to_owned(),
    };
    if resolved.len() > 1 && resolved.as_bytes()[1] == b':' {
        resolved.replace_range(..1, &resolved[..1].to_ascii_uppercase());
    }
    resolved
}

/// `cmSystemTools::GetRealPath` on Windows: the libuv real path, restoring a
/// `subst` drive prefix the input used.
#[cfg(windows)]
pub fn get_real_path(path: &str, unix_slashes: fn(&str) -> String) -> String {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static SUBST: Mutex<Option<HashMap<u8, String>>> = Mutex::new(None);
    let mut resolved = get_real_path_resolving_windows_subst(path, unix_slashes);
    let (rb, pb) = (resolved.as_bytes(), path.as_bytes());
    if rb.len() >= 2
        && rb[1] == b':'
        && pb.len() >= 2
        && pb[1] == b':'
        && !rb[0].eq_ignore_ascii_case(&pb[0])
    {
        let drive = pb[0].to_ascii_uppercase();
        let maybe_subst = format!("{}:/", drive as char);
        let resolved_subst = {
            let mut map = SUBST.lock().unwrap_or_else(|poison| poison.into_inner());
            map.get_or_insert_with(HashMap::new)
                .entry(drive)
                .or_insert_with(|| {
                    get_real_path_resolving_windows_subst(&maybe_subst, unix_slashes)
                })
                .clone()
        };
        let ns = resolved_subst.len();
        let np = resolved.len();
        if ns > 0 {
            if ns == np && resolved == resolved_subst {
                resolved = maybe_subst;
            } else if ns < np
                && resolved.as_bytes()[ns] == b'/'
                && resolved.starts_with(&resolved_subst)
            {
                resolved.replace_range(..=ns, &maybe_subst);
            }
        }
    }
    resolved
}

/// `cmsys::SystemTools::KeyWOW64`.
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum KeyWow64 {
    Default,
    Wow32,
    Wow64,
}

/// `SystemToolsParseRegistryKey`: the root (HKEY_CURRENT_USER unless a known
/// root name is exactly the text before the first backslash), the subkey up
/// to `;`, and the value name after it.
#[cfg(windows)]
fn parse_registry_key(
    key: &str,
) -> Option<(windows_sys::Win32::System::Registry::HKEY, Vec<u16>, String)> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS,
    };
    let start = key.find('\\')?;
    let valuename_pos = key.find(';');
    let valuename = valuename_pos.map_or_else(String::new, |pos| key[pos + 1..].to_owned());
    // key.substr(start + 1, valuenamepos - start - 1), npos meaning "to the end".
    let end = valuename_pos
        .filter(|&pos| pos > start)
        .unwrap_or(key.len());
    let second = wide_os(&key[start + 1..end], true);
    let root = &key[..start];
    let primary = match root {
        "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKEY_CURRENT_CONFIG" => HKEY_CURRENT_CONFIG,
        "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
        "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKEY_USERS" => HKEY_USERS,
        _ => HKEY_CURRENT_USER,
    };
    Some((primary, second, valuename))
}

/// `SystemToolsMakeRegistryMode`.
#[cfg(windows)]
fn registry_mode(mode: u32, view: KeyWow64) -> u32 {
    use windows_sys::Win32::System::Registry::{KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    match view {
        KeyWow64::Wow32 => mode | KEY_WOW64_32KEY,
        KeyWow64::Wow64 => mode | KEY_WOW64_64KEY,
        KeyWow64::Default => mode,
    }
}

/// `cmsys::SystemTools::ReadRegistryValue` (REG_SZ, or REG_EXPAND_SZ with
/// environment expansion, through 1023-byte buffers). Always `None` off
/// Windows.
pub fn read_registry_value(key: &str, view: KeyWow64) -> Option<String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
        use windows_sys::Win32::System::Registry::{
            HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
        };
        let (primary, second, valuename) = parse_registry_key(key)?;
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: NUL-terminated subkey; valid out pointer.
        if unsafe {
            RegOpenKeyExW(
                primary,
                second.as_ptr(),
                0,
                registry_mode(KEY_READ, view),
                &mut hkey,
            )
        } != 0
        {
            return None;
        }
        let name = wide_os(&valuename, true);
        let mut data = [0u16; 1024];
        let mut kind = 0u32;
        let mut size = 1023u32;
        // SAFETY: the buffer is larger than `size` bytes.
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut size,
            )
        };
        let narrow = |units: &[u16]| {
            let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            crate::bytes::decode_os(&std::ffi::OsString::from_wide(&units[..len]))
        };
        let mut value = None;
        if status == 0 {
            if kind == REG_SZ {
                value = Some(narrow(&data));
            } else if kind == REG_EXPAND_SZ {
                let mut expanded = [0u16; 1024];
                // SAFETY: NUL-terminated source; sized destination.
                if unsafe {
                    ExpandEnvironmentStringsW(
                        data.as_ptr(),
                        expanded.as_mut_ptr(),
                        expanded.len() as u32,
                    )
                } != 0
                {
                    value = Some(narrow(&expanded));
                }
            }
        }
        // SAFETY: opened above.
        unsafe { RegCloseKey(hkey) };
        value
    }
    #[cfg(not(windows))]
    {
        let _ = (key, view);
        None
    }
}

/// `cmsys::SystemTools::WriteRegistryValue` (REG_SZ). Always false off
/// Windows.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn write_registry_value(key: &str, value: &str, view: KeyWow64) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{
            HKEY, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCreateKeyExW, RegSetValueExW,
        };
        let Some((primary, second, valuename)) = parse_registry_key(key) else {
            return false;
        };
        let mut hkey: HKEY = std::ptr::null_mut();
        let mut class = [0u16; 1];
        let mut disposition = 0u32;
        // SAFETY: NUL-terminated strings; valid out pointers.
        if unsafe {
            RegCreateKeyExW(
                primary,
                second.as_ptr(),
                0,
                class.as_mut_ptr(),
                REG_OPTION_NON_VOLATILE,
                registry_mode(KEY_WRITE, view),
                std::ptr::null(),
                &mut hkey,
                &mut disposition,
            )
        } != 0
        {
            return false;
        }
        let name = wide_os(&valuename, true);
        let data = wide_os(value, true);
        // SAFETY: `data` holds the NUL-terminated value; upstream does not
        // close the key.
        unsafe {
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            ) == 0
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (key, value, view);
        false
    }
}

/// `cmsys::SystemTools::DeleteRegistryValue`. Upstream (a UNICODE build)
/// passes the narrow value name to `RegDeleteValueW` through an `LPTSTR`
/// cast, so its bytes are read as UTF-16 units: the default value (empty
/// name) is deleted, any other name names a different value. Always false
/// off Windows.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn delete_registry_value(key: &str, view: KeyWow64) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{
            HKEY, KEY_WRITE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
        };
        let Some((primary, second, valuename)) = parse_registry_key(key) else {
            return false;
        };
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: NUL-terminated subkey; valid out pointer.
        if unsafe {
            RegOpenKeyExW(
                primary,
                second.as_ptr(),
                0,
                registry_mode(KEY_WRITE, view),
                &mut hkey,
            )
        } != 0
        {
            return false;
        }
        let mut bytes = crate::bytes::encode(&valuename).into_owned();
        bytes.extend_from_slice(&[0, 0, 0]);
        let mut units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        if let Some(end) = units.iter().position(|&u| u == 0) {
            units.truncate(end + 1);
        }
        // SAFETY: `units` is NUL-terminated.
        if unsafe { RegDeleteValueW(hkey, units.as_ptr()) } == 0 {
            unsafe { RegCloseKey(hkey) };
            return true;
        }
        false
    }
    #[cfg(not(windows))]
    {
        let _ = (key, view);
        false
    }
}

/// `cmSystemTools::ExpandRegistryValues`: each `[HKEY...]` becomes the value
/// read from the registry on Windows, or `/registry` (always, elsewhere).
pub fn expand_registry_values(source: &str, view: KeyWow64) -> String {
    let mut out = source.to_owned();
    // "\\[(HKEY[^]]*)\\]"
    while let Some(start) = out.find("[HKEY") {
        let Some(len) = out[start + 1..].find(']') else {
            break;
        };
        let key = out[start + 1..start + 1 + len].to_owned();
        let reg = format!("[{key}]");
        let value = read_registry_value(&key, view).unwrap_or_else(|| "/registry".to_owned());
        out = out.replace(&reg, &value);
    }
    out
}

/// Bytes as written through a C/C++ text stream (`ofstream`, `fopen("w")`):
/// Windows text mode expands every LF byte to CRLF; POSIX writes them as is.
pub fn text_stream_bytes(data: &[u8]) -> Vec<u8> {
    #[cfg(windows)]
    {
        let mut output = Vec::with_capacity(data.len());
        for byte in data {
            if *byte == b'\n' {
                output.push(b'\r');
            }
            output.push(*byte);
        }
        output
    }
    #[cfg(not(windows))]
    {
        data.to_vec()
    }
}

/// Writes a whole file as an `ofstream` opened without `ios::binary` does.
pub fn write_text(
    path: impl AsRef<std::path::Path>,
    data: impl AsRef<[u8]>,
) -> std::io::Result<()> {
    std::fs::write(path, text_stream_bytes(data.as_ref()))
}

/// libuv `uv_strerror(uv_translate_sys_error(code))` for a Win32 or
/// WinSock error code (src/win/error.c, include/uv.h).
#[cfg(windows)]
pub fn uv_strerror_win32(code: u32) -> &'static str {
    #[allow(clippy::wildcard_imports)]
    use windows_sys::Win32::Foundation::*;
    #[allow(clippy::wildcard_imports)]
    use windows_sys::Win32::Networking::WinSock::*;
    match i64::from(code) {
        x if [
            i64::from(ERROR_NOACCESS),
            i64::from(WSAEACCES),
            i64::from(ERROR_ELEVATION_REQUIRED),
            i64::from(ERROR_CANT_ACCESS_FILE),
        ]
        .contains(&x) =>
        {
            "permission denied"
        }
        x if [
            i64::from(ERROR_ADDRESS_ALREADY_ASSOCIATED),
            i64::from(WSAEADDRINUSE),
        ]
        .contains(&x) =>
        {
            "address already in use"
        }
        x if [i64::from(WSAEADDRNOTAVAIL)].contains(&x) => "address not available",
        x if [i64::from(WSAEAFNOSUPPORT)].contains(&x) => "address family not supported",
        x if [i64::from(WSAEWOULDBLOCK)].contains(&x) => "resource temporarily unavailable",
        x if [i64::from(WSAEALREADY)].contains(&x) => "connection already in progress",
        x if [
            i64::from(ERROR_INVALID_FLAGS),
            i64::from(ERROR_INVALID_HANDLE),
        ]
        .contains(&x) =>
        {
            "bad file descriptor"
        }
        x if [
            i64::from(ERROR_LOCK_VIOLATION),
            i64::from(ERROR_PIPE_BUSY),
            i64::from(ERROR_SHARING_VIOLATION),
        ]
        .contains(&x) =>
        {
            "resource busy or locked"
        }
        x if [i64::from(ERROR_OPERATION_ABORTED), i64::from(WSAEINTR)].contains(&x) => {
            "operation canceled"
        }
        x if [i64::from(ERROR_NO_UNICODE_TRANSLATION)].contains(&x) => "invalid Unicode character",
        x if [
            i64::from(ERROR_CONNECTION_ABORTED),
            i64::from(WSAECONNABORTED),
        ]
        .contains(&x) =>
        {
            "software caused connection abort"
        }
        x if [
            i64::from(ERROR_CONNECTION_REFUSED),
            i64::from(WSAECONNREFUSED),
        ]
        .contains(&x) =>
        {
            "connection refused"
        }
        x if [i64::from(ERROR_NETNAME_DELETED), i64::from(WSAECONNRESET)].contains(&x) => {
            "connection reset by peer"
        }
        x if [
            i64::from(ERROR_ALREADY_EXISTS),
            i64::from(ERROR_FILE_EXISTS),
        ]
        .contains(&x) =>
        {
            "file already exists"
        }
        x if [i64::from(ERROR_BUFFER_OVERFLOW), i64::from(WSAEFAULT)].contains(&x) => {
            "bad address in system call argument"
        }
        x if [
            i64::from(ERROR_HOST_UNREACHABLE),
            i64::from(WSAEHOSTUNREACH),
        ]
        .contains(&x) =>
        {
            "host is unreachable"
        }
        x if [
            i64::from(ERROR_INSUFFICIENT_BUFFER),
            i64::from(ERROR_INVALID_DATA),
            i64::from(ERROR_INVALID_PARAMETER),
            i64::from(ERROR_SYMLINK_NOT_SUPPORTED),
            i64::from(WSAEINVAL),
            i64::from(WSAEPFNOSUPPORT),
        ]
        .contains(&x) =>
        {
            "invalid argument"
        }
        x if [
            i64::from(ERROR_BEGINNING_OF_MEDIA),
            i64::from(ERROR_BUS_RESET),
            i64::from(ERROR_CRC),
            i64::from(ERROR_DEVICE_DOOR_OPEN),
            i64::from(ERROR_DEVICE_REQUIRES_CLEANING),
            i64::from(ERROR_DISK_CORRUPT),
            i64::from(ERROR_EOM_OVERFLOW),
            i64::from(ERROR_FILEMARK_DETECTED),
            i64::from(ERROR_GEN_FAILURE),
            i64::from(ERROR_INVALID_BLOCK_LENGTH),
            i64::from(ERROR_IO_DEVICE),
            i64::from(ERROR_NO_DATA_DETECTED),
            i64::from(ERROR_NO_SIGNAL_SENT),
            i64::from(ERROR_OPEN_FAILED),
            i64::from(ERROR_SETMARK_DETECTED),
            i64::from(ERROR_SIGNAL_REFUSED),
        ]
        .contains(&x) =>
        {
            "i/o error"
        }
        x if [i64::from(WSAEISCONN)].contains(&x) => "socket is already connected",
        x if [i64::from(ERROR_CANT_RESOLVE_FILENAME)].contains(&x) => {
            "too many symbolic links encountered"
        }
        x if [i64::from(ERROR_TOO_MANY_OPEN_FILES), i64::from(WSAEMFILE)].contains(&x) => {
            "too many open files"
        }
        x if [i64::from(WSAEMSGSIZE)].contains(&x) => "message too long",
        x if [i64::from(ERROR_FILENAME_EXCED_RANGE)].contains(&x) => "name too long",
        x if [
            i64::from(ERROR_NETWORK_UNREACHABLE),
            i64::from(WSAENETUNREACH),
        ]
        .contains(&x) =>
        {
            "network is unreachable"
        }
        x if [i64::from(WSAENOBUFS)].contains(&x) => "no buffer space available",
        x if [
            i64::from(ERROR_BAD_PATHNAME),
            i64::from(ERROR_DIRECTORY),
            i64::from(ERROR_ENVVAR_NOT_FOUND),
            i64::from(ERROR_FILE_NOT_FOUND),
            i64::from(ERROR_INVALID_NAME),
            i64::from(ERROR_INVALID_DRIVE),
            i64::from(ERROR_INVALID_REPARSE_DATA),
            i64::from(ERROR_MOD_NOT_FOUND),
            i64::from(ERROR_PATH_NOT_FOUND),
            i64::from(WSAHOST_NOT_FOUND),
            i64::from(WSANO_DATA),
        ]
        .contains(&x) =>
        {
            "no such file or directory"
        }
        x if [
            i64::from(ERROR_NOT_ENOUGH_MEMORY),
            i64::from(ERROR_OUTOFMEMORY),
        ]
        .contains(&x) =>
        {
            "not enough memory"
        }
        x if [
            i64::from(ERROR_CANNOT_MAKE),
            i64::from(ERROR_DISK_FULL),
            i64::from(ERROR_EA_TABLE_FULL),
            i64::from(ERROR_END_OF_MEDIA),
            i64::from(ERROR_HANDLE_DISK_FULL),
        ]
        .contains(&x) =>
        {
            "no space left on device"
        }
        x if [i64::from(ERROR_NOT_CONNECTED), i64::from(WSAENOTCONN)].contains(&x) => {
            "socket is not connected"
        }
        x if [i64::from(ERROR_DIR_NOT_EMPTY)].contains(&x) => "directory not empty",
        x if [i64::from(WSAENOTSOCK)].contains(&x) => "socket operation on non-socket",
        x if [i64::from(ERROR_NOT_SUPPORTED)].contains(&x) => "operation not supported on socket",
        x if [i64::from(ERROR_BROKEN_PIPE)].contains(&x) => "end of file",
        x if [
            i64::from(ERROR_ACCESS_DENIED),
            i64::from(ERROR_PRIVILEGE_NOT_HELD),
        ]
        .contains(&x) =>
        {
            "operation not permitted"
        }
        x if [
            i64::from(ERROR_BAD_PIPE),
            i64::from(ERROR_NO_DATA),
            i64::from(ERROR_PIPE_NOT_CONNECTED),
            i64::from(WSAESHUTDOWN),
        ]
        .contains(&x) =>
        {
            "broken pipe"
        }
        x if [i64::from(WSAEPROTONOSUPPORT)].contains(&x) => "protocol not supported",
        x if [i64::from(ERROR_WRITE_PROTECT)].contains(&x) => "read-only file system",
        x if [i64::from(ERROR_SEM_TIMEOUT), i64::from(WSAETIMEDOUT)].contains(&x) => {
            "connection timed out"
        }
        x if [i64::from(ERROR_NOT_SAME_DEVICE)].contains(&x) => "cross-device link not permitted",
        x if [i64::from(ERROR_INVALID_FUNCTION)].contains(&x) => "illegal operation on a directory",
        x if [i64::from(ERROR_META_EXPANSION_TOO_LONG)].contains(&x) => "argument list too long",
        x if [i64::from(WSAESOCKTNOSUPPORT)].contains(&x) => "socket type not supported",
        _ => "unknown error",
    }
}

/// kwsys `Mkdir` for a parent prefix inside `SystemTools::MakeDirectory`,
/// whose result is ignored. On Windows this is the C runtime's `_wmkdir`, so
/// a prefix that already exists leaves `errno` at `EEXIST` for a later
/// [`last_system_error`]; elsewhere the failed call's `errno` is not read.
/// Returns whether the directory was created.
pub fn kwsys_mkdir_prefix(dir: &str) -> bool {
    #[cfg(windows)]
    {
        unsafe extern "C" {
            fn _wmkdir(path: *const u16) -> i32;
        }
        let wide = wide_extended_path(dir);
        // SAFETY: `wide` is a NUL-terminated wide string.
        unsafe { _wmkdir(wide.as_ptr()) == 0 }
    }
    #[cfg(not(windows))]
    {
        std::fs::create_dir(dir).is_ok()
    }
}

/// `cmSystemTools::GetLastSystemError()`: `strerror(errno)`. On Windows this
/// is the C runtime's `errno`, which Win32 API calls leave untouched (so an
/// operation that failed through the Win32 API typically reports the last
/// CRT failure, or "No error"). Elsewhere the failed call set `errno`.
pub fn last_system_error(error: &io::Error) -> String {
    #[cfg(windows)]
    {
        let _ = error;
        unsafe extern "C" {
            fn _errno() -> *mut i32;
        }
        // SAFETY: the UCRT returns a valid thread-local errno pointer.
        crt_strerror(unsafe { *_errno() }).to_owned()
    }
    #[cfg(not(windows))]
    {
        errno_text(error)
    }
}

/// `cmsys::SystemTools::RemoveFile`. On Windows: `DeleteFileW`, then for an
/// access failure try adding write permission, removing a directory
/// symbolic link with `RemoveDirectoryW`, and restoring the permissions.
/// A missing file is a success.
pub fn remove_file(path: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GetLastError,
            SetLastError,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            DeleteFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
            GetFileAttributesW, INVALID_FILE_ATTRIBUTES, RemoveDirectoryW,
        };
        const S_IWRITE: u32 = 0o200;
        let wide = wide_extended_path(path);
        // SAFETY (all calls): `wide` is a NUL-terminated path.
        if unsafe { DeleteFileW(wide.as_ptr()) } != 0 {
            return Ok(());
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
            return Ok(());
        }
        if err != ERROR_ACCESS_DENIED {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let Ok(mode) = get_permissions(path) else {
            unsafe { SetLastError(err) };
            return Err(io::Error::from_raw_os_error(err as i32));
        };
        if set_permissions(path, S_IWRITE).is_err() {
            unsafe { SetLastError(err) };
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let soft_link = FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT;
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        if attrs != INVALID_FILE_ATTRIBUTES
            && attrs & soft_link == soft_link
            && unsafe { RemoveDirectoryW(wide.as_ptr()) } != 0
        {
            return Ok(());
        }
        if unsafe { DeleteFileW(wide.as_ptr()) } != 0 {
            return Ok(());
        }
        let again = unsafe { GetLastError() };
        if again == ERROR_FILE_NOT_FOUND || again == ERROR_PATH_NOT_FOUND {
            return Ok(());
        }
        let _ = set_permissions(path, mode);
        unsafe { SetLastError(err) };
        Err(io::Error::from_raw_os_error(err as i32))
    }
    #[cfg(not(windows))]
    {
        match std::fs::remove_file(path) {
            Err(error) if error.raw_os_error() != Some(libc::ENOENT) => Err(error),
            _ => Ok(()),
        }
    }
}

/// `cmFileTimes(source).Store(dest)`: on Windows the creation, access and
/// write `FILETIME`s at full precision; elsewhere `stat` seconds through
/// `utime`.
pub fn copy_file_times(source: &str, dest: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_WRITE_ATTRIBUTES,
            GetFileTime, OPEN_EXISTING, SetFileTime,
        };
        const GENERIC_READ: u32 = 0x8000_0000;
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut accessed, mut written) = (zero, zero, zero);
        let src = wide_extended_path(source);
        // SAFETY (all calls): NUL-terminated paths, valid FILETIME pointers,
        // handles closed before returning.
        let handle = unsafe {
            CreateFileW(
                src.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let ok = unsafe { GetFileTime(handle, &mut created, &mut accessed, &mut written) } != 0;
        let error = io::Error::last_os_error();
        unsafe { CloseHandle(handle) };
        if !ok {
            return Err(error);
        }
        let dst = wide_extended_path(dest);
        let handle = unsafe {
            CreateFileW(
                dst.as_ptr(),
                FILE_WRITE_ATTRIBUTES,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let ok = unsafe { SetFileTime(handle, &created, &accessed, &written) } != 0;
        let error = io::Error::last_os_error();
        unsafe { CloseHandle(handle) };
        if ok { Ok(()) } else { Err(error) }
    }
    #[cfg(not(windows))]
    {
        let meta = std::fs::metadata(source)?;
        let (actime, _) = atime(&meta);
        let (modtime, _) = mtime(&meta);
        set_file_times(dest, actime, modtime)
    }
}

/// `uv_os_getppid`: the current process's parent process id, or `-1` when
/// the process entry cannot be found.
pub fn parent_process_id() -> i32 {
    #[cfg(unix)]
    {
        // SAFETY: getppid has no failure mode.
        unsafe { libc::getppid() }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32, Process32First, Process32Next,
            TH32CS_SNAPPROCESS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;

        let current = unsafe { GetCurrentProcessId() };
        // SAFETY: the snapshot API has no memory safety preconditions.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return -1;
        }
        let mut entry: PROCESSENTRY32 = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32>() as u32;
        let mut parent = -1;
        // SAFETY: entry is a properly sized output object and snapshot is a
        // valid toolhelp handle until CloseHandle.
        unsafe {
            if Process32First(snapshot, &mut entry) != 0 {
                loop {
                    if entry.th32ProcessID == current {
                        parent = entry.th32ParentProcessID as i32;
                        break;
                    }
                    if Process32Next(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snapshot);
        }
        parent
    }
}

/// `uv_kill(pid, 0)`: whether a process id currently names a live process.
pub fn process_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal zero performs no action.
        unsafe { libc::kill(pid, 0) == 0 }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_TERMINATE,
        };

        // SAFETY: OpenProcess only queries the operating system.
        let handle =
            unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION, 0, pid as u32) };
        if handle.is_null() {
            return false;
        }
        let mut status = 0u32;
        // SAFETY: handle is open and status is a valid output object.
        let alive = unsafe {
            GetExitCodeProcess(handle, &mut status) != 0 && status == STILL_ACTIVE as u32
        };
        unsafe { CloseHandle(handle) };
        alive
    }
}

#[cfg(windows)]
fn terminate_process(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        INFINITE, OpenProcess, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };

    // SAFETY: OpenProcess only queries the operating system.
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        return;
    }
    // kwsysProcessKill uses exit code 255 and waits for termination so a
    // recursive tree walk does not miss children reparented at exit.
    // SAFETY: handle is a live process handle closed before returning.
    unsafe {
        if TerminateProcess(handle, 255) != 0 {
            WaitForSingleObject(handle, INFINITE);
        }
        CloseHandle(handle);
    }
}

/// `kwsysProcess_KillPID` on Windows: terminate the process, then discover
/// and recursively terminate the process tree through Toolhelp parent ids.
#[cfg(windows)]
pub fn terminate_process_tree(pid: u32) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32, Process32First, Process32Next, TH32CS_SNAPPROCESS,
    };

    terminate_process(pid);
    // SAFETY: the snapshot API has no memory safety preconditions.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return;
    }
    let mut entry: PROCESSENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32>() as u32;
    // SAFETY: entry is a properly sized output object and snapshot is valid
    // until CloseHandle.
    unsafe {
        if Process32First(snapshot, &mut entry) != 0 {
            loop {
                if entry.th32ParentProcessID == pid {
                    terminate_process_tree(entry.th32ProcessID);
                }
                if Process32Next(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
    }
}

/// `kwsys::SystemInformation::GetHostname`. Windows uses Winsock's
/// `gethostname`; Unix uses the POSIX call. Failure yields an empty string.
pub fn hostname() -> String {
    let mut bytes = [0u8; 256];
    #[cfg(unix)]
    {
        // SAFETY: bytes is a valid writable buffer and len is its size.
        if unsafe { libc::gethostname(bytes.as_mut_ptr().cast(), bytes.len()) } != 0 {
            return String::new();
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Networking::WinSock::{WSACleanup, WSADATA, WSAStartup};
        let mut data: WSADATA = unsafe { std::mem::zeroed() };
        // MAKEWORD(2, 0), as in SystemInformation.cxx.
        // SAFETY: data is a valid output object; gethostname receives the
        // writable byte buffer and its length.
        unsafe {
            if WSAStartup(2, &mut data) != 0 {
                return String::new();
            }
            let result = windows_sys::Win32::Networking::WinSock::gethostname(
                bytes.as_mut_ptr(),
                bytes.len() as i32,
            );
            WSACleanup();
            if result != 0 {
                return String::new();
            }
        }
    }
    let len = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    crate::bytes::decode(&bytes[..len])
}
