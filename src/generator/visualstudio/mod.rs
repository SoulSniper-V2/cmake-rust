//! Visual Studio generator support (cmGlobalVisualStudioGenerator and the
//! versioned VS 2015+ generator layer).

use crate::interp::Interp;
use crate::messages::MessageType;

pub mod setup;

#[derive(Debug, Clone, Default)]
pub struct VsGeneratorState {
    pub version: u32,
    pub name: String,
    pub platform: String,
    pub default_platform: String,
    pub platform_version: Option<String>,
    pub toolset: String,
    pub toolset_version: String,
    pub toolset_version_props: String,
    pub toolset_host_architecture: String,
    pub toolset_cuda: String,
    pub toolset_cuda_custom_dir: String,
    pub toolset_cuda_nvcc_subdir: String,
    pub toolset_cuda_vsintegration_subdir: String,
    pub toolset_fortran: Option<String>,
    pub custom_vc_targets_path: String,
    pub custom_flag_table_dir: String,
    pub instance: String,
    pub instance_version: String,
    pub vc_targets_path: String,
    pub msbuild_command: String,
    pub devenv_command: String,
    pub windows_target_platform_version: String,
    pub target_framework_version: Option<String>,
    pub target_framework_identifier: Option<String>,
    pub target_framework_targets_version: Option<String>,
}

impl VsGeneratorState {
    pub fn new(name: &str) -> Option<Self> {
        let version = visual_studio_version(name)?;
        let (default_platform, host_arch) = default_host_platform(version);
        Some(Self {
            version,
            name: canonical_generator_name(name, version),
            platform: String::new(),
            default_platform,
            platform_version: None,
            toolset: String::new(),
            toolset_version: String::new(),
            toolset_version_props: String::new(),
            toolset_host_architecture: host_arch,
            toolset_cuda: String::new(),
            toolset_cuda_custom_dir: String::new(),
            toolset_cuda_nvcc_subdir: String::new(),
            toolset_cuda_vsintegration_subdir: String::new(),
            toolset_fortran: None,
            custom_vc_targets_path: String::new(),
            custom_flag_table_dir: String::new(),
            instance: String::new(),
            instance_version: String::new(),
            vc_targets_path: String::new(),
            msbuild_command: String::new(),
            devenv_command: String::new(),
            windows_target_platform_version: String::new(),
            target_framework_version: (version >= 17).then(|| "v4.7.2".to_owned()),
            target_framework_identifier: None,
            target_framework_targets_version: None,
        })
    }

    pub fn platform_name(&self) -> &str {
        if self.platform.is_empty() {
            &self.default_platform
        } else {
            &self.platform
        }
    }

    pub fn platform_toolset(&self) -> &str {
        if self.toolset.is_empty() {
            match self.version {
                14 => "v140",
                15 => "v141",
                16 => "v142",
                17 => "v143",
                _ => "",
            }
        } else {
            &self.toolset
        }
    }

    pub fn ide_version(&self) -> &'static str {
        match self.version {
            14 => "14.0",
            15 => "15.0",
            16 => "16.0",
            17 => "17.0",
            _ => "",
        }
    }

    pub fn tools_version(&self) -> &'static str {
        self.ide_version()
    }
}

pub fn visual_studio_version(name: &str) -> Option<u32> {
    for (prefix, year, version) in [
        ("Visual Studio 17", " 2022", 17),
        ("Visual Studio 16", " 2019", 16),
        ("Visual Studio 15", " 2017", 15),
        ("Visual Studio 14", " 2015", 14),
    ] {
        if name == prefix || name == format!("{prefix}{year}") {
            return Some(version);
        }
    }
    None
}

/// cmVS17GenName and friends: optional year suffix canonicalizes to the
/// documented generator name.
pub fn canonical_name(name: &str) -> Option<String> {
    let version = visual_studio_version(name)?;
    Some(match version {
        17 => "Visual Studio 17 2022".to_owned(),
        16 => "Visual Studio 16 2019".to_owned(),
        15 => "Visual Studio 15 2017".to_owned(),
        14 => "Visual Studio 14 2015".to_owned(),
        _ => name.to_owned(),
    })
}

pub fn is_visual_studio(name: &str) -> bool {
    visual_studio_version(name).is_some()
}

