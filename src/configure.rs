//! Project configuration pipeline (port of `cmake::Run` / `cmake::Configure`
//! / `cmGlobalGenerator::Configure` / `cmMakefile::Configure` for the root
//! directory). The CLI builds a `ConfigureOptions` and calls `configure`.

use std::time::Instant;

use crate::cache::CacheType;
use crate::interp::{Interp, Mode};
use crate::messages::{Frame, MessageType};
use crate::util;

/// One `-D` cache definition from the command line.
#[derive(Clone, Debug)]
pub struct CacheDefinition {
    pub name: String,
    pub value: String,
    /// None when the type was not given (UNINITIALIZED).
    pub kind: Option<CacheType>,
}

/// One command-line argument `cmake::SetCacheArgs` processes.
#[derive(Clone, Debug)]
pub enum CacheArgument {
    /// `-D`, `--toolchain` or `--install-prefix`.
    Define(CacheDefinition),
    /// A `-U` glob pattern.
    Undefine(String),
    /// A `-C` value as given, and the script's full path.
    Preload { value: String, path: String },
    /// An argument that does not parse.
    Error(String),
}

#[derive(Clone, Debug, Default)]
pub struct ConfigureOptions {
    pub source_dir: String,
    pub binary_dir: String,
    pub project_file: Option<String>,
    /// `--vs-solution-file` (cmake::VSSolutionFile), accepted only by
    /// Windows builds with Visual Studio generator support.
    pub vs_solution_file: Option<String>,
    pub generator: Option<String>,
    pub toolset: Option<String>,
    pub platform: Option<String>,
    /// Configure without cmakemain's progress callback (`--system-information`).
    pub no_progress: bool,
    /// The `CMAKE_GENERATOR` environment variable (cmake::EnvironmentGenerator).
    pub environment_generator: Option<String>,
    /// `CMAKE_GENERATOR_INSTANCE`, `_PLATFORM` and `_TOOLSET` from the
    /// environment, honored only when `CMAKE_GENERATOR` is set there.  They
    /// seed the cache but, unlike `-A`/`-T`, never count as "set".
    pub environment_instance: String,
    pub environment_platform: String,
    pub environment_toolset: String,
    /// Cache entries set ahead of the command line: preset variables
    /// (`cmake::ProcessPresetVariables`) or a try_compile project's.
    pub definitions: Vec<CacheDefinition>,
    /// The command line's cache arguments, in order (`cmake::SetCacheArgs`).
    pub cache_args: Vec<CacheArgument>,
    /// `cmake::PrintPresetVariables`/`PrintPresetEnvironment` output,
    /// printed after the cache arguments (with `-C`) are processed.
    pub preset_report: Option<String>,
    pub fresh: bool,
    pub log_level: Option<String>,
    pub log_context: bool,
    pub warn_dev: Option<bool>,
    pub warn_dev_error: Option<bool>,
    pub warn_deprecated: Option<bool>,
    pub warn_deprecated_error: Option<bool>,
    pub warn_uninitialized: bool,
    /// `--check-system-vars`.
    pub check_system_vars: bool,
    /// `--no-warn-unused-cli` (or a preset's "unusedCli": false).
    pub no_warn_unused_cli: bool,
    pub debug_trycompile: bool,
    /// `--debug-output`, `--debug-find`, `--debug-find-pkg`, `--debug-find-var`.
    pub debug: crate::interp::DebugOptions,
    /// `cmake::SetIgnoreCompileWarningAsError` / `SetIgnoreLinkWarningAsError`.
    pub ignore_compile_warning_as_error: bool,
    pub ignore_link_warning_as_error: bool,
    pub trace: bool,
    /// `--trace-expand` (cmake::TraceExpand).
    pub trace_expand: bool,
    /// `--trace-format=json-v1`.
    pub trace_json: bool,
    /// `--trace-source` files.
    pub trace_sources: Vec<String>,
    /// `--trace-redirect` file, already created.
    pub trace_redirect: Option<String>,
    /// `--explain <target> <flag>` request (cmake-rust extension).
    pub explain: Option<(String, String)>,
    /// Configure for a try_compile project (no progress output).
    pub in_try_compile: bool,
    /// `--graphviz=<file>` (or the preset's "graphviz" field).
    pub graphviz: Option<String>,
    /// `--sarif-output=<file>`, validated in the CLI.
    pub sarif_output: Option<String>,
    /// Full invocation, recorded when an instrumentation query is active.
    pub command_args: Vec<String>,
    /// A path argument named an existing build tree whose cache was read
    /// (`cmState::IsCacheLoaded` during argument processing).
    pub cache_loaded: bool,
    /// `--debugger` (cmake::SetDebuggerOn).
    pub debugger_on: bool,
    /// `--debugger-pipe` (cmake::DebuggerPipe): Unix socket path, kept as given.
    pub debugger_pipe: String,
    /// `--debugger-dap-log` (cmake::DebuggerDapLogFile, normalized).
    pub debugger_dap_log: String,
}

impl ConfigureOptions {
    pub fn project_list_file(&self, dir: &str) -> String {
        project_list_file(dir, self.project_file.as_deref().unwrap_or_default())
    }
}

/// `cmake::GetCMakeListFile`: child directories fall back to CMakeLists.txt.
pub(crate) fn project_list_file(dir: &str, name: &str) -> String {
    if !name.is_empty() && name != "CMakeLists.txt" {
        let path = format!("{dir}/{name}");
        if std::path::Path::new(&path).is_file() {
            return path;
        }
    }
    format!("{dir}/CMakeLists.txt")
}

/// `cmSystemTools::Error`.
pub fn system_error(interp: Option<&mut Interp>, message: &str) {
    if let Some(interp) = interp {
        let text = format!("CMake Error: {message}");
        let stack = interp.debug_stack();
        crate::stdio::print_err_then_plain(
            crate::stdio::TermAttr::Normal.bit(),
            &text,
            &format!("{stack}\n"),
        );
        interp.error = true;
    } else {
        crate::cmcmd::error(message);
    }
}

/// Locates the CMake data root (Modules/, Templates/).
pub fn find_cmake_root() -> Option<String> {
    if let Ok(root) = std::env::var("CMAKE_RUST_DATA_ROOT")
        && std::path::Path::new(&root).join("Modules").is_dir()
    {
        return Some(crate::cache::convert_to_unix_slashes(&root));
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let exe = crate::platform::executable_path_string(&exe);
    let bin = std::path::Path::new(&exe).parent()?;
    let prefix = bin.parent()?;
    let candidate = prefix.join(format!(
        "share/cmake-{}.{}",
        crate::interp::VERSION.0,
        crate::interp::VERSION.1
    ));
    if candidate.join("Modules").is_dir() {
        return Some(crate::cache::convert_to_unix_slashes(
            &candidate.to_string_lossy(),
        ));
    }
    None
}

/// `cmake::AddCMakePaths` plus the default definitions every cmMakefile
/// starts with.
pub fn host_executable_suffix() -> &'static str {
    if cfg!(windows) { ".exe" } else { "" }
}

pub fn add_cmake_paths(interp: &mut Interp) {
    let command = interp.cmake_command.clone();
    let directory = util::filename_path(&command);
    let root = interp.cmake_root.clone();
    let exe_suffix = host_executable_suffix();
    let entries = [
        (
            "CMAKE_COMMAND",
            command.clone(),
            "Path to CMake executable.",
        ),
        (
            "CMAKE_CPACK_COMMAND",
            format!("{directory}/cpack{exe_suffix}"),
            "Path to cpack program executable.",
        ),
        (
            "CMAKE_CTEST_COMMAND",
            format!("{directory}/ctest{exe_suffix}"),
            "Path to ctest program executable.",
        ),
        ("CMAKE_ROOT", root, "Path to CMake installation."),
    ];
    for (name, value, help) in entries {
        interp
            .cache
            .add(name, Some(&value), Some(help), CacheType::Internal);
    }
}

