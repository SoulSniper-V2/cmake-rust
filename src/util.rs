//! Small value helpers shared across the interpreter, mirroring
//! `cmValue`, `cmList`, `cmSystemTools` behaviors.

use std::ffi::CString;

/// Process-local immutable strings used as cheaply cloneable cache keys.
/// Keeping the table thread-local avoids cross-thread synchronization.
pub(crate) fn intern_string(text: &str) -> std::rc::Rc<str> {
    use std::cell::RefCell;
    use std::rc::Rc;
    thread_local! {
        static INTERNED: RefCell<crate::fasthash::FastHashSet<Rc<str>>> =
            RefCell::new(crate::fasthash::FastHashSet::default());
    }
    INTERNED.with(|interned| {
        if let Some(found) = interned.borrow().get(text) {
            return found.clone();
        }
        let value: Rc<str> = Rc::from(text);
        interned.borrow_mut().insert(value.clone());
        value
    })
}

/// Intern the upper-case ASCII form of `text` without allocating on repeated
/// lookups of the same input spelling.
pub(crate) fn intern_upper_ascii(text: &str) -> std::rc::Rc<str> {
    use std::cell::RefCell;
    use std::rc::Rc;
    thread_local! {
        static UPPER: RefCell<crate::fasthash::FastHashMap<String, Rc<str>>> =
            RefCell::new(crate::fasthash::FastHashMap::default());
    }
    UPPER.with(|upper| {
        if let Some(found) = upper.borrow().get(text) {
            return found.clone();
        }
        let value = intern_string(&text.to_ascii_uppercase());
        upper.borrow_mut().insert(text.to_owned(), value.clone());
        value
    })
}

/// `cmTrimWhitespace` uses the C whitespace characters.
pub fn trim_whitespace(value: &str) -> &str {
    value.trim_matches(|ch: char| ch.is_ascii_whitespace() || ch == '\u{b}')
}

/// `cmValue::IsOn`.
pub fn is_on(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    matches!(lower.as_str(), "1" | "y" | "on" | "yes" | "true")
}

/// `cmValue::IsNOTFOUND`.
pub fn is_notfound(value: &str) -> bool {
    value == "NOTFOUND" || value.ends_with("-NOTFOUND")
}

/// `cmValue::IsOff` for a present value.
pub fn is_off(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "" | "0" | "n" | "no" | "off" | "false" | "ignore"
    ) || is_notfound(value)
}

/// `cmIsOff(cmValue)`: a missing value is off.
pub fn is_off_opt(value: Option<&str>) -> bool {
    value.is_none_or(is_off)
}

/// `cmIsOn(cmValue)`.
pub fn is_on_opt(value: Option<&str>) -> bool {
    value.is_some_and(is_on)
}

/// `cmValue::IsOn(value) || !IsOff` style truthiness used by `cmMakefile::IsOn`
/// (IsOn of the definition) — note this is NOT the if() boolean rule.
/// C `strtod` over the whole string: returns the value only when the entire
/// string parses.
pub fn strtod_full(value: &str) -> Option<f64> {
    let c = CString::new(value).ok()?;
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    // SAFETY: `c` is a valid NUL-terminated string; `end` receives a pointer
    // into it.
    let parsed = unsafe { libc::strtod(c.as_ptr(), &mut end) };
    // SAFETY: `end` points into `c` (possibly at its terminator).
    let rest = unsafe { *end };
    (rest == 0 && !std::ptr::eq(end, c.as_ptr())).then_some(parsed)
}

/// C `sscanf("%lg")`: parses a leading floating-point number, ignoring the
/// remainder.
pub fn scan_double(value: &str) -> Option<f64> {
    let c = CString::new(value).ok()?;
    let mut out: libc::c_double = 0.0;
    // SAFETY: format string and output pointer match.
    let count = unsafe { libc::sscanf(c.as_ptr(), c"%lg".as_ptr(), &mut out) };
    (count == 1).then_some(out)
}

#[cfg(windows)]
unsafe extern "C" {
    fn _errno() -> *mut libc::c_int;
}

