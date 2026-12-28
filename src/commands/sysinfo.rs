//! Host information, variable watches, and miscellaneous configure commands.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::cache::{Cache, CacheType, parse_entry};
use crate::interp::{CmdResult, Interp, Mode, err};
use crate::messages::MessageType;
use crate::policy::{PolicyStatus, index_of, policy_warning};
use crate::properties::{self, Object};
use crate::util::{expand_list, is_off};

pub fn register(interp: &mut Interp) {
    for (name, function) in [
        ("variable_watch", variable_watch as crate::interp::Builtin),
        ("site_name", site_name),
        ("cmake_host_system_information", host_system_information),
        ("load_cache", load_cache),
        ("include_regular_expression", include_regular_expression),
        ("cmake_file_api", file_api),
        ("exec_program", exec_program),
        ("build_command", build_command),
    ] {
        interp.register(name, function);
    }
}

fn variable_watch(interp: &mut Interp, args: &[String]) -> CmdResult {
    let variable = args
        .first()
        .ok_or("must be called with at least one argument.")?;
    if variable == "CMAKE_CURRENT_LIST_FILE" {
        return err("cannot be set on the variable: CMAKE_CURRENT_LIST_FILE");
    }
    let callback = args.get(1).cloned().unwrap_or_default();
    interp
        .ext
        .variable_watches
        .entry(variable.clone())
        .or_default()
        .push(callback);
    Ok(())
}

/// The interpreter calls this after writing a binding and before completing a
/// watched read. A callback may re-enter the interpreter or add more watches.
pub fn notify_variable(interp: &mut Interp, variable: &str, access: &str, value: &str) {
    let Some(callbacks) = interp.ext.variable_watches.get(variable).cloned() else {
        return;
    };
    for (index, callback) in callbacks.into_iter().enumerate() {
        let key = (variable.to_owned(), index);
        if !interp.ext.active_variable_watches.insert(key.clone()) {
            continue;
        }
        if callback.is_empty() {
            interp.issue(
                MessageType::Log,
                &format!(
                    "Variable \"{variable}\" was accessed using {access} with value \"{value}\"."
                ),
            );
        } else {
            let stack = properties::listfile_stack(interp);
            let file = interp.get_safe("CMAKE_CURRENT_LIST_FILE");
            // `cmVariableWatchCommandVariableAccessed`: the callback runs
            // through `cmMakefile::ExecuteCommand` on a synthetic function
            // whose arguments carry the maximum fake line number.
            let fake_line = i64::MAX as usize;
            let args: Vec<crate::lexer::Arg> = [
                variable.to_owned(),
                access.to_owned(),
                value.to_owned(),
                file.clone(),
                stack,
            ]
            .into_iter()
            .map(|value| crate::lexer::Arg {
                value,
                delim: crate::lexer::Delim::Quoted,
                line: fake_line,
            })
            .collect();
            let command = crate::lexer::Command {
                name: callback.clone(),
                lname: callback.to_ascii_lowercase(),
                line: fake_line,
                line_end: fake_line,
                args,
            };
            let parsed = std::rc::Rc::new(crate::interp::ParsedFile::new(
                std::rc::Rc::from(file.as_str()),
                vec![command],
            ));
            let command = parsed.commands[0].clone();
            let (ok, _) = if interp.fatal {
                (true, crate::interp::Ctl::Normal)
            } else {
                interp.execute(&parsed, &command, None)
            };
            if !ok {
                interp.system_message(&format!(
                    "CMake Error: Error in cmake code at\nUnknown:0:\nA command failed during the invocation of callback \"{callback}\"."
                ));
            }
        }
        interp.ext.active_variable_watches.remove(&key);
    }
}

fn site_name(interp: &mut Interp, args: &[String]) -> CmdResult {
    let [output] = args else {
        return err("called with incorrect number of arguments");
    };
    if interp.read_definition(output).is_some() {
        return Ok(());
    }
    let command = interp
        .read_definition("HOSTNAME")
        .unwrap_or_else(find_hostname_program);
    // Windows: the ComputerName registry value; no hostname command runs.
    #[cfg(windows)]
    {
        let _ = command;
        let name = crate::platform::read_registry_value(
            "HKEY_LOCAL_MACHINE\\System\\CurrentControlSet\\Control\\ComputerName\\ComputerName;ComputerName",
            crate::platform::KeyWow64::Default,
        )
        .unwrap_or_else(|| "unknown".to_owned());
        interp.add_cache_def(
            output,
            Some(&name),
            Some("Name of the computer/site where compile is being run"),
            CacheType::String,
            false,
        );
        return Ok(());
    }
    #[cfg_attr(windows, allow(unreachable_code))]
    let name = if is_off(&command) {
        None
    } else {
        shlex::split(&command).and_then(|args| {
            let (program, args) = args.split_first()?;
            Command::new(program)
                .args(args)
                .stderr(Stdio::null())
                .output()
                .ok()
        })
    };
    let name = name
        .as_ref()
        .and_then(|result| std::str::from_utf8(&result.stdout).ok())
        .and_then(|text| text.split_ascii_whitespace().next())
        .unwrap_or("unknown");
    interp.add_cache_def(
        output,
        Some(name),
        Some("Name of the computer/site where compile is being run"),
        CacheType::String,
        false,
    );
    Ok(())
}

fn find_hostname_program() -> String {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let search = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&search)
        .chain(
            [
                "/usr/bsd",
                "/usr/sbin",
                "/usr/bin",
                "/bin",
                "/sbin",
                "/usr/local/bin",
            ]
            .into_iter()
            .map(std::path::PathBuf::from),
        )
        .map(|dir| {
            #[cfg(windows)]
            {
                dir.join("hostname.exe")
            }
            #[cfg(unix)]
            {
                dir.join("hostname")
            }
        })
        .find(|path| {
            path.metadata().is_ok_and(|info| {
                if !info.is_file() {
                    return false;
                }
                #[cfg(unix)]
                {
                    info.permissions().mode() & 0o111 != 0
                }
                #[cfg(windows)]
                {
                    true
                }
            })
        })
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn load_cache(interp: &mut Interp, args: &[String]) -> CmdResult {
    let dir = args
        .first()
        .ok_or("called with wrong number of arguments.")?;
    if args.get(1).is_some_and(|arg| arg == "READ_WITH_PREFIX") {
        let prefix = args
            .get(2)
            .ok_or("READ_WITH_PREFIX form must specify a prefix.")?;
        let path = format!("{dir}/CMakeCache.txt");
        if !Path::new(&path).exists() {
            return err(format!("Cannot load cache file from {path}"));
        }
        if let Ok(contents) = std::fs::read_to_string(path) {
            for (name, value, _) in contents.lines().filter_map(parse_entry) {
                if args[3..].contains(&name) {
                    let key = format!("{prefix}{name}");
                    if value.is_empty() {
                        interp.unset_def(&key);
                    } else {
                        interp.set_def(key, value);
                    }
                }
            }
        }
        return Ok(());
    }
    if interp.mode == Mode::Script {
        return err("Only load_cache(READ_WITH_PREFIX) may be used in script mode");
    }
    let files = args
        .iter()
        .take_while(|arg| !matches!(arg.as_str(), "EXCLUDE" | "INCLUDE_INTERNALS"));
    let selection = |keyword: &str, end: &str| {
        args.iter()
            .skip_while(|arg| arg.as_str() != keyword)
            .skip(1)
            .take_while(|arg| arg.as_str() != end)
            .collect::<BTreeSet<_>>()
    };
    let excludes = selection("EXCLUDE", "INCLUDE_INTERNALS");
    let includes = selection("INCLUDE_INTERNALS", "EXCLUDE");
    for dir in files {
        let mut cache = Cache::default();
        match cache.load(Path::new(dir)) {
            Ok(true) => {
                for (name, mut entry) in cache.entries {
                    if excludes.contains(&name)
                        || (entry.kind == CacheType::Internal && !includes.contains(&name))
                    {
                        continue;
                    }
                    entry.kind = CacheType::Internal;
                    entry.properties.insert("HELPSTRING".into(), format!("DO NOT EDIT, {name} loaded from external file.  To change this value edit this file: {dir}/CMakeCache.txt"));
                    interp.cache.entries.insert(name, entry);
                }
            }
            Ok(false) => interp.issue(
                MessageType::FatalError,
                &format!("Cannot load cache file from {dir}/CMakeCache.txt"),
            ),
            Err(error) => interp.issue(MessageType::FatalError, &error),
        }
    }
    Ok(())
}

