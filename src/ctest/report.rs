use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::Write as _;
use std::path::Path;

use crate::commands::string::json::{Json, write_json_multiline};
use crate::fileapi::{JsonExt, jarr, jobj, jstr, juint};
use crate::util::expand_list;

use super::Log;
use super::options::{Options, Repeat, integer, number};
use super::process::{ResultData, Status, command_info, timeout_signal};
use super::resources::parse_groups;
use super::testfile::Test;

const SEPARATOR: &str = "----------------------------------------------------------\n";

pub(super) fn clock(format: &str) -> String {
    let format = std::ffi::CString::new(format).unwrap();
    let Some(local) = crate::timeutil::localtime(crate::timeutil::time()) else {
        return String::new();
    };
    crate::bytes::decode(&crate::timeutil::strftime(&format, &local))
}

pub(super) fn number_text(value: f64) -> String {
    let mut output = [0; 64];
    // SAFETY: %g expects a double and snprintf writes only within output.
    let len = unsafe {
        libc::snprintf(
            output.as_mut_ptr().cast(),
            output.len(),
            c"%g".as_ptr(),
            value,
        )
    };
    String::from_utf8_lossy(&output[..(len.max(0) as usize).min(output.len() - 1)]).into_owned()
}

pub(super) fn start_log() -> String {
    format!("Start testing: {}\n{SEPARATOR}", clock("%b %d %H:%M %Z"))
}

pub(super) fn append_result(log: &mut String, all_count: usize, test: &Test, result: &ResultData) {
    let ResultData {
        status,
        actual,
        args,
        start,
        diagnostic,
        seconds,
        output,
        reason,
        ..
    } = result;
    let name = &test.name;
    let index = test.index;
    if !diagnostic.is_empty() {
        let _ = writeln!(log, "{diagnostic}");
    }
    let _ = write!(
        log,
        "{index}/{all_count} Testing: {name}\n{index}/{all_count} Test: {name}\nCommand: \"{actual}\""
    );
    for arg in args {
        let _ = write!(log, " \"{arg}\"");
    }
    let raw_output = if start.is_empty() { "" } else { output };
    let _ = write!(
        log,
        "\nDirectory: {}\n\"{name}\" start time: {start}\nOutput:\n{SEPARATOR}{raw_output}<end of output>\nTest time = {seconds:6.2} sec\n{SEPARATOR}",
        test.dir.display()
    );
    let pass = !status.failed() || status.not_run();
    let pass_word = if pass { "Pass" } else { "Fail" };
    if reason.is_empty() {
        let _ = writeln!(log, "Test {pass_word}ed.");
    } else {
        let _ = writeln!(log, "Test {pass_word} Reason:\n{reason}");
    }
    let end = clock("%b %d %H:%M %Z");
    let duration = *seconds as u64;
    let _ = write!(
        log,
        "\"{name}\" end time: {end}\n\"{name}\" time elapsed: {:02}:{:02}:{:02}\n{SEPARATOR}\n",
        duration / 3600,
        duration / 60 % 60,
        duration % 60
    );
}

pub(super) struct Columns {
    pub total: usize,
    pub width: usize,
    pub index_width: usize,
    memcheck: bool,
}

impl Columns {
    pub fn new(tests: &[Test], options: &Options) -> Self {
        let total = tests.len();
        let width = tests
            .iter()
            .map(|test| test.name.len())
            .max()
            .unwrap_or(0)
            .max(options.width);
        let index_width = tests.last().map_or(0, |test| test.index).to_string().len();
        Self {
            total,
            width,
            index_width,
            memcheck: !options.memcheck_type.is_empty(),
        }
    }

    pub fn start(&self, test: &Test, log: &mut Log, completed: usize) {
        if log.progress {
            log.progress(&format!(
                "{}{}\n",
                self.prefix(test, completed, true),
                test.name
            ));
        } else {
            let width = 2 * self.total.to_string().len() + 8;
            log.output(&format!(
                "{:>width$}{:>index_width$}: {}\n",
                "Start ",
                test.index,
                test.name,
                index_width = self.index_width
            ));
        }
    }

    fn prefix(&self, test: &Test, completed: usize, show_count: bool) -> String {
        let total = self.total;
        let width = total.to_string().len();
        let prefix = if show_count {
            format!("{completed:>width$}/{total:>width$} ")
        } else {
            " ".repeat(2 * width.max(2))
        };
        let index = format!(" #{}:", test.index);
        let kind = if self.memcheck { "MemCheck" } else { "Test" };
        format!(
            "{prefix}{kind}{:>width$} ",
            index,
            width = self.index_width + 3
        )
    }

    pub fn result(
        &self,
        test: &Test,
        result: &ResultData,
        completed: usize,
        attempt: usize,
        options: &Options,
        log: &mut Log,
    ) {
        let show_count = log.progress
            || match options.repeat {
                Some((Repeat::UntilFail, count)) => attempt == count,
                Some(_) | None => attempt == 1,
            };
        let mut status = match result.status {
            Status::Passed => "   Passed  ".into(),
            Status::Failed => format!("***Failed  {}", result.reason),
            Status::Skipped => "***Skipped ".into(),
            Status::Disabled => "***Not Run (Disabled) ".into(),
            Status::Timeout => result.timeout_signal.as_ref().map_or_else(
                || "***Timeout ".into(),
                |name| format!("***Timeout ({name}) "),
            ),
            Status::Signal(name) => match name {
                "SEGFAULT" => "***Exception: SegFault".into(),
                "ILLEGAL" => "***Exception: Illegal".into(),
                "INTERRUPT" => "***Exception: Interrupt".into(),
                "NUMERICAL" => "***Exception: Numerical".into(),
                _ => format!("{name}\n***Exception: "),
            },
            Status::BadCommand | Status::NotRun => "***Not Run ".into(),
        };
        let _ = writeln!(status, "{:6.2} sec", result.seconds);
        if !log.progress || !matches!(result.status, Status::Passed | Status::Skipped) {
            let gap = usize::from(!log.progress);
            let prefix = self.prefix(test, completed, show_count);
            let dots = ".".repeat(self.width + 4 - gap - test.name.len());
            if log.progress {
                log.progress("\n");
            }
            log.output(&format!(
                "{prefix}{}{}{dots}{status}",
                test.name,
                " ".repeat(gap)
            ));
        }
        if log.progress && completed == self.total {
            log.progress(&format!(
                "{}{}\n",
                self.prefix(test, completed, true),
                test.name
            ));
        }
        if options.output_on_failure
            && result.status.failed()
            && !result.status.not_run()
            && result.status != Status::BadCommand
        {
            log.output(&format!("{}\n", result.output));
        }
    }
}