pub fn add_default_definitions(interp: &mut Interp) {
    let (major, minor, patch) = crate::interp::VERSION;
    interp.set_def("CMAKE_MAJOR_VERSION", major.to_string());
    interp.set_def("CMAKE_MINOR_VERSION", minor.to_string());
    interp.set_def("CMAKE_PATCH_VERSION", patch.to_string());
    interp.set_def("CMAKE_TWEAK_VERSION", "0");
    interp.set_def("CMAKE_VERSION", crate::interp::VERSION_STRING);
    interp.set_def("CMAKE_FILES_DIRECTORY", "/CMakeFiles");
    let host_system_name = crate::platform::system_name();
    interp.set_def("CMAKE_HOST_SYSTEM_NAME", host_system_name);
    if host_system_name == "Windows" {
        interp.set_def("WIN32", "1");
        interp.set_def("CMAKE_HOST_WIN32", "1");
        interp.set_def("CMAKE_HOST_EXECUTABLE_SUFFIX", ".exe");
    } else {
        interp.set_def("UNIX", "1");
        interp.set_def("CMAKE_HOST_UNIX", "1");
        interp.set_def("CMAKE_HOST_EXECUTABLE_SUFFIX", "");
    }
    if cfg!(target_os = "macos") {
        interp.set_def("CMAKE_HOST_APPLE", "1");
        interp.set_def("APPLE", "1");
    } else if cfg!(unix) {
        interp.set_def("CMAKE_HOST_LINUX", "1");
        interp.set_def("LINUX", "1");
    }
}

/// `cmake::ProcessCacheArg`.
fn process_cache_arg(interp: &mut Interp, name: &str, value: &str, kind: CacheType) {
    let cached = interp
        .cache
        .get(name)
        .filter(|entry| entry.initialized)
        .map(|entry| entry.value.clone());
    interp.cache.add(
        name,
        Some(value),
        Some("No help, variable specified on the command line."),
        kind,
    );
    let mut vars = interp.cli_vars.borrow_mut();
    vars.remove(name);
    if interp.warn_unused_cli && cached.as_deref() != interp.cache.value(name) {
        vars.insert(name.to_owned(), false);
    }
}

/// The `-U` argument's effect (`UnSetLambda` in `cmake::SetCacheArgs`).
pub(crate) fn unset_cache_entries(cache: &mut crate::cache::Cache, pattern: &str) {
    let regex = glob_to_regex(pattern);
    let names: Vec<String> = cache
        .entries
        .iter()
        .filter(|(name, entry)| entry.kind != CacheType::Static && regex.find(name).is_some())
        .map(|(name, _)| name.clone())
        .collect();
    for name in names {
        cache.remove(&name);
    }
}

/// Applies the cache arguments (`cmake::SetCacheArgs`).
fn apply_cache_args(interp: &mut Interp, options: &ConfigureOptions) -> bool {
    if interp.cache.value("CMAKE_POLICY_VERSION_MINIMUM").is_none()
        && let Ok(value) = std::env::var("CMAKE_POLICY_VERSION_MINIMUM")
        && !value.is_empty()
    {
        interp.cache.add(
            "CMAKE_POLICY_VERSION_MINIMUM",
            Some(&value),
            Some("Override policy version for cmake_minimum_required calls."),
            CacheType::String,
        );
        if let Some(entry) = interp.cache.entries.get_mut("CMAKE_POLICY_VERSION_MINIMUM") {
            entry.properties.insert("ADVANCED".into(), "1".into());
        }
    }
    for definition in &options.definitions {
        process_cache_arg(
            interp,
            &definition.name,
            &definition.value,
            definition.kind.unwrap_or(CacheType::Uninitialized),
        );
    }
    for argument in &options.cache_args {
        match argument {
            CacheArgument::Define(definition) => process_cache_arg(
                interp,
                &definition.name,
                &definition.value,
                definition.kind.unwrap_or(CacheType::Uninitialized),
            ),
            CacheArgument::Undefine(pattern) => unset_cache_entries(&mut interp.cache, pattern),
            CacheArgument::Preload { value, path } => {
                interp.stdout_line(&format!("loading initial cache file {value}"));
                interp.cache.touched.clear();
                read_temporary_list_file(interp, path);
                let touched = std::mem::take(&mut interp.cache.touched);
                let mut vars = interp.cli_vars.borrow_mut();
                vars.retain(|name, _| !touched.contains(name));
            }
            CacheArgument::Error(message) => {
                system_error(Some(interp), message);
                return false;
            }
        }
    }
    // Later cache additions (cmake::AddCacheEntry) stop watching a key.
    interp.cache.touched.clear();
    true
}

/// `cmake::ReadListFile`: a temporary makefile over reset state.  Only the
/// cache, the commands it defines and the diagnostics reach the project.
fn read_temporary_list_file(interp: &mut Interp, path: &str) {
    let mut list = Interp::new(
        Mode::Project,
        &interp.home_source,
        &interp.home_binary,
        &interp.cmake_root,
    );
    list.debug = interp.debug.clone();
    list.warn_uninitialized = interp.warn_uninitialized;
    list.check_system_vars = interp.check_system_vars;
    list.warn_unused_cli = interp.warn_unused_cli;
    list.trace = interp.trace.clone();
    list.ext.misc = interp.ext.misc.clone();
    add_default_definitions(&mut list);
    let (source, binary) = (interp.home_source.clone(), interp.home_binary.clone());
    for (name, value) in [
        ("CMAKE_SOURCE_DIR", &source),
        ("CMAKE_BINARY_DIR", &binary),
        ("CMAKE_CURRENT_SOURCE_DIR", &source),
        ("CMAKE_CURRENT_BINARY_DIR", &binary),
    ] {
        list.set_def(name, value.clone());
    }
    let swap = |interp: &mut Interp, list: &mut Interp| {
        std::mem::swap(&mut interp.cache, &mut list.cache);
        std::mem::swap(&mut interp.cli_vars, &mut list.cli_vars);
        std::mem::swap(&mut interp.commands, &mut list.commands);
        std::mem::swap(&mut interp.sarif_log, &mut list.sarif_log);
        std::mem::swap(&mut interp.debugger, &mut list.debugger);
        std::mem::swap(&mut interp.stdout_log, &mut list.stdout_log);
        std::mem::swap(&mut interp.stderr_capture, &mut list.stderr_capture);
        std::mem::swap(&mut interp.fatal, &mut list.fatal);
        std::mem::swap(&mut interp.error, &mut list.error);
    };
    swap(interp, &mut list);
    if !std::path::Path::new(path).is_file() {
        system_error(Some(&mut list), &format!("Not a file: {path}"));
    }
    if !list.read_list_file(path) {
        system_error(Some(&mut list), &format!("Error processing file: {path}"));
    }
    swap(interp, &mut list);
}

/// `cmake::RunCheckForUnusedVariables`.
pub fn check_for_unused_variables(interp: &mut Interp) {
    if !interp.warn_unused_cli {
        return;
    }
    // cmake::LoadCache/SaveCache unwatch the cache format entries; normal
    // mode marks the SARIF variable as used.
    const UNWATCHED: [&str; 5] = [
        "CMAKE_CACHE_MAJOR_VERSION",
        "CMAKE_CACHE_MINOR_VERSION",
        "CMAKE_CACHE_PATCH_VERSION",
        "CMAKE_CACHEFILE_DIR",
        "CMAKE_EXPORT_SARIF",
    ];
    let unused: Vec<String> = interp
        .cli_vars
        .borrow()
        .iter()
        .filter(|(name, used)| {
            !**used && !interp.cache.touched.contains(*name) && !UNWATCHED.contains(&name.as_str())
        })
        .map(|(name, _)| name.clone())
        .collect();
    if !unused.is_empty() {
        let mut message = "Manually-specified variables were not used by the project:".to_owned();
        for name in unused {
            message += &format!("\n  {name}");
        }
        interp.issue_at(MessageType::Warning, &message, &[]);
    }
}

/// `cmsys::Glob::PatternToRegex` (no recursion, anchored).
pub(crate) fn glob_to_regex(pattern: &str) -> crate::cmregex::Regex {
    let mut regex = String::from("^");
    for ch in pattern.chars() {
        match ch {
            '*' => regex.push_str(".*"),
            '?' => regex.push('.'),
            '.' | '+' | '^' | '$' | '(' | ')' | '|' | '\\' => {
                regex.push('\\');
                regex.push(ch);
            }
            other => regex.push(other),
        }
    }
    regex.push('$');
    crate::cmregex::Regex::new(&regex)
        .unwrap_or_else(|_| crate::cmregex::Regex::new("^$").expect("valid"))
}

