//! `cm::PathResolver` (cmPathResolver.cxx), and the
//! `cmSystemTools` entry points built on it (`ToNormalizedPathOnDisk`
//! with `ResolveTildePath`).

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Symlinks {
    #[allow(dead_code)]
    None,
    /// Resolve a symlink only when a following `..` would step out of it.
    Lazy,
    Eager,
}

#[derive(Clone, Copy)]
pub struct Policy {
    pub symlinks: Symlinks,
    pub existence_required: bool,
    /// Match the on-disk spelling of existing components. Upstream enables
    /// this for Logical/Real/Case paths on Windows and macOS.
    pub actual_case: bool,
}

/// `Policies::LogicalPath`.
pub const LOGICAL_PATH: Policy = Policy {
    symlinks: Symlinks::Lazy,
    existence_required: false,
    actual_case: cfg!(any(windows, target_os = "macos")),
};
/// `Policies::RealPath` (ported with the full policy set; unused so far).
#[allow(dead_code)]
pub const REAL_PATH: Policy = Policy {
    symlinks: Symlinks::Eager,
    existence_required: true,
    actual_case: cfg!(any(windows, target_os = "macos")),
};
/// `Policies::CasePath`.
#[allow(dead_code)]
pub const CASE_PATH: Policy = Policy {
    symlinks: Symlinks::None,
    existence_required: false,
    actual_case: cfg!(any(windows, target_os = "macos")),
};
/// `Policies::NaivePath` (and `CasePath` off Windows and macOS).
#[allow(dead_code)]
pub const NAIVE_PATH: Policy = Policy {
    symlinks: Symlinks::None,
    existence_required: false,
    actual_case: false,
};

const MAX_SYMBOLIC_LINKS: usize = 32;

enum Control {
    Continue(usize),
    Restart,
    Error(i32),
}

struct Impl {
    policy: Policy,
    p: String,
    symlink_depth: usize,
}

fn read_link(path: &str) -> Result<Option<String>, i32> {
    match std::fs::read_link(crate::bytes::path(path)) {
        Ok(target) => Ok(Some(crate::bytes::decode_os(target.as_os_str()))),
        Err(error) => Err(error.raw_os_error().unwrap_or(libc::EINVAL)),
    }
}

fn path_exists(path: &str) -> bool {
    // lstat-like existence: symlink_metadata does not follow the final link.
    std::fs::symlink_metadata(crate::bytes::path(path)).is_ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    None,
    Posix,
    Drive,
    Network,
}

fn classify_root(path: &str) -> Root {
    if cfg!(windows) {
        let bytes = path.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return Root::Drive;
        }
        if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1] == b'/' && bytes[2] != b'/' {
            return Root::Network;
        }
    }
    if path.starts_with('/') {
        Root::Posix
    } else {
        Root::None
    }
}

#[cfg(windows)]
fn working_directory_on_drive(letter: char) -> String {
    let valid = |path: &str| {
        let mut chars = path.chars();
        let drive = chars.next().unwrap_or_default();
        chars.next() == Some(':')
            && chars.next() == Some('/')
            && drive.eq_ignore_ascii_case(&letter)
    };
    // cmd.exe records per-drive working directories in variables such as
    // "=C:". Rust can read them even though they cannot be assigned in
    // ordinary POSIX-like environments.
    if let Ok(mut dir) = std::env::var(format!("={letter}:")) {
        dir = dir.replace('\\', "/");
        if valid(&dir) {
            let mut dir = format!("{letter}{}", &dir[1..]);
            if !dir.ends_with('/') {
                dir.push('/');
            }
            return dir;
        }
    }
    let current = logical_working_directory().replace('\\', "/");
    if valid(&current) {
        let mut dir = format!("{letter}{}", &current[1..]);
        if !dir.ends_with('/') {
            dir.push('/');
        }
        return dir;
    }
    format!("{letter}:/")
}