fn errno_location() -> *mut libc::c_int {
    #[cfg(all(unix, not(target_os = "macos")))]
    unsafe {
        libc::__errno_location()
    }
    #[cfg(target_os = "macos")]
    unsafe {
        libc::__error()
    }
    #[cfg(windows)]
    unsafe {
        _errno()
    }
}

/// `ULONG_MAX`: C `unsigned long` is 32 bits on Windows (LLP64).
pub const C_ULONG_MAX: u64 = if cfg!(windows) {
    u32::MAX as u64
} else {
    u64::MAX
};

/// Whether `value` is beyond C `ULONG_MAX` (strtoul's ERANGE).
pub fn exceeds_c_ulong(value: u64) -> bool {
    cfg!(windows) && value > u64::from(u32::MAX)
}

/// C `strtol(value, &end, 10)` semantics: (parsed, fully consumed).
pub fn strtol(value: &str, base: i32) -> (i64, bool) {
    let Ok(c) = CString::new(value) else {
        return (0, false);
    };
    let mut end: *mut libc::c_char = std::ptr::null_mut();
    // SAFETY: valid string.
    let parsed = unsafe {
        *errno_location() = 0;
        libc::strtol(c.as_ptr(), &mut end, base)
    };
    // `cmStrToLong` treats ERANGE as failure.
    let erange = unsafe { *errno_location() } == libc::ERANGE;
    // SAFETY: end points into c.
    let rest = unsafe { *end };
    (
        parsed as i64,
        rest == 0 && !std::ptr::eq(end, c.as_ptr()) && !erange,
    )
}

/// `cmList` expansion of a single value (`cmExpandList`). Splits on `;`
/// outside of square brackets, turns `\;` into `;`, and drops empty
/// elements unless `keep_empty`.
pub fn expand_list(value: &str, keep_empty: bool) -> Vec<String> {
    let mut out = Vec::new();
    expand_list_into(value, keep_empty, &mut out);
    out
}

pub fn expand_list_into(value: &str, keep_empty: bool, out: &mut Vec<String>) {
    // Mirrors cmList::Insert with ExpandElements::Yes.
    if value.is_empty() && !keep_empty {
        return;
    }
    if !value.contains(';') {
        out.push(value.to_owned());
        return;
    }
    let encoded = crate::bytes::encode(value);
    let bytes = encoded.as_ref();
    let mut item: Vec<u8> = Vec::new();
    let mut square: i64 = 0;
    let mut last = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if bytes.get(index + 1) == Some(&b';') => {
                item.extend_from_slice(&bytes[last..index]);
                last = index + 1;
                index += 1;
            }
            b'[' => square += 1,
            b']' => square -= 1,
            b';' if square == 0 => {
                item.extend_from_slice(&bytes[last..index]);
                last = index + 1;
                if !item.is_empty() || keep_empty {
                    out.push(crate::bytes::decode(&item));
                    item.clear();
                }
            }
            _ => {}
        }
        index += 1;
    }
    item.extend_from_slice(&bytes[last..]);
    if !item.is_empty() || keep_empty {
        out.push(crate::bytes::decode(&item));
    }
}

/// `cmList::to_string`: join with `;`.
pub fn join_list<S: AsRef<str>>(items: &[S]) -> String {
    let mut out = String::new();
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(';');
        }
        out.push_str(item.as_ref());
    }
    out
}

/// `cmSystemTools::VersionCompare`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareOp {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
}

impl CompareOp {
    fn bits(self) -> u8 {
        match self {
            CompareOp::Less => 1,
            CompareOp::Greater => 2,
            CompareOp::Equal => 4,
            CompareOp::LessEqual => 1 | 4,
            CompareOp::GreaterEqual => 2 | 4,
        }
    }
}