pub(super) fn show_human(tests: &[Test], options: &Options, log: &mut Log) {
    let columns = Columns::new(tests, options);
    for test in tests {
        command_info(test, &options.config, log);
        if !test.list("LABELS").is_empty() {
            log.verbose(&format!("Labels: {}\n", test.list("LABELS").join(" ")));
        }
        let index = format!(" #{}:", test.index);
        let disabled = if test.enabled("DISABLED") {
            " (Disabled)"
        } else {
            ""
        };
        log.output(&format!(
            "  Test{:>width$} {}{disabled}\n",
            index,
            test.name,
            width = columns.index_width + 3
        ));
    }
    log.output(&format!("\nTotal Tests: {}\n", tests.len()));
}

fn strings(values: &[String]) -> Json {
    Json::Array(values.iter().map(jstr).collect())
}

#[derive(Default)]
struct Backtrace {
    commands: Vec<String>,
    files: Vec<String>,
    nodes: Vec<Json>,
}

impl Backtrace {
    fn add(&mut self, triples: &str) -> Option<usize> {
        if triples.is_empty() {
            return None;
        }
        let triples = expand_list(triples, true);
        if !triples.len().is_multiple_of(3) {
            return None;
        }
        let mut nodes = Vec::new();
        for triple in triples.chunks_exact(3) {
            let mut node = jobj();
            node.set("file", juint(intern(&mut self.files, &triple[0]) as u64));
            let line = integer(&triple[1]);
            if line != 0 {
                node.set("line", Json::Int(line.into()));
            }
            if !triple[2].is_empty() {
                node.set(
                    "command",
                    juint(intern(&mut self.commands, &triple[2]) as u64),
                );
            }
            nodes.push(node);
        }
        let mut parent = None;
        for mut node in nodes.into_iter().rev() {
            if let Some(index) = parent {
                node.set("parent", juint(index as u64));
            }
            parent = Some(self.nodes.len());
            self.nodes.push(node);
        }
        parent
    }

    fn finish(self) -> Json {
        let mut graph = jobj();
        graph.set("commands", strings(&self.commands));
        graph.set("files", strings(&self.files));
        graph.set("nodes", Json::Array(self.nodes));
        graph
    }
}

fn intern(values: &mut Vec<String>, value: &str) -> usize {
    if let Some(index) = values.iter().position(|known| known == value) {
        index
    } else {
        values.push(value.into());
        values.len() - 1
    }
}

fn special_property(name: &str, test: &Test) -> Option<Json> {
    let value = test.property(name);
    match name {
        "ATTACHED_FILES"
        | "ATTACHED_FILES_ON_FAIL"
        | "DEPENDS"
        | "ENVIRONMENT"
        | "ENVIRONMENT_MODIFICATION"
        | "FAIL_REGULAR_EXPRESSION"
        | "FIXTURES_CLEANUP"
        | "FIXTURES_REQUIRED"
        | "FIXTURES_SETUP"
        | "LABELS"
        | "PASS_REGULAR_EXPRESSION"
        | "REQUIRED_FILES"
        | "RESOURCE_LOCK"
        | "SKIP_REGULAR_EXPRESSION" => {
            let values = test.list(name);
            (!values.is_empty()).then(|| strings(values))
        }
        "DISABLED" | "PROCESSOR_AFFINITY" | "RUN_SERIAL" | "WILL_FAIL" => {
            test.enabled(name).then_some(Json::Bool(true))
        }
        "TIMEOUT" => test
            .properties
            .contains_key(name)
            .then(|| Json::Real(number(value))),
        "TIMEOUT_SIGNAL_NAME" => timeout_signal(value).map(|_| jstr(value)),
        "TIMEOUT_SIGNAL_GRACE_PERIOD" => {
            let timeout = number(value);
            (timeout > 0.0 && timeout <= 60.0).then_some(Json::Real(timeout))
        }
        "TIMEOUT_AFTER_MATCH" => {
            let args = expand_list(value, false);
            let [time, patterns] = args.as_slice() else {
                return None;
            };
            let mut object = jobj();
            object.set("timeout", Json::Real(number(time)));
            object.set("regex", strings(&expand_list(patterns, false)));
            Some(object)
        }
        "COST" => {
            let cost = number(value) as f32;
            (cost != 0.0).then_some(Json::Real(cost.into()))
        }
        "SKIP_RETURN_CODE" => {
            let code = integer(value);
            (!value.is_empty() && (0..=255).contains(&code)).then_some(Json::Int(code.into()))
        }
        "PROCESSORS" => (test.processors() != 1).then(|| juint(test.processors() as u64)),
        "RESOURCE_GROUPS" => {
            let groups = parse_groups(value)?;
            (!groups.is_empty()).then(|| {
                Json::Array(
                    groups
                        .into_iter()
                        .map(|requirements| {
                            let mut group = jobj();
                            group.set(
                                "requirements",
                                Json::Array(
                                    requirements
                                        .into_iter()
                                        .map(|(kind, slots)| {
                                            let mut element = jobj();
                                            element.set(".type", jstr(kind));
                                            element.set("slots", juint(slots.into()));
                                            element
                                        })
                                        .collect(),
                                ),
                            );
                            group
                        })
                        .collect(),
                )
            })
        }
        "MEASUREMENT" => (!test.measurements.is_empty()).then(|| {
            Json::Array(
                test.measurements
                    .iter()
                    .map(|(name, value)| {
                        let mut element = jobj();
                        element.set("measurement", jstr(name));
                        element.set("value", jstr(value));
                        element
                    })
                    .collect(),
            )
        }),
        "WORKING_DIRECTORY" => {
            (!test.dir.as_os_str().is_empty()).then(|| jstr(test.dir.to_string_lossy()))
        }
        _ => (!value.is_empty()).then(|| jstr(value)),
    }
}

const PROPERTY_ORDER: &[&str] = &[
    "ATTACHED_FILES_ON_FAIL",
    "ATTACHED_FILES",
    "COST",
    "DEPENDS",
    "DISABLED",
    "ENVIRONMENT",
    "ENVIRONMENT_MODIFICATION",
    "FAIL_REGULAR_EXPRESSION",
    "SKIP_REGULAR_EXPRESSION",
    "FIXTURES_CLEANUP",
    "FIXTURES_REQUIRED",
    "FIXTURES_SETUP",
    "GENERATED_RESOURCE_SPEC_FILE",
    "LABELS",
    "MEASUREMENT",
    "PASS_REGULAR_EXPRESSION",
    "RESOURCE_GROUPS",
    "PROCESSOR_AFFINITY",
    "PROCESSORS",
    "REQUIRED_FILES",
    "RESOURCE_LOCK",
    "RUN_SERIAL",
    "SKIP_RETURN_CODE",
    "TIMEOUT",
    "TIMEOUT_SIGNAL_NAME",
    "TIMEOUT_SIGNAL_GRACE_PERIOD",
    "TIMEOUT_AFTER_MATCH",
    "WILL_FAIL",
    "WORKING_DIRECTORY",
];

