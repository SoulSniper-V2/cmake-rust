//! Small time conversion helpers shared by timestamp, profiling, fileapi and
//! archive code. The conversion functions use the C runtime on each
//! platform: upstream cmake's `cmTimestamp` does the same rather than
//! reimplementing the calendar rules.

/// Broken-down time as exposed by the platform C runtime.
pub type Tm = libc::tm;

pub fn time() -> i64 {
    // SAFETY: the output pointer is null, so time only returns the epoch.
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

pub fn now_unix_micros() -> (i64, u32) {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (duration.as_secs() as i64, duration.subsec_micros())
}

pub fn gmtime(time: i64) -> Option<Tm> {
    let raw = time as libc::time_t;
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    #[cfg(unix)]
    {
        // SAFETY: tm is a valid output object.
        if unsafe { libc::gmtime_r(&raw, &mut tm) }.is_null() {
            None
        } else {
            Some(tm)
        }
    }
    #[cfg(windows)]
    {
        // SAFETY: both pointers reference valid time objects.
        if unsafe { libc::gmtime_s(&mut tm, &raw) } == 0 {
            Some(tm)
        } else {
            None
        }
    }
}

pub fn localtime(time: i64) -> Option<Tm> {
    let raw = time as libc::time_t;
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    #[cfg(unix)]
    {
        // SAFETY: tm is a valid output object.
        if unsafe { libc::localtime_r(&raw, &mut tm) }.is_null() {
            None
        } else {
            Some(tm)
        }
    }
    #[cfg(windows)]
    {
        // SAFETY: both pointers reference valid time objects.
        if unsafe { libc::localtime_s(&mut tm, &raw) } == 0 {
            Some(tm)
        } else {
            None
        }
    }
}

#[cfg(windows)]
unsafe extern "C" {
    #[link_name = "strftime"]
    fn win_strftime(
        output: *mut libc::c_char,
        size: libc::size_t,
        format: *const libc::c_char,
        tm: *const Tm,
    ) -> libc::size_t;
    fn _mkgmtime64(tm: *mut Tm) -> libc::time_t;
    fn _mktime64(tm: *mut Tm) -> libc::time_t;
}

/// `strftime`, returning bytes written without the terminating NUL. A zero
/// byte count is returned when conversion fails or does not fit, matching C.
pub fn strftime(format: &std::ffi::CStr, tm: &Tm) -> Vec<u8> {
    let mut buffer = vec![0u8; 4096];
    let size = unsafe {
        #[cfg(unix)]
        {
            libc::strftime(
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                format.as_ptr(),
                tm,
            )
        }
        #[cfg(windows)]
        {
            win_strftime(
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                format.as_ptr(),
                tm,
            )
        }
    };
    buffer.truncate(size);
    buffer
}

pub fn timegm(tm: &mut Tm) -> i64 {
    #[cfg(unix)]
    unsafe {
        libc::timegm(tm) as i64
    }
    #[cfg(windows)]
    unsafe {
        _mkgmtime64(tm) as i64
    }
}

/// `mktime`: the broken-down time interpreted in the local timezone.
pub fn mktime(tm: &mut Tm) -> i64 {
    #[cfg(unix)]
    unsafe {
        libc::mktime(tm) as i64
    }
    #[cfg(windows)]
    unsafe {
        _mktime64(tm) as i64
    }
}