pub fn version_compare(op: CompareOp, lhs: &str, rhs: &str) -> bool {
    let l = lhs.as_bytes();
    let r = rhs.as_bytes();
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    let (mut el, mut er) = (0usize, 0usize);
    while at(l, el).is_ascii_digit() || at(r, er).is_ascii_digit() {
        while at(l, el) == b'0' {
            el += 1;
        }
        while at(r, er) == b'0' {
            er += 1;
        }
        let (bl, br) = (el, er);
        while at(l, el).is_ascii_digit() {
            el += 1;
        }
        while at(r, er).is_ascii_digit() {
            er += 1;
        }
        let mut ord = (el - bl).cmp(&(er - br));
        if ord.is_eq() {
            ord = l[bl..el].cmp(&r[br..er]);
        }
        match ord {
            std::cmp::Ordering::Less => return op.bits() & 1 != 0,
            std::cmp::Ordering::Greater => return op.bits() & 2 != 0,
            std::cmp::Ordering::Equal => {}
        }
        if at(r, er) == b'.' {
            er += 1;
        }
        if at(l, el) == b'.' {
            el += 1;
        }
    }
    op.bits() & 4 != 0
}

/// `cmOutputConverter::EscapeForCMake` with quotes.
pub fn escape_for_cmake(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            '\\' => out.push_str("\\\\"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// `cmSystemTools::MakeCidentifier`.
pub fn make_c_identifier(input: &str) -> String {
    let mut result = String::with_capacity(input.len() + 1);
    if input.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        result.push('_');
    }
    for byte in input.bytes() {
        result.push(if byte.is_ascii_alphanumeric() || byte == b'_' {
            char::from(byte)
        } else {
            '_'
        });
    }
    result
}

/// `cmSystemTools::GetFilenamePath`: directory part using `/`.
pub fn filename_path(path: &str) -> String {
    let found = if cfg!(windows) {
        path.rfind(['/', '\\'])
    } else {
        path.rfind('/')
    };
    match found {
        Some(0) => path[..1].to_owned(),
        Some(index) => path[..index].to_owned(),
        None => String::new(),
    }
}

/// `cmSystemTools::GetFilenameName`: kwsys splits on `/`, and also on `\`
/// on Windows.
pub fn filename_name(path: &str) -> String {
    let found = if cfg!(windows) {
        path.rfind(['/', '\\'])
    } else {
        path.rfind('/')
    };
    match found {
        Some(index) => path[index + 1..].to_owned(),
        None => path.to_owned(),
    }
}

/// `cmSystemTools::GetFilenameLastExtension`.
pub fn filename_last_extension(path: &str) -> String {
    let name = filename_name(path);
    name.rfind('.')
        .map_or_else(String::new, |dot| name[dot..].to_owned())
}

/// `cmSystemTools::GetFilenameWithoutLastExtension`.
pub fn filename_without_last_extension(path: &str) -> String {
    let name = filename_name(path);
    name.rfind('.')
        .map_or_else(|| name.clone(), |dot| name[..dot].to_owned())
}

/// `cmSystemTools::GetCurrentDateTime`: `strftime` of the local time.
pub fn current_date_time(format: &str) -> String {
    let Ok(format) = CString::new(format) else {
        return String::new();
    };
    let Some(tm) = crate::timeutil::localtime(crate::timeutil::time()) else {
        return String::new();
    };
    crate::bytes::decode(&crate::timeutil::strftime(&format, &tm))
}
/// `cmSystemTools::FileIsFullPath`.
pub fn is_full_path(path: &str) -> bool {
    #[cfg(windows)]
    {
        let bytes = path.as_bytes();
        bytes.len() >= 2 && (bytes[1] == b':' || bytes[0] == b'\\' || bytes[0] == b'/')
    }
    #[cfg(unix)]
    {
        path.starts_with('/') || path.starts_with('~')
    }
}

/// `cmSystemTools::CollapseFullPath(path, base)`: joins relative paths with
/// `base` and normalizes `.`/`..` components lexically (no symlink
/// resolution), matching kwsys `CollapseFullPath`.
pub fn collapse_full_path(path: &str, base: &str) -> String {
    if base.is_empty() {
        crate::commands::legacy_fs::collapse_from_cwd(path)
    } else {
        crate::commands::legacy_fs::collapse(path, base)
    }
}

/// `cmSystemTools::RelativePath` (kwsys `SystemTools::RelativePath`): both
/// paths must be full (else ""), are collapsed against the working
/// directory, and each ascent is spelled `../` (so a pure ascent keeps its
/// trailing slash). With nothing in common the remote path is returned.
pub fn relative_path(local: &str, remote: &str) -> String {
    if !is_full_path(local) || !is_full_path(remote) {
        return String::new();
    }
    // kwsys SplitString(path, '/', true): a leading "/" becomes its own
    // component.
    let split = |path: &str| -> Vec<String> {
        let mut parts = Vec::new();
        let mut rest = path;
        if let Some(stripped) = rest.strip_prefix('/') {
            parts.push("/".to_owned());
            rest = stripped;
        }
        parts.extend(rest.split('/').map(str::to_owned));
        parts
    };
    let mut local_split = split(&collapse_full_path(local, ""));
    let mut remote_split = split(&collapse_full_path(remote, ""));
    let mut same = 0;
    while same < local_split.len()
        && same < remote_split.len()
        && local_split[same] == remote_split[same]
    {
        local_split[same].clear();
        remote_split[same].clear();
        same += 1;
    }
    if same == 0 {
        return remote.to_owned();
    }
    let mut parts: Vec<String> = local_split
        .iter()
        .filter(|part| !part.is_empty())
        .map(|_| "../".to_owned())
        .collect();
    parts.extend(remote_split.into_iter().filter(|part| !part.is_empty()));
    let mut out = String::new();
    for part in parts {
        if !out.is_empty() && !out.ends_with('/') {
            out.push('/');
        }
        out.push_str(&part);
    }
    out
}

/// `cmSystemTools::IsSubDirectory(cSubdir, cDir)`.
pub fn is_subdirectory(sub: &str, dir: &str) -> bool {
    let sub = unix_slashes(sub);
    let dir = unix_slashes(dir);
    let sub = crate::bytes::encode(&sub);
    let dir = crate::bytes::encode(&dir);
    if dir.is_empty() || sub.len() <= dir.len() {
        return false;
    }
    let slash = dir.len() - usize::from(dir.ends_with(b"/"));
    if sub[slash] != b'/' {
        return false;
    }
    let prefix = &sub[..dir.len()];
    if cfg!(any(windows, target_os = "macos")) {
        // kwsys ComparePath uses a case-insensitive C-string comparison.
        fn c_str(bytes: &[u8]) -> &[u8] {
            bytes.split(|&byte| byte == 0).next().unwrap_or_default()
        }
        c_str(prefix).eq_ignore_ascii_case(c_str(&dir))
    } else {
        prefix == dir.as_ref()
    }
}

/// `convert_to_unix_slashes`, borrowing `path` when the conversion would not
/// change it (no backslash, repeated slash, `~` prefix or trailing slash).
fn unix_slashes(path: &str) -> std::borrow::Cow<'_, str> {
    let unchanged = !path.starts_with('~')
        && !path.contains('\\')
        && !path.contains("//")
        && (path.len() <= 1 || !path.ends_with('/'));
    if unchanged {
        std::borrow::Cow::Borrowed(path)
    } else {
        std::borrow::Cow::Owned(crate::cache::convert_to_unix_slashes(path))
    }
}