#[cfg(windows)]
fn read_name(path: &str) -> Result<String, i32> {
    // ReadNameOnDisk on Windows uses FileNameInfo. Reading the parent and
    // performing a case-insensitive comparison exposes the same on-disk
    // spelling for ordinary files, including symlink components.
    let trimmed = path.trim_end_matches('/');
    let Some((parent, leaf)) = trimmed.rsplit_once('/') else {
        return Err(libc::ENOENT);
    };
    let parent_storage;
    let parent = if parent.is_empty() {
        "/"
    } else if parent.ends_with(':') {
        parent_storage = format!("{parent}/");
        &parent_storage
    } else {
        parent
    };
    let entries = std::fs::read_dir(crate::bytes::path(parent))
        .map_err(|error| error.raw_os_error().unwrap_or(libc::ENOENT))?;
    for entry in entries.flatten() {
        let name = crate::bytes::decode_os(&entry.file_name());
        if name.eq_ignore_ascii_case(leaf) {
            return Ok(name);
        }
    }
    Err(libc::ENOENT)
}

/// `ReadNameOnDisk` on Darwin asks the kernel for the on-disk spelling.
#[cfg(target_os = "macos")]
fn read_name(path: &str) -> Result<String, i32> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::MetadataExt;

    let errno = |error: std::io::Error| error.raw_os_error().unwrap_or(libc::ENOENT);
    let metadata = std::fs::symlink_metadata(crate::bytes::path(path)).map_err(errno)?;
    if !metadata.is_dir() && metadata.nlink() >= 2 {
        // F_GETPATH can choose another name for a multiply linked inode.
        let (parent, leaf) = path.rsplit_once('/').ok_or(libc::ENOENT)?;
        let parent = if parent.is_empty() { "/" } else { parent };
        for entry in std::fs::read_dir(crate::bytes::path(parent)).map_err(errno)? {
            let name = crate::bytes::decode_os(&entry.map_err(errno)?.file_name());
            if name.eq_ignore_ascii_case(leaf) {
                return Ok(name);
            }
        }
        return Err(libc::ENOENT);
    }
    let path = std::ffi::CString::new(crate::bytes::encode(path)).map_err(|_| libc::EINVAL)?;
    // SAFETY: path is NUL-terminated, and O_SYMLINK opens the link itself.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_SYMLINK | libc::O_RDONLY) };
    if fd < 0 {
        return Err(errno(std::io::Error::last_os_error()));
    }
    // SAFETY: a successful open returned a newly owned descriptor.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut raw = [0u8; libc::MAXPATHLEN as usize + 1];
    // SAFETY: the descriptor is live and the output buffer holds MAXPATHLEN
    // bytes plus a terminating NUL.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, raw.as_mut_ptr()) } < 0 {
        return Err(errno(std::io::Error::last_os_error()));
    }
    let value = std::ffi::CStr::from_bytes_until_nul(&raw).map_err(|_| libc::EIO)?;
    Ok(crate::util::filename_name(&crate::bytes::decode(value.to_bytes())).to_owned())
}

impl Impl {
    /// `ImplBase::ReadSymlink`.
    fn read_symlink(&mut self, path: &str) -> Result<Option<String>, i32> {
        match read_link(path) {
            Ok(target) => {
                self.symlink_depth += 1;
                if self.symlink_depth >= MAX_SYMBOLIC_LINKS {
                    return Err(libc::ELOOP);
                }
                Ok(target.filter(|target| !target.is_empty()))
            }
            // The path was not a symlink.
            Err(libc::EINVAL) => Ok(None),
            #[cfg(windows)]
            Err(4390) => Ok(None),
            Err(code) => Err(code),
        }
    }

    /// `ImplBase::ResolveSymlink`.
    fn resolve_symlink(
        &mut self,
        root: Root,
        slash: usize,
        next_slash: usize,
        target: String,
    ) -> Control {
        let target = target.replace('\\', "/");
        let target_root = classify_root(&target);
        if target_root == Root::None {
            // A symlink to a relative path: "*/link/" => "*/dest/".
            self.p.replace_range(slash + 1..next_slash, &target);
            return Control::Continue(slash);
        }
        if cfg!(windows) && root == Root::Drive && target_root == Root::Posix {
            // Preserve the drive when a link on a drive-letter path targets
            // a POSIX-style absolute path: "C:/*/link/" => "C:/dest/".
            self.p.replace_range(2..next_slash, &target);
            return Control::Restart;
        }
        // A symlink to an absolute path: "*/link/" => "/dest/", restart.
        self.p.replace_range(..next_slash, &target);
        Control::Restart
    }