fn canonical_generator_name(name: &str, version: u32) -> String {
    // The versioned factories accept names with or without the year suffix
    // but canonicalize to the full documented name.
    match version {
        17 if name == "Visual Studio 17" || name.starts_with("Visual Studio 17 ") => {
            "Visual Studio 17 2022".to_owned()
        }
        16 if name == "Visual Studio 16" || name.starts_with("Visual Studio 16 ") => {
            "Visual Studio 16 2019".to_owned()
        }
        15 if name == "Visual Studio 15" || name.starts_with("Visual Studio 15 ") => {
            "Visual Studio 15 2017".to_owned()
        }
        14 if name == "Visual Studio 14" || name.starts_with("Visual Studio 14 ") => {
            "Visual Studio 14 2015".to_owned()
        }
        _ => name.to_owned(),
    }
}

pub fn default_host_platform(version: u32) -> (String, String) {
    // cmake-rust targets x86_64 Windows for this port.  On a 64-bit x64
    // process upstream selects x64 as the default platform for VS 2019+ and
    // x64 as the preferred host architecture.  ARM64 host detection is in
    // setup::host_is_arm64 for native ARM builds.
    if version >= 16 {
        if setup::host_is_arm64() {
            (
                "ARM64".to_owned(),
                if version >= 17 { "ARM64" } else { "" }.to_owned(),
            )
        } else {
            ("x64".to_owned(), "x64".to_owned())
        }
    } else {
        ("Win32".to_owned(), String::new())
    }
}

/// `cmake::EvaluateDefaultGlobalGenerator` on Windows: newest installed VS,
/// falling back to NMake when none is registered.
pub fn default_windows_generator() -> &'static str {
    #[cfg(windows)]
    {
        if setup::Helper::new(17).is_vs_installed() {
            return "Visual Studio 17 2022";
        }
        if setup::Helper::new(16).is_vs_installed() {
            return "Visual Studio 16 2019";
        }
        if setup::Helper::new(15).is_vs_installed() {
            return "Visual Studio 15 2017";
        }
    }
    "NMake Makefiles"
}

pub fn fatal(interp: &mut Interp, text: String) -> bool {
    interp.issue(MessageType::FatalError, &text);
    interp.set_fatal();
    false
}

/// `cmGlobalVisualStudio7Generator::GetGUID`: an RFC 4122 version-3
/// (MD5 name-based) UUID in the CMake namespace, uppercase.
pub fn project_guid(binary_dir: &str, name: &str) -> String {
    use md5::{Digest, Md5};
    const NAMESPACE: [u8; 16] = [
        0xee, 0x30, 0xc4, 0xbe, 0x51, 0x92, 0x4f, 0xb0, 0xb3, 0x35, 0x72, 0x2a, 0x2d, 0xff, 0xe7,
        0x60,
    ];
    let mut input = NAMESPACE.to_vec();
    input.extend_from_slice(binary_dir.as_bytes());
    input.push(b'|');
    input.extend_from_slice(name.as_bytes());
    let digest = Md5::digest(&input);
    let mut uuid = [0u8; 16];
    uuid.copy_from_slice(&digest[..16]);
    uuid[6] = (uuid[6] & 0x0f) | (3 << 4);
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        uuid[0],
        uuid[1],
        uuid[2],
        uuid[3],
        uuid[4],
        uuid[5],
        uuid[6],
        uuid[7],
        uuid[8],
        uuid[9],
        uuid[10],
        uuid[11],
        uuid[12],
        uuid[13],
        uuid[14],
        uuid[15]
    )
}

pub fn windows_slashes(path: &str) -> String {
    path.replace('/', "\\")
}

pub fn write_if_different(path: &str, data: &[u8]) -> std::io::Result<()> {
    // Visual Studio project files are written through cmGeneratedFileStream
    // in text mode, so newline conversion is part of the generated bytes.
    let data = crate::platform::text_stream_bytes(data);
    if let Ok(old) = std::fs::read(path)
        && old == data
    {
        return Ok(());
    }
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, data)
}

pub mod generate;
pub mod options;
pub mod project;
pub mod sln;
pub mod xml;

fn split_fields(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(',').map(str::to_owned).collect()
    }
}