/// `cmSystemTools::RelativeIfUnder`.
pub fn relative_if_under(top: &str, path: &str) -> String {
    if path == top {
        ".".to_owned()
    } else if is_subdirectory(path, top) {
        path[top.len() + 1..].to_owned()
    } else {
        path.to_owned()
    }
}

/// cmSystemTools::ParseUnixCommandLine (kwsysSystem__ParseUnixCommand).
/// Bytes are kept as-is, and C-locale `isspace` (including `\v`) separates.
/// `cmSystemTools::ParseWindowsCommandLine`: the MSVC command-line
/// parsing rules, where backslashes are literal except before a quote.
#[allow(dead_code)]
pub(crate) fn parse_windows_command_line(command: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut arg = Vec::new();
    let mut in_argument = false;
    let mut in_quotes = false;
    let mut backslashes = 0usize;
    for &c in crate::bytes::encode(command).iter() {
        if c == b'\\' {
            backslashes += 1;
            in_argument = true;
        } else if c == b'"' {
            let pairs = backslashes / 2;
            let escaped = !backslashes.is_multiple_of(2);
            arg.extend(std::iter::repeat_n(b'\\', pairs));
            backslashes = 0;
            if escaped {
                arg.push(b'"');
            } else {
                in_quotes = !in_quotes;
            }
            in_argument = true;
        } else {
            arg.extend(std::iter::repeat_n(b'\\', backslashes));
            backslashes = 0;
            if c.is_ascii_whitespace() {
                if in_quotes {
                    arg.push(c);
                } else if in_argument {
                    args.push(crate::bytes::decode(&std::mem::take(&mut arg)));
                    in_argument = false;
                }
            } else {
                in_argument = true;
                arg.push(c);
            }
        }
    }
    arg.extend(std::iter::repeat_n(b'\\', backslashes));
    if in_argument {
        args.push(crate::bytes::decode(&arg));
    }
    args
}

