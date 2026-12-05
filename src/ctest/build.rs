//! Build-command execution and diagnostic scraping ported from
//! `cmCTestBuildHandler.cxx` and the `cmCTest::RunMakeCommand` helper it uses.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::Path;
use std::sync::mpsc;

use crate::cmregex::Regex;
use crate::interp::Interp;

use super::report::BuildDiagnostic;

pub(crate) const TICK_LEN: usize = 1024;
const TICK_LINE_LEN: usize = 50;

// `cmCTestErrorMatches` from cmCTestBuildHandler.cxx.
const ERROR_MATCHES: &[&str] = &[
    "^[Bb]us [Ee]rror",
    "^[Ss]egmentation [Vv]iolation",
    "^[Ss]egmentation [Ff]ault",
    ":.*[Pp]ermission [Dd]enied",
    r"([^ :]+):([0-9]+): ([^ \t])",
    r"([^:]+): error[ \t]*[0-9]+[ \t]*:",
    "^Error ([0-9]+):",
    "^Fatal",
    "^Error: ",
    "^Error ",
    "[0-9] ERROR: ",
    r#"^"[^"]+", line [0-9]+: [^Ww]"#,
    "^cc[^C]*CC: ERROR File = ([^,]+), Line = ([0-9]+)",
    r"^ld([^:])*:([ \t])*ERROR([^:])*:",
    r"^ild:([ \t])*\(undefined symbol\)",
    "([^ :]+) : (error|fatal error|catastrophic error)",
    "([^:]+): (Error:|error|undefined reference|multiply defined)",
    r"([^:]+)\(([^\)]+)\) ?: (error|fatal error|catastrophic error)",
    "^fatal error C[0-9]+:",
    ": syntax error ",
    "^collect2: ld returned 1 exit status",
    "ld terminated with signal",
    "Unsatisfied symbol",
    "^Unresolved:",
    "Undefined symbol",
    r"^Undefined[ \t]+first referenced",
    "^CMake Error.*:",
    r":[ \t]cannot find",
    r":[ \t]can't find",
    r": \*\*\* No rule to make target [`'].*\'.  Stop",
    r": \*\*\* No targets specified and no makefile found",
    ": Invalid loader fixup for symbol",
    ": Invalid fixups exist",
    ": Can't find library for",
    ": internal link edit command failed",
    r": Unrecognized option [`'].*\'",
    r#"", line [0-9]+\.[0-9]+: [0-9]+-[0-9]+ \([^WI]\)"#,
    "ld: 0706-006 Cannot find or open library file: -l ",
    r"ild: \(argument error\) can't find library argument ::",
    "^could not be found and will not be loaded.",
    "s:616 string too big",
    "make: Fatal error: ",
    "ld: 0711-993 Error occurred while writing to the output file:",
    "ld: fatal: ",
    "final link failed:",
    r"make: \*\*\*.*Error",
    r"make\[.*\]: \*\*\*.*Error",
    r"\*\*\* Error code",
    "nternal error:",
    r"Makefile:[0-9]+: \*\*\* .*  Stop\.",
    ": No such file or directory",
    ": Invalid argument",
    r"^The project cannot be built\.",
    r"^\[ERROR\]",
    "^Command .* failed with exit code",
    "lcc: \"([^\"]+)\", (line|строка) ([0-9]+): (error|ошибка)",
];

// `cmCTestErrorExceptions` from cmCTestBuildHandler.cxx.
const ERROR_EXCEPTIONS: &[&str] = &[
    "instantiated from ",
    "candidates are:",
    ": warning",
    ": WARNING",
    r": \(Warning\)",
    ": note",
    "Note:",
    "makefile:",
    "Makefile:",
    r":[ \t]+Where:",
    "([^ :]+):([0-9]+): Warning",
    "------ Build started: .* ------",
];