fn parse_keyed_fields(
    interp: &mut Interp,
    name: &str,
    original: &str,
    what: &str,
    mut first: impl FnMut(&str),
    mut field: impl FnMut(&str, &str) -> bool,
) -> bool {
    let fields = split_fields(original);
    if fields.is_empty() {
        return true;
    }
    let mut iter = fields.into_iter();
    if let Some(head) = iter.next() {
        if !head.contains('=') {
            first(&head);
        } else if let Some((key, value)) = head.split_once('=') {
            if !field(key, value) {
                return fatal(
                    interp,
                    format!(
                        "Generator\n  {name}\ngiven {what} specification\n  {original}\nthat contains invalid field '{key}={value}'."
                    ),
                );
            }
        }
    }
    let mut handled = std::collections::BTreeSet::new();
    for item in iter {
        let Some((key, value)) = item.split_once('=') else {
            return fatal(
                interp,
                format!(
                    "Generator\n  {name}\ngiven {what} specification\n  {original}\nthat contains a field after the first ',' with no '='."
                ),
            );
        };
        if !handled.insert(key.to_owned()) {
            return fatal(
                interp,
                format!(
                    "Generator\n  {name}\ngiven {what} specification\n  {original}\nthat contains duplicate field key '{key}'."
                ),
            );
        }
        if !field(key, value) {
            return fatal(
                interp,
                format!(
                    "Generator\n  {name}\ngiven {what} specification\n  {original}\nthat contains invalid field '{item}'."
                ),
            );
        }
    }
    true
}

fn parse_generator_instance(state: &mut VsGeneratorState, spec: &str) -> (String, String) {
    let mut location = String::new();
    let mut version = String::new();
    for (index, item) in split_fields(spec).into_iter().enumerate() {
        if index == 0 && !item.contains('=') {
            location = item;
        } else if let Some((key, value)) = item.split_once('=') {
            if key == "version" {
                version = value.to_owned();
            }
        }
    }
    state.instance = crate::cache::convert_to_unix_slashes(&location);
    (location, version)
}

fn select_instance(interp: &mut Interp, state: &mut VsGeneratorState, spec: &str) -> bool {
    let (_location, version) = parse_generator_instance(state, spec);
    if !version.is_empty() {
        let major = state.version.to_string();
        let pattern = format!("^{major}\\.[0-9]+\\.[0-9]+\\.[0-9]+$");
        if !regex::Regex::new(&pattern)
            .expect("valid regex")
            .is_match(&version)
        {
            return fatal(
                interp,
                format!(
                    "Generator\n  {}\ngiven instance specification\n  {spec}\nbut the version field is not 4 integer components starting in {major}.",
                    state.name
                ),
            );
        }
    }
    let mut helper = setup::Helper::new(state.version);
    let selected = if spec.is_empty() || helper.set_instance(&state.instance, &version) {
        helper.instance_info()
    } else {
        None
    };
    let Some(info) = selected else {
        let mut text = format!(
            "Generator\n  {}\ncould not find specified instance of Visual Studio:\n  {spec}",
            state.name
        );
        if spec.is_empty() {
            text = format!(
                "Generator\n  {}\ncould not find any instance of Visual Studio.\n",
                state.name
            );
        } else if !state.instance.is_empty()
            && version.is_empty()
            && std::path::Path::new(&state.instance).is_dir()
        {
            text.push_str("\nThe directory exists, but the instance is not known to the Visual Studio Installer, and no 'version=' field was given.");
        }
        return fatal(interp, text);
    };
    state.instance = info.install_location;
    state.instance_version = info.version;
    if !state.instance_version.is_empty() {
        interp.set_def("CMAKE_VS_VERSION_BUILD_NUMBER", &state.instance_version);
    }
    if interp.cache.value("CMAKE_GENERATOR_INSTANCE") != Some(state.instance.as_str()) {
        interp.cache.add(
            "CMAKE_GENERATOR_INSTANCE",
            Some(&state.instance),
            Some("Generator instance identifier."),
            crate::cache::CacheType::Internal,
        );
    }
    true
}