    /// `Impl::ResolveRoot` (and `ResolveRelativePath`).
    fn resolve_root(&mut self) -> Control {
        let root = classify_root(&self.p);
        if root == Root::None {
            let mut cwd = logical_working_directory().replace('\\', "/");
            if classify_root(&cwd) == Root::None {
                cwd.insert(0, '/');
            }
            if !cwd.ends_with('/') {
                cwd.push('/');
            }
            self.p.insert_str(0, &cwd);
            return Control::Restart;
        }
        let mut root_slash = 0;
        if cfg!(windows) && root == Root::Drive {
            if self.p.len() == 2 || self.p.as_bytes().get(2) != Some(&b'/') {
                #[cfg(windows)]
                {
                    let letter = self.p.as_bytes()[0] as char;
                    self.p
                        .replace_range(..2, &working_directory_on_drive(letter));
                }
                return Control::Restart;
            }
            if self.policy.actual_case {
                // Normalize the drive letter to upper case.
                self.p.replace_range(..1, &self.p[..1].to_ascii_uppercase());
            }
            root_slash = 2;
        } else if cfg!(windows) && root == Root::Network {
            root_slash = self.p[2..].find('/').map_or(self.p.len(), |n| n + 2);
            if root_slash == self.p.len() {
                self.p.push('/');
            }
        }
        if self.policy.existence_required && root != Root::Network {
            let path = self.p[..=root_slash].to_owned();
            if !path_exists(&path) {
                self.p = path;
                return Control::Error(libc::ENOENT);
            }
        }
        Control::Continue(root_slash)
    }

    /// `Impl::ResolveComponent`.
    fn resolve_component(&mut self, root: Root, root_slash: usize, mut slash: usize) -> Control {
        let mut next_slash = self.p[slash + 1..]
            .find('/')
            .map_or(self.p.len(), |i| slash + 1 + i);
        let component = self.p[slash + 1..next_slash].to_owned();
        if slash == root_slash {
            if component.is_empty() || component == "." || component == ".." {
                // "//", "/./", "/../" => "/"
                let end = (next_slash + 1).min(self.p.len());
                self.p.replace_range(slash + 1..end, "");
                return Control::Continue(slash);
            }
        } else {
            if component.is_empty() || component == "." {
                // "*//", "*/./" => "*/"
                self.p.replace_range(slash..next_slash, "");
                return Control::Continue(slash);
            }
            if component == ".." {
                // Rewind to the previous component.
                next_slash = slash;
                slash = self.p[..slash].rfind('/').unwrap_or(0);
                if self.policy.symlinks == Symlinks::Lazy {
                    let path = self.p[..next_slash].to_owned();
                    match self.read_symlink(&path) {
                        Ok(Some(target)) => {
                            return self.resolve_symlink(root, slash, next_slash, target);
                        }
                        Ok(None) => {}
                        Err(code) => {
                            if self.policy.existence_required {
                                self.p = path;
                                return Control::Error(code);
                            }
                        }
                    }
                }
                // "*/dir/../" => "*/"
                let end = (next_slash + 4).min(self.p.len());
                self.p.replace_range(slash + 1..end, "");
                return Control::Continue(slash);
            }
        }
        // A named component.
        if self.policy.symlinks == Symlinks::Eager {
            let path = self.p[..next_slash].to_owned();
            match self.read_symlink(&path) {
                Ok(Some(target)) => return self.resolve_symlink(root, slash, next_slash, target),
                Ok(None) => {}
                Err(code) => {
                    if self.policy.existence_required {
                        self.p = path;
                        return Control::Error(code);
                    }
                }
            }
        }
        #[allow(unused_mut)]
        let mut exists = false;
        #[cfg(any(windows, target_os = "macos"))]
        if self.policy.actual_case {
            let path = self.p[..next_slash].to_owned();
            match read_name(&path) {
                Ok(name) => {
                    exists = true;
                    if !name.is_empty() {
                        self.p.replace_range(slash + 1..next_slash, &name);
                        next_slash = slash + 1 + name.len();
                    }
                }
                Err(code) => {
                    if self.policy.existence_required {
                        self.p = path;
                        return Control::Error(code);
                    }
                }
            }
        }
        if self.policy.existence_required && !exists {
            let path = self.p[..next_slash].to_owned();
            if !path_exists(&path) {
                self.p = path;
                return Control::Error(libc::ENOENT);
            }
        }
        Control::Continue(next_slash)
    }