// `cmCTestWarningMatches` from cmCTestBuildHandler.cxx.
const WARNING_MATCHES: &[&str] = &[
    "([^ :]+):([0-9]+): warning:",
    "([^ :]+):([0-9]+): note:",
    "^cc[^C]*CC: WARNING File = ([^,]+), Line = ([0-9]+)",
    r"^ld([^:])*:([ \t])*WARNING([^:])*:",
    "([^:]+): warning ([0-9]+):",
    r#"^"[^"]+", line [0-9]+: [Ww](arning|arnung)"#,
    r"([^:]+): warning[ \t]*[0-9]+[ \t]*:",
    "^(Warning|Warnung) ([0-9]+):",
    "^(Warning|Warnung)[ :]",
    "WARNING: ",
    "([^ :]+) : warning",
    "([^:]+): warning",
    r#"", line [0-9]+\.[0-9]+: [0-9]+-[0-9]+ \([WI]\)"#,
    "^cxx: Warning:",
    ".*file: .* has no symbols",
    "([^ :]+):([0-9]+): (Warning|Warnung)",
    r"\([0-9]*\): remark #[0-9]*",
    r#"".*", line [0-9]+: remark\([0-9]*\):"#,
    "cc-[0-9]* CC: REMARK File = .*, Line = [0-9]*",
    "^CMake Warning.*:",
    r"^\[WARNING\]",
    "lcc: \"([^\"]+)\", (line|строка) ([0-9]+): (warning|предупреждение)",
];

// `cmCTestWarningExceptions` from cmCTestBuildHandler.cxx.
const WARNING_EXCEPTIONS: &[&str] = &[
    r"/usr/.*/X11/Xlib\.h:[0-9]+: war.*: ANSI C\+\+ forbids declaration",
    r"/usr/.*/X11/Xutil\.h:[0-9]+: war.*: ANSI C\+\+ forbids declaration",
    r"/usr/.*/X11/XResource\.h:[0-9]+: war.*: ANSI C\+\+ forbids declaration",
    "WARNING 84 :",
    "WARNING 47 :",
    "makefile:",
    "Makefile:",
    "warning:  Clock skew detected.  Your build may be incomplete.",
    "/usr/openwin/include/GL/[^:]+:",
    "bind_at_load",
    "XrmQGetResource",
    "IceFlush",
    r"warning LNK4089: all references to [^ \t]+ discarded by .OPT:REF",
    "ld32: WARNING 85: definition of dataKey in",
    "cc: warning 422: Unknown option \"\\+b",
    "_with_warning_C",
];

// `cmCTestWarningErrorFileLine` from cmCTestBuildHandler.cxx.
const WARNING_ERROR_FILE_LINE: &[(&str, usize, usize)] = &[
    (r"^Warning W[0-9]+ ([a-zA-Z.\:/0-9_+ ~-]+) ([0-9]+):", 1, 2),
    (r"^([a-zA-Z./0-9_+ ~-]+):([0-9]+):", 1, 2),
    (r"^([a-zA-Z.\:/0-9_+ ~-]+)\(([0-9]+)\)", 1, 2),
    (r"^[0-9]+>([a-zA-Z.\:/0-9_+ ~-]+)\(([0-9]+)\)", 1, 2),
    (r"^([a-zA-Z./0-9_+ ~-]+)\(([0-9]+)\)", 1, 2),
    (r#""([a-zA-Z./0-9_+ ~-]+)", line ([0-9]+)"#, 1, 2),
    ("File = ([a-zA-Z./0-9_+ ~-]+), Line = ([0-9]+)", 1, 2),
    (
        "lcc: \"([^\"]+)\", (line|строка) ([0-9]+): (error|ошибка|warning|предупреждение)",
        1,
        3,
    ),
];

pub(crate) struct FileLineRegex {
    pub regex: Regex,
    pub file_index: usize,
    pub line_index: usize,
}

pub(crate) fn error_warning_file_line_regexes() -> Vec<FileLineRegex> {
    WARNING_ERROR_FILE_LINE
        .iter()
        .filter_map(|(pattern, file_index, line_index)| {
            Regex::new(pattern).ok().map(|regex| FileLineRegex {
                regex,
                file_index: *file_index,
                line_index: *line_index,
            })
        })
        .collect()
}

fn compile_regexes(patterns: &[String]) -> Vec<Regex> {
    patterns
        .iter()
        .filter_map(|pattern| Regex::new(pattern).ok())
        .collect()
}

pub(crate) fn c_atoi(value: &str) -> i32 {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let negative = if bytes.get(index) == Some(&b'-') {
        index += 1;
        true
    } else {
        if bytes.get(index) == Some(&b'+') {
            index += 1;
        }
        false
    };
    let mut value = 0i64;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(bytes[index] - b'0'));
        index += 1;
    }
    let signed = if negative { -value } else { value };
    signed as i32
}

