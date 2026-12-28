//! Optional reuse of `try_compile` build results between build trees.
//!
//! Most of a fresh configure is spent compiling the same small feature checks
//! that an earlier configure already compiled.  With `CMAKE_RUST_CHECK_CACHE`
//! naming a directory, the outcome of such a build (exit code, output text and
//! the linked file) is stored there and replayed when nothing it could depend
//! on has changed.  Without the variable nothing here runs.
//!
//! A failed check is as important as a successful one, and it depends on files
//! that do not exist yet.  So the key does not follow a dependency list; it
//! covers everything the build can search:
//!
//! - the generated Ninja files and the check's sources;
//! - every file and directory those Ninja files name;
//! - all headers below the implicit include directories, and the entries of
//!   the implicit link directories and the linker's own default directories;
//! - the compiler, assembler and linkers, the toolchain programs in the
//!   `PATH` directories, and the environment variables those tools read.
//!
//! Anything that cannot be accounted for is built normally and not stored.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::interp::Interp;

/// Bump when the key or the entry layout changes.
const FORMAT: &str = "cmake-rust check cache 2";
/// Files up to this size are identified by content instead of time stamp.
const CONTENT_LIMIT: u64 = 256 * 1024;
const ARTIFACT_LIMIT: u64 = 16 * 1024 * 1024;
/// Include directories of the project itself are read again for every check.
const PROJECT_TREE_LIMIT: usize = 4000;
const SYSTEM_TREE_LIMIT: usize = 200_000;

const SCRATCH: &str = "\u{1}S";
const SCRATCH_NAME: &str = "\u{1}N";
const TARGET: &str = "\u{1}T";
const BINARY: &str = "\u{1}B";

/// Directories GNU ld and lld search without being told to, and header
/// directories a compiler does not report while they are missing.
const DEFAULT_LINK_DIRS: [&str; 10] = [
    "/usr/local/lib/x86_64-linux-gnu",
    "/usr/local/lib/aarch64-linux-gnu",
    "/usr/local/lib",
    "/usr/local/lib64",
    "/lib/x86_64-linux-gnu",
    "/lib/aarch64-linux-gnu",
    "/lib",
    "/lib64",
    "/usr/lib",
    "/usr/lib64",
];
const DEFAULT_INCLUDE_DIRS: [&str; 2] = ["/usr/local/include", "/usr/include"];

/// Variables read by GCC, Clang, binutils, Ninja, common compiler wrappers
/// and the message catalogs.
const ENVIRONMENT: [&str; 21] = [
    "CPATH",
    "C_INCLUDE_PATH",
    "CPLUS_INCLUDE_PATH",
    "OBJC_INCLUDE_PATH",
    "LIBRARY_PATH",
    "COMPILER_PATH",
    "GNUTARGET",
    "LDEMULATION",
    "COLLECT_NO_DEMANGLE",
    "SOURCE_DATE_EPOCH",
    "DEPENDENCIES_OUTPUT",
    "SUNPRO_DEPENDENCIES",
    "PATH",
    "LANG",
    "LANGUAGE",
    "SDKROOT",
    "SYSROOT",
    "CONDA_PREFIX",
    "CONDA_BUILD_SYSROOT",
    "QEMU_LD_PREFIX",
    "CLICOLOR_FORCE",
];
const ENVIRONMENT_PREFIXES: [&str; 10] = [
    "LC_", "LD_", "GCC_", "CCC_", "CLANG_", "NINJA_", "NIX_", "CCACHE_", "DISTCC_", "ASAN_",
];

/// Failures with one of these texts say something about the machine at that
/// moment and not about the check.
const TRANSIENT: [&str; 11] = [
    "No space left",
    "annot allocate memory",
    "out of memory",
    "internal compiler error",
    "Killed",
    "Terminated",
    "terminated by signal",
    "Permission denied",
    "Too many open files",
    "temporarily unavailable",
    "ninja: error",
];

#[derive(serde::Serialize, serde::Deserialize)]
struct Header {
    code: i32,
    text: String,
    /// The linked file's path, with the names above replaced.
    artifact: Option<String>,
    mode: u32,
    target: String,
    scratch_name: String,
    /// Set when the linked file names the build tree it was made for.
    binary_dir: Option<String>,
}

struct Tree {
    digest: [u8; 32],
    directories: Vec<(PathBuf, i128)>,
}

