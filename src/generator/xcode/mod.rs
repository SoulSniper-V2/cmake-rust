//! Xcode generator entry points and build-tool command construction.

mod commands;
mod pbx;
mod project;
mod scheme;

use std::io;
use std::path::Path;
use std::process::Command;

use crate::interp::Interp;
use crate::messages::MessageType;

pub(crate) use project::{generate, prepare_guids};

pub(crate) const CONFIGURATION: &str = "$(CONFIGURATION)$(EFFECTIVE_PLATFORM_NAME)";

pub(crate) fn build_tool() -> String {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|dir| dir.join("xcodebuild"))
        .find(|path| path.is_file())
        .map_or_else(
            || "xcodebuild".to_owned(),
            |path| path.to_string_lossy().into_owned(),
        )
}

/// Compute Xcode's numeric version as major * 10 + minor.
pub(crate) fn version() -> io::Result<(String, u32)> {
    let output = Command::new(build_tool()).arg("-version").output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "xcodebuild -version failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let version = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Xcode "))
        .ok_or_else(|| io::Error::other("No Xcode version in xcodebuild -version output"))?;
    let mut components = version.split('.');
    let major = components.next().and_then(|part| part.parse::<u32>().ok());
    let minor = components.next().unwrap_or("0").parse::<u32>().ok();
    let number = major
        .zip(minor)
        .and_then(|(a, b)| a.checked_mul(10)?.checked_add(b));
    match number {
        Some(number) if number >= 120 => Ok((version.to_owned(), number)),
        _ => Err(io::Error::other(format!("Xcode {version} not supported."))),
    }
}

/// Parse cmGlobalXCodeGenerator's optional toolset name and buildsystem field.
fn toolset(
    specification: &str,
    version: &str,
    number: u32,
) -> Result<(String, &'static str), String> {
    let mut fields = specification
        .split(',')
        .filter(|field| !field.is_empty())
        .peekable();
    let toolset = fields.next_if(|field| !field.contains('=')).unwrap_or("");
    let mut system = None;
    for field in fields {
        let failure = |text: String| Err(format!("Generator\n  Xcode\n{text}"));
        let Some((key, value)) = field.split_once('=') else {
            return failure(format!(
                "given toolset specification\n  {specification}\nthat contains a field after the first ',' with no '='."
            ));
        };
        if key != "buildsystem" {
            return failure(format!(
                "given toolset specification that contains invalid field '{key}'."
            ));
        }
        if system.is_some() {
            return failure(format!(
                "given toolset specification\n  {specification}\nthat contains duplicate field key '{key}'."
            ));
        }
        let prefix = format!("toolset specification field\n  buildsystem={value}\n");
        system = Some(match value {
            "12" => "12",
            "1" if number >= 140 => {
                return failure(format!("{prefix}is not allowed with Xcode {version}."));
            }
            "1" => "1",
            _ => {
                return failure(format!(
                    "{prefix}value is unknown.  It must be '1' or '12'."
                ));
            }
        });
    }
    Ok((toolset.to_owned(), system.unwrap_or("12")))
}

pub(crate) fn setup(interp: &mut Interp) -> bool {
    match version() {
        Ok(version) => {
            interp.langs.xcode_version = Some(version);
            true
        }
        Err(error) => {
            interp.issue(MessageType::FatalError, &error.to_string());
            interp.set_fatal();
            false
        }
    }
}

pub(crate) fn set_toolset(interp: &mut Interp) -> bool {
    let Some((version, number)) = &interp.langs.xcode_version else {
        return false;
    };
    let result = match toolset(
        &interp.get_safe("CMAKE_GENERATOR_TOOLSET"),
        version,
        *number,
    ) {
        Ok((_, "1")) => Err(format!(
            "cmake-rust does not support the original Xcode build system (Xcode {version})."
        )),
        result => result,
    };
    match result {
        Ok((toolset, system)) => {
            if !toolset.is_empty() {
                interp.set_def("CMAKE_XCODE_PLATFORM_TOOLSET", toolset);
            }
            interp.set_def("CMAKE_XCODE_BUILD_SYSTEM", system);
            true
        }
        Err(message) => {
            interp.issue(MessageType::FatalError, &message);
            interp.set_fatal();
            false
        }
    }
}

pub(crate) struct BuildRequest<'a> {
    pub directory: &'a Path,
    pub project: &'a str,
    pub make_program: &'a str,
    pub config: &'a str,
    pub targets: &'a [String],
    pub jobs: Option<u32>,
    pub native: &'a [String],
    pub sysroot: &'a str,
}

pub(crate) fn commands(request: BuildRequest<'_>) -> Vec<Vec<String>> {
    let BuildRequest {
        directory,
        project,
        make_program,
        config,
        targets,
        jobs,
        native,
        sysroot,
    } = request;
    let workspace = format!("{project}.xcworkspace");
    let scoped_to_workspace = !project.is_empty() && directory.join(&workspace).is_dir();
    let clean = targets.iter().any(|target| target == "clean");
    let mut command = vec![if make_program.is_empty() {
        build_tool()
    } else {
        make_program.to_owned()
    }];
    if scoped_to_workspace {
        command.extend(["-workspace".to_owned(), workspace]);
    } else if !project.is_empty() {
        command.extend(["-project".to_owned(), format!("{project}.xcodeproj")]);
    }
    let config = if config.is_empty() { "Debug" } else { config };
    command.extend([
        if clean { "clean" } else { "build" }.to_owned(),
        "-configuration".to_owned(),
        config.to_owned(),
    ]);
    if scoped_to_workspace {
        use crate::apple::Sdk;
        let platform = match Sdk::of(sysroot) {
            Sdk::IPhoneOs => "iOS",
            Sdk::IPhoneSimulator => "iOS Simulator",
            Sdk::AppleTvOs => "tvOS",
            Sdk::AppleTvSimulator => "tvOS Simulator",
            Sdk::WatchOs => "watchOS",
            Sdk::WatchSimulator => "watchOS Simulator",
            _ => "MacOS",
        };
        command.extend([
            "-destination".to_owned(),
            format!("generic/platform={platform}"),
        ]);
    }
    command.push("-parallelizeTargets".to_owned());
    if let Some(jobs) = jobs.filter(|jobs| *jobs != 0) {
        command.extend(["-jobs".to_owned(), jobs.to_string()]);
    }
    command.push("-hideShellScriptEnvironment".to_owned());
    command.extend_from_slice(native);
    let flag = if scoped_to_workspace {
        "-scheme"
    } else {
        "-target"
    };
    if clean || targets.iter().all(String::is_empty) {
        command.extend([flag.to_owned(), "ALL_BUILD".to_owned()]);
    } else if scoped_to_workspace && targets.len() > 1 {
        return targets
            .iter()
            .filter(|target| !target.is_empty())
            .map(|target| {
                let mut cmd = command.clone();
                cmd.extend([flag.to_owned(), target.clone()]);
                cmd
            })
            .collect();
    } else {
        for target in targets.iter().filter(|target| !target.is_empty()) {
            command.extend([flag.to_owned(), target.clone()]);
        }
    }
    vec![command]
}