/// Builds an interpreter for configuring `options`.
/// The cmake instance's trace settings (`SetTrace*`, `SetTraceFile`).
pub fn install_trace(interp: &mut Interp, options: &ConfigureOptions) {
    interp.warn_uninitialized = options.warn_uninitialized;
    interp.warn_unused_cli = !options.no_warn_unused_cli && !options.in_try_compile;
    interp.check_system_vars = options.check_system_vars;
    if !options.trace {
        return;
    }
    let file = options.trace_redirect.as_ref().and_then(|path| {
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .ok()
            .map(std::cell::RefCell::new)
    });
    interp.trace = Some(std::rc::Rc::new(crate::interp::TraceConfig {
        expand: options.trace_expand,
        json: options.trace_json,
        sources: options.trace_sources.clone(),
        file,
    }));
}

/// `cmake::PrintTraceFormatVersion`.
pub fn print_trace_format_version(options: &ConfigureOptions) {
    if !options.trace || !options.trace_json {
        return;
    }
    use std::io::Write;
    let header = "{\"version\":{\"major\":1,\"minor\":2}}";
    match &options.trace_redirect {
        Some(path) => {
            if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(path) {
                let _ = file.write_all(&crate::platform::text_stream_bytes(
                    format!("{header}\n").as_bytes(),
                ));
            }
        }
        None => eprintln!("{header}"),
    }
}

pub fn new_project_interp(options: &ConfigureOptions, root: &str) -> Interp {
    let mut interp = Interp::new(
        Mode::Project,
        &options.source_dir,
        &options.binary_dir,
        root,
    );
    install_trace(&mut interp, options);
    interp.in_try_compile = options.in_try_compile;
    interp.debug_trycompile = options.debug_trycompile;
    if !options.in_try_compile {
        interp.debug = options.debug.clone();
        interp.ignore_compile_warning_as_error = options.ignore_compile_warning_as_error;
        interp.ignore_link_warning_as_error = options.ignore_link_warning_as_error;
    }
    add_default_definitions(&mut interp);
    if let Some(level) = &options.log_level {
        interp.ext.misc.insert("log-level".into(), level.clone());
    }
    if options.log_context {
        interp.ext.misc.insert("log-context".into(), "1".into());
    }
    interp
}

/// `cmake::StartDebuggerIfEnabled`: attach the DAP adapter when `--debugger`
/// was given. Fails (like upstream) when the pipe path is missing or the
/// connection cannot be made.
pub(crate) fn start_debugger(interp: &mut Interp, options: &ConfigureOptions) -> bool {
    if !options.debugger_on || interp.debugger.is_some() {
        return true;
    }
    if options.debugger_pipe.is_empty() {
        eprintln!("Error: --debugger-pipe must be set when debugging is enabled.");
        return false;
    }
    match crate::debugger::Debugger::start(
        &options.debugger_pipe,
        Some(options.debugger_dap_log.as_str()).filter(|p| !p.is_empty()),
    ) {
        Ok(debugger) => {
            interp.debugger = Some(debugger);
            true
        }
        Err(message) => {
            eprintln!("Error: Failed to create debugger adapter.");
            eprintln!("{message}");
            false
        }
    }
}

/// Runs configure and generate. Returns the process exit code.
/// `run_configure` returns this sentinel when
/// `__CMAKE_DELETE_CACHE_CHANGE_VARS_` was set during configure, in place of
/// `cmake::HandleDeleteCacheVariables` re-entering `cmake::Configure`.
pub const RESTART_CONFIGURE: i32 = -7;

pub fn configure(options: &ConfigureOptions) -> i32 {
    let Some(root) = find_cmake_root() else {
        crate::cmcmd::error("Could not find CMAKE_ROOT !!!");
        return 1;
    };
    // cmake::Run keeps one SARIF results log (written when Run returns)
    // across the cmake::Configure restart of HandleDeleteCacheVariables.
    let mut sarif_log = crate::sarif::ResultsLog::default();
    let mut debugger = None;
    loop {
        let mut interp = new_project_interp(options, &root);
        interp.debugger = debugger.clone();
        interp.sarif_log = std::mem::take(&mut sarif_log);
        let code = run_configure(&mut interp, options);
        if code == RESTART_CONFIGURE {
            handle_delete_cache_variables(&interp, options);
            sarif_log = std::mem::take(&mut interp.sarif_log);
            // `cmake::DebugAdapter` outlives a HandleDeleteCacheVariables
            // restart; StopDebuggerIfNeeded runs once, at process end.
            debugger = interp.debugger.take();
            continue;
        }
        // `cmake::StopDebuggerIfNeeded`: report the exit status and end the
        // debug session (joining its thread on drop).
        debugger = interp.debugger.take();
        if let Some(session) = &debugger {
            session.report_exit_code(i64::from(code != 0));
        }
        if let Some(path) = &options.sarif_output {
            interp.sarif_log.write(path, false);
        } else if util::is_on_opt(interp.cache.value("CMAKE_EXPORT_SARIF")) {
            let path = format!("{}/.cmake/sarif/cmake.sarif", options.binary_dir);
            interp.sarif_log.write(&path, true);
        }
        if code != 0 {
            return 1;
        }
        return 0;
    }
}

/// `cmake::HandleDeleteCacheVariables`: delete the cache, restore the
/// changed compiler entries, warn, and let the caller re-run configure.
fn handle_delete_cache_variables(interp: &Interp, options: &ConfigureOptions) {
    let vars = interp
        .global_props
        .get("__CMAKE_DELETE_CACHE_CHANGE_VARS_")
        .unwrap_or_default()
        .to_owned();
    let mut saved = Vec::new();
    let mut warning = String::from(
        "You have changed variables that require your cache to be deleted.\n\
         Configure will be re-run and you may have to reset some variables.\n\
         The following variables have changed:\n",
    );
    let parts: Vec<&str> = vars.split(';').collect();
    let mut index = 0;
    while index < parts.len() {
        let key = parts[index].to_owned();
        warning.push_str(&key);
        warning.push_str("= ");
        index += 1;
        let value = if index < parts.len() {
            let value = parts[index];
            warning.push_str(value);
            warning.push('\n');
            index += 1;
            value.to_owned()
        } else {
            warning.push('\n');
            String::new()
        };
        let (kind, help) = interp
            .cache
            .entries
            .get(&key)
            .map(|entry| {
                (
                    entry.kind.as_str().to_owned(),
                    entry.properties.get("HELPSTRING").cloned(),
                )
            })
            .unwrap_or_else(|| ("UNINITIALIZED".to_owned(), None));
        saved.push((key, value, kind, help));
    }
    // cmake::DeleteCache + LoadCache: drop the cache, then restore the
    // changed entries so the next configure sees them.
    let binary = &options.binary_dir;
    let _ = std::fs::remove_file(format!("{binary}/CMakeCache.txt"));
    let _ = std::fs::remove_dir_all(format!("{binary}/CMakeFiles"));
    let _ = std::fs::create_dir_all(binary);
    let mut text = String::new();
    for (key, value, kind, help) in saved {
        text.push_str(&format!(
            "//{}\n{key}:{kind}={value}\n\n",
            help.unwrap_or_default()
        ));
    }
    let _ = crate::platform::write_text(format!("{binary}/CMakeCache.txt"), text);
    // `cmSystemTools::Message` terminates the output with a newline.
    eprintln!("{warning}");
}

/// `cmake::Run` with `noconfigure` (`-N`): process the cache arguments only.
pub fn process_cache_only(cache: &mut crate::cache::Cache, options: &ConfigureOptions) -> i32 {
    let Some(root) = find_cmake_root() else {
        eprintln!("CMake Error: Could not find CMAKE_ROOT !!!");
        return 1;
    };
    let mut interp = new_project_interp(options, &root);
    interp.cache = std::mem::take(cache);
    add_cmake_paths(&mut interp);
    let ready = prepare_run(&mut interp, options);
    if let Some(path) = &options.sarif_output {
        interp.sarif_log.write(path, false);
    }
    *cache = interp.cache;
    i32::from(!ready)
}