pub(super) fn show_json(tests: &[Test], options: &Options, log: &mut Log) {
    let mut backtrace = Backtrace::default();
    let mut entries = jarr();
    for test in tests {
        let actual = command_info(test, &options.config, log);
        if actual == "NOT_AVAILABLE" {
            continue;
        }
        let mut entry = jobj();
        entry.set("name", jstr(&test.name));
        if !options.config.is_empty() {
            entry.set("config", jstr(&options.config));
        }
        if !actual.is_empty() {
            let command = std::iter::once(jstr(actual))
                .chain(test.command[1..].iter().map(jstr))
                .collect();
            entry.set("command", Json::Array(command));
        }
        let mut props = jarr();
        for (key, value) in PROPERTY_ORDER
            .iter()
            .filter_map(|key| special_property(key, test).map(|value| (*key, value)))
            .chain(
                test.properties
                    .iter()
                    .filter(|(key, _)| {
                        key.as_str() != "_BACKTRACE_TRIPLES"
                            && !PROPERTY_ORDER.contains(&key.as_str())
                    })
                    .map(|(key, value)| (key.as_str(), jstr(value))),
            )
        {
            let mut prop = jobj();
            prop.set("name", jstr(key));
            prop.set("value", value);
            props.push(prop);
        }
        if !props.is_empty_container() {
            entry.set("properties", props);
        }
        if let Some(index) = backtrace.add(test.property("_BACKTRACE_TRIPLES")) {
            entry.set("backtrace", juint(index as u64));
        }
        entries.push(entry);
    }
    let mut version = jobj();
    version.set("major", juint(1));
    version.set("minor", juint(0));
    let mut root = jobj();
    root.set("kind", jstr("ctestInfo"));
    root.set("version", version);
    root.set("tests", entries);
    root.set("backtraceGraph", backtrace.finish());
    log.direct(&write_json_multiline(&root));
}

/// cmXMLSafe::WriteImpl: escape text for XML output. Attribute values
/// escape quotes (DoQuotes); element content leaves them literal.
/// Carriage returns are dropped and characters outside the XML range
/// become [NON-XML-CHAR-0x..] markers.
fn xml_escape_mode(value: &str, quotes: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if let Some(byte) = crate::bytes::encoded_byte(c) {
            let _ = write!(out, "[NON-UTF-8-BYTE-0x{byte:X}]");
            continue;
        }
        let code = c as u32;
        if !matches!(
            code,
            0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
        ) {
            let _ = write!(out, "[NON-XML-CHAR-0x{code:X}]");
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if quotes => out.push_str("&quot;"),
            '\'' if quotes => out.push_str("&apos;"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

fn xml_escape(value: &str) -> String {
    xml_escape_mode(value, true)
}

#[allow(clippy::too_many_arguments)] // mirrors the upstream signature
pub(super) fn junit(
    path: &Path,
    tests: &[Test],
    results: &[Option<ResultData>],
    build: &str,
    site: &str,
    date: &str,
    elapsed: f64,
    options: &Options,
) -> std::io::Result<()> {
    let total = results.iter().flatten().count();
    let count = |check: fn(Status) -> bool| {
        results
            .iter()
            .flatten()
            .filter(|result| check(result.status))
            .count()
    };
    let failed = count(|status| status.failed() && !status.not_run());
    let skipped = count(|status| matches!(status, Status::NotRun | Status::Skipped));
    let disabled = count(|status| status == Status::Disabled);
    let build = if build.is_empty() { "(empty)" } else { build };
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"{}\"\n\ttests=\"{total}\"\n\tfailures=\"{failed}\"\n\tdisabled=\"{disabled}\"\n\tskipped=\"{skipped}\"\n\thostname=\"{}\"\n\ttime=\"{}\"\n\ttimestamp=\"{date}\"\n\t>\n",
        xml_escape(build),
        xml_escape(site),
        elapsed as u64
    );
    for (test, result) in tests.iter().zip(results) {
        let Some(result) = result else { continue };
        let name = xml_escape(&test.name);
        let status = match result.status {
            Status::Passed => "run",
            Status::Disabled => "disabled",
            Status::NotRun | Status::Skipped => "notrun",
            _ => "fail",
        };
        let _ = writeln!(
            xml,
            "\t<testcase name=\"{name}\" classname=\"{name}\" time=\"{}\" status=\"{status}\">",
            number_text(result.seconds)
        );
        if status == "notrun" {
            let _ = writeln!(
                xml,
                "\t\t<skipped message=\"{}\"/>",
                xml_escape(&result.completion)
            );
        } else if status == "fail" {
            let _ = writeln!(
                xml,
                "\t\t<failure message=\"{}\"/>",
                xml_escape(result.status.description())
            );
        }
        let labels = test.list("LABELS");
        if labels.is_empty() {
            xml.push_str("\t\t<properties/>\n");
        } else {
            let _ = writeln!(
                xml,
                "\t\t<properties>\n\t\t\t<property name=\"cmake_labels\" value=\"{}\"/>\n\t\t</properties>",
                xml_escape(&labels.join(";"))
            );
        }
        let output = truncate_test_output(
            &result.output,
            if result.status == Status::Passed {
                options.output_size_passed.unwrap_or(1024)
            } else {
                options.output_size_failed.unwrap_or(300 * 1024)
            },
            &options.output_truncation,
        );
        let _ = writeln!(
            xml,
            "\t\t<system-out>{}</system-out>\n\t</testcase>",
            xml_content(&output)
        );
    }
    xml.push_str("</testsuite>\n");
    crate::platform::write_text(path, xml)
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in data.chunks(3) {
        let a = u32::from(chunk[0]);
        let b = u32::from(*chunk.get(1).unwrap_or(&0));
        let c = u32::from(*chunk.get(2).unwrap_or(&0));
        let value = (a << 16) | (b << 8) | c;
        output.push(ALPHABET[(value >> 18) as usize & 63] as char);
        output.push(ALPHABET[(value >> 12) as usize & 63] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[value as usize & 63] as char
        } else {
            '='
        });
    }
    output
}

fn measurement_attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let start = text.find(&key)? + key.len();
    let end = text[start..].find('"')? + start;
    Some(&text[start..end])
}

fn measurement_content<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let start = text.find('>')? + 1;
    let end = text.rfind(&format!("</{tag}>"))?;
    (end >= start).then_some(&text[start..end])
}

fn compressed_file(path: &Path) -> Option<Vec<u8>> {
    let data = std::fs::read(path).ok()?;
    let metadata = std::fs::metadata(path).ok()?;
    let filename = path.file_name()?.to_string_lossy().into_owned();
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(data.len() as u64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        header.set_mode(metadata.mode() & 0o777);
        header.set_mtime(metadata.mtime() as u64);
        header.set_uid(u64::from(metadata.uid()));
        header.set_gid(u64::from(metadata.gid()));
        unsafe {
            let passwd = libc::getpwuid(metadata.uid());
            if !passwd.is_null() {
                let name = std::ffi::CStr::from_ptr((*passwd).pw_name).to_string_lossy();
                header.set_username(&name).ok()?;
            }
            let group = libc::getgrgid(metadata.gid());
            if !group.is_null() {
                let name = std::ffi::CStr::from_ptr((*group).gr_name).to_string_lossy();
                header.set_groupname(&name).ok()?;
            }
        }
    }
    #[cfg(not(unix))]
    {
        header.set_mode(0o644);
        header.set_mtime(
            metadata
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs(),
        );
    }
    header.set_cksum();
    let mut builder = tar::Builder::new(Vec::new());
    builder
        .append_data(&mut header, filename, data.as_slice())
        .ok()?;
    let tar = builder.into_inner().ok()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as u32);
    let operating_system = if cfg!(unix) { 3 } else { 0 };
    let mut encoder = flate2::GzBuilder::new()
        .mtime(now)
        .operating_system(operating_system)
        .write(Vec::new(), flate2::Compression::default());
    encoder.write_all(&tar).ok()?;
    encoder.finish().ok()
}