/// Words in the names of programs that GCC and Clang start or search for.
const TOOLCHAIN_WORDS: [&str; 25] = [
    "as", "ld", "lld", "mold", "gold", "wild", "collect", "real", "cc", "c++", "cpp", "gcc", "g++",
    "clang", "clang++", "llvm", "lto", "nm", "ar", "ranlib", "strip", "objcopy", "dwp", "sh",
    "ninja",
];

/// Texts found in the GCC and Clang drivers and not in programs that stand in
/// for them, such as ccache.
const DRIVER_MARKS: [&[u8]; 2] = [b"COLLECT_GCC", b"CCC_OVERRIDE_OPTIONS"];

/// System directories already read by this process.
static TREES: Mutex<Option<HashMap<(PathBuf, bool), Tree>>> = Mutex::new(None);

pub struct Check<'a> {
    pub scratch: &'a str,
    pub target: &'a str,
    pub home_source: &'a str,
    pub home_binary: &'a str,
}

pub struct Pending {
    directory: PathBuf,
    key: String,
}

fn directory() -> Option<PathBuf> {
    std::env::var_os("CMAKE_RUST_CHECK_CACHE")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

pub fn enabled() -> bool {
    directory().is_some()
}

fn log(directory: &Path, event: &str, detail: &str) {
    if std::env::var_os("CMAKE_RUST_CHECK_CACHE_LOG").is_none() {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("log"))
    {
        let _ = writeln!(file, "{event} {detail}");
    }
}

/// Returns the stored result, or what `store` needs to keep the new one.
/// `Err(None)` means this check cannot be cached.
pub fn look_up(inner: &Interp, check: &Check) -> Result<(i32, String), Option<Pending>> {
    let Some(directory) = directory() else {
        return Err(None);
    };
    let key = match key(inner, check) {
        Ok(key) => key,
        Err(reason) => {
            log(&directory, "skip", &reason);
            return Err(None);
        }
    };
    let pending = Pending { directory, key };
    match replay(&pending, check) {
        Some(result) => {
            log(&pending.directory, "hit", &pending.key);
            Ok(result)
        }
        None => {
            log(&pending.directory, "miss", &pending.key);
            Err(Some(pending))
        }
    }
}

fn entry(pending: &Pending) -> PathBuf {
    let (first, rest) = pending.key.split_at(2);
    pending.directory.join(first).join(rest)
}

fn replay(pending: &Pending, check: &Check) -> Option<(i32, String)> {
    let data = std::fs::read(entry(pending)).ok()?;
    let end = data.iter().position(|byte| *byte == b'\n')?;
    let header: Header = serde_json::from_slice(&data[..end]).ok()?;
    if let Some(artifact) = &header.artifact {
        if header
            .binary_dir
            .as_deref()
            .is_some_and(|dir| dir != check.home_binary)
        {
            return None;
        }
        let name = scratch_name(check.scratch);
        // The generated names have a fixed length, so replacing them keeps
        // every offset in the linked file.
        if header.target.len() != check.target.len() || header.scratch_name.len() != name.len() {
            return None;
        }
        let mut blob = data[end + 1..].to_vec();
        replace_same_length(&mut blob, header.target.as_bytes(), check.target.as_bytes());
        replace_same_length(&mut blob, header.scratch_name.as_bytes(), name.as_bytes());
        let path = expand(artifact, check);
        if !path.starts_with(&format!("{}/", check.scratch)) || path.contains("/../") {
            return None;
        }
        std::fs::create_dir_all(Path::new(&path).parent()?).ok()?;
        std::fs::write(&path, blob).ok()?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(header.mode)).ok()?;
    }
    Some((header.code, expand(&header.text, check)))
}

/// Keeps the result of a build that `look_up` did not know.
pub fn store(pending: &Pending, check: &Check, code: i32, text: &str) {
    if let Err(reason) = try_store(pending, check, code, text) {
        log(&pending.directory, "unstored", &reason);
    }
}