/// `cmake::Run` between loading the cache and configuring.
fn prepare_run(interp: &mut Interp, options: &ConfigureOptions) -> bool {
    let builtins = interp.commands.clone();
    if !apply_cache_args(interp, options) {
        system_error(
            Some(interp),
            "Run 'cmake --help' for all supported options.",
        );
        return false;
    }
    if let Some(report) = &options.preset_report {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(&crate::bytes::encode(report));
        let _ = out.flush();
    }
    // cmake::Run: MAKEFLAGS would leak into try_compile builds.
    if std::env::var_os("MAKEFLAGS").is_some() {
        // SAFETY: single-threaded configure.
        unsafe { std::env::set_var("MAKEFLAGS", "") };
    }
    // cmake::PreLoadCMakeFiles
    for dir in [interp.home_source.clone(), interp.home_binary.clone()] {
        if dir.is_empty() {
            continue;
        }
        let pre_load = format!("{dir}/PreLoad.cmake");
        if std::path::Path::new(&pre_load).exists() {
            read_temporary_list_file(interp, &pre_load);
        }
    }
    // cmake::Configure -> CleanupCommandsAndMacros
    interp.commands = builtins;
    true
}

/// `cmake::Run` for NORMAL_MODE after argument parsing.
pub fn run_configure(interp: &mut Interp, options: &ConfigureOptions) -> i32 {
    let binary = options.binary_dir.clone();
    if options.fresh {
        let _ = std::fs::remove_file(format!("{binary}/CMakeCache.txt"));
        let _ = std::fs::remove_dir_all(format!("{binary}/CMakeFiles"));
    }
    match interp.cache.load(std::path::Path::new(&binary)) {
        Ok(_) => {}
        Err(message) => {
            system_error(Some(interp), &message);
        }
    }
    for message in std::mem::take(&mut interp.cache.load_errors) {
        system_error(Some(interp), &message);
    }
    add_cmake_paths(interp);
    if !prepare_run(interp, options) {
        return -1;
    }
    // cmake::Run starts the debugger between CheckBuildSystem and Configure.
    if !start_debugger(interp, options) {
        return -1;
    }
    // cmake::Configure: apply `DiagLevels` (from -W flags and presets) to
    // the cache, then sync the messenger with the cache.
    // cmake::Configure
    let configure_profile = project_profile_entry(options, "configure");
    // DiagLevel: 0 = DIAG_IGNORE, 1 = DIAG_WARN, 2 = DIAG_ERROR.
    let level = |warn: Option<bool>, error: Option<bool>| -> Option<u8> {
        if error == Some(true) {
            Some(2)
        } else if warn == Some(true) {
            Some(1)
        } else if warn == Some(false) {
            Some(0)
        } else {
            None
        }
    };
    let set_internal = |interp: &mut Interp, name: &str, value: bool, help: &str| {
        let value = if value { "TRUE" } else { "FALSE" };
        interp
            .cache
            .add(name, Some(value), Some(help), CacheType::Internal);
    };
    const WARN_DEPRECATED_HELP: &str = "Whether to issue warnings for deprecated functionality.";
    const ERROR_DEPRECATED_HELP: &str =
        "Whether to issue deprecation errors for macros and functions.";
    let set_deprecated = |interp: &mut Interp, level: u8| {
        // SetSuppressDeprecatedWarnings + SetDeprecatedWarningsAsErrors
        set_internal(
            interp,
            "CMAKE_WARN_DEPRECATED",
            level != 0,
            WARN_DEPRECATED_HELP,
        );
        set_internal(
            interp,
            "CMAKE_ERROR_DEPRECATED",
            level == 2,
            ERROR_DEPRECATED_HELP,
        );
    };
    if let Some(deprecated) = level(options.warn_deprecated, options.warn_deprecated_error) {
        set_deprecated(interp, deprecated);
    }
    if let Some(dev) = level(options.warn_dev, options.warn_dev_error) {
        let set_deprecated_variables = interp.cache.value("CMAKE_WARN_DEPRECATED").is_none()
            && interp.cache.value("CMAKE_ERROR_DEPRECATED").is_none();
        // SetSuppressDevWarnings + SetDevWarningsAsErrors
        set_internal(
            interp,
            "CMAKE_SUPPRESS_DEVELOPER_WARNINGS",
            dev == 0,
            "Suppress Warnings that are meant for the author of the CMakeLists.txt files.",
        );
        set_internal(
            interp,
            "CMAKE_SUPPRESS_DEVELOPER_ERRORS",
            dev != 2,
            "Suppress errors that are meant for the author of the CMakeLists.txt files.",
        );
        if set_deprecated_variables {
            set_deprecated(interp, dev);
        }
    }
    interp.warn_deprecated = !interp
        .cache
        .value("CMAKE_WARN_DEPRECATED")
        .is_some_and(util::is_off);
    interp.deprecated_as_errors = interp
        .cache
        .value("CMAKE_ERROR_DEPRECATED")
        .is_some_and(util::is_on);
    interp.suppress_dev_warnings = interp
        .cache
        .value("CMAKE_SUPPRESS_DEVELOPER_WARNINGS")
        .is_some_and(util::is_on);
    interp.dev_warnings_as_errors = interp
        .cache
        .value("CMAKE_SUPPRESS_DEVELOPER_ERRORS")
        .is_some_and(util::is_off);
    let mut file_api = None;
    let mut instrumentation = crate::instrumentation::Instrumentation::new(&binary);
    if !options.in_try_compile {
        instrumentation.clear_generated();
        instrumentation.load();
        if instrumentation.errors {
            return 1;
        }
    }
    let clock = crate::instrumentation::Timer::start(!options.in_try_compile);
    let code = actual_configure(interp, options, &mut file_api);
    if !options.in_try_compile {
        instrumentation.load();
        instrumentation.write_snippet("configure", &options.command_args, clock, 0);
        if instrumentation.enabled {
            instrumentation.setup_launchers(interp);
        }
    }
    drop(configure_profile);
    // `cmake::Configure`: HandleDeleteCacheVariables is consulted after
    // ActualConfigure, before any generation, even when configure failed.
    if !options.in_try_compile
        && !interp.in_try_compile
        && interp
            .global_props
            .get("__CMAKE_DELETE_CACHE_CHANGE_VARS_")
            .is_some_and(|vars| !vars.is_empty())
    {
        return RESTART_CONFIGURE;
    }
    if code != 0 {
        if cfg!(windows) && options.vs_solution_file.is_some() {
            // cmake::Configure reports this before attempting the IDE macro
            // callback when a Visual Studio regeneration fails.
            interp.stderr_line(
                "CMake Configure step failed.  Build files cannot be regenerated correctly.  Attempting to stop IDE build.",
            );
        }
        return code;
    }
    let generate_profile = project_profile_entry(options, "generate");
    let clock = instrumentation.timer();
    let code = crate::generator::generate(interp, options);
    // Cache entries the generators added were saved with the cache.
    let entries = interp.ext.generate_cache_entries.take();
    if !entries.is_empty() {
        for (name, value) in &entries {
            interp.cache.add(
                name,
                Some(value),
                Some(name),
                crate::cache::CacheType::String,
            );
        }
        let binary = options.binary_dir.clone();
        save_cache(interp, &binary);
    }
    instrumentation.write_snippet("generate", &options.command_args, clock, code);
    if let Some(api) = &mut file_api {
        interp.ext.generate_failed = code != 0;
        let index_for = if code != 0 {
            crate::fileapi::IndexFor::FailedGenerate
        } else {
            crate::fileapi::IndexFor::Success
        };
        let diagnostics = api.write_replies(interp, index_for);
        crate::generator::issue_diagnostics(interp, diagnostics);
    }
    drop(generate_profile);
    if code != 0 {
        interp.stderr_line(
            "CMake Generate step failed.  Build files cannot be regenerated correctly.",
        );
        return code;
    }
    if !options.in_try_compile {
        instrumentation.collect("postGenerate");
        crate::commands::core::status_line(
            interp,
            &format!("Build files have been written to: {}", options.binary_dir),
        );
    }
    match interp.ext.explanation.take() {
        Some(Ok(report)) => interp.stdout_line(&report),
        Some(Err(message)) => {
            system_error(Some(interp), &message);
            return -1;
        }
        None => {}
    }
    0
}

/// The "project" profiling entries of cmake::Configure and cmake::Generate
/// (try_compile projects run in a separate, unprofiled cmake instance).
fn project_profile_entry(options: &ConfigureOptions, name: &str) -> crate::profiling::Entry {
    if options.in_try_compile {
        return crate::profiling::Entry::none();
    }
    crate::profiling::entry("project", name, || None)
}