fn custom_measurements(measurements: &[String]) -> String {
    let mut xml = String::new();
    for measurement in measurements {
        let file = measurement.starts_with("<DartMeasurementFile")
            || measurement.starts_with("<CTestMeasurementFile");
        let tag = if file {
            if measurement.starts_with("<Dart") {
                "DartMeasurementFile"
            } else {
                "CTestMeasurementFile"
            }
        } else if measurement.starts_with("<Dart") {
            "DartMeasurement"
        } else {
            "CTestMeasurement"
        };
        let Some(name) = measurement_attribute(measurement, "name") else {
            continue;
        };
        let Some(content) = measurement_content(measurement, tag) else {
            continue;
        };
        if !file {
            let measurement_type = measurement_attribute(measurement, "type").unwrap_or("");
            let _ = writeln!(
                xml,
                "\t\t\t\t<NamedMeasurement type=\"{}\" name=\"{}\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                xml_escape(measurement_type),
                xml_escape(name),
                xml_content(content),
            );
            continue;
        }
        let measurement_type = measurement_attribute(measurement, "type").unwrap_or("");
        let filename_text =
            content.trim_matches(|ch| matches!(ch, ' ' | '\n' | '\t' | '\r' | '\x0b' | '\x0c'));
        let path = Path::new(filename_text);
        if !path.is_file() {
            let _ = writeln!(
                xml,
                "\t\t\t\t<NamedMeasurement name=\"{}\" text=\"text/string\">\n\t\t\t\t\t<Value>File {} not found</Value>\n\t\t\t\t</NamedMeasurement>",
                xml_escape(name),
                xml_content(filename_text),
            );
        } else if std::fs::metadata(path).is_ok_and(|metadata| metadata.len() == 0) {
            let _ = writeln!(
                xml,
                "\t\t\t\t<NamedMeasurement name=\"{}\" type=\"text/string\" encoding=\"none\">\n\t\t\t\t\t<Value>Image {} is empty</Value>\n\t\t\t\t</NamedMeasurement>",
                xml_escape(name),
                xml_content(filename_text),
            );
        } else if measurement_type == "file" {
            let filename = path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default();
            let data = compressed_file(path).unwrap_or_default();
            let _ = writeln!(
                xml,
                "\t\t\t\t<NamedMeasurement name=\"{}\" encoding=\"base64\" compression=\"tar/gzip\" filename=\"{}\" type=\"file\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                xml_escape(name),
                xml_escape(&filename),
                base64(&data),
            );
        } else {
            let data = std::fs::read(path).unwrap_or_default();
            let _ = writeln!(
                xml,
                "\t\t\t\t<NamedMeasurement name=\"{}\" type=\"{}\" encoding=\"base64\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                xml_escape(name),
                xml_escape(measurement_type),
                base64(&data),
            );
        }
    }
    xml
}

fn xml_content(text: &str) -> String {
    xml_escape_mode(text, false)
}

fn clock_at(format: &str, time: libc::time_t) -> String {
    let format = std::ffi::CString::new(format).unwrap();
    let Some(local) = crate::timeutil::localtime(time) else {
        return String::new();
    };
    crate::bytes::decode(&crate::timeutil::strftime(&format, &local))
}

fn xml_attribute_number(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::Bool(value) => u8::from(*value).to_string(),
        serde_json::Value::String(value) => xml_escape(value),
        _ => String::new(),
    }
}

fn command_line(result: &ResultData, test: &Test) -> String {
    let actual = if result.actual.is_empty() {
        test.command.first().cloned().unwrap_or_default()
    } else {
        result.actual.clone()
    };
    let args = if result.args.is_empty() && result.actual.is_empty() {
        &test.command[1..]
    } else {
        result.args.as_slice()
    };
    let mut line = actual.replace(' ', "\\ ");
    for arg in args {
        let _ = write!(line, " \"{arg}\"");
    }
    line
}

fn instrumentation_measurements(binary: &Path, test_name: &str) -> String {
    let directory = binary.join(format!(
        ".cmake/instrumentation-{}/v1/cdash/test",
        crate::instrumentation::UUID
    ));
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return String::new();
    };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    let mut xml = String::new();
    for path in paths {
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        let Ok(root) = serde_json::from_slice::<serde_json::Value>(&data) else {
            continue;
        };
        if root["role"].as_str() != Some("test") || root["testName"].as_str() != Some(test_name) {
            continue;
        }
        if let Some(dynamic) = root["dynamicSystemInformation"].as_object() {
            for (key, value) in dynamic {
                let mut name = key.clone();
                if let Some(first) = name.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                let value = match value {
                    serde_json::Value::String(text) => text.clone(),
                    value => value.to_string(),
                };
                let _ = writeln!(
                    xml,
                    "\t\t\t\t<NamedMeasurement type=\"numeric/double\" name=\"{}\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                    xml_escape(&name),
                    xml_content(&value),
                );
            }
        }
        let _ = std::fs::remove_file(path);
    }
    xml
}

fn safe_build_id_field(value: &str) -> String {
    let mut safe = value.to_owned();
    for ch in [
        '\\', ':', '*', '?', '"', '<', '>', '|', '\n', '\r', '\t', '\x0C', '\x0B',
    ] {
        safe = safe.replace(ch, "");
    }
    if safe.is_empty() {
        "(empty)".into()
    } else {
        safe
    }
}

fn base64_mark_end(data: &[u8]) -> String {
    let mut output = base64(data);
    if data.len().is_multiple_of(3) {
        output.push_str("====");
    }
    output
}

fn short_path_to_file(config: &BTreeMap<String, String>, binary: &Path, fname: &str) -> String {
    let collapsed = crate::util::collapse_full_path(fname, "");
    let build_dir = crate::util::collapse_full_path(&binary.to_string_lossy(), "");
    let source = config.get("SourceDirectory").map_or("", String::as_str);
    let source_dir = if source.is_empty() {
        build_dir.clone()
    } else {
        crate::util::collapse_full_path(source, "")
    };
    let src_rel = crate::util::relative_path(&source_dir, &collapsed);
    let bld_rel = crate::util::relative_path(&build_dir, &collapsed);
    let in_src = !src_rel.contains("..");
    let in_bld = !bld_rel.contains("..");
    let res = if in_src && in_bld {
        if src_rel.len() < bld_rel.len() {
            src_rel
        } else {
            bld_rel
        }
    } else if in_src {
        src_rel
    } else {
        bld_rel
    };
    let mut path = if in_src || in_bld {
        let mut path = format!("./{}", res.replace('\\', "/"));
        if path.ends_with('/') {
            path.pop();
        }
        path
    } else {
        collapsed
    };
    // Upstream sanitizes the rendered path for dashboard consumption.
    path = path.replace([':', ' '], "_");
    path
}