fn windows10_sdk_version(_state: &VsGeneratorState, requested: Option<&str>) -> String {
    #[cfg(windows)]
    {
        let mut roots = Vec::new();
        if let Ok(root) = std::env::var("CMAKE_WINDOWS_KITS_10_DIR") {
            roots.push(crate::cache::convert_to_unix_slashes(&root));
        }
        for key in [
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows Kits\\Installed Roots;KitsRoot10",
            "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Windows Kits\\Installed Roots;KitsRoot10",
        ] {
            if let Some(root) =
                crate::platform::read_registry_value(key, crate::platform::KeyWow64::Wow32)
            {
                roots.push(crate::cache::convert_to_unix_slashes(&root));
                break;
            }
        }
        let mut sdks = Vec::new();
        for root in roots {
            let include = std::path::Path::new(&root).join("Include");
            if let Ok(entries) = std::fs::read_dir(include) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.join("um/windows.h").is_file()
                        && let Some(name) = path.file_name().and_then(|n| n.to_str())
                    {
                        sdks.push(name.to_owned());
                    }
                }
            }
        }
        sdks.sort_by(|a, b| {
            if crate::util::version_compare(crate::util::CompareOp::Greater, a, b) {
                std::cmp::Ordering::Less
            } else if a == b {
                std::cmp::Ordering::Equal
            } else {
                std::cmp::Ordering::Greater
            }
        });
        sdks.dedup();
        if let Some(requested) = requested {
            return sdks
                .iter()
                .find(|sdk| {
                    crate::util::version_compare(crate::util::CompareOp::Equal, sdk, requested)
                })
                .cloned()
                .unwrap_or_default();
        }
        if let Ok(env) = std::env::var("WindowsSDKVersion") {
            if let Some(hit) = sdks
                .iter()
                .find(|sdk| crate::util::version_compare(crate::util::CompareOp::Equal, sdk, &env))
            {
                return hit.clone();
            }
        }
        sdks.first().cloned().unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        let _ = (_state, requested);
        String::new()
    }
}

fn set_windows_target_platform_version(
    interp: &mut Interp,
    state: &mut VsGeneratorState,
    version: &str,
) {
    state.windows_target_platform_version = version.to_owned();
    let system_version = interp.get_safe("CMAKE_SYSTEM_VERSION");
    if !version.is_empty()
        && !crate::util::version_compare(crate::util::CompareOp::Equal, version, &system_version)
    {
        crate::commands::core::status_line(
            interp,
            &format!("Selecting Windows SDK version {version} to target Windows {system_version}."),
        );
    }
    interp.set_def("CMAKE_VS_WINDOWS_TARGET_PLATFORM_VERSION", version);
}

fn initialize_platform_windows(interp: &mut Interp, state: &mut VsGeneratorState) -> bool {
    if let Some(version) = state.platform_version.clone() {
        if version == "10.0" {
            if state.version >= 16 {
                set_windows_target_platform_version(interp, state, "10.0");
                return true;
            }
            return fatal(
                interp,
                format!(
                    "Generator\n  {}\ngiven platform specification containing a\n  version=10.0\nfield.  The value 10.0 is only supported by VS 2019 and above.\n",
                    state.name
                ),
            );
        }
        if version.starts_with("10.0.") {
            let found = windows10_sdk_version(state, Some(&version));
            if found.is_empty() {
                return fatal(
                    interp,
                    format!(
                        "Generator\n  {}\ngiven platform specification with\n  version={version}\nfield, but no Windows SDK with that version was found.",
                        state.name
                    ),
                );
            }
            set_windows_target_platform_version(interp, state, &found);
            return true;
        }
        if version == "8.1" {
            set_windows_target_platform_version(interp, state, "8.1");
            return true;
        }
        if version.is_empty() {
            return fatal(
                interp,
                format!(
                    "Generator\n  {}\ngiven platform specification with empty\n  version=\nfield.\n",
                    state.name
                ),
            );
        }
        return fatal(
            interp,
            format!(
                "Generator\n  {}\ngiven platform specification containing a\n  version={version}\nfield with unsupported value.\n",
                state.name
            ),
        );
    }
    // Desktop Windows uses the newest Windows 10 SDK when available.
    let found = windows10_sdk_version(state, None);
    set_windows_target_platform_version(interp, state, &found);
    true
}