/// `cmake::ActualConfigure`.
fn actual_configure(
    interp: &mut Interp,
    options: &ConfigureOptions,
    file_api: &mut Option<crate::fileapi::FileApi>,
) -> i32 {
    let home = options.source_dir.clone();
    let binary = options.binary_dir.clone();
    let _ = std::fs::remove_dir_all(format!("{binary}/CMakeFiles/CMakeScratch"));
    let cached_name = interp
        .cache
        .value("CMAKE_LIST_FILE_NAME")
        .unwrap_or_default();
    let requested_name = options.project_file.as_deref().unwrap_or_default();
    if !cached_name.is_empty() && !requested_name.is_empty() && cached_name != requested_name {
        let message = format!(
            "CMakeLists filename : \"{requested_name}\"\nDoes not match the previous: \"{cached_name}\"\nEither remove the CMakeCache.txt file and CMakeFiles directory or choose a different binary directory."
        );
        system_error(Some(interp), &message);
        return -2;
    }
    let list_name = [requested_name, cached_name, "CMakeLists.txt"]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default()
        .to_owned();
    interp.project_file.clone_from(&list_name);
    if list_name != "CMakeLists.txt" {
        interp.issue_at(
            MessageType::Warning,
            "This project has been configured with a project file other than CMakeLists.txt.  This feature is intended for temporary use during development and not for publication of a final product.",
            &[],
        );
    }
    interp.cache.add(
        "CMAKE_LIST_FILE_NAME",
        Some(&list_name),
        Some("Name of CMakeLists files to read"),
        CacheType::Internal,
    );
    // DoPreConfigureChecks
    let source_list = format!("{home}/{list_name}");
    if !std::path::Path::new(&source_list).is_file() {
        let path = std::path::Path::new(&home);
        let mut message = if path.is_dir() {
            format!("The source directory \"{home}\" does not appear to contain {list_name}.\n")
        } else if path.exists() {
            format!("The source directory \"{home}\" is a file, not a directory.\n")
        } else {
            format!("The source directory \"{home}\" does not exist.\n")
        };
        message.push_str("Specify --help for usage, or press the help button on the CMake GUI.");
        system_error(Some(interp), &message);
        return -2;
    }
    if let Some(cached) = interp
        .cache
        .value("CMAKE_HOME_DIRECTORY")
        .map(str::to_owned)
    {
        let cache_start = format!("{cached}/{list_name}");
        if !same_file(&cache_start, &source_list) {
            let message = format!(
                "The source \"{source_list}\" does not match the source \"{cache_start}\" used to generate cache.  Re-run cmake with a different source directory."
            );
            system_error(Some(interp), &message);
            return -2;
        }
    } else {
        interp.cache.add(
            "CMAKE_HOME_DIRECTORY",
            Some(&home),
            Some("Source directory with the top level CMakeLists.txt file for this project"),
            CacheType::Internal,
        );
    }
    let _ = std::fs::create_dir_all(&binary);
    let redirects = format!("{binary}/CMakeFiles/pkgRedirects");
    let _ = std::fs::remove_dir_all(&redirects);
    if std::fs::create_dir_all(&redirects).is_err() {
        system_error(
            Some(interp),
            &format!(
                "Unable to (re)create the private pkgRedirects directory:\n  {redirects}\nThis may be caused by not having read/write access to the build directory.\nTry specifying a location with read/write access like:\n  cmake -B build\nIf using a CMake presets file, ensure that preset parameter\n'binaryDir' expands to a writable directory.\n"
            ),
        );
        return -1;
    }
    interp.cache.add(
        "CMAKE_FIND_PACKAGE_REDIRECTS_DIR",
        Some(&redirects),
        Some("Value Computed by CMake."),
        CacheType::Static,
    );
    // Generator selection.
    let requested = options.generator.clone();
    let cached = interp.cache.value("CMAKE_GENERATOR").map(str::to_owned);
    let cached_extra = interp
        .cache
        .value("CMAKE_EXTRA_GENERATOR")
        .filter(|extra| !extra.is_empty())
        .map(str::to_owned);
    // `cmExternalMakefileProjectGeneratorFactory` names resolve to a
    // (extra, global) pair; anything else is a plain global generator name.
    let mut resolved = requested.clone().or_else(|| {
        cached.clone().map(|global| {
            cached_extra.clone().map_or(global.clone(), |extra| {
                crate::generator::extra::create_full_generator_name(&global, &extra)
            })
        })
    });
    // cmake::EvaluateDefaultGlobalGenerator.  The default proper is Ninja:
    // cmake-rust keeps Ninja as its Linux default even though Unix Makefiles is implemented.
    if resolved.is_none()
        && let Some(environment) = options.environment_generator.as_deref()
    {
        if crate::cli::known_generator(environment) {
            resolved = Some(environment.to_owned());
        } else {
            system_error(
                Some(interp),
                "CMAKE_GENERATOR was set but the specified generator doesn't exist. Using CMake default.",
            );
        }
    }
    let (generator, extra) = resolved
        .as_deref()
        .and_then(crate::generator::extra::split_generator_name)
        .map_or_else(
            || {
                // On Windows, Visual Studio generators are not ported yet;
                // cmake.cxx falls back to NMake when no VS installation is
                // detected.  Ninja remains the Linux default in cmake-rust.
                let default = if cfg!(windows) {
                    crate::generator::visualstudio::default_windows_generator()
                } else if cfg!(target_os = "macos") {
                    "Unix Makefiles"
                } else {
                    "Ninja"
                };
                (resolved.clone().unwrap_or_else(|| default.to_owned()), None)
            },
            |(extra, global)| {
                let global =
                    crate::generator::visualstudio::canonical_name(&global).unwrap_or(global);
                (global, Some(extra))
            },
        );
    let visual_studio_supported =
        cfg!(windows) && crate::generator::visualstudio::is_visual_studio(&generator);
    let makefile_supported = if cfg!(windows) {
        crate::generator::make_flavor::is_makefile_generator(&generator)
    } else {
        // Kitware registers Watcom WMake on every host; the other
        // Windows Makefile flavors are registered only on Windows.
        matches!(generator.as_str(), "Unix Makefiles" | "Watcom WMake")
    };
    let xcode = cfg!(target_os = "macos") && generator == "Xcode";
    if !xcode
        && generator != "Ninja"
        && generator != "Ninja Multi-Config"
        && !makefile_supported
        && !visual_studio_supported
        && !crate::generator::ghs::is_ghs_multi(&generator)
    {
        let name = resolved.as_deref().unwrap_or(&generator);
        let mut message = format!("Could not create named generator {name}");
        if crate::cli::known_generator(name) {
            // The name is a Kitware CMake 4.1.0 generator, but cmake-rust
            // does not port this global generator.
            message.push_str(&format!(
                "\nThe \"{generator}\" generator is not implemented by cmake-rust; use a supported generator."
            ));
        }
        system_error(Some(interp), &message);
        return -1;
    }
    if cfg!(windows) && requested.is_none() && cached.is_none() {
        println!("-- Building for: {generator}");
    }
    if (makefile_supported || matches!(generator.as_str(), "Ninja" | "Ninja Multi-Config"))
        && interp.cache.get("CMAKE_EDIT_COMMAND").is_none()
    {
        // cmGlobalCommonGenerator::GetEditCacheCommand records the editor
        // shared by the Makefile and Ninja edit_cache targets.
        let command = interp.cmake_command.clone();
        let directory = util::filename_path(&command);
        let cmake_gui = format!("{directory}/cmake-gui{}", host_executable_suffix());
        if crate::platform::file_exists(&cmake_gui) {
            interp.cache.add(
                "CMAKE_EDIT_COMMAND",
                Some(&cmake_gui),
                Some("Path to cache edit program executable."),
                CacheType::Internal,
            );
        }
    }
    interp.ext.multi_config = xcode || generator == "Ninja Multi-Config" || visual_studio_supported;
    interp.ext.no_progress = options.no_progress;
    // cmake::ActualConfigure compares the generator's full name with the
    // cached CMAKE_GENERATOR/CMAKE_EXTRA_GENERATOR pair.
    let full_name = crate::generator::extra::create_full_generator_name(
        &generator,
        extra.as_deref().unwrap_or(""),
    );
    if let Some(cached) = &cached {
        let previous = crate::generator::extra::create_full_generator_name(
            cached,
            cached_extra.as_deref().unwrap_or(""),
        );
        if previous != full_name {
            let message = format!(
                "Error: generator : {full_name}\nDoes not match the generator used previously: {previous}\nEither remove the CMakeCache.txt file and CMakeFiles directory or choose a different binary directory."
            );
            system_error(Some(interp), &message);
            return -2;
        }
    }
    interp.ext.extra_generator = extra.clone();
    if cached.is_none() {
        interp.cache.add(
            "CMAKE_GENERATOR",
            Some(&generator),
            Some("Name of generator."),
            CacheType::Internal,
        );
        interp.cache.add(
            "CMAKE_EXTRA_GENERATOR",
            Some(extra.as_deref().unwrap_or("")),
            Some("Name of external makefile project generator."),
            CacheType::Internal,
        );
        if interp.cache.value("CMAKE_TOOLCHAIN_FILE").is_none()
            && let Ok(toolchain) = std::env::var("CMAKE_TOOLCHAIN_FILE")
            && !toolchain.is_empty()
        {
            interp.cache.add(
                "CMAKE_TOOLCHAIN_FILE",
                Some(&toolchain),
                Some("The CMake toolchain file"),
                CacheType::Filepath,
            );
        }
    }
    // cmake::ActualConfigure: an explicitly set instance, platform or toolset
    // must match the cached one; otherwise the cache keeps its value.
    let settings = [
        (
            "CMAKE_GENERATOR_INSTANCE",
            "instance",
            None,
            &options.environment_instance,
            "Generator instance identifier.",
        ),
        (
            "CMAKE_GENERATOR_PLATFORM",
            "platform",
            options.platform.as_ref(),
            &options.environment_platform,
            "Name of generator platform.",
        ),
        (
            "CMAKE_GENERATOR_TOOLSET",
            "toolset",
            options.toolset.as_ref(),
            &options.environment_toolset,
            "Name of generator toolset.",
        ),
    ];
    for (name, what, set, environment, help) in settings {
        if let Some(previous) = interp.cache.value(name).map(str::to_owned) {
            if let Some(value) = set
                && *value != previous
            {
                let message = format!(
                    "Error: generator {what}: {value}\nDoes not match the {what} used previously: {previous}\nEither remove the CMakeCache.txt file and CMakeFiles directory or choose a different binary directory."
                );
                system_error(Some(interp), &message);
                return -2;
            }
        } else {
            let value = set.unwrap_or(environment);
            interp
                .cache
                .add(name, Some(value), Some(help), CacheType::Internal);
        }
    }
    if interp.cache.value("CMAKE_TEST_LAUNCHER").is_none()
        && let Ok(launcher) = std::env::var("CMAKE_TEST_LAUNCHER")
        && !launcher.is_empty()
    {
        interp.cache.add(
            "CMAKE_TEST_LAUNCHER",
            Some(&launcher),
            Some("Test launcher to run tests executable."),
            CacheType::String,
        );
    }
    if interp
        .cache
        .value("CMAKE_CROSSCOMPILING_EMULATOR")
        .is_none()
        && let Ok(emulator) = std::env::var("CMAKE_CROSSCOMPILING_EMULATOR")
        && !emulator.is_empty()
    {
        interp.cache.add(
            "CMAKE_CROSSCOMPILING_EMULATOR",
            Some(&emulator),
            Some("Emulator to run executables and tests when cross compiling."),
            CacheType::String,
        );
    }
    // cmake::ActualConfigure: the file API reads queries before configuring.
    let mut api = crate::fileapi::FileApi::new(&binary);
    api.read_queries();
    *file_api = Some(api);
    // `cmGlobalGenerator::Configure` warns about the deprecated extra
    // generator before configuring the top-level directory.
    if let Some(extra) = &interp.ext.extra_generator
        && !options.in_try_compile
    {
        let message = format!(
            "Support for \"Extra Generators\" like\n  {extra}\nis deprecated and will be removed from a future version of CMake.  IDEs may use the cmake-file-api(7) to view CMake-generated project build trees."
        );
        interp.issue_at(MessageType::DeprecationWarning, &message, &[]);
    }
    let start = Instant::now();
    if xcode && !crate::generator::xcode::setup(interp) {
        return -1;
    }
    configure_root(interp, &source_list);
    check_reserved_global_targets(interp);
    if let Some(api) = file_api {
        api.add_project_queries(interp);
    }
    let elapsed = start.elapsed().as_secs_f64();
    if !options.in_try_compile {
        let message = if interp.error {
            "Configuring incomplete, errors occurred!".to_owned()
        } else {
            format!("Configuring done ({elapsed:.1}s)")
        };
        crate::commands::core::status_line(interp, &message);
    }
    if interp.is_on("CTEST_USE_LAUNCHERS")
        && interp.global_props.get("RULE_LAUNCH_COMPILE").is_none()
    {
        interp.issue_at(
            MessageType::FatalError,
            "CTEST_USE_LAUNCHERS is enabled, but the RULE_LAUNCH_COMPILE global property is not defined.\nDid you forget to include(CTest) in the toplevel CMakeLists.txt ?",
            &[],
        );
    }
    match crate::commands::file::save_verification_script(interp, &binary) {
        Ok(verify) => interp.ext.glob_verify = verify,
        Err(message) => system_error(Some(interp), &message),
    }
    save_cache(interp, &binary);
    if interp.error {
        if let Some(api) = file_api {
            let diagnostics = api.write_replies(interp, crate::fileapi::IndexFor::FailedConfigure);
            crate::generator::issue_diagnostics(interp, diagnostics);
        }
        return -1;
    }
    0
}