fn try_store(pending: &Pending, check: &Check, code: i32, text: &str) -> Result<(), String> {
    if text.contains('\u{1}') {
        return Err("control character in the output".into());
    }
    if code != 0
        && let Some(found) = TRANSIENT.iter().find(|item| text.contains(**item))
    {
        return Err(format!("transient failure: {found}"));
    }
    let mut header = Header {
        code,
        text: contract(text, check),
        artifact: None,
        mode: 0,
        target: check.target.to_owned(),
        scratch_name: scratch_name(check.scratch).to_owned(),
        binary_dir: None,
    };
    let mut blob = Vec::new();
    if code == 0 {
        let location = std::fs::read_to_string(format!("{}/{}_loc", check.scratch, check.target))
            .map_err(|error| format!("no output location: {error}"))?;
        let location = location.lines().next().unwrap_or_default();
        if !location.starts_with(&format!("{}/", check.scratch)) {
            return Err("output outside the scratch directory".into());
        }
        let metadata = std::fs::metadata(location).map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.len() > ARTIFACT_LIMIT {
            return Err("output is not a small file".into());
        }
        blob = std::fs::read(location).map_err(|error| error.to_string())?;
        header.artifact = Some(contract(location, check));
        header.mode = metadata.permissions().mode() & 0o777;
        if find(&blob, check.home_binary.as_bytes()).is_some() {
            header.binary_dir = Some(check.home_binary.to_owned());
        }
    }
    let path = entry(pending);
    let parent = path.parent().ok_or("no parent")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut data = serde_json::to_vec(&header).map_err(|error| error.to_string())?;
    data.push(b'\n');
    data.append(&mut blob);
    // Other configures may read the entry at any time.
    let temporary = parent.join(format!(
        ".{}.{}",
        std::process::id(),
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    std::fs::write(&temporary, data)
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| error.to_string())
}

fn scratch_name(scratch: &str) -> &str {
    scratch.rsplit('/').next().unwrap_or(scratch)
}

fn contract(text: &str, check: &Check) -> String {
    text.replace(check.scratch, SCRATCH)
        .replace(scratch_name(check.scratch), SCRATCH_NAME)
        .replace(check.target, TARGET)
        .replace(check.home_binary, BINARY)
}

fn expand(text: &str, check: &Check) -> String {
    text.replace(SCRATCH, check.scratch)
        .replace(SCRATCH_NAME, scratch_name(check.scratch))
        .replace(TARGET, check.target)
        .replace(BINARY, check.home_binary)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len().max(1))
        .position(|window| window == needle)
}

fn replace_same_length(data: &mut [u8], from: &[u8], to: &[u8]) {
    let mut start = 0;
    while let Some(offset) = find(&data[start..], from) {
        let at = start + offset;
        data[at..at + to.len()].copy_from_slice(to);
        start = at + to.len();
    }
}

struct Key<'a> {
    hash: Sha256,
    check: &'a Check<'a>,
}

impl Key<'_> {
    fn add(&mut self, tag: &str, value: &[u8]) {
        for part in [tag.as_bytes(), value] {
            self.hash.update((part.len() as u64).to_le_bytes());
            self.hash.update(part);
        }
    }

    fn is_project_path(&self, path: &Path) -> bool {
        [self.check.home_source, self.check.home_binary]
            .iter()
            .any(|root| path.starts_with(root))
    }

    /// Identifies one file or directory named by the build.
    fn add_path(&mut self, path: &Path, recursive: bool) -> Result<(), String> {
        let name = contract(&path.to_string_lossy(), self.check);
        let Ok(metadata) = std::fs::metadata(path) else {
            self.add("missing", name.as_bytes());
            return Ok(());
        };
        if metadata.is_file() {
            self.add("file", name.as_bytes());
            let identity = file_identity(path, &metadata, true)?;
            self.add("identity", &identity);
        } else if metadata.is_dir() {
            let project = self.is_project_path(path);
            let digest = if project {
                read_tree(path, recursive, true, PROJECT_TREE_LIMIT)?.digest
            } else {
                system_tree(path, recursive)?
            };
            self.add("directory", name.as_bytes());
            self.add("entries", &digest);
        } else {
            return Err(format!("{} is a special file", path.display()));
        }
        Ok(())
    }
}

fn modified(metadata: &std::fs::Metadata) -> i128 {
    i128::from(metadata.mtime()) * 1_000_000_000 + i128::from(metadata.mtime_nsec())
}

fn file_identity(
    path: &Path,
    metadata: &std::fs::Metadata,
    content: bool,
) -> Result<Vec<u8>, String> {
    if content && metadata.len() <= CONTENT_LIMIT {
        let data = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        return Ok(Sha256::digest(data).to_vec());
    }
    let mut identity = metadata.len().to_le_bytes().to_vec();
    identity.extend(modified(metadata).to_le_bytes());
    Ok(identity)
}