fn set_generator_platform(interp: &mut Interp, state: &mut VsGeneratorState, spec: &str) -> bool {
    state.platform.clear();
    state.platform_version = None;
    if !parse_keyed_fields(
        interp,
        &state.name.clone(),
        spec,
        "platform",
        |first| state.platform = first.to_owned(),
        |key, value| {
            if key == "version" {
                state.platform_version = Some(value.to_owned());
                true
            } else {
                false
            }
        },
    ) {
        return false;
    }
    if interp.get_safe("CMAKE_SYSTEM_NAME") == "Windows"
        && !initialize_platform_windows(interp, state)
    {
        return false;
    }
    if state.platform_name() == "x64" {
        interp.set_def("CMAKE_FORCE_WIN64", "TRUE");
    }
    interp.set_def("CMAKE_VS_PLATFORM_NAME", state.platform_name());
    if let Some(v) = &state.target_framework_version {
        interp.set_def("CMAKE_VS_TARGET_FRAMEWORK_VERSION", v);
    }
    true
}

fn find_msbuild(state: &VsGeneratorState) -> String {
    if state.version >= 17 {
        let candidate = format!("{}/MSBuild/Current/Bin/amd64/MSBuild.exe", state.instance);
        if std::path::Path::new(&candidate).is_file() {
            return candidate;
        }
    }
    for candidate in [
        format!("{}/MSBuild/Current/Bin/MSBuild.exe", state.instance),
        format!("{}/MSBuild/15.0/Bin/MSBuild.exe", state.instance),
    ] {
        if std::path::Path::new(&candidate).is_file() {
            return candidate;
        }
    }
    "MSBuild.exe".to_owned()
}

fn find_devenv(state: &VsGeneratorState) -> String {
    let candidate = format!("{}/Common7/IDE/devenv.com", state.instance);
    if std::path::Path::new(&candidate).is_file() {
        candidate
    } else {
        "devenv.com".to_owned()
    }
}

fn write_vc_targets_probe(state: &VsGeneratorState, path: &str) -> std::io::Result<()> {
    let platform = state.platform_name();
    let mut sdk = String::new();
    if !state.windows_target_platform_version.is_empty() {
        sdk = format!(
            "\t\t<WindowsTargetPlatformVersion>{}</WindowsTargetPlatformVersion>\n",
            state.windows_target_platform_version
        );
    }
    let host = if state.toolset_host_architecture.is_empty() {
        String::new()
    } else {
        format!(
            "\t<PropertyGroup>\n\t\t<PreferredToolArchitecture>{}</PreferredToolArchitecture>\n\t</PropertyGroup>\n",
            state.toolset_host_architecture
        )
    };
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Project DefaultTargets=\"Build\" ToolsVersion=\"4.0\" xmlns=\"http://schemas.microsoft.com/developer/msbuild/2003\">\n\t<ItemGroup Label=\"ProjectConfigurations\">\n\t\t<ProjectConfiguration Include=\"Debug|{platform}\">\n\t\t\t<Configuration>Debug</Configuration>\n\t\t\t<Platform>{platform}</Platform>\n\t\t</ProjectConfiguration>\n\t</ItemGroup>\n\t<PropertyGroup Label=\"Globals\">\n\t\t<ProjectGuid>{{F3FC6D86-508D-3FB1-96D2-995F08B142EC}}</ProjectGuid>\n\t\t<Keyword>Win32Proj</Keyword>\n\t\t<Platform>{platform}</Platform>\n{sdk}\t</PropertyGroup>\n\t<Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.Default.props\"/>\n{host}\t<PropertyGroup Label=\"Configuration\">\n\t\t<ConfigurationType>Utility</ConfigurationType>\n\t\t<CharacterSet>MultiByte</CharacterSet>\n\t\t<PlatformToolset>{}</PlatformToolset>\n\t</PropertyGroup>\n\t<Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.props\"/>\n\t<ItemDefinitionGroup>\n\t\t<PostBuildEvent>\n\t\t\t<Command>echo VCTargetsPath=$(VCTargetsPath)</Command>\n\t\t</PostBuildEvent>\n\t</ItemDefinitionGroup>\n\t<Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.targets\"/>\n</Project>\n",
        state.platform_toolset()
    );
    std::fs::write(path, text)
}