fn custom_list(interp: &Interp, name: &str) -> Vec<String> {
    interp
        .get_def(name)
        .map_or_else(Vec::new, |value| crate::util::expand_list(value, false))
}

fn custom_integer(interp: &Interp, name: &str) -> Option<i32> {
    interp.get_def(name).map(c_atoi)
}

pub(crate) struct BuildScraper {
    error_match_regex: Vec<Regex>,
    error_exception_regex: Vec<Regex>,
    warning_match_regex: Vec<Regex>,
    warning_exception_regex: Vec<Regex>,
    pub really_custom_warning_matches: Vec<String>,
    pub really_custom_warning_exceptions: Vec<String>,
    pub max_errors: i32,
    pub max_warnings: i32,
    max_pre_context: usize,
    max_post_context: usize,
    use_launchers: bool,
    stdout_queue: VecDeque<u8>,
    stderr_queue: VecDeque<u8>,
    output_line_counter: usize,
    pub diagnostics: Vec<BuildDiagnostic>,
    last_diagnostic: Option<usize>,
    post_context_count: usize,
    pre_context: VecDeque<String>,
    pub total_errors: i32,
    pub total_warnings: i32,
    last_tick_char: char,
    error_quota_reached: bool,
    warning_quota_reached: bool,
    tick: usize,
    pub output_log_size: usize,
}

impl BuildScraper {
    pub(crate) fn new(interp: &Interp, use_launchers: bool) -> Self {
        // PopulateCustomVectors installs the user's vectors first; ProcessHandler
        // then appends the built-in tables to those same vectors.
        let mut error_matches = custom_list(interp, "CTEST_CUSTOM_ERROR_MATCH");
        let mut error_exceptions = custom_list(interp, "CTEST_CUSTOM_ERROR_EXCEPTION");
        let mut warning_matches = custom_list(interp, "CTEST_CUSTOM_WARNING_MATCH");
        let mut warning_exceptions = custom_list(interp, "CTEST_CUSTOM_WARNING_EXCEPTION");
        error_matches.extend(ERROR_MATCHES.iter().map(|item| (*item).to_owned()));
        error_exceptions.extend(ERROR_EXCEPTIONS.iter().map(|item| (*item).to_owned()));
        warning_matches.extend(WARNING_MATCHES.iter().map(|item| (*item).to_owned()));
        warning_exceptions.extend(WARNING_EXCEPTIONS.iter().map(|item| (*item).to_owned()));

        let max_errors =
            custom_integer(interp, "CTEST_CUSTOM_MAXIMUM_NUMBER_OF_ERRORS").unwrap_or(50);
        let max_warnings =
            custom_integer(interp, "CTEST_CUSTOM_MAXIMUM_NUMBER_OF_WARNINGS").unwrap_or(50);
        let max_pre_context = custom_integer(interp, "CTEST_CUSTOM_ERROR_PRE_CONTEXT")
            .filter(|value| *value != -1)
            .map_or(10, |value| value as usize);
        let max_post_context = custom_integer(interp, "CTEST_CUSTOM_ERROR_POST_CONTEXT")
            .filter(|value| *value != -1)
            .map_or(10, |value| value as usize);

        let error_match_regex = compile_regexes(&error_matches);
        let error_exception_regex = compile_regexes(&error_exceptions);
        let warning_match_regex = compile_regexes(&warning_matches);
        let warning_exception_regex = compile_regexes(&warning_exceptions);
        Self {
            error_match_regex,
            error_exception_regex,
            warning_match_regex,
            warning_exception_regex,
            really_custom_warning_matches: custom_list(interp, "CTEST_CUSTOM_WARNING_MATCH"),
            really_custom_warning_exceptions: custom_list(interp, "CTEST_CUSTOM_WARNING_EXCEPTION"),
            max_errors,
            max_warnings,
            max_pre_context,
            max_post_context,
            use_launchers,
            stdout_queue: VecDeque::new(),
            stderr_queue: VecDeque::new(),
            output_line_counter: 0,
            diagnostics: Vec::new(),
            last_diagnostic: None,
            post_context_count: 0,
            pre_context: VecDeque::new(),
            total_errors: 0,
            total_warnings: 0,
            last_tick_char: '.',
            error_quota_reached: false,
            warning_quota_reached: false,
            tick: 0,
            output_log_size: 0,
        }
    }