fn compress_test_output(text: &str) -> Option<String> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text.as_bytes()).ok()?;
    let compressed = encoder.finish().ok()?;
    let encoded = base64_mark_end(&compressed);
    (encoded.len() < text.len()).then_some(encoded)
}

pub(super) fn test_xml(
    binary: &Path,
    options: &Options,
    config: &BTreeMap<String, String>,
    tests: &[Test],
    results: &[Option<ResultData>],
    start_epoch: i64,
) -> std::io::Result<()> {
    let info = crate::commands::sysinfo::instrumentation_static_info();
    let value = |key: &str| xml_attribute_number(info.get(key).unwrap_or(&serde_json::Value::Null));
    let end_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64);
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let config_value = |key: &str| config.get(key).map_or("", String::as_str);
    let build_name = if options.dashboard_build_name.is_empty() {
        config_value("BuildName")
    } else {
        &options.dashboard_build_name
    };
    let site = if options.dashboard_site.is_empty() {
        config_value("Site")
    } else {
        &options.dashboard_site
    };
    let build_stamp = safe_build_id_field(&format!(
        "{}-{}",
        options.dashboard_tag, options.dashboard_model
    ));
    let _ = writeln!(
        xml,
        "<Site BuildName=\"{}\"\n\tBuildStamp=\"{}\"\n\tName=\"{}\"\n\tGenerator=\"ctest-{}\"\n\tCompilerName=\"{}\"\n\tCompilerVersion=\"{}\"\n\tOSName=\"{}\"\n\tHostname=\"{}\"\n\tOSRelease=\"{}\"\n\tOSVersion=\"{}\"\n\tOSPlatform=\"{}\"\n\tIs64Bits=\"{}\"\n\tVendorString=\"{}\"\n\tVendorID=\"{}\"\n\tFamilyID=\"{}\"\n\tModelID=\"{}\"\n\tModelName=\"{}\"\n\tProcessorCacheSize=\"{}\"\n\tNumberOfLogicalCPU=\"{}\"\n\tNumberOfPhysicalCPU=\"{}\"\n\tTotalVirtualMemory=\"{}\"\n\tTotalPhysicalMemory=\"{}\"\n\tLogicalProcessorsPerPhysical=\"1\"\n\tProcessorClockFrequency=\"{}\"\n\t>",
        xml_escape(&safe_build_id_field(build_name)),
        xml_escape(&build_stamp),
        xml_escape(&safe_build_id_field(site)),
        crate::interp::VERSION_STRING,
        xml_escape(config_value("Compiler")),
        xml_escape(config_value("CompilerVersion")),
        value("OSName"),
        value("hostname"),
        value("OSRelease"),
        value("OSVersion"),
        value("OSPlatform"),
        value("is64Bits"),
        value("vendorString"),
        value("vendorID"),
        value("familyId"),
        value("modelId"),
        value("processorName"),
        value("processorCacheSize"),
        value("numberOfLogicalCPU"),
        value("numberOfPhysicalCPU"),
        value("totalVirtualMemory"),
        value("totalPhysicalMemory"),
        value("processorClockFrequency"),
    );
    xml.push_str(&subprojects_xml(options));
    if !options.change_id.is_empty() {
        xml = xml.replacen(
            "\n\t>\n",
            &format!("\n\tChangeId=\"{}\"\n\t>\n", xml_escape(&options.change_id)),
            1,
        );
    }
    xml.push_str("\t<Testing>\n");
    let _ = writeln!(
        xml,
        "\t\t<StartDateTime>{}</StartDateTime>\n\t\t<StartTestTime>{}</StartTestTime>",
        clock_at("%b %d %H:%M %Z", start_epoch),
        start_epoch
    );
    let short_path = |path: &Path| short_path_to_file(config, binary, &path.to_string_lossy());
    let full_name = |test: &Test| {
        short_path_to_file(
            config,
            binary,
            &format!("{}/{}", test.dir.to_string_lossy(), test.name),
        )
    };
    if results.iter().all(Option::is_none) {
        xml.push_str("\t\t<TestList/>\n");
    } else {
        xml.push_str("\t\t<TestList>\n");
        for (test, result) in tests.iter().zip(results) {
            if result.is_some() {
                let _ = writeln!(xml, "\t\t\t<Test>{}</Test>", xml_content(&full_name(test)));
            }
        }
        xml.push_str("\t\t</TestList>\n");
    }
    for (test, result) in tests.iter().zip(results) {
        let Some(result) = result else { continue };
        let status = if result.status == Status::Passed {
            "passed"
        } else if result.status.not_run() {
            "notrun"
        } else {
            "failed"
        };
        let command = command_line(result, test);
        // Tests that never ran have their command line and environment
        // cleared upstream (cmCTestRunTest.cxx), leaving the measurements
        // empty in Test.xml.
        let never_ran = matches!(result.status, Status::NotRun | Status::Disabled);
        let command = if never_ran { String::new() } else { command };
        let _ = writeln!(
            xml,
            "\t\t<Test Status=\"{status}\">\n\t\t\t<Name>{}</Name>\n\t\t\t<Path>{}</Path>\n\t\t\t<FullName>{}</FullName>\n\t\t\t<FullCommandLine>{}</FullCommandLine>\n\t\t\t<Results>",
            xml_content(&test.name),
            xml_content(&short_path(&test.dir)),
            xml_content(&full_name(test)),
            xml_content(&command),
        );
        if !result.status.not_run() && (result.status != Status::Passed || result.exit_value != 0) {
            let _ = writeln!(
                xml,
                "\t\t\t\t<NamedMeasurement type=\"text/string\" name=\"Exit Code\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>\n\t\t\t\t<NamedMeasurement type=\"text/string\" name=\"Exit Value\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                xml_content(result.status.description()),
                result.exit_value,
            );
        }
        if !result.status.not_run() {
            let _ = writeln!(
                xml,
                "\t\t\t\t<NamedMeasurement type=\"numeric/double\" name=\"Execution Time\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                number_text(result.seconds),
            );
            if !result.reason.is_empty() {
                let name = if result.status == Status::Passed {
                    "Pass Reason"
                } else {
                    "Fail Reason"
                };
                let _ = writeln!(
                    xml,
                    "\t\t\t\t<NamedMeasurement type=\"text/string\" name=\"{name}\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                    xml_content(&result.reason),
                );
            }
        }
        let custom_measurements = custom_measurements(&result.measurements);
        let mut property_measurements = String::new();
        for (name, value) in &test.measurements {
            let _ = writeln!(
                property_measurements,
                "\t\t\t\t<NamedMeasurement type=\"text/string\" name=\"{}\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>",
                xml_escape(name),
                xml_content(value),
            );
        }
        let environment = if never_ran {
            String::new()
        } else if result.environment.is_empty() {
            "#CTEST_RESOURCE_GROUP_COUNT=".into()
        } else {
            result.environment.clone()
        };
        let output = truncate_test_output(
            &result.output,
            if result.status == Status::Passed {
                options.output_size_passed.unwrap_or(1024)
            } else {
                options.output_size_failed.unwrap_or(300 * 1024)
            },
            &options.output_truncation,
        );
        let compress_output = !options.no_compress_output
            && options.junit.is_none()
            && options.memcheck_type.is_empty();
        let (value_attrs, value_content) =
            if compress_output && let Some(compressed) = compress_test_output(&output) {
                (" encoding=\"base64\" compression=\"gzip\"", compressed)
            } else {
                ("", xml_content(&output))
            };
        let _ = writeln!(
            xml,
            "{}\t\t\t\t<NamedMeasurement type=\"numeric/double\" name=\"Processors\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>\n\t\t\t\t<NamedMeasurement type=\"text/string\" name=\"Completion Status\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>\n\t\t\t\t<NamedMeasurement type=\"text/string\" name=\"Command Line\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>\n\t\t\t\t<NamedMeasurement type=\"text/string\" name=\"Environment\">\n\t\t\t\t\t<Value>{}</Value>\n\t\t\t\t</NamedMeasurement>\n{}\t\t\t\t<Measurement>\n\t\t\t\t\t<Value{value_attrs}>{value_content}</Value>\n\t\t\t\t</Measurement>\n{}\t\t\t</Results>",
            custom_measurements,
            test.processors(),
            xml_content(&result.completion),
            xml_content(&command),
            xml_content(&environment),
            property_measurements,
            instrumentation_measurements(binary, &test.name),
        );
        // Static labels retain their property order.  A dynamic
        // <CTestLabel> insertion sorts the whole upstream vector, but does
        // not deduplicate labels already present in it.
        let mut labels = test.list("LABELS").to_vec();
        if !result.labels.is_empty() {
            for label in &result.labels {
                if !labels.iter().any(|item| item == label) {
                    labels.push(label.clone());
                }
            }
            labels.sort();
        }
        if !labels.is_empty() {
            xml.push_str("\t\t\t<Labels>\n");
            for label in labels {
                let _ = writeln!(xml, "\t\t\t\t<Label>{}</Label>", xml_content(&label));
            }
            xml.push_str("\t\t\t</Labels>\n");
        }
        xml.push_str("\t\t</Test>\n");
    }
    let _ = writeln!(
        xml,
        "\t\t<EndDateTime>{}</EndDateTime>\n\t\t<EndTestTime>{}</EndTestTime>\n\t\t<ElapsedMinutes>{}</ElapsedMinutes>\n\t</Testing>\n</Site>",
        clock_at("%b %d %H:%M %Z", end_epoch),
        end_epoch,
        (end_epoch - start_epoch) / 60,
    );
    let directory = binary.join("Testing").join(&options.dashboard_tag);
    std::fs::create_dir_all(&directory)?;
    if options.memcheck_type.is_empty() {
        crate::platform::write_text(directory.join("Test.xml"), xml)
    } else {
        let dynamic = xml
            .replacen(
                "\t<Testing>",
                &format!(
                    "\t<DynamicAnalysis Checker=\"{}\">",
                    xml_escape(&options.memcheck_type)
                ),
                1,
            )
            .replacen("\t</Testing>", "\t</DynamicAnalysis>", 1);
        crate::platform::write_text(directory.join("DynamicAnalysis.xml"), dynamic)?;
        crate::platform::write_text(directory.join("DynamicAnalysis-Test.xml"), xml)
    }
}