fn read_tree(root: &Path, recursive: bool, content: bool, limit: usize) -> Result<Tree, String> {
    let mut hash = Sha256::new();
    let mut directories = Vec::new();
    let mut visited = HashSet::new();
    let mut pending = vec![root.to_owned()];
    let mut count = 0;
    while let Some(directory) = pending.pop() {
        let failed = |error: std::io::Error| format!("{}: {error}", directory.display());
        let metadata = std::fs::metadata(&directory).map_err(failed)?;
        // Taken before the entries are read, so a later change is noticed.
        directories.push((directory.clone(), modified(&metadata)));
        if !visited.insert((metadata.dev(), metadata.ino())) {
            continue;
        }
        let mut entries = std::fs::read_dir(&directory)
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(failed)?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        count += entries.len();
        if count > limit {
            return Err(format!("{} has too many files", root.display()));
        }
        for entry in entries {
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap_or(&path);
            hash.update(relative.as_os_str().as_bytes());
            hash.update([0]);
            // Follows links: a compiler reads what they point to.
            match std::fs::metadata(&path) {
                Ok(metadata) if metadata.is_dir() => {
                    hash.update(b"d");
                    if recursive {
                        pending.push(path);
                    }
                }
                Ok(metadata) => {
                    hash.update(b"f");
                    hash.update(file_identity(
                        &path,
                        &metadata,
                        content && metadata.is_file(),
                    )?);
                }
                Err(_) => hash.update(b"broken"),
            }
        }
    }
    Ok(Tree {
        digest: hash.finalize().into(),
        directories,
    })
}

/// Reads a directory outside the project once per process, then only checks
/// that no directory below it gained, lost or replaced an entry.
fn system_tree(path: &Path, recursive: bool) -> Result<[u8; 32], String> {
    let mut guard = TREES.lock().map_err(|error| error.to_string())?;
    let trees = guard.get_or_insert_with(HashMap::new);
    let slot = (path.to_owned(), recursive);
    if let Some(tree) = trees.get(&slot)
        && tree.directories.iter().all(|(directory, time)| {
            std::fs::metadata(directory).is_ok_and(|metadata| modified(&metadata) == *time)
        })
    {
        return Ok(tree.digest);
    }
    let tree = read_tree(path, recursive, false, SYSTEM_TREE_LIMIT)?;
    let digest = tree.digest;
    trees.insert(slot, tree);
    Ok(digest)
}

/// Whether a compiler is GCC's or Clang's own driver.  Anything else, such as
/// a shell script, may run any program in `PATH`.
fn is_driver(compiler: &Path) -> bool {
    static KNOWN: Mutex<Option<HashMap<(PathBuf, i128), bool>>> = Mutex::new(None);
    let Ok(metadata) = std::fs::metadata(compiler) else {
        return false;
    };
    let Ok(mut guard) = KNOWN.lock() else {
        return false;
    };
    *guard
        .get_or_insert_with(HashMap::new)
        .entry((compiler.to_owned(), modified(&metadata)))
        .or_insert_with(|| {
            std::fs::read(compiler).is_ok_and(|data| {
                data.starts_with(b"\x7fELF")
                    && DRIVER_MARKS.iter().any(|mark| find(&data, mark).is_some())
            })
        })
}

fn is_toolchain_name(name: &str) -> bool {
    name.split(['-', '_', '.']).any(|word| {
        let word = word.trim_end_matches(|c: char| c.is_ascii_digit());
        TOOLCHAIN_WORDS.contains(&word)
    })
}