    fn strip_color(data: &[u8]) -> Vec<u8> {
        let mut output = Vec::with_capacity(data.len());
        let mut index = 0;
        while index < data.len() {
            if data[index] == 0x1b {
                let mut end = index + 1;
                if data.get(end) == Some(&b'[') {
                    end += 1;
                    while end < data.len() && (data[end].is_ascii_digit() || data[end] == b';') {
                        end += 1;
                    }
                    if data.get(end) == Some(&b'm') {
                        index = end + 1;
                        continue;
                    }
                }
            }
            output.push(data[index]);
            index += 1;
        }
        output
    }

    fn process_single_line(&mut self, line: &[u8]) -> LineType {
        if self.use_launchers {
            return LineType::Regular;
        }
        let plain = Self::strip_color(line);
        let mut warning_line = false;
        let mut error_line = false;
        if !self.error_quota_reached {
            if self
                .error_match_regex
                .iter()
                .any(|regex| regex.find_bytes(&plain, 0, false).is_some())
            {
                error_line = true;
            }
            if self
                .error_exception_regex
                .iter()
                .any(|regex| regex.find_bytes(&plain, 0, false).is_some())
            {
                error_line = false;
            }
        }
        if !self.warning_quota_reached {
            if self
                .warning_match_regex
                .iter()
                .any(|regex| regex.find_bytes(&plain, 0, false).is_some())
            {
                warning_line = true;
            }
            if self
                .warning_exception_regex
                .iter()
                .any(|regex| regex.find_bytes(&plain, 0, false).is_some())
            {
                warning_line = false;
            }
        }
        if error_line {
            LineType::Error
        } else if warning_line {
            LineType::Warning
        } else {
            LineType::Regular
        }
    }

    /// Process one output chunk exactly as `cmCTestBuildHandler::ProcessBuffer`.
    /// The returned string is the progress output produced while processing it.
    pub(crate) fn process_chunk(&mut self, data: &[u8], stderr: bool) -> String {
        let queue = if stderr {
            &mut self.stderr_queue
        } else {
            &mut self.stdout_queue
        };
        queue.extend(data.iter().copied());
        self.output_log_size += data.len();

        loop {
            if self.total_warnings >= self.max_warnings {
                self.warning_quota_reached = true;
            }
            if self.total_errors >= self.max_errors {
                self.error_quota_reached = true;
            }
            let queue = if stderr {
                &mut self.stderr_queue
            } else {
                &mut self.stdout_queue
            };
            let Some(newline) = queue.iter().position(|byte| *byte == b'\n') else {
                break;
            };
            let line: Vec<u8> = queue.drain(..newline).collect();
            queue.pop_front();
            let line_type = self.process_single_line(&line);
            let line_text = crate::bytes::decode(&line);
            let diagnostic = match line_type {
                LineType::Warning => {
                    self.last_tick_char = '*';
                    self.total_warnings += 1;
                    Some(false)
                }
                LineType::Error => {
                    self.last_tick_char = '!';
                    self.total_errors += 1;
                    Some(true)
                }
                LineType::Regular => None,
            };
            if let Some(error) = diagnostic {
                let mut pre_context = String::new();
                for line in &self.pre_context {
                    pre_context.push_str(line);
                    pre_context.push('\n');
                }
                self.pre_context.clear();
                self.diagnostics.push(BuildDiagnostic {
                    error,
                    line: self.output_line_counter + 1,
                    text: line_text,
                    pre_context,
                    post_context: String::new(),
                    source_file: String::new(),
                    line_number: -1,
                });
                self.last_diagnostic = Some(self.diagnostics.len() - 1);
                self.post_context_count = 0;
            } else if let Some(last) = self.last_diagnostic {
                if self.post_context_count < self.max_post_context {
                    self.post_context_count += 1;
                    let diagnostic = &mut self.diagnostics[last];
                    diagnostic.post_context.push_str(&line_text);
                    if self.post_context_count < self.max_post_context {
                        diagnostic.post_context.push('\n');
                    }
                } else {
                    self.pre_context.push_back(line_text);
                    while self.pre_context.len() > self.max_pre_context {
                        self.pre_context.pop_front();
                    }
                }
            } else {
                self.pre_context.push_back(line_text);
                while self.pre_context.len() > self.max_pre_context {
                    self.pre_context.pop_front();
                }
            }
            self.output_line_counter += 1;
        }

        let mut progress = String::new();
        let mut tick_displayed = false;
        while self.output_log_size > self.tick * TICK_LEN {
            self.tick += 1;
            progress.push(self.last_tick_char);
            tick_displayed = true;
            if self.tick.is_multiple_of(TICK_LINE_LEN) {
                let _ = write!(
                    progress,
                    "  Size: {}K\n    ",
                    (self.output_log_size + 512) / 1024
                );
            }
        }
        if tick_displayed {
            self.last_tick_char = '.';
        }
        progress
    }