fn truncate_test_output(output: &str, length: usize, mode: &str) -> String {
    if length == 0 || length >= output.len() || output.contains("CTEST_FULL_OUTPUT") {
        return output.to_owned();
    }
    let message = format!(
        "\n[This part of the test output was removed since it exceeds the threshold of {length} bytes.]\n"
    );
    // cmCTestTestHandler::CleanTestOutput advances at most the requested
    // number of bytes and backs off rather than splitting a UTF-8 character.
    let boundary = |mut index: usize| {
        while index > 0 && !output.is_char_boundary(index) {
            index -= 1;
        }
        index
    };
    match mode {
        "head" => {
            let index = boundary(output.len().saturating_sub(length));
            format!("{message}...{}", &output[index..])
        }
        "middle" => {
            let first = boundary(length / 2);
            let keep_tail = length - length / 2;
            let second = boundary(output.len().saturating_sub(keep_tail));
            format!("{}...{message}...{}", &output[..first], &output[second..])
        }
        _ => {
            let index = boundary(length);
            format!("{}...{message}", &output[..index])
        }
    }
}

fn site_xml_header(options: &Options) -> String {
    let info = crate::commands::sysinfo::instrumentation_static_info();
    let value = |key: &str| xml_attribute_number(info.get(key).unwrap_or(&serde_json::Value::Null));
    format!(
        "<Site BuildName=\"{}\"\n\tBuildStamp=\"{}-{}\"\n\tName=\"{}\"\n\tGenerator=\"ctest-{}\"\n\tCompilerName=\"\"\n\tCompilerVersion=\"\"\n\tOSName=\"{}\"\n\tHostname=\"{}\"\n\tOSRelease=\"{}\"\n\tOSVersion=\"{}\"\n\tOSPlatform=\"{}\"\n\tIs64Bits=\"{}\"\n\tVendorString=\"{}\"\n\tVendorID=\"{}\"\n\tFamilyID=\"{}\"\n\tModelID=\"{}\"\n\tModelName=\"{}\"\n\tProcessorCacheSize=\"{}\"\n\tNumberOfLogicalCPU=\"{}\"\n\tNumberOfPhysicalCPU=\"{}\"\n\tTotalVirtualMemory=\"{}\"\n\tTotalPhysicalMemory=\"{}\"\n\tLogicalProcessorsPerPhysical=\"1\"\n\tProcessorClockFrequency=\"{}\"\n\t>\n",
        xml_escape(&safe_build_id_field(&options.dashboard_build_name)),
        xml_escape(&options.dashboard_tag),
        xml_escape(&options.dashboard_model),
        xml_escape(&safe_build_id_field(&options.dashboard_site)),
        crate::interp::VERSION_STRING,
        value("OSName"),
        value("hostname"),
        value("OSRelease"),
        value("OSVersion"),
        value("OSPlatform"),
        value("is64Bits"),
        value("vendorString"),
        value("vendorID"),
        value("familyId"),
        value("modelId"),
        value("processorName"),
        value("processorCacheSize"),
        value("numberOfLogicalCPU"),
        value("numberOfPhysicalCPU"),
        value("totalVirtualMemory"),
        value("totalPhysicalMemory"),
        value("processorClockFrequency"),
    )
}