/// `cmake::SaveCache` -> `cmCacheManager::SaveCache` for `binary`.
fn save_cache(interp: &mut Interp, binary: &str) {
    // `cmCacheManager::OutputNewlineTruncationWarning` issues the
    // messenger warning while saving the cache.
    let newline_keys: Vec<String> = interp
        .cache
        .entries
        .iter()
        .filter(|(_, entry)| entry.initialized && entry.value.contains('\n'))
        .map(|(key, _)| key.clone())
        .collect();
    for key in newline_keys {
        interp.issue(
            MessageType::Warning,
            &format!("Value of {key} contained a newline; truncating"),
        );
    }
    let version = crate::interp::VERSION;
    let command = interp.cmake_command.clone();
    if let Err(error) = interp
        .cache
        .save(std::path::Path::new(binary), &command, version)
    {
        system_error(
            Some(interp),
            &format!("Unable to open cache file for save. {binary}/CMakeCache.txt: {error}"),
        );
    }
}

fn same_file(lhs: &str, rhs: &str) -> bool {
    match (std::fs::canonicalize(lhs), std::fs::canonicalize(rhs)) {
        (Ok(a), Ok(b)) => a == b,
        _ => lhs == rhs,
    }
}

/// `cmGlobalGenerator::CheckReservedTargetName` as run by
/// `AddGlobalTarget_{Package,PackageSource,Test}` during
/// `cmGlobalGenerator::Configure`: a target already using a reserved name
/// aborts the run with the error reported at the target's backtrace.
fn check_reserved_global_targets(interp: &mut Interp) {
    fn reserved(interp: &mut Interp, names: &[&str], reason: &str) {
        for name in names {
            if let Some(key) = crate::state::find_global_target_key(interp, name) {
                let backtrace = interp.ext.targets[&key].backtrace.clone();
                interp.issue_at(
                    MessageType::FatalError,
                    &format!("The target name \"{name}\" is reserved {reason}."),
                    &backtrace,
                );
                return;
            }
            // `cmGlobalGenerator::FindTarget` also finds ALIAS names.
            if let Some((_, _, backtrace)) = interp
                .ext
                .alias_backtraces
                .iter()
                .find(|(_, alias, _)| alias == name)
            {
                let backtrace = backtrace.clone();
                interp.issue_at(
                    MessageType::FatalError,
                    &format!("The target name \"{name}\" is reserved {reason}."),
                    &backtrace,
                );
                return;
            }
        }
    }
    let root_binary = interp.makefiles[0].binary_dir.clone();
    if std::path::Path::new(&format!("{root_binary}/CPackConfig.cmake")).exists() {
        reserved(
            interp,
            &["package", "PACKAGE"],
            "when CPack packaging is enabled",
        );
    }
    if std::path::Path::new(&format!("{root_binary}/CPackSourceConfig.cmake")).exists() {
        reserved(
            interp,
            &["package_source"],
            "when CPack source packaging is enabled",
        );
    }
    if interp.is_on("CMAKE_TESTING_ENABLED") {
        reserved(
            interp,
            &["test", "RUN_TESTS"],
            "when CTest testing is enabled",
        );
    }
}