    pub(crate) fn add_nonzero_return_warning(&mut self, program: &str) {
        self.diagnostics.push(BuildDiagnostic {
            error: false,
            line: 1,
            text: format!("*** WARNING non-zero return value in ctest from: {program}"),
            pre_context: String::new(),
            post_context: String::new(),
            source_file: String::new(),
            line_number: -1,
        });
        self.total_warnings += 1;
    }

    pub(crate) fn add_spawn_error(&mut self, error: &str) {
        self.diagnostics.push(BuildDiagnostic {
            error: true,
            line: 1,
            text: format!("*** ERROR executing: {error}"),
            pre_context: String::new(),
            post_context: String::new(),
            source_file: String::new(),
            line_number: -1,
        });
        self.total_errors += 1;
    }

    /// `cmSystemTools::ReplaceString` over the diagnostic text and contexts.
    pub(crate) fn replace_in_diagnostics(&mut self, from: &str, to: &str) {
        if from.is_empty() {
            return;
        }
        for diagnostic in &mut self.diagnostics {
            diagnostic.text = diagnostic.text.replace(from, to);
            diagnostic.pre_context = diagnostic.pre_context.replace(from, to);
            diagnostic.post_context = diagnostic.post_context.replace(from, to);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineType {
    Regular,
    Warning,
    Error,
}

pub(crate) enum OutputEvent {
    Progress(String),
    Output(Vec<u8>),
}

pub(crate) struct MakeCommandResult {
    pub ret_val: i32,
    pub output: Vec<u8>,
    pub events: Vec<OutputEvent>,
    pub spawn_error: Option<String>,
}

struct ConfigureProgress {
    tick: usize,
    size: usize,
}

impl ConfigureProgress {
    fn add(&mut self, size: usize) -> String {
        self.size += size;
        let mut progress = String::new();
        while self.size > self.tick * TICK_LEN {
            self.tick += 1;
            progress.push('.');
            if self.tick.is_multiple_of(TICK_LINE_LEN) {
                let _ = write!(
                    progress,
                    "  Size: {}K\n    ",
                    (self.size as f64 / 1024.0) as usize + 1
                );
            }
        }
        progress
    }
}

fn spawn_readers(
    child: &mut std::process::Child,
    merged: bool,
    tx: &mpsc::Sender<(bool, Vec<u8>)>,
) -> Vec<std::thread::JoinHandle<()>> {
    let mut readers = Vec::new();
    let mut spawn = |pipe: Option<std::process::ChildStdout>, stderr: bool| {
        if let Some(mut pipe) = pipe {
            let tx = tx.clone();
            readers.push(std::thread::spawn(move || {
                let mut buffer = [0u8; 65536];
                loop {
                    match pipe.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            if tx.send((stderr, buffer[..count].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
            }));
        }
    };
    spawn(child.stdout.take(), false);
    if !merged {
        let pipe = child.stderr.take();
        if let Some(mut pipe) = pipe {
            let tx = tx.clone();
            readers.push(std::thread::spawn(move || {
                let mut buffer = [0u8; 65536];
                loop {
                    match pipe.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            if tx.send((true, buffer[..count].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
            }));
        }
    }
    readers
}

/// Execute a parsed command without a shell, streaming output chunks.  With
/// `merged` this models `cmCTest::RunMakeCommand`; with a scraper it models the
/// two independently queued streams of `cmCTestBuildHandler::RunMakeCommand`.
pub(crate) fn run_make_command(
    command: &str,
    directory: &Path,
    merged: bool,
    mut scraper: Option<&mut BuildScraper>,
    launch_logs: Option<&Path>,
) -> MakeCommandResult {
    let args = crate::commands::try_compile::parse_arguments(command);
    if args.is_empty() {
        return MakeCommandResult {
            ret_val: 0,
            output: Vec::new(),
            events: Vec::new(),
            spawn_error: None,
        };
    }
    let mut process = std::process::Command::new(&args[0]);
    process
        .args(&args[1..])
        .current_dir(directory)
        .stdin(std::process::Stdio::null());
    process.env_remove("CTEST_LAUNCH_LOGS");
    if let Some(launch_logs) = launch_logs {
        process.env("CTEST_LAUNCH_LOGS", launch_logs);
    }

    #[cfg(unix)]
    let mut pipe_read = None;
    #[cfg(unix)]
    if merged {
        use std::os::unix::io::FromRawFd;
        let mut fds = [0; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } == 0 {
            let (read, write) = unsafe {
                (
                    std::fs::File::from_raw_fd(fds[0]),
                    std::fs::File::from_raw_fd(fds[1]),
                )
            };
            if let Ok(write_err) = write.try_clone() {
                process.stdout(std::process::Stdio::from(write));
                process.stderr(std::process::Stdio::from(write_err));
                pipe_read = Some(read);
            } else {
                process.stdout(std::process::Stdio::piped());
                process.stderr(std::process::Stdio::null());
                pipe_read = None;
            }
        } else {
            process.stdout(std::process::Stdio::piped());
            process.stderr(std::process::Stdio::null());
        }
    }
    #[cfg(not(unix))]
    if merged {
        process.stdout(std::process::Stdio::piped());
        process.stderr(std::process::Stdio::null());
    }
    if !merged {
        process.stdout(std::process::Stdio::piped());
        process.stderr(std::process::Stdio::piped());
    }

    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            return MakeCommandResult {
                ret_val: 0,
                output: Vec::new(),
                events: Vec::new(),
                spawn_error: Some(crate::cmcmd::process_error(&error)),
            };
        }
    };

    // The parent must not retain its copies of the merged pipe's write
    // descriptors; otherwise the reader never observes end-of-file.
    drop(process);

    let (tx, rx) = mpsc::channel();
    let mut readers = if merged {
        #[cfg(unix)]
        if let Some(mut pipe) = pipe_read {
            let tx = tx.clone();
            vec![std::thread::spawn(move || {
                let mut buffer = [0u8; 65536];
                loop {
                    match pipe.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            if tx.send((false, buffer[..count].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
            })]
        } else {
            spawn_readers(&mut child, true, &tx)
        }
        #[cfg(not(unix))]
        spawn_readers(&mut child, true, &tx)
    } else {
        spawn_readers(&mut child, false, &tx)
    };
    drop(tx);

    let mut output = Vec::new();
    let mut events = Vec::new();
    let mut configure_progress = ConfigureProgress { tick: 0, size: 0 };
    while let Ok((stderr, mut data)) = rx.recv() {
        for byte in &mut data {
            if *byte == 0 {
                *byte = b'\n';
            }
        }
        if let Some(scraper) = scraper.as_deref_mut() {
            let progress = scraper.process_chunk(&data, stderr);
            if !progress.is_empty() {
                events.push(OutputEvent::Progress(progress));
            }
        } else {
            let progress = configure_progress.add(data.len());
            if !progress.is_empty() {
                events.push(OutputEvent::Progress(progress));
            }
        }
        output.extend_from_slice(&data);
        events.push(OutputEvent::Output(data));
    }
    for reader in readers.drain(..) {
        let _ = reader.join();
    }
    let ret_val = child
        .wait()
        .ok()
        .and_then(|status| status.code())
        .unwrap_or(-1);
    MakeCommandResult {
        ret_val,
        output,
        events,
        spawn_error: None,
    }
}