fn find_vc_targets_path(interp: &mut Interp, state: &mut VsGeneratorState) -> bool {
    if !state.custom_vc_targets_path.is_empty() {
        return true;
    }
    let root_bin = format!(
        "{}/CMakeFiles/{}",
        interp.home_binary,
        crate::interp::VERSION_STRING
    );
    let txt = format!("{root_bin}/VCTargetsPath.txt");
    if let Ok(text) = std::fs::read_to_string(&txt)
        && let Some(line) = text.lines().next()
        && std::path::Path::new(line).is_dir()
    {
        state.vc_targets_path = crate::cache::convert_to_unix_slashes(line);
        return true;
    }
    if std::fs::create_dir_all(&root_bin).is_err() {
        return fatal(interp, format!("Failed to make directory:\n  {root_bin}"));
    }
    let project = format!("{root_bin}/VCTargetsPath.vcxproj");
    if write_vc_targets_probe(state, &project).is_err() {
        return fatal(interp, format!("Failed to write file:\n  {project}"));
    }
    let output = std::process::Command::new(&state.msbuild_command)
        .arg("VCTargetsPath.vcxproj")
        .arg("/p:Configuration=Debug")
        .arg(format!("/p:Platform={}", state.platform_name()))
        .arg(format!("/p:VisualStudioVersion={}", state.ide_version()))
        .current_dir(&root_bin)
        .output();
    let Ok(output) = output else {
        return fatal(
            interp,
            format!(
                "Failed to run MSBuild command:\n  {}\nto get the value of VCTargetsPath:\n  \n",
                state.msbuild_command
            ),
        );
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let re = regex::Regex::new("\n *VCTargetsPath=([^%\r\n]+)[\r\n]").expect("valid regex");
    let Some(captures) = re.captures(&text) else {
        let indented = text.replace('\n', "\n  ");
        return fatal(
            interp,
            format!(
                "Failed to run MSBuild command:\n  {}\nto get the value of VCTargetsPath:\n  {indented}\n",
                state.msbuild_command
            ),
        );
    };
    if !output.status.success() {
        let indented = text.replace('\n', "\n  ");
        return fatal(
            interp,
            format!(
                "Failed to run MSBuild command:\n  {}\nto get the value of VCTargetsPath:\n  {indented}\nExit code: {}\n",
                state.msbuild_command,
                output.status.code().unwrap_or(1)
            ),
        );
    }
    state.vc_targets_path = crate::cache::convert_to_unix_slashes(&captures[1]);
    let _ = std::fs::write(&txt, format!("{}\n", state.vc_targets_path));
    true
}

fn parse_toolset(interp: &mut Interp, state: &mut VsGeneratorState, spec: &str) -> bool {
    if !parse_keyed_fields(
        interp,
        &state.name.clone(),
        spec,
        "toolset",
        |first| state.toolset = first.to_owned(),
        |key, value| {
            match key {
                "host" => state.toolset_host_architecture = value.to_owned(),
                "version" => state.toolset_version = value.to_owned(),
                "cuda" => {
                    if value.chars().any(|c| !c.is_ascii_digit() && c != '.') {
                        state.toolset_cuda_custom_dir = value.to_owned();
                        if !state.toolset_cuda_custom_dir.ends_with('\\') {
                            state.toolset_cuda_custom_dir.push('\\');
                        }
                    } else {
                        state.toolset_cuda = value.to_owned();
                    }
                }
                "fortran" => state.toolset_fortran = Some(value.to_owned()),
                "VCTargetsPath" => state.custom_vc_targets_path = value.replace('/', "\\"),
                "customFlagTableDir" => {
                    state.custom_flag_table_dir = crate::cache::convert_to_unix_slashes(value)
                }
                _ => return false,
            }
            true
        },
    ) {
        return false;
    }
    if let Some(fortran) = &state.toolset_fortran
        && fortran != "ifx"
        && fortran != "ifort"
    {
        let value = fortran.clone();
        return fatal(
            interp,
            format!(
                "Generator\n  {}\ngiven toolset\n  fortran={value}\nbut the value is not \"ifx\" or \"ifort\".",
                state.name
            ),
        );
    }
    true
}

fn finish_toolset(interp: &mut Interp, state: &mut VsGeneratorState) -> bool {
    if !find_vc_targets_path(interp, state) {
        return false;
    }
    if !(state.custom_flag_table_dir.is_empty()
        || crate::util::is_full_path(&state.custom_flag_table_dir)
            && std::path::Path::new(&state.custom_flag_table_dir).is_dir())
    {
        return fatal(
            interp,
            format!(
                "Generator\n  {}\ngiven toolset\n  customFlagTableDir={}\nthat is not an absolute path to an existing directory.",
                state.name, state.custom_flag_table_dir
            ),
        );
    }
    if state.toolset_cuda.is_empty() {
        let bc = format!("{}/BuildCustomizations", state.vc_targets_path);
        let mut versions = Vec::new();
        if let Ok(entries) = std::fs::read_dir(bc) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Some(rest) = name.strip_prefix("CUDA ")
                    && let Some(version) = rest.strip_suffix(".props")
                {
                    versions.push(version.to_owned());
                }
            }
        }
        versions.sort_by(|a, b| b.cmp(a));
        state.toolset_cuda = versions.first().cloned().unwrap_or_default();
    }
    let toolset = state.platform_toolset().to_owned();
    interp.set_def("CMAKE_VS_PLATFORM_TOOLSET", &toolset);
    if !state.toolset_version.is_empty() {
        interp.set_def("CMAKE_VS_PLATFORM_TOOLSET_VERSION", &state.toolset_version);
    }
    if !state.toolset_host_architecture.is_empty() {
        interp.set_def(
            "CMAKE_VS_PLATFORM_TOOLSET_HOST_ARCHITECTURE",
            &state.toolset_host_architecture,
        );
    }
    if !state.toolset_cuda.is_empty() {
        interp.set_def("CMAKE_VS_PLATFORM_TOOLSET_CUDA", &state.toolset_cuda);
    }
    if !state.toolset_cuda_custom_dir.is_empty() {
        interp.set_def(
            "CMAKE_VS_PLATFORM_TOOLSET_CUDA_CUSTOM_DIR",
            &state.toolset_cuda_custom_dir,
        );
    }
    if let Some(fortran) = &state.toolset_fortran {
        interp.set_def("CMAKE_VS_PLATFORM_TOOLSET_FORTRAN", fortran);
    }
    if !state.custom_vc_targets_path.is_empty() {
        interp.set_def(
            "CMAKE_VS_PLATFORM_TOOLSET_VCTARGETS_CUSTOM_DIR",
            &state.custom_vc_targets_path,
        );
    }
    true
}

