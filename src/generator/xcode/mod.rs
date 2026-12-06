//! Xcode generator entry points and build-tool command construction.

mod commands;
mod linking;
mod pbx;
mod project;
mod scheme;

use std::fmt::Write as _;
use std::io;
use std::path::Path;
use std::process::Command;

use crate::interp::Interp;
use crate::messages::MessageType;
use crate::state::Target;
use crate::util::{expand_list, is_on};

use super::ctx::GenCtx;

pub(crate) use project::{add_extra_targets, generate, prepare_guids};

thread_local! {
    /// The `CurrentRootGenerator` of the project being written.
    static PROJECT_ROOT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The directory index of `CurrentRootGenerator`.
pub(super) fn project_root() -> usize {
    PROJECT_ROOT.with(std::cell::Cell::get)
}

pub(super) fn set_project_root(root: usize) {
    PROJECT_ROOT.with(|cell| cell.set(root));
}

pub(crate) const CONFIGURATION: &str = "$(CONFIGURATION)$(EFFECTIVE_PLATFORM_NAME)";
const CURRENT_ARCH: &str = "$(CURRENT_ARCH)";

pub(super) fn target_temp_dir(ctx: &GenCtx, target: &Target, config: &str) -> String {
    format!(
        "{}/build/{}.build/{config}",
        ctx.interp.home_binary, target.name
    )
}

pub(super) fn architectures(ctx: &GenCtx, directory: usize) -> Vec<String> {
    architecture_list(|name| ctx.var(directory, name))
}

fn architecture_list(get_var: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let archs = expand_list(
        &get_var("CMAKE_OSX_ARCHITECTURES").unwrap_or_default(),
        false,
    );
    if archs.is_empty() {
        expand_list(
            &get_var("_CMAKE_APPLE_ARCHS_DEFAULT").unwrap_or_default(),
            false,
        )
    } else {
        archs
    }
}

/// cmGlobalXCodeGenerator::UseEffectivePlatformName.
pub(super) fn use_effective_platform_name(ctx: &GenCtx, directory: usize) -> bool {
    effective_platform_name(ctx.interp, &ctx.var_safe(directory, "CMAKE_OSX_SYSROOT"))
}

fn effective_platform_name(interp: &Interp, sysroot: &str) -> bool {
    interp
        .global_props
        .get("XCODE_EMIT_EFFECTIVE_PLATFORM_NAME")
        .map_or_else(
            || crate::apple::Sdk::of(sysroot) != crate::apple::Sdk::MacOs,
            is_on,
        )
}

/// `cmLocalXCodeGenerator::AddGeneratorSpecificInstallSetup`.
pub(super) fn install_setup(ctx: &GenCtx, directory: usize, out: &mut String) {
    writeln!(
        out,
        "set(CMAKE_BINARY_DIR \"{}\")\n",
        ctx.interp.home_binary
    )
    .unwrap();
    use crate::apple::Sdk;
    let platform = match Sdk::of(&ctx.var_safe(directory, "CMAKE_OSX_SYSROOT")) {
        Sdk::MacOs => return,
        Sdk::AppleTvOs => "appletvos",
        Sdk::AppleTvSimulator => "appletvsimulator",
        Sdk::IPhoneOs => "iphoneos",
        Sdk::IPhoneSimulator => "iphonesimulator",
        Sdk::WatchOs => "watchos",
        Sdk::WatchSimulator => "watchsimulator",
        Sdk::XrOs => "xros",
        Sdk::XrSimulator => "xrsimulator",
    };
    for (name, fallback) in [
        ("PLATFORM_NAME", platform.to_owned()),
        ("EFFECTIVE_PLATFORM_NAME", format!("-{platform}")),
    ] {
        write!(
            out,
            r#"if(NOT {name})
  if(NOT "$ENV{{{name}}}" STREQUAL "")
    set({name} "$ENV{{{name}}}")
  endif()
  if(NOT {name})
    set({name} {fallback})
  endif()
endif()

"#
        )
        .unwrap();
    }
}

/// cmGlobalXCodeGenerator::XCodeEscapePath, for values in build settings.
pub(super) fn escape_path(path: &str) -> String {
    if path.contains([' ', '[', ']']) {
        format!("\"{path}\"")
    } else {
        path.to_owned()
    }
}

/// The target architecture used in cmGlobalXCodeGenerator's object paths.
pub(super) fn object_arch(ctx: &GenCtx, target: &Target) -> String {
    target_object_arch(target).unwrap_or_else(|| {
        let archs = architectures(ctx, target.makefile);
        let effective = use_effective_platform_name(ctx, target.makefile);
        let compiler_arch = ctx.var(target.makefile, "CMAKE_XCODE_ARCHS");
        let default = compiler_arch.as_deref().map(first_arch).or(ctx
            .interp
            .langs
            .xcode_object_arch_default
            .as_deref());
        object_dir_arch(&archs, effective, default).to_owned()
    })
}

fn target_object_arch(target: &Target) -> Option<String> {
    match expand_list(
        target.props.get("OSX_ARCHITECTURES").unwrap_or_default(),
        false,
    )
    .as_slice()
    {
        [arch] => Some(arch.clone()),
        [] => None,
        _ => Some(CURRENT_ARCH.to_owned()),
    }
}

fn first_arch(value: &str) -> &str {
    value.split(';').next().unwrap_or_default()
}

fn object_dir_arch<'a>(archs: &'a [String], effective: bool, default: Option<&'a str>) -> &'a str {
    match archs {
        _ if effective => CURRENT_ARCH,
        [arch] => arch,
        [] => default.unwrap_or(CURRENT_ARCH),
        _ => CURRENT_ARCH,
    }
}

/// Record the default architecture when language enablement finishes so
/// install(TARGETS) can validate object locations before generation.
pub(crate) fn update_object_arch(interp: &mut Interp) {
    let archs = architecture_list(|name| interp.get_def(name).map(str::to_owned));
    if archs.is_empty()
        && let Some(value) = interp.get_def("CMAKE_XCODE_ARCHS")
    {
        interp.langs.xcode_object_arch_default = Some(first_arch(value).to_owned());
    }
    let effective = effective_platform_name(interp, &interp.get_safe("CMAKE_OSX_SYSROOT"));
    interp.langs.xcode_object_arch = Some(
        object_dir_arch(
            &archs,
            effective,
            interp.langs.xcode_object_arch_default.as_deref(),
        )
        .to_owned(),
    );
}

pub(crate) fn object_install_location_known(interp: &Interp, target: &Target) -> bool {
    let override_arch = target_object_arch(target);
    let arch = override_arch
        .as_deref()
        .or(interp.langs.xcode_object_arch.as_deref());
    !arch.unwrap_or(CURRENT_ARCH).contains('$')
}

/// Build settings use the Xcode placeholder. Install and export scripts
/// substitute the default object directory and the selected configuration.
pub(super) fn object_directory(ctx: &GenCtx, target: &Target, config: Option<&str>) -> String {
    let (config, subdir) = config.map_or(
        (CONFIGURATION, "$(OBJECT_FILE_DIR_normal:base)"),
        |config| (config, "Objects-normal"),
    );
    let temp_dir = target_temp_dir(ctx, target, config);
    let arch = object_arch(ctx, target);
    format!("{temp_dir}/{subdir}/{arch}/")
}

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