fn subprojects_xml(options: &Options) -> String {
    let mut labels = options.labels_for_subprojects.clone();
    labels.sort();
    labels.dedup();
    let mut xml = String::new();
    for label in labels {
        let _ = writeln!(
            xml,
            "\t<Subproject name=\"{}\">\n\t\t<Label>{}</Label>\n\t</Subproject>",
            xml_escape(&label),
            xml_content(&label),
        );
    }
    xml
}

fn write_step_xml(
    xml_file: &Path,
    options: &Options,
    body: String,
    append: bool,
) -> std::io::Result<()> {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let mut header = site_xml_header(options);
    if append {
        header = header.replacen(
            "\n\tCompilerName=\"",
            "\n\tAppend=\"true\"\n\tCompilerName=\"",
            1,
        );
    }
    if !options.change_id.is_empty() {
        header = header.replacen(
            "\n\t>\n",
            &format!("\n\tChangeId=\"{}\"\n\t>\n", xml_escape(&options.change_id)),
            1,
        );
    }
    xml.push_str(&header);
    xml.push_str(&subprojects_xml(options));
    xml.push_str(&body);
    xml.push_str("</Site>\n");
    crate::platform::write_text(xml_file, xml)
}

fn snippet_xml(path: &Path, indent: &str) -> Option<String> {
    let root: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let role = root["role"].as_str()?;
    if root["command"].is_null() || root["dynamicSystemInformation"].is_null() {
        return None;
    }
    let mut element = role.to_owned();
    if let Some(first) = element.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let mut attrs = String::new();
    if let Some(object) = root.as_object() {
        let mut keys: Vec<_> = object.keys().collect();
        keys.sort();
        for key in keys {
            let value = &root[key];
            if value.is_object()
                || value.is_array()
                || matches!(
                    key.as_str(),
                    "role" | "target" | "targetType" | "targetLabels"
                )
            {
                continue;
            }
            let mut text = match value {
                serde_json::Value::String(text) => text.clone(),
                value => value.to_string(),
            };
            if key == "command"
                && let Some(end) = text.find(char::is_whitespace)
            {
                text.truncate(end);
                text.push_str(" (truncated)");
            }
            let _ = write!(attrs, " {}=\"{}\"", xml_escape(key), xml_escape(&text));
        }
    }
    let mut xml = format!("{indent}<{element}{attrs}>\n");
    if let Some(dynamic) = root["dynamicSystemInformation"].as_object() {
        for (key, value) in dynamic {
            let mut name = key.clone();
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            let value = match value {
                serde_json::Value::String(text) => text.clone(),
                value => value.to_string(),
            };
            let _ = writeln!(
                xml,
                "{indent}\t<NamedMeasurement type=\"numeric/double\" name=\"{}\">\n{indent}\t\t<Value>{}</Value>\n{indent}\t</NamedMeasurement>",
                xml_escape(&name),
                xml_content(&value)
            );
        }
    }
    if let (Some(outputs), Some(sizes)) =
        (root["outputs"].as_array(), root["outputSizes"].as_array())
    {
        let count = outputs.len().min(sizes.len());
        if count != 0 {
            let _ = writeln!(xml, "{indent}\t<Outputs>");
            for index in 0..count {
                let _ = writeln!(
                    xml,
                    "{indent}\t\t<Output name=\"{}\" size=\"{}\"/>",
                    xml_escape(outputs[index].as_str().unwrap_or_default()),
                    xml_escape(&sizes[index].to_string())
                );
            }
            let _ = writeln!(xml, "{indent}\t</Outputs>");
        }
    }
    let _ = writeln!(xml, "{indent}</{element}>");
    let _ = std::fs::remove_file(path);
    Some(xml)
}

fn snippet_files_xml(directory: &Path, indent: &str) -> String {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return String::new();
    };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| snippet_xml(&path, indent))
        .collect()
}

fn configure_instrumentation_xml(binary: &Path) -> String {
    let dir = binary.join(format!(
        ".cmake/instrumentation-{}/v1/cdash/configure",
        crate::instrumentation::UUID
    ));
    let commands = snippet_files_xml(&dir, "\t\t\t");
    if commands.is_empty() {
        String::new()
    } else {
        format!("\t\t<Commands>\n{commands}\t\t</Commands>\n")
    }
}

fn build_instrumentation_xml(binary: &Path) -> String {
    let base = binary.join(format!(
        ".cmake/instrumentation-{}/v1/cdash/build",
        crate::instrumentation::UUID
    ));
    let mut xml = String::new();
    let targets_dir = base.join("targets");
    if let Ok(entries) = std::fs::read_dir(&targets_dir) {
        let mut targets: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        targets.sort();
        let mut all = String::new();
        for target in targets {
            let mut target_type = String::new();
            if let Ok(files) = std::fs::read_dir(&target) {
                for file in files.flatten() {
                    if let Ok(data) = std::fs::read(file.path())
                        && let Ok(root) = serde_json::from_slice::<serde_json::Value>(&data)
                        && let Some(value) = root["targetType"].as_str()
                    {
                        target_type = value.to_owned();
                        break;
                    }
                }
            }
            let commands = snippet_files_xml(&target, "\t\t\t\t");
            if !commands.is_empty() {
                let name = target.file_name().unwrap_or_default().to_string_lossy();
                let _ = writeln!(
                    all,
                    "\t\t\t<Target name=\"{}\" type=\"{}\">\n\t\t\t\t<Commands>\n{commands}\t\t\t\t</Commands>\n\t\t\t</Target>",
                    xml_escape(&name),
                    xml_escape(&target_type)
                );
            }
            let _ = std::fs::remove_dir(&target);
        }
        if !all.is_empty() {
            let _ = writeln!(xml, "\t\t<Targets>\n{all}\t\t</Targets>");
        }
    }
    let commands = snippet_files_xml(&base.join("commands"), "\t\t\t");
    if !commands.is_empty() {
        let _ = writeln!(xml, "\t\t<Commands>\n{commands}\t\t</Commands>");
    }
    xml
}

#[allow(clippy::too_many_arguments)]
pub(super) fn configure_xml(
    xml_file: &Path,
    binary: &Path,
    options: &Options,
    command: &str,
    output: &str,
    status: i32,
    start_epoch: i64,
    end_epoch: i64,
    append: bool,
) -> std::io::Result<()> {
    let body = format!(
        "\t<Configure>\n\t\t<StartDateTime>{}</StartDateTime>\n\t\t<StartConfigureTime>{}</StartConfigureTime>\n\t\t<ConfigureCommand>{}</ConfigureCommand>\n\t\t<Log>{}</Log>\n\t\t<ConfigureStatus>{}</ConfigureStatus>\n\t\t<EndDateTime>{}</EndDateTime>\n\t\t<EndConfigureTime>{}</EndConfigureTime>\n\t\t<ElapsedMinutes>{}</ElapsedMinutes>\n{}\t</Configure>\n",
        clock_at("%b %d %H:%M %Z", start_epoch),
        start_epoch,
        xml_content(command),
        xml_content(output),
        status,
        clock_at("%b %d %H:%M %Z", end_epoch),
        end_epoch,
        (end_epoch - start_epoch) / 60,
        configure_instrumentation_xml(binary),
    );
    write_step_xml(xml_file, options, body, append)
}