/// `cmGlobalGenerator::EnableLanguage`'s Visual Studio initialization chain:
/// SetGeneratorInstance, SetSystemName, SetGeneratorPlatform,
/// SetGeneratorToolset and FindMakeProgram.
pub fn initialize_generator(interp: &mut Interp) -> bool {
    let name = interp.get_safe("CMAKE_GENERATOR");
    let Some(mut state) = VsGeneratorState::new(&name) else {
        return true;
    };
    let instance_spec = interp.get_safe("CMAKE_GENERATOR_INSTANCE");
    if !select_instance(interp, &mut state, &instance_spec) {
        return false;
    }
    state.msbuild_command = find_msbuild(&state);
    state.devenv_command = find_devenv(&state);
    let platform_spec = interp.get_safe("CMAKE_GENERATOR_PLATFORM");
    if !set_generator_platform(interp, &mut state, &platform_spec) {
        return false;
    }
    let toolset_spec = interp.get_safe("CMAKE_GENERATOR_TOOLSET");
    if !parse_toolset(interp, &mut state, &toolset_spec) || !finish_toolset(interp, &mut state) {
        return false;
    }
    if interp
        .get_def("CMAKE_MAKE_PROGRAM")
        .is_none_or(crate::util::is_off)
    {
        interp.set_def("CMAKE_MAKE_PROGRAM", &state.msbuild_command);
    }
    interp.set_def("CMAKE_VS_MSBUILD_COMMAND", &state.msbuild_command);
    interp.set_def("CMAKE_VS_DEVENV_COMMAND", &state.devenv_command);
    interp.ext.visual_studio = Some(state);
    true
}