/// `cmGlobalGenerator::Configure` + `cmMakefile::Configure` for the root.
fn configure_root(interp: &mut Interp, list_file: &str) {
    interp.makefiles[0].backtrace[0].file = std::rc::Rc::from(list_file);
    let binary = interp.home_binary.clone();
    let source = interp.home_source.clone();
    interp.set_def("CMAKE_SOURCE_DIR", source.clone());
    interp.set_def("CMAKE_BINARY_DIR", binary.clone());
    interp.set_def("CMAKE_CURRENT_SOURCE_DIR", source);
    interp.set_def("CMAKE_CURRENT_BINARY_DIR", binary.clone());
    let _ = std::fs::create_dir_all(format!("{binary}/CMakeFiles"));
    interp.run_root_list_file(list_file);
    interp.record_directory_vars();
    if interp.root_check_cmp0000 && !interp.fatal {
        let (major, minor, _) = crate::interp::VERSION;
        let text = format!(
            "No cmake_minimum_required command is present.  A line of code such as\n  cmake_minimum_required(VERSION {major}.{minor})\nshould be added at the top of the file.  The version specified may be lower if you wish to support older CMake versions for this project.  For more information run \"cmake --help-policy CMP0000\"."
        );
        let frame = Frame::directory(std::rc::Rc::from(list_file), 0);
        interp.issue_at(MessageType::FatalError, &text, &[frame]);
        interp.set_fatal();
    }
    reserve_global_target_codegen(interp);
    let count = interp.makefiles.len().to_string();
    interp.cache.add(
        "CMAKE_NUMBER_OF_MAKEFILES",
        Some(&count),
        Some("number of local generators"),
        CacheType::Internal,
    );
}

/// Parses try_compile CMAKE_FLAGS-style `-D` arguments into definitions.
fn parse_cache_args(args: &[String]) -> Vec<CacheDefinition> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(rest) = arg.strip_prefix("-D") {
            let entry = if rest.is_empty() {
                index += 1;
                args.get(index).cloned().unwrap_or_default()
            } else {
                rest.to_owned()
            };
            if let Some((name, value, kind)) = crate::cache::parse_entry(&entry) {
                out.push(CacheDefinition {
                    name,
                    value,
                    kind: (kind != CacheType::Uninitialized).then_some(kind),
                });
            }
        }
        index += 1;
    }
    out
}