#[derive(Debug)]
pub(super) struct BuildDiagnostic {
    pub error: bool,
    pub line: usize,
    pub text: String,
    pub pre_context: String,
    pub post_context: String,
    pub source_file: String,
    pub line_number: i32,
}

pub(super) struct BuildXmlInput<'a> {
    pub command: &'a str,
    pub diagnostics: &'a mut [BuildDiagnostic],
    pub launch_dir: Option<&'a Path>,
    pub start_epoch: i64,
    pub end_epoch: i64,
    pub max_errors: i32,
    pub max_warnings: i32,
    pub source_dir: &'a str,
    pub build_cwd: &'a Path,
    pub append: bool,
}

fn c_atoi(value: &str) -> i32 {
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
    let mut number = 0i64;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        number = number * 10 + i64::from(bytes[index] - b'0');
        index += 1;
    }
    (if negative { -number } else { number }) as i32
}

fn extract_source_line(diagnostic: &mut BuildDiagnostic, source_dir: &str, build_cwd: &Path) {
    for item in super::build::error_warning_file_line_regexes() {
        let Some(found) = item.regex.find(&diagnostic.text) else {
            continue;
        };
        let Some(file) = found.text(&diagnostic.text, item.file_index) else {
            continue;
        };
        let Some(line) = found.text(&diagnostic.text, item.line_index) else {
            continue;
        };
        let mut source_file = file.replace('\\', "/");
        if source_file.contains("/.../") {
            source_file = source_file.replace("/.../", "");
            if let Some(position) = source_file.find('/') {
                source_file = source_file[position + 1..].to_owned();
            }
        } else {
            source_file =
                crate::util::collapse_full_path(&source_file, &build_cwd.to_string_lossy())
                    .replace('\\', "/");
            source_file = source_file.replace(source_dir, "");
        }
        diagnostic.source_file = source_file;
        diagnostic.line_number = c_atoi(&line);
        break;
    }
}

pub(super) fn build_xml(
    xml_file: &Path,
    binary: &Path,
    options: &Options,
    input: BuildXmlInput<'_>,
) -> std::io::Result<(i32, i32)> {
    let BuildXmlInput {
        command,
        diagnostics,
        launch_dir,
        start_epoch,
        end_epoch,
        max_errors,
        max_warnings,
        source_dir,
        build_cwd,
        append,
    } = input;
    let mut body = format!(
        "\t<Build>\n\t\t<StartDateTime>{}</StartDateTime>\n\t\t<StartBuildTime>{}</StartBuildTime>\n\t\t<BuildCommand>{}</BuildCommand>\n",
        clock_at("%b %d %H:%M %Z", start_epoch),
        start_epoch,
        xml_content(command),
    );
    let mut total_errors = 0;
    let mut total_warnings = 0;
    if let Some(launch_dir) = launch_dir {
        let mut selected = Vec::new();
        let mut errors_allowed = max_errors;
        let mut warnings_allowed = max_warnings;
        if let Ok(entries) = std::fs::read_dir(launch_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let is_error = name.starts_with("error-") && name.ends_with(".xml");
                let is_warning = name.starts_with("warning-") && name.ends_with(".xml");
                if is_error && errors_allowed != 0 {
                    errors_allowed -= 1;
                    selected.push(entry.path());
                    total_errors += 1;
                } else if is_warning && warnings_allowed != 0 {
                    warnings_allowed -= 1;
                    selected.push(entry.path());
                    total_warnings += 1;
                }
            }
        }
        selected.sort_by_key(|path| {
            (
                path.metadata()
                    .and_then(|metadata| metadata.modified())
                    .ok(),
                path.clone(),
            )
        });
        for fragment in selected {
            if let Ok(contents) = std::fs::read_to_string(fragment) {
                // cmXMLWriter::FragmentFile splices the fragment at the
                // writer's current element position.  The writer-generated
                // leading newline is therefore not part of the payload.
                let contents = contents.strip_prefix('\n').unwrap_or(&contents);
                body.push_str(contents);
                if !contents.ends_with('\n') {
                    body.push('\n');
                }
            }
        }
    } else {
        let mut errors_allowed = max_errors;
        let mut warnings_allowed = max_warnings;
        for diagnostic in diagnostics.iter_mut() {
            if errors_allowed == 0 && warnings_allowed == 0 {
                break;
            }
            if (diagnostic.error && errors_allowed == 0)
                || (!diagnostic.error && warnings_allowed == 0)
            {
                continue;
            }
            if diagnostic.error {
                errors_allowed -= 1;
            } else {
                warnings_allowed -= 1;
            }
            extract_source_line(diagnostic, source_dir, build_cwd);
            let tag = if diagnostic.error { "Error" } else { "Warning" };
            let mut post_context = diagnostic.post_context.clone();
            if (diagnostic.error && errors_allowed == 0)
                || (!diagnostic.error && warnings_allowed == 0)
            {
                post_context.push_str(
                    "\nThe maximum number of reported warnings or errors has been reached!!!\n",
                );
            }
            let _ = writeln!(
                body,
                "\t\t<{tag}>\n\t\t\t<BuildLogLine>{}</BuildLogLine>\n\t\t\t<Text>{}</Text>",
                diagnostic.line,
                xml_content(&diagnostic.text),
            );
            if !diagnostic.source_file.is_empty() && diagnostic.line_number >= 0 {
                let _ = writeln!(
                    body,
                    "\t\t\t<SourceFile>{}</SourceFile>\n\t\t\t<SourceLineNumber>{}</SourceLineNumber>",
                    xml_content(&diagnostic.source_file),
                    diagnostic.line_number,
                );
            }
            let _ = writeln!(
                body,
                "\t\t\t<PreContext>{}</PreContext>\n\t\t\t<PostContext>{}</PostContext>\n\t\t\t<RepeatCount>0</RepeatCount>\n\t\t</{tag}>",
                xml_content(&diagnostic.pre_context),
                xml_content(&post_context),
            );
        }
    }
    body.push_str(&build_instrumentation_xml(binary));
    let _ = writeln!(
        body,
        "\t\t<Log Encoding=\"base64\" Compression=\"bin/gzip\"/>\n\t\t<EndDateTime>{}</EndDateTime>\n\t\t<EndBuildTime>{}</EndBuildTime>\n\t\t<ElapsedMinutes>{}</ElapsedMinutes>\n\t</Build>",
        clock_at("%b %d %H:%M %Z", end_epoch),
        end_epoch,
        (end_epoch - start_epoch) / 60,
    );
    write_step_xml(xml_file, options, body, append)?;
    Ok((total_errors, total_warnings))
}