/// The toolchain programs in one `PATH` directory, sorted by name.
fn toolchain_programs(directory: &Path) -> Vec<PathBuf> {
    type Listing = (i128, Vec<PathBuf>);
    static LISTINGS: Mutex<Option<HashMap<PathBuf, Listing>>> = Mutex::new(None);
    let Ok(metadata) = std::fs::metadata(directory) else {
        return Vec::new();
    };
    let time = modified(&metadata);
    let mut guard = LISTINGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let listings = guard.get_or_insert_with(HashMap::new);
    if let Some((listed, programs)) = listings.get(directory)
        && *listed == time
    {
        return programs.clone();
    }
    let mut programs: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| is_toolchain_name(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    programs.sort();
    listings.insert(directory.to_owned(), (time, programs.clone()));
    programs
}

/// The statements of build.ninja that a check's build can run.
fn relevant_statements(ninja: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in ninja.lines() {
        if line.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            skipping = ["edit_cache", "rebuild_cache", "list_install_components"]
                .iter()
                .any(|name| line.starts_with(&format!("build CMakeFiles/{name}.util:")));
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Every absolute path in the Ninja files.  The flag says whether the
/// compiler can look below it for headers.
fn named_paths(text: &str) -> Result<BTreeMap<PathBuf, bool>, String> {
    let mut paths = BTreeMap::new();
    for line in text.lines() {
        // A path with a space is spelled several ways here (Ninja, shell);
        // none of them is worth guessing.
        if line.contains("\\ ") || line.contains("$ ") {
            return Err("a path or argument contains a space".into());
        }
        for quote in ['"', '\''] {
            if line
                .split(quote)
                .skip(1)
                .step_by(2)
                .any(|part| part.contains('/') && part.contains(' '))
            {
                return Err("a quoted path contains a space".into());
            }
        }
        let mut after_include = false;
        for word in line.split_whitespace() {
            let word = word.replace("$:", ":").replace("$$", "$");
            let includes = after_include
                || [
                    "-I",
                    "-isystem",
                    "-iquote",
                    "-idirafter",
                    "-iframework",
                    "-F",
                ]
                .iter()
                .any(|flag| word.starts_with(flag))
                || word.contains("sysroot");
            after_include = matches!(
                word.as_str(),
                "-I" | "-isystem" | "-iquote" | "-idirafter" | "-iframework" | "-F" | "-isysroot"
            );
            for part in word.split(['=', ',', ':', ';', '"', '\'', '(', ')', '<', '>', '|', '&']) {
                let Some(start) = part.find('/') else {
                    continue;
                };
                // "a/b" is relative to the scratch directory.
                let flag = &part[..start];
                if flag.ends_with("..") || part.contains("/../") {
                    return Err(format!("relative path {part}"));
                }
                if !(flag.is_empty() || flag.starts_with('-') || flag.starts_with('@')) {
                    continue;
                }
                let path = PathBuf::from(&part[start..]);
                if path == Path::new("/") {
                    continue;
                }
                *paths.entry(path).or_insert(false) |= includes;
            }
        }
    }
    Ok(paths)
}

/// The languages whose compiler or linker the check's rules run.
fn rule_languages(ninja: &str, target: &str) -> Result<BTreeSet<String>, String> {
    let mut languages = BTreeSet::new();
    for line in ninja.lines() {
        let Some(rule) = line.strip_prefix("rule ") else {
            continue;
        };
        if !rule.contains(target) {
            continue;
        }
        let language = [
            "_COMPILER__",
            "_EXECUTABLE_LINKER__",
            "_STATIC_LIBRARY_LINKER__",
        ]
        .iter()
        .find_map(|kind| rule.split_once(kind))
        .ok_or_else(|| format!("rule {}", rule.replace(target, "")))?
        .0;
        languages.insert(language.to_owned());
    }
    if languages.is_empty() {
        return Err("no compiler rule".into());
    }
    Ok(languages)
}

/// Whether a source can name a file that the compiler looks for next to it.
/// Anything other than a plain `#include <name>` counts.
fn includes_neighbours(source: &[u8]) -> bool {
    if ["__has_include", "%:", "??="]
        .iter()
        .any(|text| find(source, text.as_bytes()).is_some())
    {
        return true;
    }
    source.split(|byte| *byte == b'\n').any(|line| {
        line.trim_ascii_start()
            .strip_prefix(b"#")
            .map(<[u8]>::trim_ascii_start)
            .is_some_and(|directive| {
                let reads_file = ["include", "import", "embed"]
                    .iter()
                    .any(|name| directive.starts_with(name.as_bytes()));
                reads_file && find(directive, b"<").is_none()
                    || directive.trim_ascii_end().ends_with(b"\\")
            })
    })
}

fn scratch_files(root: &Path, directory: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            scratch_files(root, &path, out)?;
            continue;
        }
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let name = relative.to_string_lossy();
        // Written for CMake itself; Ninja and the compiler do not read them.
        let ignored = matches!(
            name.as_ref(),
            "CMakeCache.txt"
                | "CMakeLists.txt"
                | "cmake_install.cmake"
                | "build.ninja"
                | "CMakeFiles/rules.ninja"
                | "CMakeFiles/InstallScripts.json"
                | "CMakeFiles/TargetDirectories.txt"
                | "CMakeFiles/cmake.check_cache"
        ) || name.ends_with("_loc")
            || name.ends_with("Targets.cmake");
        if !ignored {
            out.push(path);
        }
    }
    Ok(())
}

fn key(inner: &Interp, check: &Check) -> Result<String, String> {
    if check.target.is_empty()
        || !(check.scratch.contains("/CMakeScratch/TryCompile-")
            || check.scratch.ends_with("/CMakeFiles/CMakeTmp"))
    {
        return Err("not a generated scratch project".into());
    }
    let scratch = Path::new(check.scratch);
    // Results left by an earlier build in the same directory would be used
    // by Ninja, so only a fresh directory has a predictable outcome.
    if scratch.join(".ninja_log").exists() {
        return Err("the scratch directory was built before".into());
    }
    let mut key = Key {
        hash: Sha256::new(),
        check,
    };
    key.add("format", FORMAT.as_bytes());
    key.add("version", env!("CARGO_PKG_VERSION").as_bytes());

    let read = |name: &str| {
        std::fs::read(scratch.join(name))
            .map_err(|error| format!("{name}: {error}"))
            .and_then(|data| String::from_utf8(data).map_err(|_| format!("{name} is not UTF-8")))
    };
    let ninja = format!(
        "{}\n{}",
        relevant_statements(&read("build.ninja")?),
        relevant_statements(&read("CMakeFiles/rules.ninja")?)
    );
    if ninja.contains('\u{1}') {
        return Err("control character in build.ninja".into());
    }
    key.add("ninja", contract(&ninja, check).as_bytes());

    // The languages must be known well enough to list what they search.
    let mut include_dirs: BTreeSet<String> = DEFAULT_INCLUDE_DIRS
        .iter()
        .map(|dir| (*dir).to_owned())
        .collect();
    let mut link_dirs: BTreeSet<String> = DEFAULT_LINK_DIRS
        .iter()
        .map(|dir| (*dir).to_owned())
        .collect();
    let mut tools: BTreeSet<String> = BTreeSet::new();
    let mut plain = true;
    for language in &rule_languages(&ninja, check.target)? {
        if !matches!(language.as_str(), "C" | "CXX" | "OBJC" | "OBJCXX" | "ASM") {
            return Err(format!("language {language}"));
        }
        let get = |suffix: &str| inner.get_safe(&format!("CMAKE_{language}_{suffix}"));
        let id = get("COMPILER_ID");
        if !matches!(id.as_str(), "GNU" | "Clang") {
            return Err(format!("{language} compiler {id:?}"));
        }
        let implicit_links = get("IMPLICIT_LINK_DIRECTORIES");
        if implicit_links.is_empty() && language != "ASM" {
            return Err(format!("{language} search directories are not known yet"));
        }
        link_dirs.extend(crate::util::expand_list(&implicit_links, false));
        include_dirs.extend(crate::util::expand_list(
            &get("IMPLICIT_INCLUDE_DIRECTORIES"),
            false,
        ));
        let compiler = crate::util::expand_list(&get("COMPILER"), false)
            .into_iter()
            .next();
        plain &= get("COMPILER_LAUNCHER").is_empty()
            && get("LINKER_LAUNCHER").is_empty()
            && compiler
                .as_ref()
                .is_some_and(|compiler| is_driver(Path::new(compiler)));
        tools.extend(compiler);
        key.add(
            "compiler id",
            format!("{id} {}", get("COMPILER_VERSION")).as_bytes(),
        );
    }

    let mut files = Vec::new();
    scratch_files(scratch, scratch, &mut files).map_err(|error| error.to_string())?;
    files.sort();
    for file in files {
        key.add(
            "source",
            contract(&file.to_string_lossy(), check).as_bytes(),
        );
        let data = std::fs::read(&file).map_err(|error| error.to_string())?;
        match String::from_utf8(data) {
            Ok(text) => key.add("text", contract(&text, check).as_bytes()),
            Err(error) => key.add("bytes", error.as_bytes()),
        }
    }

    for (path, headers) in named_paths(&ninja)? {
        if path.starts_with(scratch) {
            continue;
        }
        key.add_path(&path, headers)?;
        // A source can include files next to it.
        if let Some(parent) = path.parent()
            && key.is_project_path(&path)
            && path.is_file()
            && std::fs::read(&path).map_or(true, |source| includes_neighbours(&source))
        {
            key.add_path(parent, false)?;
        }
    }
    for dir in &include_dirs {
        key.add_path(Path::new(dir), true)?;
    }
    for dir in &link_dirs {
        key.add_path(Path::new(dir), false)?;
    }

    let search: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    for name in [
        "as", "ld", "ld.bfd", "ld.gold", "ld.lld", "ld.mold", "sh", "ninja",
    ] {
        tools.extend(
            search
                .iter()
                .map(|dir| dir.join(name))
                .find(|path| path.is_file())
                .map(|path| path.to_string_lossy().into_owned()),
        );
    }
    for tool in &tools {
        // /usr/bin/cc is usually a link into /etc/alternatives.
        let real = std::fs::canonicalize(tool).map_err(|error| format!("{tool}: {error}"))?;
        key.add("tool", tool.as_bytes());
        key.add_path(&real, false)?;
    }
    for dir in &search {
        key.add("PATH entry", dir.as_os_str().as_bytes());
        if plain {
            for program in toolchain_programs(dir) {
                key.add("program", program.as_os_str().as_bytes());
                if let Ok(metadata) = std::fs::metadata(&program) {
                    key.add("identity", &file_identity(&program, &metadata, false)?);
                }
            }
        } else {
            let time = std::fs::metadata(dir).map_or(0, |metadata| modified(&metadata));
            key.add("time", &time.to_le_bytes());
        }
    }

    let environment: BTreeMap<_, _> = std::env::vars_os()
        .filter(|(name, _)| {
            ENVIRONMENT.iter().any(|item| name == OsStr::new(item))
                || ENVIRONMENT_PREFIXES
                    .iter()
                    .any(|prefix| name.as_bytes().starts_with(prefix.as_bytes()))
        })
        .collect();
    for (name, value) in &environment {
        key.add("variable", name.as_bytes());
        key.add("value", value.as_bytes());
    }

    Ok(key
        .hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolchain_names() {
        for name in [
            "ld",
            "x86_64-linux-gnu-ld.bfd",
            "clang++-18",
            "gcc14",
            "ld64.lld",
            "llvm-ar",
            "real-ld",
            "c++",
        ] {
            assert!(is_toolchain_name(name), "{name}");
        }
        for name in ["rm", "node", "python3.13", "less", "unrelated"] {
            assert!(!is_toolchain_name(name), "{name}");
        }
        assert!(!is_driver(Path::new("/bin/sh")));
    }

    #[test]
    fn named_paths_reads_flags_and_rejects_spaces() {
        let paths = named_paths(
            "  FLAGS = -O2 -I/opt/a/include -isystem /opt/b/include -DDIR=/opt/c\n  LINK = -L/opt/d -Wl,-rpath,/opt/e /opt/f/libf.so CMakeFiles/x.dir/a.o\n",
        )
        .unwrap();
        let expected: BTreeMap<PathBuf, bool> = [
            ("/opt/a/include", true),
            ("/opt/b/include", true),
            ("/opt/c", false),
            ("/opt/d", false),
            ("/opt/e", false),
            ("/opt/f/libf.so", false),
        ]
        .into_iter()
        .map(|(path, headers)| (PathBuf::from(path), headers))
        .collect();
        assert_eq!(paths, expected);
        assert!(named_paths("  FLAGS = -I\"/opt/a b/include\"\n").is_err());
        assert!(named_paths("  FLAGS = -I/opt/a\\ b\n").is_err());
        assert!(named_paths("build x: CC /opt/a$ b.c\n").is_err());
        assert!(named_paths("  FLAGS = -I../include\n").is_err());
    }

    #[test]
    fn a_tree_digest_follows_new_changed_and_removed_files() {
        let root = std::env::temp_dir().join(format!("check-cache-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.h"), "1").unwrap();
        let digest = || read_tree(&root, true, true, 100).unwrap().digest;
        let first = digest();
        assert_eq!(first, digest());
        std::fs::write(root.join("sub/a.h"), "2").unwrap();
        assert_ne!(first, digest());
        std::fs::write(root.join("sub/a.h"), "1").unwrap();
        assert_eq!(first, digest());
        std::fs::write(root.join("sub/b.h"), "").unwrap();
        assert_ne!(first, digest());
        std::fs::remove_file(root.join("sub/b.h")).unwrap();
        assert_eq!(first, digest());
        assert!(read_tree(&root, true, true, 1).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