/// `cmMakefile::TryCompile` + `cmGlobalGenerator::TryCompile`: configures,
/// generates and builds a test project in-process. Returns the build tool's
/// exit code (or 1 on configure/generate failure) and the captured output.
pub fn try_compile_project(
    outer: &mut Interp,
    srcdir: &str,
    bindir: &str,
    target_name: &str,
    fast: bool,
    cmake_args: Option<&[String]>,
) -> (i32, String) {
    let _profiling = crate::profiling::suspend();
    let _ = std::fs::create_dir_all(bindir);
    let previous_cwd = std::env::current_dir().ok();
    if std::env::set_current_dir(bindir).is_err() {
        let text = format!("Failed to change working directory to {bindir}");
        outer.issue(MessageType::FatalError, &text);
        outer.set_fatal();
        return (1, String::new());
    }
    let options = ConfigureOptions {
        source_dir: srcdir.to_owned(),
        binary_dir: bindir.to_owned(),
        in_try_compile: true,
        debug_trycompile: outer.debug_trycompile,
        generator: outer.get_def("CMAKE_GENERATOR").map(str::to_owned),
        // cmMakefile::TryCompile: SetGeneratorPlatform/SetGeneratorToolset
        // from the calling project's definitions.
        platform: Some(outer.get_safe("CMAKE_GENERATOR_PLATFORM").to_owned()),
        toolset: Some(outer.get_safe("CMAKE_GENERATOR_TOOLSET").to_owned()),
        definitions: cmake_args.map(parse_cache_args).unwrap_or_default(),
        ..ConfigureOptions::default()
    };
    let root = outer.cmake_root.clone();
    let mut inner = new_project_interp(&options, &root);
    inner.recursion_depth_base = outer.recursion_depth_now();
    let _ = inner.cache.load(std::path::Path::new(bindir));
    add_cmake_paths(&mut inner);
    // Tell the single-configuration generator which configuration to use.
    if let Some(config) = outer
        .get_def("CMAKE_TRY_COMPILE_CONFIGURATION")
        .filter(|_| !outer.ext.multi_config)
        .map(str::to_owned)
    {
        inner.cache.add(
            "CMAKE_BUILD_TYPE",
            Some(&config),
            Some("Build configuration"),
            CacheType::String,
        );
    }
    if let Some(depth) = outer
        .get_def("CMAKE_MAXIMUM_RECURSION_DEPTH")
        .map(str::to_owned)
    {
        inner.cache.add(
            "CMAKE_MAXIMUM_RECURSION_DEPTH",
            Some(&depth),
            Some("Maximum recursion depth"),
            CacheType::String,
        );
    }
    for definition in &options.definitions {
        inner.cache.add(
            &definition.name,
            Some(&definition.value),
            Some("No help, variable specified on the command line."),
            definition.kind.unwrap_or(CacheType::Uninitialized),
        );
    }
    // EnableLanguagesFromGenerator.
    let configured = outer
        .langs
        .configured_files_path
        .clone()
        .unwrap_or_else(|| format!("{}/CMakeFiles", outer.home_binary));
    inner.langs = outer.langs.clone();
    inner.langs.configured_files_path = Some(configured);
    inner.langs.in_progress.clear();
    if let Some(make) = outer.cache.value("CMAKE_MAKE_PROGRAM").map(str::to_owned) {
        inner.cache.add(
            "CMAKE_MAKE_PROGRAM",
            Some(&make),
            Some("make program"),
            CacheType::Filepath,
        );
    }
    let suppress = if outer.is_on("CMAKE_SUPPRESS_DEVELOPER_WARNINGS") {
        "TRUE"
    } else {
        "FALSE"
    };
    inner.cache.add(
        "CMAKE_SUPPRESS_DEVELOPER_WARNINGS",
        Some(suppress),
        Some(""),
        CacheType::Internal,
    );
    inner.suppress_dev_warnings = outer.suppress_dev_warnings;
    // cmake::SetTraceRedirect: the inner instance traces into the parent's
    // output with the parent's settings.
    inner.trace = outer.trace.clone();
    let restore = |previous: &Option<std::path::PathBuf>| {
        if let Some(previous) = previous {
            let _ = std::env::set_current_dir(previous);
        }
    };
    // The try_compile cmake instance runs the file API like any other.
    let mut file_api = None;
    if actual_configure(&mut inner, &options, &mut file_api) != 0 {
        outer.issue(
            MessageType::FatalError,
            "Failed to configure test project build system.",
        );
        outer.set_fatal();
        restore(&previous_cwd);
        return (1, String::new());
    }
    let generated = crate::generator::generate(&mut inner, &options);
    if let Some(api) = &mut file_api {
        inner.ext.generate_failed = generated != 0;
        let index_for = if generated != 0 {
            crate::fileapi::IndexFor::FailedGenerate
        } else {
            crate::fileapi::IndexFor::Success
        };
        let diagnostics = api.write_replies(&inner, index_for);
        crate::generator::issue_diagnostics(&mut inner, diagnostics);
    }
    if generated != 0 {
        outer.issue(
            MessageType::FatalError,
            "Failed to generate test project build system.",
        );
        outer.set_fatal();
        restore(&previous_cwd);
        return (1, String::new());
    }
    // cmGlobalGenerator::Build
    let mut output = format!("Change Dir: '{bindir}'\n");
    let make = inner.get_safe("CMAKE_MAKE_PROGRAM");
    let generator = inner.get_safe("CMAKE_GENERATOR");
    let command = if generator == "Xcode" {
        crate::generator::xcode::commands(crate::generator::xcode::BuildRequest {
            directory: std::path::Path::new(bindir),
            project: &inner.get_safe("CMAKE_PROJECT_NAME"),
            make_program: &make,
            config: &outer.get_safe("CMAKE_TRY_COMPILE_CONFIGURATION"),
            targets: &[target_name.to_owned()],
            jobs: None,
            native: &[],
            sysroot: &inner.get_safe("CMAKE_OSX_SYSROOT"),
        })
        .remove(0)
    } else if crate::generator::visualstudio::is_visual_studio(&generator) {
        // cmGlobalVisualStudio10Generator::GenerateBuildCommand.  TryCompile
        // passes cmake::NO_BUILD_PARALLEL_LEVEL, so there is no /m flag, and
        // verbose=true, so MSBuild uses normal verbosity.
        let mut config = outer.get_safe("CMAKE_TRY_COMPILE_CONFIGURATION");
        if config.is_empty() {
            config = "Debug".to_owned();
        }
        let target = if target_name.is_empty() {
            "ALL_BUILD"
        } else {
            target_name
        };
        let (platform, ide_version) = inner
            .ext
            .visual_studio
            .as_ref()
            .map(|state| {
                (
                    state.platform_name().to_owned(),
                    state.ide_version().to_owned(),
                )
            })
            .unwrap_or_else(|| {
                let cached = inner.get_safe("CMAKE_GENERATOR_PLATFORM");
                let platform = if cached.is_empty() {
                    if cfg!(target_arch = "x86_64") || cfg!(target_arch = "aarch64") {
                        "x64".to_owned()
                    } else {
                        "Win32".to_owned()
                    }
                } else {
                    cached.split(',').next().unwrap_or(&cached).to_owned()
                };
                (platform.to_owned(), "17.0".to_owned())
            });
        vec![
            make,
            format!("{target}.vcxproj"),
            format!("/p:Configuration={config}"),
            format!("/p:Platform={platform}"),
            format!("/p:VisualStudioVersion={ide_version}"),
            "/v:n".to_owned(),
        ]
    } else if let Some(flavor) = crate::generator::make_flavor::flavor(&generator) {
        let mut command = vec![
            inner.cmake_command.clone(),
            "-E".to_owned(),
            "env".to_owned(),
            "VERBOSE=1".to_owned(),
            make,
            "-f".to_owned(),
            "Makefile".to_owned(),
        ];
        if flavor.nmake && !flavor.make_silent_flag.is_empty() {
            command.push(flavor.make_silent_flag.to_owned());
        }
        if !target_name.is_empty() {
            let mut target = if fast {
                format!("{target_name}/fast")
            } else {
                target_name.to_owned()
            };
            if cfg!(windows) && !flavor.force_unix_paths {
                target = target.replace('/', "\\");
            }
            command.push(target);
        }
        command
    } else if crate::generator::ghs::is_ghs_multi(&generator) {
        let project = inner.get_safe("CMAKE_PROJECT_NAME");
        let project = if project.is_empty() {
            "CMAKE_TRY_COMPILE"
        } else {
            &project
        };
        let mut command = vec![make, "-top".to_owned(), format!("{project}.top.gpj")];
        if target_name.is_empty() {
            command.push("ALL_BUILD.tgt.gpj".to_owned());
        } else {
            command.push(format!("{target_name}.tgt.gpj"));
        }
        command.push("-commands".to_owned());
        command
    } else {
        let mut command = vec![make, "-v".to_owned()];
        // cmGlobalNinjaMultiGenerator::AppendNinjaFileArgument
        let config = outer.get_safe("CMAKE_TRY_COMPILE_CONFIGURATION");
        if outer.ext.multi_config && !config.is_empty() {
            command.push("-f".to_owned());
            command.push(format!("build-{config}.ninja"));
        }
        if !target_name.is_empty() {
            command.push(target_name.to_owned());
        }
        command
    };
    let printable: Vec<String> = command
        .iter()
        .map(|arg| crate::outconv::escape_for_shell(arg, crate::outconv::FLAG_IS_UNIX))
        .collect();
    output.push_str(&format!(
        "\nRun Build Command(s): {}\n",
        printable.join(" ")
    ));
    #[cfg(target_os = "linux")]
    let result = {
        let home_source = outer.home_source.clone();
        let home_binary = outer.home_binary.clone();
        let check = crate::check_cache::Check {
            scratch: bindir,
            target: target_name,
            home_source: &home_source,
            home_binary: &home_binary,
        };
        // --debug-trycompile keeps the scratch directory for inspection, so
        // it always gets a real build.
        let usable = fast
            && generator == "Ninja"
            && !outer.debug_trycompile
            && crate::check_cache::enabled();
        let found = if usable {
            crate::check_cache::look_up(&inner, &check)
        } else {
            Err(None)
        };
        match found {
            Ok(result) => Ok(result),
            Err(pending) => {
                let result = run_merged(&command, bindir);
                if let (Some(pending), Ok((code, text))) = (pending, &result) {
                    crate::check_cache::store(&pending, &check, *code, text);
                }
                result
            }
        }
    };
    #[cfg(not(target_os = "linux"))]
    let result = run_merged(&command, bindir);
    let code = match result {
        Ok((mut code, text)) => {
            // cmGlobalGenerator::Build: the Open Watcom linker does not
            // return a failing exit status when a library is missing.  In
            // captured-output builds CMake scans for the W1008 diagnostic
            // and turns it into a build failure.
            if crate::generator::make_flavor::flavor(&generator)
                .is_some_and(|flavor| flavor.watcom_wmake)
                && code == 0
                && text.contains("W1008: cannot open")
            {
                code = 1;
            }
            output.push_str(&text);
            code
        }
        Err(error) => {
            let message = format!(
                "Generator: build tool execution failed, command was: {}",
                command.join(" ")
            );
            system_error(Some(outer), &message);
            output.push_str(&format!(
                "{error}\nGenerator: build tool execution failed, command was: {}\n",
                printable.join(" ")
            ));
            restore(&previous_cwd);
            return (1, output);
        }
    };
    output.push('\n');
    restore(&previous_cwd);
    (code, output)
}

/// Runs a command with stdout and stderr merged in order
/// (`cmSystemTools::RunSingleCommand` with both outputs to one buffer).
pub fn run_merged(command: &[String], cwd: &str) -> std::io::Result<(i32, String)> {
    use std::io::Read;
    let (mut reader, writer) = std::io::pipe()?;
    let stderr = writer.try_clone()?;
    let mut child = std::process::Command::new(crate::bytes::encode_os(&command[0]))
        .args(command[1..].iter().map(|arg| crate::bytes::encode_os(arg)))
        .current_dir(crate::bytes::path(cwd))
        .stdin(std::process::Stdio::null())
        .stdout(writer)
        .stderr(stderr)
        .spawn()?;
    let mut buffer = Vec::new();
    reader.read_to_end(&mut buffer)?;
    let status = child.wait()?;
    let code = status.code().unwrap_or(1);
    Ok((code, crate::bytes::decode(&buffer)))
}

/// `cmGlobalGenerator::ReserveGlobalTargetCodegen`: CMP0171 as set at the
/// end of the top-level CMakeLists.txt enables the per-directory `codegen`
/// targets, which reserves the target name.
fn reserve_global_target_codegen(interp: &mut Interp) {
    use crate::policy::PolicyStatus;
    let status = interp.policy_status_at(0, "CMP0171");
    if status == PolicyStatus::New {
        interp
            .ext
            .misc
            .insert("allow-global-target-codegen".to_owned(), "1".to_owned());
    }
    let Some(key) = crate::state::find_global_target_key(interp, "codegen") else {
        return;
    };
    let backtrace = interp.ext.targets[&key].backtrace.clone();
    let policy = crate::policy::index_of("CMP0171").expect("CMP0171");
    match status {
        PolicyStatus::Warn => interp.issue_at(
            MessageType::AuthorWarning,
            &format!(
                "{}\nThe target name \"codegen\" is reserved.",
                crate::policy::policy_warning(policy)
            ),
            &backtrace,
        ),
        PolicyStatus::Old => {}
        PolicyStatus::New => {
            interp.issue_at(
                MessageType::FatalError,
                "The target name \"codegen\" is reserved.",
                &backtrace,
            );
            interp.set_fatal();
        }
    }
}