    /// `Impl::ResolvePath`.
    fn resolve_path(&mut self) -> Control {
        let root = classify_root(&self.p);
        let root_slash = match self.resolve_root() {
            Control::Continue(slash) => slash,
            other => return other,
        };
        let mut slash = root_slash;
        while self.p.len() > root_slash + 1 && slash < self.p.len() {
            match self.resolve_component(root, root_slash, slash) {
                Control::Continue(next) => slash = next,
                other => return other,
            }
        }
        Control::Continue(self.p.len())
    }
}

/// `cmSystemTools::GetLogicalWorkingDirectory` (`InitLogicalWorkingDirectory`):
/// PWD normalized on disk when it names the current directory (preserving
/// symlinks), else the physical directory.
pub fn logical_working_directory() -> String {
    let Ok(current) = std::env::current_dir() else {
        return String::new();
    };
    logical_from_pwd(
        std::env::var_os("PWD").map(|value| crate::bytes::decode_os(&value)),
        &current,
    )
}

/// `InitLogicalWorkingDirectory` given PWD and the physical directory.
pub fn logical_from_pwd(pwd: Option<String>, current: &std::path::Path) -> String {
    match pwd {
        Some(pwd)
            if std::path::Path::new(&pwd).is_absolute()
                && std::fs::canonicalize(&pwd).ok().as_deref() == Some(current) =>
        {
            to_normalized_path_on_disk(&pwd)
        }
        _ => current.to_string_lossy().replace('\\', "/"),
    }
}

/// `Resolver<Policy>::Resolve`: the resolved path, or the partial path and
/// the errno of the failure.
pub fn resolve(input: &str, policy: Policy) -> Result<String, (String, i32)> {
    let mut resolver = Impl {
        policy,
        p: input.replace('\\', "/"),
        symlink_depth: 0,
    };
    loop {
        match resolver.resolve_path() {
            Control::Continue(_) => return Ok(resolver.p),
            Control::Restart => continue,
            Control::Error(code) => return Err((resolver.p, code)),
        }
    }
}

/// cmSystemTools.cxx `ResolveTildePath`: `~` or `~/...` from HOME, and
/// `~user/...` from the password database.
pub fn resolve_tilde_path(p: &str) -> String {
    if !p.starts_with('~') {
        return p.to_owned();
    }
    let last = p.find(['/', '\\']).unwrap_or(p.len());
    let home = if last == 1 {
        crate::platform::current_home()
    } else {
        crate::platform::home_of_user(&p[1..last])
    };
    match home {
        Some(home) => format!("{home}{}", &p[last..]),
        None => p.to_owned(),
    }
}

/// `cmSystemTools::ToNormalizedPathOnDisk`: tilde expansion, then the
/// LogicalPath resolver relative to the working directory.
pub fn to_normalized_path_on_disk(p: &str) -> String {
    let p = resolve_tilde_path(p);
    // cmSystemTools uses CasePath on Windows: normalize case without
    // following symlinks. Elsewhere it uses LogicalPath's lazy symlink rule.
    let policy = if cfg!(windows) {
        CASE_PATH
    } else {
        LOGICAL_PATH
    };
    match resolve(&p, policy) {
        Ok(path) | Err((path, _)) => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_working_directory_normalizes_pwd() {
        // InitLogicalWorkingDirectory: ToNormalizedPathOnDisk(PWD).
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let spelled = format!("{}//.", dir.display());
        assert_eq!(
            logical_from_pwd(Some(spelled), &dir),
            dir.to_string_lossy().replace('\\', "/")
        );
        assert_eq!(
            logical_from_pwd(Some("rel".into()), &dir),
            dir.to_string_lossy().replace('\\', "/")
        );
    }

    #[test]
    fn logical_path_normalizes_lexically_without_symlinks() {
        assert_eq!(resolve("/a/./b//c/../d/", NAIVE_PATH).unwrap(), "/a/b/d");
        assert_eq!(resolve("/../x", NAIVE_PATH).unwrap(), "/x");
        assert_eq!(resolve("/", NAIVE_PATH).unwrap(), "/");
        assert_eq!(resolve("//", NAIVE_PATH).unwrap(), "/");
        assert_eq!(resolve("/a/..", NAIVE_PATH).unwrap(), "/");
    }
}