fn include_regular_expression(interp: &mut Interp, args: &[String]) -> CmdResult {
    if interp.mode == Mode::Script {
        return err("command is not scriptable");
    }
    if !(1..=2).contains(&args.len()) {
        return err("called with incorrect number of arguments");
    }
    let directory = Object::Directory(interp.mf_index());
    properties::set(
        interp,
        directory,
        "INCLUDE_REGULAR_EXPRESSION",
        Some(&args[0]),
    );
    if let Some(complain) = args.get(1) {
        properties::set(
            interp,
            directory,
            "COMPLAIN_REGULAR_EXPRESSION",
            Some(complain),
        );
    }
    Ok(())
}

fn file_api(interp: &mut Interp, args: &[String]) -> CmdResult {
    if interp.mode == Mode::Script {
        return err("command is not scriptable");
    }
    let subcommand = args.first().ok_or("must be called with arguments.")?;
    if subcommand != "QUERY" {
        return err(format!("does not recognize sub-command {subcommand}"));
    }
    let modes = [
        ("CODEMODEL", 2, 8),
        ("CACHE", 2, 0),
        ("CMAKEFILES", 1, 1),
        ("TOOLCHAINS", 1, 0),
    ];
    let mut values = BTreeMap::<&str, Vec<&str>>::new();
    let mut field = "";
    for arg in &args[1..] {
        if arg == "API_VERSION" || modes.iter().any(|(name, ..)| name == arg) {
            values.entry(arg).or_default();
            field = arg;
        } else if field.is_empty() {
            return err(format!(
                "QUERY subcommand given unknown argument \"{arg}\"."
            ));
        } else {
            values.entry(field).or_default().push(arg);
            if field == "API_VERSION" {
                field = "";
            }
        }
    }
    if let Some((keyword, _)) = values.iter().find(|(_, values)| values.is_empty()) {
        interp.issue(
            MessageType::FatalError,
            &format!("Error after keyword \"{keyword}\":\n  missing required value\n"),
        );
        return Ok(());
    }
    let api = values
        .get("API_VERSION")
        .and_then(|values| values.last())
        .copied()
        .unwrap_or_default();
    if !api.bytes().all(|byte| byte.is_ascii_digit()) {
        return err("QUERY subcommand given a non-integer API_VERSION.");
    }
    if api.parse::<u32>() != Ok(1) {
        return err(format!(
            "QUERY subcommand given an unsupported API_VERSION \"{api}\" (the only currently supported version is 1)."
        ));
    }
    let mut errors = Vec::new();
    for (keyword, major, minor) in modes {
        let Some(versions) = values.get(keyword) else {
            continue;
        };
        let mut error = format!(
            "None of the specified {keyword} versions is supported by this version of CMake."
        );
        for version in versions {
            let atoi = |text: &str| {
                std::ffi::CString::new(text).ok().map_or(0, |text| {
                    // SAFETY: atoi receives a valid C string for the duration of the call.
                    unsafe { libc::atoi(text.as_ptr()) }
                })
            };
            let requested_major = atoi(version);
            let requested_minor = version.split_once('.').map_or(0, |(_, text)| atoi(text));
            if requested_major < 1 || requested_minor < 0 {
                error = format!("Given a malformed version \"{version}\" for {keyword}.");
                break;
            }
            if requested_major == major && requested_minor <= minor {
                interp
                    .ext
                    .file_api_queries
                    .insert(keyword.into(), (major as u32, requested_minor as u32));
                error.clear();
                break;
            }
        }
        if !error.is_empty() {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        err(format!(
            "QUERY subcommand was given invalid arguments:\n  {}",
            errors.join("\n  ")
        ))
    }
}

fn exec_program(interp: &mut Interp, args: &[String]) -> CmdResult {
    match interp.policy_status("CMP0153") {
        PolicyStatus::New => {
            interp.issue(MessageType::FatalError, "The exec_program command should not be called; see CMP0153. Use execute_process() instead.");
            return Ok(());
        }
        PolicyStatus::Warn => {
            let warning = policy_warning(index_of("CMP0153").expect("registered policy"));
            interp.issue(
                MessageType::AuthorWarning,
                &format!("{warning}\nUse execute_process() instead."),
            );
        }
        PolicyStatus::Old => {}
    }
    let Some((program, tail)) = args.split_first() else {
        return err("called with incorrect number of arguments");
    };
    let mut arguments = Vec::new();
    let mut positional = Vec::new();
    let mut field = "";
    let mut output = "";
    let mut result = "";
    for arg in tail {
        if arg == "OUTPUT_VARIABLE" || (field != "OUTPUT_VARIABLE" && arg == "RETURN_VALUE") {
            field = arg;
        } else if field == "OUTPUT_VARIABLE" {
            if !output.is_empty() {
                return err("called with incorrect number of arguments");
            }
            output = arg;
            field = "";
        } else if field == "RETURN_VALUE" {
            if !result.is_empty() {
                return err("called with incorrect number of arguments");
            }
            result = arg;
            field = "";
        } else if arg == "ARGS" {
            field = arg;
        } else if field == "ARGS" {
            arguments.push(arg.as_str());
        } else {
            positional.push(arg);
        }
    }
    let mut command = if arguments.is_empty() {
        program.clone()
    } else {
        format!(
            "{} {} ",
            shlex::try_quote(program).map_or_else(|_| program.clone(), |text| text.into_owned()),
            arguments.join(" ")
        )
    };
    if let [dir] = positional.as_slice() {
        let _ = std::fs::create_dir_all(dir);
        command = format!("cd \"{dir}\" && {command}");
    }
    let (code, text) = if cfg!(windows) {
        // Upstream does not use a shell on Windows. It passes the legacy
        // command line verbatim to cmsysProcess after ConvertToRunCommandPath.
        let display_program = program.replace('/', "\\");
        let display = if arguments.is_empty() {
            display_program.clone()
        } else {
            format!("{display_program} {}", arguments.join(" "))
        };
        let run = Command::new(program).args(&arguments).output();
        run.map_or_else(
            |error| {
                let reason = if error.kind() == std::io::ErrorKind::NotFound {
                    "The system cannot find the file specified".to_owned()
                } else {
                    error.to_string()
                };
                (
                    -1,
                    format!("\nProcess failed because: {reason}\n\nfor command: {display}"),
                )
            },
            |result| {
                let mut text = String::from_utf8_lossy(&result.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&result.stderr));
                (result.status.code().unwrap_or(-1), text)
            },
        )
    } else {
        command.push_str(" 2>&1");
        if output.is_empty() {
            interp.stdout_line(&format!("running {command}"));
        }
        let run = Command::new("/bin/sh").args(["-c", &command]).output();
        run.map_or_else(
            |error| (-1, format!("\nProcess failed because: {error}")),
            |result| {
                (
                    result.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&result.stdout).into_owned(),
                )
            },
        )
    };
    if output.is_empty() {
        print!("{text}");
    } else {
        let trimmed = text.trim_matches([' ', '\n', '\r', '\t']);
        interp.set_def(
            output,
            if trimmed.is_empty() {
                text.as_str()
            } else {
                trimmed
            },
        );
    }
    if !result.is_empty() {
        interp.set_def(result, code.to_string());
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct HostInformation {
    os: BTreeMap<&'static str, String>,
    cpu: BTreeMap<String, String>,
    memory: BTreeMap<String, u64>,
    logical: usize,
    physical: usize,
}

/// `cmsys::SystemInformation::GetNumberOfPhysicalCPU`.
pub(crate) fn physical_cores() -> usize {
    HostInformation::read().physical
}

/// `cmExtraCodeLiteGenerator::CreateProjectSourceEntries`:
/// `info.GetNumberOfLogicalCPU() * info.GetNumberOfPhysicalCPU()`.
pub(crate) fn codelite_cpu_count() -> usize {
    let info = HostInformation::read();
    info.logical * info.physical
}

pub(crate) fn instrumentation_static_info() -> serde_json::Value {
    let info = HostInformation::read();
    let os = |name| info.os.get(name).map_or("", String::as_str);
    let cpu = |name| info.cpu.get(name).map_or("", String::as_str);
    let memory = |name| info.memory.get(name).copied().unwrap_or(0) / 1024;
    let vendor = cpu("vendor_id");
    serde_json::json!({
        "familyId": cpu("cpu family"),
        "hostname": os("HOSTNAME"),
        "is64Bits": usize::BITS == 64,
        "modelId": cpu("model"),
        "numberOfLogicalCPU": info.logical,
        "numberOfPhysicalCPU": info.physical,
        "OSName": os("OS_NAME"),
        "OSPlatform": os("OS_PLATFORM"),
        "OSRelease": os("OS_RELEASE"),
        "OSVersion": os("OS_VERSION"),
        "processorAPICID": cpu("apicid").parse::<i32>().unwrap_or(-1),
        "processorCacheSize": cpu("cache size").split_whitespace().next().and_then(|s| s.parse::<i32>().ok()).unwrap_or(-1),
        "processorClockFrequency": cpu("cpu MHz").parse::<f64>().unwrap_or(0.0),
        "processorName": cpu("model name"),
        "totalPhysicalMemory": memory("MemTotal"),
        "totalVirtualMemory": memory("SwapTotal"),
        "vendorString": vendor,
        "vendorID": match vendor {
            "GenuineIntel" => "Intel Corporation",
            "AuthenticAMD" => "Advanced Micro Devices",
            _ => vendor,
        },
    })
}

impl HostInformation {
    #[cfg(unix)]
    fn read_uname() -> Self {
        let mut info = Self::default();
        // SAFETY: uname writes a complete utsname on success. Its fields
        // are NUL-terminated arrays under the POSIX contract.
        unsafe {
            let mut buffer = std::mem::MaybeUninit::<libc::utsname>::uninit();
            if libc::uname(buffer.as_mut_ptr()) == 0 {
                let buffer = buffer.assume_init();
                for (key, value) in [
                    ("OS_NAME", &buffer.sysname),
                    ("OS_RELEASE", &buffer.release),
                    ("OS_VERSION", &buffer.version),
                    ("OS_PLATFORM", &buffer.machine),
                    ("HOSTNAME", &buffer.nodename),
                ] {
                    info.os.insert(
                        key,
                        std::ffi::CStr::from_ptr(value.as_ptr())
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        info
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    fn read() -> Self {
        let mut info = Self::read_uname();
        let cpus = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let mut packages = BTreeMap::new();
        for section in cpus.split("\n\n") {
            let details: BTreeMap<_, _> = section
                .lines()
                .filter_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    Some((key.trim().to_owned(), value.trim().to_owned()))
                })
                .collect();
            if details.contains_key("processor") {
                info.logical += 1;
                if let Some(package) = details.get("physical id") {
                    let cores = details
                        .get("cpu cores")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(1);
                    packages.insert(package.clone(), cores);
                }
            }
            if info.cpu.is_empty() {
                info.cpu = details;
            }
        }
        info.logical = info.logical.max(1);
        info.physical = if packages.is_empty() {
            info.logical
        } else {
            packages.values().sum()
        };
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        for (key, value) in meminfo.lines().filter_map(|line| line.split_once(':')) {
            if let Some(value) = value
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<u64>().ok())
            {
                info.memory.insert(key.into(), value);
            }
        }
        info
    }

    /// kwsys `SystemInformationImplementation::QueryOSInformation` and
    /// `ParseSysCtl`, using the kernel values rather than Linux procfs.
    #[cfg(target_os = "macos")]
    fn read() -> Self {
        let mut info = Self::read_uname();
        for (key, option) in [
            ("OS_NAME", "-productName"),
            ("OS_RELEASE", "-productVersion"),
            ("OS_VERSION", "-buildVersion"),
        ] {
            let version = Command::new("sw_vers")
                .arg(option)
                .output()
                .map(|output| crate::bytes::decode(&output.stdout).replace(['\r', '\n'], ""))
                .unwrap_or_default();
            info.os.insert(key, version);
        }

        info.logical = mac_sysctl_i32(c"hw.logicalcpu").unwrap_or(1) as usize;
        info.physical = mac_sysctl_i32(c"hw.physicalcpu").unwrap_or(1) as usize;
        let brand = mac_sysctl_string(c"machdep.cpu.brand_string");
        info.cpu.insert("model name".into(), brand.clone());
        info.cpu.insert("extended processor name".into(), brand);
        let frequency = mac_sysctl_i64(c"hw.cpufrequency").unwrap_or_default() as f32 / 1_000_000.0;
        info.cpu.insert("cpu MHz".into(), frequency.to_string());
        if let Some(family) = mac_sysctl_i32(c"machdep.cpu.family") {
            info.cpu.insert("cpu family".into(), family.to_string());
            info.cpu
                .insert("vendor_id".into(), mac_sysctl_string(c"machdep.cpu.vendor"));
            info.cpu.insert(
                "model".into(),
                mac_sysctl_i32(c"machdep.cpu.model")
                    .unwrap_or_default()
                    .to_string(),
            );
            let features = mac_sysctl_string(c"machdep.cpu.features");
            let flags = features
                .split_ascii_whitespace()
                .filter(|flag| {
                    matches!(
                        *flag,
                        "FPU" | "TSC" | "MMX" | "SSE" | "SSE2" | "APIC" | "CMOV" | "MTRR" | "ACPI"
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            info.cpu.insert("flags".into(), flags);
        } else {
            let machine = mac_sysctl_string(c"hw.machine");
            if machine.contains("arm64") {
                info.cpu.insert("vendor_id".into(), "Apple".into());
                if mac_sysctl_i32(c"hw.optional.floatingpoint").is_some_and(|fpu| fpu != 0) {
                    info.cpu.insert("flags".into(), "fpu".into());
                }
            } else if machine.contains("Power") {
                info.cpu.insert("vendor_id".into(), "IBM".into());
                info.cpu.insert(
                    "cpu family".into(),
                    mac_sysctl_i32(c"hw.cputype")
                        .unwrap_or_default()
                        .to_string(),
                );
                info.cpu.insert(
                    "model".into(),
                    mac_sysctl_i32(c"hw.cpusubtype")
                        .unwrap_or_default()
                        .to_string(),
                );
            }
        }

        let total = mac_sysctl_i64(c"hw.memsize").unwrap_or_default() as u64;
        info.memory.insert("MemTotal".into(), total / 1024);
        mac_memory(&mut info.memory);
        info
    }

    #[cfg(windows)]
    fn read() -> Self {
        use windows_sys::Win32::System::SystemInformation::{
            ComputerNameDnsFullyQualified, ComputerNamePhysicalDnsHostname, GetComputerNameExA,
            GetLogicalProcessorInformation, GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX,
            RelationProcessorCore, SYSTEM_INFO, SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
        };
        use windows_sys::Win32::System::Threading::{
            IsProcessorFeaturePresent, PF_MMX_INSTRUCTIONS_AVAILABLE,
            PF_XMMI_INSTRUCTIONS_AVAILABLE, PF_XMMI64_INSTRUCTIONS_AVAILABLE,
        };

        let mut info = Self::default();
        let computer_name = |kind| -> String {
            let mut size = 0u32;
            // SAFETY: null output is valid when querying the required size.
            unsafe { GetComputerNameExA(kind, std::ptr::null_mut(), &mut size) };
            if size == 0 {
                return String::new();
            }
            let mut buffer = vec![0u8; size as usize];
            // SAFETY: buffer has the size requested by the first call.
            if unsafe { GetComputerNameExA(kind, buffer.as_mut_ptr(), &mut size) } == 0 {
                return String::new();
            }
            buffer.truncate(size as usize);
            crate::bytes::decode(&buffer)
        };
        let host = computer_name(ComputerNamePhysicalDnsHostname);
        info.os.insert("OS_NAME", "Windows".into());
        let (release, version) = windows_os_version();
        info.os.insert("OS_RELEASE", release);
        info.os.insert("OS_VERSION", version);
        info.os.insert(
            "OS_PLATFORM",
            std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_default(),
        );
        info.os.insert("HOSTNAME", host);
        info.os
            .insert("FQDN_WINDOWS", computer_name(ComputerNameDnsFullyQualified));

        // SAFETY: sys_info is a valid output object.
        let mut system_info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut system_info) };
        info.logical = system_info.dwNumberOfProcessors.max(1) as usize;
        info.physical = info.logical;
        let mut length = 0u32;
        // SAFETY: null with zero length queries the needed byte count.
        unsafe { GetLogicalProcessorInformation(std::ptr::null_mut(), &mut length) };
        if length != 0 {
            let count =
                length as usize / std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
            let mut entries = vec![
                SYSTEM_LOGICAL_PROCESSOR_INFORMATION {
                    ProcessorMask: 0,
                    Relationship: 0,
                    Anonymous: unsafe { std::mem::zeroed() },
                };
                count
            ];
            // SAFETY: entries spans exactly `length` writable bytes.
            if unsafe { GetLogicalProcessorInformation(entries.as_mut_ptr(), &mut length) } != 0 {
                let physical = entries
                    .iter()
                    .filter(|entry| entry.Relationship == RelationProcessorCore)
                    .count();
                if physical != 0 {
                    info.physical = physical;
                }
            }
        }

        let mut memory: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        memory.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: memory is valid and has its length initialized.
        if unsafe { GlobalMemoryStatusEx(&mut memory) } != 0 {
            info.memory
                .insert("MemTotal".into(), memory.ullTotalPhys / 1024);
            info.memory
                .insert("MemFree".into(), memory.ullAvailPhys / 1024);
            info.memory
                .insert("MemAvailable".into(), memory.ullAvailPhys / 1024);
            info.memory
                .insert("SwapTotal".into(), memory.ullTotalPageFile / 1024);
            info.memory
                .insert("SwapFree".into(), memory.ullAvailPageFile / 1024);
        }

        let mut flags = Vec::new();
        // SAFETY: IsProcessorFeaturePresent is side-effect free.
        unsafe {
            if IsProcessorFeaturePresent(PF_MMX_INSTRUCTIONS_AVAILABLE) != 0 {
                flags.push("mmx");
            }
            if IsProcessorFeaturePresent(PF_XMMI_INSTRUCTIONS_AVAILABLE) != 0 {
                flags.push("sse");
            }
            if IsProcessorFeaturePresent(PF_XMMI64_INSTRUCTIONS_AVAILABLE) != 0 {
                flags.push("sse2");
            }
        }
        info.cpu.insert("flags".into(), flags.join(" "));
        windows_cpu_identity(&mut info);
        info
    }

    fn query(&self, key: &str) -> Option<String> {
        let memory = |key: &str| self.memory.get(key).copied().unwrap_or(0);
        let flag = |flag: &str| {
            self.cpu
                .get("flags")
                .is_some_and(|flags| flags.split_whitespace().any(|value| value == flag))
        };
        let boolean = |value: bool| if value { "1" } else { "0" }.to_owned();
        Some(match key {
            "FQDN" => {
                fully_qualified_name(self.os.get("HOSTNAME").map_or("localhost", String::as_str))
            }
            "NUMBER_OF_LOGICAL_CORES" => self.logical.to_string(),
            "NUMBER_OF_PHYSICAL_CORES" => self.physical.to_string(),
            "TOTAL_VIRTUAL_MEMORY" => (memory("SwapTotal") / 1024).to_string(),
            "AVAILABLE_VIRTUAL_MEMORY" => (memory("SwapFree") / 1024).to_string(),
            "TOTAL_PHYSICAL_MEMORY" => (memory("MemTotal") / 1024).to_string(),
            "AVAILABLE_PHYSICAL_MEMORY" => {
                ((memory("MemFree") + memory("Buffers") + memory("Cached")) / 1024).to_string()
            }
            "IS_64BIT" => boolean(usize::BITS == 64),
            "HAS_FPU" => boolean(flag("fpu")),
            "HAS_MMX" => boolean(flag("mmx")),
            "HAS_MMX_PLUS" => boolean(flag("mmxext")),
            "HAS_SSE" => boolean(flag("sse")),
            "HAS_SSE2" => boolean(flag("sse2")),
            "HAS_SSE_MMX" => boolean(flag("ssemmx")),
            "HAS_SSE_FP" | "HAS_IA64" => boolean(false),
            "HAS_AMD_3DNOW" => boolean(flag("3dnow")),
            "HAS_AMD_3DNOW_PLUS" => boolean(flag("3dnowext")),
            "HAS_SERIAL_NUMBER" => boolean(flag("pn")),
            "PROCESSOR_SERIAL_NUMBER" => String::new(),
            #[cfg(windows)]
            "MSYSTEM_PREFIX" => msystem_prefix(),
            "PROCESSOR_NAME" => self
                .cpu
                .get("extended processor name")
                .cloned()
                .unwrap_or_else(|| self.processor_name()),
            "PROCESSOR_DESCRIPTION" => {
                let mut model = self.cpu.get("model name").cloned().unwrap_or_default();
                if model.is_empty() {
                    let frequency = self.cpu.get("cpu MHz").cloned().unwrap_or_default();
                    let vendor = self.cpu.get("vendor_id").cloned().unwrap_or_default();
                    let name = self
                        .cpu
                        .get("extended processor name")
                        .cloned()
                        .unwrap_or_else(|| self.processor_name());
                    model = format!("{frequency} MHz {vendor} {name}");
                }
                let mut description = format!("{} core {model}", self.physical);
                while description.contains("  ") {
                    description = description.replace("  ", " ");
                }
                description
            }
            _ => self.os.get(key)?.clone(),
        })
    }

    fn processor_name(&self) -> String {
        let cpu = |key: &str| self.cpu.get(key).map_or("", String::as_str);
        match (cpu("vendor_id"), cpu("cpu family"), cpu("model")) {
            ("GenuineIntel", "6", "1") => "Pentium Pro",
            ("GenuineIntel", "6", "3" | "5" | "6") => "Pentium II",
            ("GenuineIntel", "6", "7" | "8" | "10" | "11") => "Pentium III",
            ("GenuineIntel", "6", _) => "Unknown P6 family",
            ("GenuineIntel", "15", _) => "Pentium 4",
            _ => return cpu("model name").to_owned(),
        }
        .into()
    }
}

#[cfg(target_os = "macos")]
fn mac_sysctl(name: &std::ffi::CStr, buffer: &mut [u8]) -> Option<usize> {
    let mut length = buffer.len();
    // SAFETY: the name is NUL-terminated and the writable buffer has length
    // bytes. Null newp and zero newlen make this a read-only query.
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && length <= buffer.len()).then_some(length)
}

#[cfg(target_os = "macos")]
fn mac_sysctl_i32(name: &std::ffi::CStr) -> Option<i32> {
    let mut value = [0; 4];
    (mac_sysctl(name, &mut value)? == value.len()).then(|| i32::from_ne_bytes(value))
}

#[cfg(target_os = "macos")]
fn mac_sysctl_i64(name: &std::ffi::CStr) -> Option<i64> {
    let mut value = [0; 8];
    (mac_sysctl(name, &mut value)? == value.len()).then(|| i64::from_ne_bytes(value))
}

#[cfg(target_os = "macos")]
fn mac_sysctl_string(name: &std::ffi::CStr) -> String {
    let mut value = [0; 4096];
    let Some(length) = mac_sysctl(name, &mut value) else {
        return String::new();
    };
    let bytes = &value[..length];
    crate::bytes::decode(bytes.strip_suffix(&[0]).unwrap_or(bytes))
}

#[cfg(target_os = "macos")]
#[allow(
    deprecated,
    reason = "libc still provides mach_host_self; no extra crate for one call"
)]
fn mac_memory(memory: &mut BTreeMap<String, u64>) {
    let mut stats = std::mem::MaybeUninit::<libc::vm_statistics_data_t>::uninit();
    let mut count = (std::mem::size_of::<libc::vm_statistics_data_t>()
        / std::mem::size_of::<libc::integer_t>())
        as libc::mach_msg_type_number_t;
    // SAFETY: count describes the stats buffer in integer_t words.
    let status = unsafe {
        libc::host_statistics(
            libc::mach_host_self(),
            libc::HOST_VM_INFO,
            stats.as_mut_ptr().cast(),
            &mut count,
        )
    };
    if status == libc::KERN_SUCCESS
        && let Some(pagesize) = mac_sysctl_i64(c"hw.pagesize")
    {
        // SAFETY: host_statistics succeeded and initialized the page counts.
        let stats = unsafe { stats.assume_init() };
        let available =
            (u64::from(stats.free_count) + u64::from(stats.inactive_count)) * pagesize as u64;
        memory.insert("MemFree".into(), available / 1024);
    }

    let mut mib = [libc::CTL_VM, libc::VM_SWAPUSAGE];
    let mut usage = std::mem::MaybeUninit::<libc::xsw_usage>::uninit();
    let mut length = std::mem::size_of::<libc::xsw_usage>();
    // SAFETY: both buffers have the sizes supplied to sysctl.
    let status = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            usage.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if status == 0 && length == std::mem::size_of::<libc::xsw_usage>() {
        // SAFETY: sysctl successfully returned the complete xsw_usage value.
        let usage = unsafe { usage.assume_init() };
        memory.insert("SwapTotal".into(), usage.xsu_total / 1024);
        memory.insert("SwapFree".into(), usage.xsu_avail / 1024);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn cpuid(leaf: u32) -> [u32; 4] {
    let result = std::arch::x86_64::__cpuid(leaf);
    [result.eax, result.ebx, result.ecx, result.edx]
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn cpuid_bytes(leaf: u32) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    for (index, value) in cpuid(leaf).into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn classical_cpu_name(vendor: &str, family: u32, model: u32, extended_family: u32) -> String {
    if vendor != "GenuineIntel" {
        return format!("Unknown {vendor} family");
    }
    match family {
        3 => "Newer i80386 family",
        4 => match model {
            0 => "i80486DX-25/33",
            1 => "i80486DX-50",
            2 => "i80486SX",
            3 => "i80486DX2",
            4 => "i80486SL",
            5 => "i80486SX2",
            7 => "i80486DX2 WriteBack",
            8 => "i80486DX4",
            9 => "i80486DX4 WriteBack",
            _ => "Unknown 80486 family",
        },
        5 => match model {
            0 => "P5 A-Step",
            1 => "P5",
            2 | 7 => "P54C",
            3 => "P24T OverDrive",
            4 => "P55C",
            8 => "P55C (0.25micron)",
            _ => "Unknown Pentium family",
        },
        6 => match model {
            0 => "P6 A-Step",
            1 => "P6",
            3 => "Pentium II (0.28 micron)",
            5 => "Pentium II (0.25 micron)",
            6 => "Pentium II With On-Die L2 Cache",
            7 => "Pentium III (0.25 micron)",
            8 => "Pentium III (0.18 micron) With 256 KB On-Die L2 Cache ",
            0xa => "Pentium III (0.18 micron) With 1 Or 2 MB On-Die L2 Cache ",
            0xb => "Pentium III (0.13 micron) With 256 Or 512 KB On-Die L2 Cache ",
            23 => "Intel(R) Core(TM)2 Duo CPU     T9500  @ 2.60GHz",
            _ => "Unknown P6 family",
        },
        7 => "Intel Merced (IA-64)",
        0xf => match extended_family {
            0 => match model {
                0 | 1 => "Pentium IV (0.18 micron)",
                2 => "Pentium IV (0.13 micron)",
                _ => "Unknown Pentium 4 family",
            },
            1 => "Intel McKinley (IA-64)",
            _ => "Pentium",
        },
        _ => "Unknown Intel family",
    }
    .to_owned()
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn extended_cpuid_supported(vendor: &str, family: u32, model: u32, leaf: u32) -> bool {
    let vendor_supported = match vendor {
        "AuthenticAMD" | "AMD ISBETTER" | "HygonGenuine" => {
            family >= 5 && !(family == 5 && model < 6)
        }
        "CyrixInstead" => family >= 5 && !(family == 5 && model < 4) && !(family == 6 && model < 5),
        "CentaurHauls" => family >= 5 && !(family == 5 && model < 8),
        "GenuineIntel" => family >= 0xf,
        _ => true,
    };
    if !vendor_supported {
        return false;
    }
    let extended_max = cpuid(0x80000000)[0];
    (leaf & 0x7fffffff) <= (extended_max & 0x7fffffff)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn windows_cpu_identity(info: &mut HostInformation) {
    let vendor_leaf = cpuid(0);
    let mut vendor = Vec::with_capacity(12);
    vendor.extend_from_slice(&vendor_leaf[1].to_le_bytes());
    vendor.extend_from_slice(&vendor_leaf[3].to_le_bytes());
    vendor.extend_from_slice(&vendor_leaf[2].to_le_bytes());
    let vendor = String::from_utf8_lossy(&vendor).into_owned();
    let signature = cpuid(1);
    let eax = signature[0];
    let edx = signature[3];
    let family = (eax & 0x00000f00) >> 8;
    let model = (eax & 0x000000f0) >> 4;
    let extended_family = (eax & 0x0ff00000) >> 20;
    info.cpu.insert("vendor_id".into(), vendor.clone());
    info.cpu.insert("cpu family".into(), family.to_string());
    info.cpu.insert("model".into(), model.to_string());

    let mut flags = Vec::new();
    if edx & 0x00000001 != 0 {
        flags.push("fpu");
    }
    if edx & 0x00040000 != 0 {
        flags.push("pn");
    }
    if edx & 0x00800000 != 0 {
        flags.push("mmx");
    }
    if edx & 0x02000000 != 0 {
        flags.push("sse");
    }
    if edx & 0x04000000 != 0 {
        flags.push("sse2");
    }
    if edx & 0x40000000 != 0 {
        flags.push("ia64");
    }
    if vendor != "GenuineIntel" && extended_cpuid_supported(&vendor, family, model, 0x80000001) {
        let extended = cpuid(0x80000001)[3];
        if extended & 0x80000000 != 0 {
            flags.push("3dnow");
        }
        if extended & 0x40000000 != 0 {
            flags.push("3dnowext");
        }
        if extended & 0x00400000 != 0 {
            flags.push("ssemmx");
            if vendor == "AuthenticAMD" || vendor == "HygonGenuine" {
                flags.push("mmxext");
            }
        }
    }
    info.cpu.insert("flags".into(), flags.join(" "));

    let mut brand = Vec::new();
    if (0x80000002..=0x80000004).all(|leaf| extended_cpuid_supported(&vendor, family, model, leaf))
    {
        for leaf in 0x80000002..=0x80000004 {
            brand.extend_from_slice(&cpuid_bytes(leaf));
        }
    }
    let brand = String::from_utf8_lossy(&brand)
        .trim_end_matches('\0')
        .trim()
        .to_owned();
    let classical = classical_cpu_name(&vendor, family, model, extended_family);
    if brand.is_empty() {
        info.cpu.insert("extended processor name".into(), classical);
    } else {
        info.cpu.insert("model name".into(), brand.clone());
        info.cpu.insert("extended processor name".into(), brand);
    }
    if let Ok(mhz) = windows_registry_read_value(
        "HKEY_LOCAL_MACHINE\\HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0",
        "~MHz",
    ) {
        info.cpu.insert("cpu MHz".into(), mhz);
    }
}

#[cfg(all(windows, not(target_arch = "x86_64")))]
fn windows_cpu_identity(info: &mut HostInformation) {
    info.cpu.insert(
        "model name".into(),
        std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default(),
    );
}

#[cfg(windows)]
fn windows_os_version() -> (String, String) {
    use windows_sys::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOEXW};

    let mut info: OSVERSIONINFOEXW = unsafe { std::mem::zeroed() };
    info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOEXW>() as u32;
    // SAFETY: info is a valid version-info structure whose size field is set.
    if unsafe { GetVersionExW((&raw mut info).cast()) } == 0 {
        return (String::new(), String::new());
    }
    let mut release = String::new();
    if info.dwMajorVersion <= 4 {
        release.push_str("NT");
    }
    if info.dwMajorVersion == 5 && info.dwMinorVersion == 0 {
        release.push_str("2000");
    }
    if info.dwMajorVersion == 5 && matches!(info.dwMinorVersion, 1 | 2) {
        release.push_str("XP");
    }
    const VER_NT_WORKSTATION: u8 = 1;
    const VER_NT_SERVER: u8 = 3;
    const VER_SUITE_DATACENTER: u16 = 0x80;
    const VER_SUITE_ENTERPRISE: u16 = 0x2;
    const VER_SUITE_PERSONAL: u16 = 0x200;
    if info.wProductType == VER_NT_WORKSTATION {
        if info.dwMajorVersion == 6 && info.dwMinorVersion == 0 {
            release.push_str("Vista");
        }
        if info.dwMajorVersion == 6 && info.dwMinorVersion == 1 {
            release.push('7');
        }
        if info.wSuiteMask & VER_SUITE_PERSONAL != 0 {
            release.push_str(" Personal");
        } else {
            release.push_str(" Professional");
        }
    } else if info.wProductType == VER_NT_SERVER {
        if info.dwMajorVersion == 5 && info.dwMinorVersion == 1 {
            release.push_str(".NET");
        }
        if info.wSuiteMask & VER_SUITE_DATACENTER != 0 {
            release.push_str(" DataCenter Server");
        } else if info.wSuiteMask & VER_SUITE_ENTERPRISE != 0 {
            release.push_str(" Advanced Server");
        } else {
            release.push_str(" Server");
        }
    }
    let csd_len = info
        .szCSDVersion
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(info.szCSDVersion.len());
    let csd = String::from_utf16_lossy(&info.szCSDVersion[..csd_len]);
    let version = if info.dwMajorVersion <= 4 {
        format!(
            "version {}.{} {} (Build {})",
            info.dwMajorVersion,
            info.dwMinorVersion,
            csd,
            info.dwBuildNumber & 0xffff
        )
    } else {
        format!("{} (Build {})", csd, info.dwBuildNumber & 0xffff)
    };
    (release, version)
}

#[cfg(windows)]
fn msystem_prefix() -> String {
    let Ok(msystem) = std::env::var("MSYSTEM") else {
        return String::new();
    };
    if msystem.is_empty() {
        return String::new();
    }
    if let Ok(mut prefix) = std::env::var("MSYSTEM_PREFIX") {
        prefix = prefix.replace('\\', "/");
        if std::path::Path::new(&prefix).is_dir() {
            return prefix;
        }
    }
    let prefixes: &[&str] = match msystem.as_str() {
        "MSYS" => &["/usr"],
        "MINGW32" => &["/mingw32", "/mingw"],
        "MINGW64" => &["/mingw64"],
        "UCRT64" => &["/ucrt64"],
        "CLANG32" => &["/clang32"],
        "CLANG64" => &["/clang64"],
        "CLANGARM64" => &["/clangarm64"],
        _ => &[],
    };
    find_msystem_prefix(prefixes)
}

#[cfg(windows)]
fn find_msystem_prefix(prefixes: &[&str]) -> String {
    for prefix in prefixes {
        for mut command in [Command::new("cygpath"), {
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg(format!("cd \"{prefix}\" && cmd //c cd"));
            command
        }] {
            if command.get_program() == "cygpath" {
                command.arg("-w").arg(prefix);
            }
            if let Ok(output) = command.output()
                && output.status.success()
            {
                let mut out = String::from_utf8_lossy(&output.stdout)
                    .trim()
                    .replace('\\', "/");
                if std::path::Path::new(&out).is_dir() {
                    return std::mem::take(&mut out);
                }
            }
        }
    }
    String::new()
}

#[cfg(unix)]
fn fully_qualified_name(hostname: &str) -> String {
    let mut addresses = std::ptr::null_mut();
    // SAFETY: on success getifaddrs returns a linked list owned by this
    // call. The information stays valid until freeifaddrs.
    unsafe {
        if libc::getifaddrs(&mut addresses) != 0 {
            return hostname.to_owned();
        }
        let mut result = hostname.to_owned();
        let mut entry = addresses;
        while let Some(interface) = entry.as_ref() {
            entry = interface.ifa_next;
            let Some(address) = interface.ifa_addr.as_ref() else {
                continue;
            };
            if interface.ifa_flags & libc::IFF_LOOPBACK as libc::c_uint != 0 {
                continue;
            }
            let length = match i32::from(address.sa_family) {
                libc::AF_INET => std::mem::size_of::<libc::sockaddr_in>(),
                libc::AF_INET6 => std::mem::size_of::<libc::sockaddr_in6>(),
                _ => continue,
            };
            let mut host = [0; libc::NI_MAXHOST as usize];
            if libc::getnameinfo(
                address,
                length as libc::socklen_t,
                host.as_mut_ptr(),
                host.len() as libc::socklen_t,
                std::ptr::null_mut(),
                0,
                libc::NI_NAMEREQD,
            ) == 0
            {
                let candidate = std::ffi::CStr::from_ptr(host.as_ptr()).to_string_lossy();
                if candidate.len() > hostname.len() && candidate.contains(hostname) {
                    result = candidate.into_owned();
                    break;
                }
            }
        }
        libc::freeifaddrs(addresses);
        result
    }
}

#[cfg(windows)]
fn fully_qualified_name(hostname: &str) -> String {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNameDnsFullyQualified, GetComputerNameExA,
    };
    let mut size = 0u32;
    // SAFETY: null output is valid when querying the required size.
    unsafe {
        GetComputerNameExA(
            ComputerNameDnsFullyQualified,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if size == 0 {
        return hostname.to_owned();
    }
    let mut buffer = vec![0u8; size as usize];
    // SAFETY: buffer has the size requested by the first call.
    if unsafe {
        GetComputerNameExA(
            ComputerNameDnsFullyQualified,
            buffer.as_mut_ptr(),
            &mut size,
        )
    } == 0
    {
        return hostname.to_owned();
    }
    buffer.truncate(size as usize);
    let fqdn = crate::bytes::decode(&buffer);
    if fqdn.is_empty() {
        hostname.to_owned()
    } else {
        fqdn
    }
}

fn parse_os_release(line: &str) -> Option<(String, String)> {
    let (key, value) = line
        .trim_start_matches(char::is_whitespace)
        .split_once('=')?;
    let mut key_bytes = key.bytes();
    if !key_bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        || !key_bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    let mut chars = value.chars();
    let first = chars.next()?;
    let mut text = String::new();
    match first {
        '\'' | '"' => {
            for ch in chars {
                if ch == first && !text.ends_with('\\') {
                    break;
                }
                if ch == first {
                    text.pop();
                }
                text.push(ch);
            }
        }
        '#' | '\\' => return None,
        _ => {
            text.push(first);
            text.extend(chars.take_while(|ch| *ch != '#' && !ch.is_ascii_whitespace()));
        }
    }
    (!text.is_empty()).then(|| (key.to_owned(), text))
}

fn distribution(interp: &mut Interp) -> BTreeMap<String, String> {
    let sysroot = interp.get_safe("CMAKE_SYSROOT");
    for path in ["/etc/os-release", "/usr/lib/os-release"] {
        let path = format!("{sysroot}{path}");
        if Path::new(&path).is_file() {
            let mut data = BTreeMap::new();
            if let Ok(text) = std::fs::read_to_string(path) {
                for (key, value) in text.lines().filter_map(parse_os_release) {
                    data.entry(key).or_insert(value);
                }
            }
            if !data.is_empty() {
                return data;
            }
            break;
        }
    }
    let root = format!("{}/Modules/Internal/OSRelease", interp.cmake_root);
    let mut scripts: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path().to_string_lossy().into_owned())
        .collect();
    scripts.extend(expand_list(
        &interp.get_safe("CMAKE_GET_OS_RELEASE_FALLBACK_SCRIPTS"),
        false,
    ));
    let order = |path: &str| {
        let name = Path::new(path).file_name()?.to_str()?;
        let prefix = name.get(..3)?;
        (name.len() >= 11
            && prefix.bytes().all(|byte| byte.is_ascii_digit())
            && name.as_bytes()[3] == b'-')
            .then(|| prefix.parse::<u32>().ok())
            .flatten()
    };
    scripts.retain(|path| order(path).is_some());
    scripts.sort_by_cached_key(|path| order(path));
    let result_name = "CMAKE_GET_OS_RELEASE_FALLBACK_RESULT";
    let mut data = BTreeMap::new();
    for script in scripts {
        interp.unset_def(result_name);
        if !interp.read_dependent_file(&script, false) || interp.error {
            continue;
        }
        for variable in expand_list(&interp.get_safe(result_name), false) {
            let value = interp.get_safe(&variable);
            interp.unset_def(&variable);
            if let Some(key) = variable.strip_prefix("CMAKE_GET_OS_RELEASE_FALLBACK_RESULT_") {
                data.entry(key.to_owned()).or_insert(value);
            }
        }
        if !data.is_empty() {
            data.insert("USED_FALLBACK_SCRIPT".into(), script);
            break;
        }
    }
    interp.unset_def(result_name);
    data
}

fn host_system_information(interp: &mut Interp, args: &[String]) -> CmdResult {
    if args.len() < 2 || args[0] != "RESULT" {
        return err("missing RESULT specification.");
    }
    if args.len() < 4 || args[2] != "QUERY" {
        return err("missing QUERY specification");
    }
    let output = &args[1];
    if args[3] == "WINDOWS_REGISTRY" {
        return registry_query(interp, output, &args[4..]);
    }
    let mut result = String::new();
    for key in &args[3..] {
        if !result.is_empty() {
            result.push(';');
        }
        if let Some(key) = key.strip_prefix("DISTRIB_") {
            if interp.ext.distribution.is_none() {
                interp.ext.distribution = Some(distribution(interp));
            }
            let data = interp
                .ext
                .distribution
                .as_ref()
                .expect("initialized distribution");
            if key == "INFO" {
                let values: Vec<_> = data
                    .iter()
                    .map(|(key, value)| (format!("{output}_{key}"), value.clone()))
                    .collect();
                result.push_str(
                    &values
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(";"),
                );
                for (name, value) in values {
                    interp.set_def(name, value);
                }
            } else if let Some(value) = data.get(key) {
                result.push_str(value);
            }
        } else {
            let info = interp
                .ext
                .host_information
                .get_or_insert_with(HostInformation::read);
            let value = info
                .query(key)
                .ok_or_else(|| format!("does not recognize <key> {key}"))?;
            result.push_str(&value);
        }
    }
    interp.set_def(output, result);
    Ok(())
}

fn registry_query(interp: &mut Interp, result: &str, args: &[String]) -> CmdResult {
    let Some((args_key, args)) = args.split_first() else {
        return err("missing <key> specification.");
    };
    let mut options = BTreeMap::new();
    let mut unknown = Vec::new();
    let mut missing = BTreeSet::new();
    let keywords = [
        "VALUE",
        "VALUE_NAMES",
        "SUBKEYS",
        "VIEW",
        "SEPARATOR",
        "ERROR_VARIABLE",
    ];
    let mut index = 0;
    while let Some(arg) = args.get(index).map(String::as_str) {
        index += 1;
        match arg {
            "VALUE_NAMES" | "SUBKEYS" => {
                options.insert(arg, "1");
            }
            "VALUE" | "VIEW" | "SEPARATOR" | "ERROR_VARIABLE" => {
                if let Some(value) = args
                    .get(index)
                    .filter(|value| !keywords.contains(&value.as_str()))
                {
                    options.insert(arg, value.as_str());
                    index += 1;
                } else {
                    missing.insert(arg);
                }
            }
            _ => unknown.push(arg),
        }
    }
    if !unknown.is_empty() {
        return err(format!(
            "given invalid argument(s) \"{}\".",
            unknown.join(", ")
        ));
    }
    if !missing.is_empty() {
        let errors: String = missing
            .iter()
            .map(|keyword| {
                format!("Error after keyword \"{keyword}\":\n  missing required value\n")
            })
            .collect();
        interp.issue(MessageType::FatalError, &errors);
        return Ok(());
    }
    let _ = args_key;
    let view = options.get("VIEW").copied().unwrap_or_default();
    if !matches!(
        view,
        "" | "64" | "32" | "64_32" | "32_64" | "HOST" | "TARGET" | "BOTH"
    ) {
        return err(format!("given invalid value for VIEW: {view}."));
    }
    let value = options.get("VALUE").is_some_and(|value| !value.is_empty());
    if usize::from(value)
        + usize::from(options.contains_key("VALUE_NAMES"))
        + usize::from(options.contains_key("SUBKEYS"))
        > 1
    {
        return err("given mutually exclusive sub-options VALUE, VALUE_NAMES or SUBKEYS.");
    }
    interp.set_def(result, "");
    #[cfg(windows)]
    let registry_error = {
        let key = args_key;
        let value_name = options.get("VALUE").copied().unwrap_or("");
        match windows_registry_read_value(key, value_name) {
            Ok(value) => {
                interp.set_def(result, value);
                String::new()
            }
            Err(error) => error,
        }
    };
    #[cfg(not(windows))]
    let registry_error = "No Registry on this platform.".to_owned();
    if let Some(error) = options
        .get("ERROR_VARIABLE")
        .filter(|name| !name.is_empty())
    {
        interp.set_def(*error, registry_error);
    }
    Ok(())
}

#[cfg(windows)]
fn windows_registry_read_value(key: &str, value_name: &str) -> Result<String, String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        HKEY_USERS, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_QWORD, REG_SZ, RegCloseKey,
        RegOpenKeyExW, RegQueryValueExW,
    };

    let split = key.find(['\\', '/']).map_or(key.len(), |index| index);
    let root = &key[..split];
    let subkey = if split == key.len() {
        ""
    } else {
        &key[split + 1..]
    };
    let root: HKEY = if root.eq_ignore_ascii_case("HKCU")
        || root.eq_ignore_ascii_case("HKEY_CURRENT_USER")
    {
        HKEY_CURRENT_USER
    } else if root.eq_ignore_ascii_case("HKLM") || root.eq_ignore_ascii_case("HKEY_LOCAL_MACHINE") {
        HKEY_LOCAL_MACHINE
    } else if root.eq_ignore_ascii_case("HKCR") || root.eq_ignore_ascii_case("HKEY_CLASSES_ROOT") {
        HKEY_CLASSES_ROOT
    } else if root.eq_ignore_ascii_case("HKCC") || root.eq_ignore_ascii_case("HKEY_CURRENT_CONFIG")
    {
        HKEY_CURRENT_CONFIG
    } else if root.eq_ignore_ascii_case("HKU") || root.eq_ignore_ascii_case("HKEY_USERS") {
        HKEY_USERS
    } else {
        return Err(format!("{root}: invalid root key."));
    };
    fn wide(text: &str) -> Vec<u16> {
        text.replace('/', "\\")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    }
    fn system_error(code: u32) -> String {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::System::Diagnostics::Debug::{
            FORMAT_MESSAGE_ALLOCATE_BUFFER, FORMAT_MESSAGE_FROM_SYSTEM, FormatMessageW,
        };

        let mut message: *mut u16 = std::ptr::null_mut();
        // SAFETY: FormatMessage allocates the output buffer when requested;
        // it is freed with LocalFree below.
        let len = unsafe {
            FormatMessageW(
                FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_ALLOCATE_BUFFER,
                std::ptr::null(),
                code,
                0,
                (&raw mut message).cast(),
                1024,
                std::ptr::null(),
            )
        };
        if len == 0 || message.is_null() {
            return "Windows Registry: unexpected error.".to_owned();
        }
        // SAFETY: message points to len UTF-16 code units.
        let text =
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(message, len as usize) });
        // SAFETY: message was allocated by FormatMessageW.
        unsafe { LocalFree(message.cast()) };
        text.trim().to_owned()
    }
    let subkey_wide = wide(subkey);
    let mut handle = std::ptr::null_mut();
    // SAFETY: all output pointers are valid and subkey_wide is null-terminated.
    let status = unsafe { RegOpenKeyExW(root, subkey_wide.as_ptr(), 0, KEY_READ, &mut handle) };
    if status != ERROR_SUCCESS {
        return Err(system_error(status));
    }
    struct Close(HKEY);
    impl Drop for Close {
        fn drop(&mut self) {
            // SAFETY: the key was opened successfully and is closed once.
            unsafe { RegCloseKey(self.0) };
        }
    }
    let _close = Close(handle);
    let name_wide = wide(value_name);
    let mut kind = 0;
    let mut size = 0u32;
    // SAFETY: querying the size with a null data pointer is valid.
    let status = unsafe {
        RegQueryValueExW(
            handle,
            name_wide.as_ptr(),
            std::ptr::null(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(system_error(status));
    }
    let mut data = vec![0u8; usize::max(size as usize, 1)];
    // SAFETY: data has size writable bytes and all other pointers are valid.
    let status = unsafe {
        RegQueryValueExW(
            handle,
            name_wide.as_ptr(),
            std::ptr::null(),
            &mut kind,
            data.as_mut_ptr(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(system_error(status));
    }
    match kind {
        REG_SZ | REG_EXPAND_SZ => {
            let units = size as usize / 2;
            let wide = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u16>(), units) };
            let len = wide
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(wide.len());
            Ok(String::from_utf16_lossy(&wide[..len]))
        }
        REG_DWORD if size >= 4 => {
            Ok(u32::from_le_bytes(data[..4].try_into().expect("four bytes")).to_string())
        }
        REG_QWORD if size >= 8 => {
            Ok(u64::from_le_bytes(data[..8].try_into().expect("eight bytes")).to_string())
        }
        other => Err(format!("{other}: unsupported type.")),
    }
}

/// `cmBuildCommand`.
fn build_command(interp: &mut Interp, args: &[String]) -> CmdResult {
    // Support the legacy signature of the command.
    if args.len() == 2 {
        let define = &args[0];
        let config = std::env::var("CMAKE_CONFIG_TYPE")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "Release".to_owned());
        let command = generate_cmake_build_command(interp, "", &config, "");
        if interp.get_def(define).is_some() {
            return Ok(());
        }
        interp.add_cache_def(
            define,
            Some(&command),
            Some("Command used to build entire project from the command line."),
            CacheType::String,
            false,
        );
        return Ok(());
    }
    let Some(variable) = args.first() else {
        return err("requires at least one argument naming a CMake variable");
    };
    #[derive(PartialEq)]
    enum Doing {
        None,
        Configuration,
        ProjectName,
        Target,
        Parallel,
    }
    let mut doing = Doing::None;
    let (mut configuration, mut project_name, mut target, mut parallel) =
        (String::new(), String::new(), String::new(), String::new());
    for arg in &args[1..] {
        match arg.as_str() {
            "CONFIGURATION" => doing = Doing::Configuration,
            "PROJECT_NAME" => doing = Doing::ProjectName,
            "TARGET" => doing = Doing::Target,
            "PARALLEL_LEVEL" => doing = Doing::Parallel,
            _ => {
                let slot = match doing {
                    Doing::Configuration => &mut configuration,
                    Doing::ProjectName => &mut project_name,
                    Doing::Target => &mut target,
                    Doing::Parallel => &mut parallel,
                    Doing::None => return err(format!("unknown argument \"{arg}\"")),
                };
                *slot = arg.clone();
                doing = Doing::None;
            }
        }
    }
    if configuration.is_empty() {
        configuration = std::env::var("CMAKE_CONFIG_TYPE").unwrap_or_default();
    }
    if configuration.is_empty() {
        configuration = "Release".to_owned();
    }
    if !project_name.is_empty() {
        interp.issue(
            MessageType::AuthorWarning,
            "Ignoring PROJECT_NAME option because it has no effect.",
        );
    }
    let command = generate_cmake_build_command(interp, &target, &configuration, &parallel);
    interp.set_def(variable, command);
    Ok(())
}

/// `cmGlobalGenerator::GenerateCMakeBuildCommand` (no native options).
fn generate_cmake_build_command(
    interp: &Interp,
    target: &str,
    config: &str,
    parallel: &str,
) -> String {
    let mut command = format!(
        "{} --build .",
        convert_to_unix_output_path(&interp.cmake_command)
    );
    if !config.is_empty() {
        command.push_str(&format!(" --config \"{config}\""));
    }
    if !parallel.is_empty() {
        command.push_str(&format!(" --parallel \"{parallel}\""));
    }
    if !target.is_empty() {
        command.push_str(&format!(" --target \"{target}\""));
    }
    command
}

/// `cmSystemTools::ConvertToOutputPath`.
pub(crate) fn convert_to_output_path(path: &str) -> String {
    if !cfg!(windows) {
        return convert_to_unix_output_path(path);
    }
    // kwsys ConvertToWindowsOutputPath: remove double backslashes, but not
    // at the beginning.
    let mut ret = path.replace('/', "\\");
    while let Some(found) = ret.get(1..).and_then(|rest| rest.find("\\\\")) {
        ret.remove(found + 1);
    }
    if ret.contains(' ') && !ret.starts_with('"') {
        ret = format!("\"{ret}\"");
    }
    ret
}

/// `kwsys::SystemTools::ConvertToUnixOutputPath`.
pub(crate) fn convert_to_unix_output_path(path: &str) -> String {
    // Remove "//" except at the beginning.
    let mut ret = path.to_owned();
    let mut pos = 1;
    while let Some(found) = ret.get(pos..).and_then(|rest| rest.find("//")) {
        ret.remove(pos + found);
        pos += found;
    }
    if !ret.contains(' ') {
        return ret;
    }
    let mut result = String::with_capacity(ret.len());
    let mut last = '\u{1}';
    for ch in ret.chars() {
        if ch == ' ' && last != '\\' {
            result.push('\\');
        }
        result.push(ch);
        last = ch;
    }
    result
}