pub(crate) fn parse_unix_command_line(command: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut arg = Vec::new();
    let mut in_argument = false;
    let mut in_escape = false;
    let mut in_single = false;
    let mut in_double = false;
    let push = |arg: &mut Vec<u8>, args: &mut Vec<String>| {
        args.push(crate::bytes::decode(&std::mem::take(arg)));
    };
    let command_bytes = crate::bytes::encode(command);
    for &c in command_bytes.iter() {
        if in_escape {
            in_argument = true;
            arg.push(c);
            in_escape = false;
        } else if c == b'\\' {
            in_escape = true;
        } else if c == b'\'' && !in_double {
            in_single = !in_single;
            in_argument = true;
        } else if c == b'"' && !in_single {
            in_double = !in_double;
            in_argument = true;
        } else if c.is_ascii_whitespace() || c == 0x0b {
            if in_argument {
                if in_single || in_double {
                    arg.push(c);
                } else {
                    push(&mut arg, &mut args);
                    in_argument = false;
                }
            }
        } else {
            in_argument = true;
            arg.push(c);
        }
    }
    if in_argument {
        push(&mut arg, &mut args);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_command_lines_preserve_path_backslashes() {
        assert_eq!(
            parse_windows_command_line(r"C:\tools\cmake.exe -E echo a\b"),
            ["C:\\tools\\cmake.exe", "-E", "echo", "a\\b"]
        );
        assert_eq!(
            parse_windows_command_line(r#"\\server\share\tool.exe "quoted value" x"#),
            ["\\\\server\\share\\tool.exe", "quoted value", "x"]
        );
    }

    #[test]
    fn lists() {
        assert_eq!(expand_list("a;b;;c", false), ["a", "b", "c"]);
        assert_eq!(expand_list("a;b;;c", true), ["a", "b", "", "c"]);
        assert_eq!(expand_list("a\\;b;[c;d]", false), ["a;b", "[c;d]"]);
        assert_eq!(expand_list("a\\b", false), ["a\\b"]);
        assert_eq!(expand_list("", true), [""]);
    }

    #[test]
    fn versions() {
        assert!(version_compare(CompareOp::Less, "1.2", "1.10"));
        assert!(version_compare(CompareOp::Equal, "1.02", "1.2"));
        assert!(version_compare(CompareOp::Equal, "1.2", "1.2.0"));
        assert!(version_compare(CompareOp::Greater, "3.28.1", "3.28"));
    }

    #[test]
    fn numbers() {
        assert_eq!(strtod_full("0x10"), Some(16.0));
        assert_eq!(strtod_full("1e3"), Some(1000.0));
        assert_eq!(strtod_full("1a"), None);
        assert_eq!(scan_double(" 5abc"), Some(5.0));
    }
}

#[cfg(test)]
mod relative_path_tests {
    use super::relative_path;

    #[test]
    fn kwsys_relative_path() {
        assert_eq!(relative_path("/a/b", "/a/b"), "");
        assert_eq!(relative_path("/a/b", "/a/b/./c"), "c");
        assert_eq!(relative_path("/a/b/c", "/a"), "../../");
        assert_eq!(relative_path("/a/b", "/a/x/y"), "../x/y");
        assert_eq!(relative_path("/a", "/x"), "../x");
        assert_eq!(relative_path("rel", "/x"), "");
        assert_eq!(relative_path("/a/b/../c", "/a/c/d"), "d");
    }
}
