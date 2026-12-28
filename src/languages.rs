//! Language enablement (port of `cmGlobalGenerator::EnableLanguage` and the
//! Ninja generator's `FindMakeProgram`). The actual compiler detection and
//! platform logic lives in CMake's own Modules, which we execute.

use std::collections::{BTreeMap, BTreeSet};

use crate::cache::CacheType;
use crate::interp::Interp;
use crate::messages::MessageType;
use crate::util;

#[derive(Debug, Default, Clone)]
pub struct LangState {
    /// Languages whose CMake<LANG>Compiler.cmake has been loaded.
    pub enabled: Vec<String>,
    pub ready: BTreeSet<String>,
    pub in_progress: BTreeSet<String>,
    /// File extension -> language.
    pub extension_to_language: BTreeMap<String, String>,
    pub ignore_extensions: BTreeSet<String>,
    pub output_extension: BTreeMap<String, String>,
    pub linker_preference: BTreeMap<String, i32>,
    /// `ninja --version`.
    pub ninja_version: Option<String>,
    /// `cmGlobalNMakeMakefileGenerator::NMakeVersion`.
    pub nmake_version: Option<String>,
    /// Xcode version string and the generator's major * 10 + minor comparison.
    pub xcode_version: Option<(String, u32)>,
    /// Xcode's compiler default and the architecture used for object paths.
    pub xcode_object_arch_default: Option<String>,
    pub xcode_object_arch: Option<String>,
    /// Configured-files path when in a try_compile (outer CMakeFiles/<ver>).
    pub configured_files_path: Option<String>,
}

fn modules_file(interp: &Interp, name: &str) -> Option<String> {
    crate::commands::core::find_module(interp, name.trim_end_matches(".cmake"))
}

/// `cmMakefile::ReadListFile` used by EnableLanguage (no policy scope push
/// semantics differ slightly: these are read with a policy scope).
fn read(interp: &mut Interp, path: &str) -> bool {
    if !std::path::Path::new(path).is_file() {
        return false;
    }
    interp.read_dependent_file(path, false);
    true
}

fn required_definition(interp: &mut Interp, name: &str) -> String {
    if let Some(value) = interp.get_def(name) {
        return value.to_owned();
    }
    interp.error = true;
    interp.stderr_line(&format!(
        "CMake Error: Error required internal CMake variable not set, cmake may not be built correctly.\nMissing variable is:\n{name}"
    ));
    String::new()
}

fn set_language_enabled_flag(interp: &mut Interp, lang: &str) {
    // cmState::EnableLanguage keeps EnabledLanguages sorted; the
    // ENABLED_LANGUAGES global property is computed from it on read.
    if let Err(position) = interp
        .langs
        .enabled
        .binary_search_by(|existing| existing.as_str().cmp(lang))
    {
        interp.langs.enabled.insert(position, lang.to_owned());
    }
    // Filled now for try_compile's source signature, and again by
    // set_language_enabled_maps for compiler- or platform-specific entries.
    fill_extension_to_language_map(interp, lang);
}

/// `cmGlobalGenerator::FillExtensionToLanguageMap`: the language enabled
/// last claims an extension listed by several (`.s` is ASM-ATT once both ASM
/// and ASM-ATT are enabled, in that order).
fn fill_extension_to_language_map(interp: &mut Interp, lang: &str) {
    if let Some(extensions) = interp
        .get_def(&format!("CMAKE_{lang}_SOURCE_FILE_EXTENSIONS"))
        .map(str::to_owned)
    {
        for extension in util::expand_list(&extensions, false) {
            interp
                .langs
                .extension_to_language
                .insert(extension, lang.to_owned());
        }
    }
}

/// `cmGlobalGenerator::SetLanguageEnabledMaps`.
fn set_language_enabled_maps(interp: &mut Interp, lang: &str) {
    if lang == "NONE" {
        return;
    }
    let preference = interp
        .get_def(&format!("CMAKE_{lang}_LINKER_PREFERENCE"))
        .map(|value| util::strtol(value, 10).0 as i32)
        .unwrap_or(0);
    interp
        .langs
        .linker_preference
        .insert(lang.to_owned(), preference);
    if let Some(output) = interp
        .get_def(&format!("CMAKE_{lang}_OUTPUT_EXTENSION"))
        .map(str::to_owned)
    {
        interp
            .langs
            .output_extension
            .insert(lang.to_owned(), output.clone());
        if let Some(stripped) = output.strip_prefix('.') {
            interp
                .langs
                .output_extension
                .insert(format!("{lang}:nodot"), stripped.to_owned());
        }
    }
    fill_extension_to_language_map(interp, lang);
    if let Some(ignores) = interp
        .get_def(&format!("CMAKE_{lang}_IGNORE_EXTENSIONS"))
        .map(str::to_owned)
    {
        for extension in util::expand_list(&ignores, false) {
            interp.langs.ignore_extensions.insert(extension);
        }
    }
}

/// `cmGlobalNinjaGenerator::FindMakeProgram`.
fn find_make_program(interp: &mut Interp) -> bool {
    let current = interp.get_def("CMAKE_MAKE_PROGRAM").map(str::to_owned);
    let generator = interp.get_def("CMAKE_GENERATOR").unwrap_or("Ninja");
    if generator == "Xcode" {
        if current.as_deref().is_none_or(util::is_off) {
            interp.set_def("CMAKE_MAKE_PROGRAM", crate::generator::xcode::build_tool());
        }
        return true;
    }
    let flavor = crate::generator::make_flavor::flavor(generator);
    if current.as_deref().is_none_or(util::is_off) {
        // The generator's FindMakeProgramFile.
        let module = flavor.map_or("CMakeNinjaFindMake.cmake", |f| f.find_make_program_file);
        if let Some(path) = modules_file(interp, module) {
            read(interp, &path);
        }
    }
    let program = interp.get_def("CMAKE_MAKE_PROGRAM").map(str::to_owned);
    if program.as_deref().is_none_or(util::is_off) {
        let generator = flavor.map_or_else(
            || {
                interp
                    .get_def("CMAKE_GENERATOR")
                    .unwrap_or("Ninja")
                    .to_owned()
            },
            |f| f.name.to_owned(),
        );
        crate::configure::system_error(
            Some(interp),
            &format!(
                "CMake was unable to find a build program corresponding to \"{generator}\".  CMAKE_MAKE_PROGRAM is not set.  You probably need to select a different build tool."
            ),
        );
        interp.set_fatal();
        return false;
    }
    let program = program.unwrap_or_default();
    // cmGlobalNMakeMakefileGenerator::FindMakeProgram: `nmake -?` must run;
    // its banner gives the version (NMake 9+ reads UTF-8 makefiles).
    if flavor.is_some_and(|f| f.name == "NMake Makefiles") {
        let output = std::process::Command::new(&program).arg("-?").output();
        match output {
            Ok(output) => {
                let err = String::from_utf8_lossy(&output.stderr).into_owned();
                let pattern =
                    regex::Regex::new("Program Maintenance Utility Version ([1-9][0-9.]+)")
                        .expect("valid regex");
                if let Some(captures) = pattern.captures(&err) {
                    interp.langs.nmake_version = Some(captures[1].to_owned());
                }
            }
            Err(error) => {
                let text = format!(
                    "Running\n '{program}' '-?'\nfailed with:\n {}",
                    crate::cmcmd::process_error(&error)
                );
                interp.issue(MessageType::FatalError, &text);
                interp.set_fatal();
                return false;
            }
        }
        return true;
    }
    if flavor.is_some() {
        return true;
    }
    if interp.langs.ninja_version.is_none() {
        match std::process::Command::new(&program)
            .arg("--version")
            .output()
        {
            Ok(output) if output.status.success() => {
                let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                interp.langs.ninja_version = Some(version);
            }
            _ => {
                let text = format!(
                    "Running\n '{program}' '--version'\nfailed with:\n no such file or directory"
                );
                interp.issue(MessageType::FatalError, &text);
                interp.set_fatal();
                return false;
            }
        }
    }
    true
}

/// `cmGlobalGenerator::EnableLanguage`.
/// `cmGlobalNinjaGenerator::EnableLanguage` and
/// `cmGlobalUnixMakefileGenerator3::EnableLanguage` (inherited by every
/// Makefile-family generator) then call `ResolveLanguageCompiler` for each
/// language, which runs even when enabling stopped early.  The IDE
/// generators (Visual Studio, Xcode, Green Hills MULTI) do not.
pub fn enable_language(interp: &mut Interp, languages: &[String], optional: bool) {
    if reject_in_visual_studio(interp, languages) {
        return;
    }
    enable_language_common(interp, languages, optional);
    // A toolchain file may have named the system.
    if reject_in_visual_studio(interp, &[]) {
        return;
    }
    // cmGlobalXCodeGenerator::EnableLanguage: ComputeArchitectures.
    if interp.get_def("CMAKE_GENERATOR") == Some("Xcode") {
        crate::generator::xcode::update_object_arch(interp);
    }
    let generator = interp.get_def("CMAKE_GENERATOR").unwrap_or_default();
    let resolves = generator.starts_with("Ninja")
        || generator.ends_with("Makefiles")
        || generator.ends_with("Makefiles JOM")
        || generator == "Watcom WMake";
    if !resolves {
        return;
    }
    for lang in languages {
        if lang != "NONE" {
            resolve_language_compiler(interp, lang, optional);
        }
    }
}

/// Reports a language or target system that the Visual Studio generators
/// here cannot write projects for.
fn reject_in_visual_studio(interp: &mut Interp, languages: &[String]) -> bool {
    let Some(missing) = missing_in_visual_studio(interp, languages) else {
        return false;
    };
    interp.issue(
        MessageType::FatalError,
        &format!(
            "cmake-rust does not support {missing} with the Visual Studio generators yet.  Use the Ninja generator in a Visual Studio developer prompt, or Kitware CMake 4.1."
        ),
    );
    true
}

/// The part of these languages and the target system that the Visual Studio
/// generators here cannot write projects for.
fn missing_in_visual_studio(interp: &Interp, languages: &[String]) -> Option<String> {
    // The generator's own state is made while its first language is enabled.
    if !interp
        .get_def("CMAKE_GENERATOR")?
        .starts_with("Visual Studio ")
    {
        return None;
    }
    let system = interp.get_def("CMAKE_SYSTEM_NAME").unwrap_or_default();
    if matches!(
        system,
        "Android" | "WindowsCE" | "WindowsPhone" | "WindowsStore"
    ) {
        return Some(format!("CMAKE_SYSTEM_NAME \"{system}\""));
    }
    languages
        .iter()
        .find(|lang| matches!(lang.as_str(), "CSharp" | "CUDA" | "Fortran"))
        .map(|lang| format!("the language {lang}"))
}

/// `cmGlobalGenerator::EnableLanguage`.
fn enable_language_common(interp: &mut Interp, languages: &[String], optional: bool) {
    // Makefile-generator subclasses seed their compiler defaults before the
    // platform compiler-determination modules run.
    if let Some(flavor) =
        crate::generator::make_flavor::flavor(interp.get_def("CMAKE_GENERATOR").unwrap_or(""))
    {
        if flavor.nmake {
            interp.set_def("CMAKE_GENERATOR_CC", "cl");
            interp.set_def("CMAKE_GENERATOR_CXX", "cl");
        }
        if flavor.msys_shell {
            interp.set_def("MSYS", "1");
        }
        if flavor.borland_make {
            interp.set_def("BORLAND", "1");
            interp.set_def("CMAKE_GENERATOR_CC", "bcc32");
            interp.set_def("CMAKE_GENERATOR_CXX", "bcc32");
        }
        if flavor.watcom_wmake {
            interp.set_def("WATCOM", "1");
            interp.set_def("CMAKE_QUOTE_INCLUDE_PATHS", "1");
            interp.set_def("CMAKE_MANGLE_OBJECT_FILE_NAMES", "1");
            interp.set_def("CMAKE_MAKE_SYMBOLIC_RULE", ".SYMBOLIC");
            // cmGlobalWatcomWMakeGenerator::SetSystemName: 16-bit x86
            // targets use the non-386 compiler driver.
            let compiler = if interp.get_def("CMAKE_SYSTEM_PROCESSOR") == Some("I86") {
                "wcl"
            } else {
                "wcl386"
            };
            interp.set_def("CMAKE_GENERATOR_CC", compiler);
            interp.set_def("CMAKE_GENERATOR_CXX", compiler);
        }
    }
    // cmMakefile::EnableLanguage: cmGlobalGenerator::GetCMakeCFGIntDir is "."
    // for single-configuration generators and the build tool's own
    // configuration variable for multi-configuration generators.
    let multi_config = interp.ext.multi_config;
    let xcode = interp.get_def("CMAKE_GENERATOR") == Some("Xcode");
    if xcode && let Some((version, _)) = interp.langs.xcode_version.clone() {
        interp.set_def("XCODE", "1");
        interp.set_def("XCODE_VERSION", version);
        interp.set_def("CMAKE_GENERATOR_NO_COMPILER_ENV", "1");
    }
    if multi_config {
        interp.set_def(
            "CMAKE_CFG_INTDIR",
            if xcode {
                crate::generator::xcode::CONFIGURATION
            } else if interp.ext.visual_studio.is_some() {
                "$(Configuration)"
            } else {
                "${CONFIGURATION}"
            },
        );
        // cmGlobalNinjaGenerator::EnableLanguage ->
        // cmMakefile::InitCMAKE_CONFIGURATION_TYPES.
        if interp.get_def("CMAKE_CONFIGURATION_TYPES").is_none() {
            let env = if interp.in_try_compile {
                None
            } else {
                std::env::var("CMAKE_CONFIGURATION_TYPES").ok()
            };
            let default_configs = if xcode
                || crate::generator::visualstudio::is_visual_studio(
                    interp.get_def("CMAKE_GENERATOR").unwrap_or(""),
                ) {
                // cmGlobalVisualStudio7Generator::EnableLanguage.
                "Debug;Release;MinSizeRel;RelWithDebInfo"
            } else {
                // cmGlobalNinjaGenerator::EnableLanguage.
                "Debug;Release;RelWithDebInfo"
            };
            let def = env.unwrap_or_else(|| default_configs.to_owned());
            interp.add_cache_def(
                "CMAKE_CONFIGURATION_TYPES",
                Some(&def),
                Some("Semicolon separated list of supported configuration types, only supports Debug, Release, MinSizeRel, and RelWithDebInfo, anything else will be ignored."),
                CacheType::String,
                false,
            );
        }
    } else {
        interp.set_def("CMAKE_CFG_INTDIR", ".");
        // cmGlobalGenerator::EnableLanguage (single-config only).
        if !interp.in_try_compile
            && interp.get_def("CMAKE_BUILD_TYPE").is_none()
            && let Ok(build_type) = std::env::var("CMAKE_BUILD_TYPE")
        {
            interp.add_cache_def(
                "CMAKE_BUILD_TYPE",
                Some(&build_type),
                Some("Choose the type of build.  Options include: empty, Debug, Release, RelWithDebInfo, MinSizeRel."),
                CacheType::String,
                false,
            );
        }
    }
    if languages.is_empty() {
        crate::configure::system_error(Some(interp), "EnableLanguage must have a lang specified!");
        interp.set_fatal();
        return;
    }
    let unique: BTreeSet<String> = languages.iter().cloned().collect();
    for lang in &unique {
        if !interp.langs.in_progress.insert(lang.clone()) {
            let text = format!(
                "Language '{lang}' is currently being enabled.  Recursive call not allowed."
            );
            interp.issue(MessageType::FatalError, &text);
            interp.set_fatal();
            return;
        }
    }
    if interp.in_try_compile {
        for lang in languages {
            if lang == "NONE" {
                set_language_enabled_flag(interp, "NONE");
            } else if !interp.langs.ready.contains(lang) {
                let text = format!("The test project needs language {lang} which is not enabled.");
                interp.issue(MessageType::FatalError, &text);
                interp.set_fatal();
                return;
            }
        }
    }
    let mut fatal_error = false;
    interp.set_def("RUN_CONFIGURE", "ON");
    let mut root_bin = match &interp.langs.configured_files_path {
        Some(path) => path.clone(),
        None => format!("{}/CMakeFiles", interp.home_binary),
    };
    root_bin.push('/');
    root_bin.push_str(crate::interp::VERSION_STRING);
    interp.set_def("CMAKE_PLATFORM_INFO_DIR", root_bin.clone());
    if !interp.in_try_compile {
        if std::path::Path::new(&root_bin).is_dir()
            && !interp.is_on("CMAKE_PLATFORM_INFO_INITIALIZED")
        {
            let _ = std::fs::remove_dir_all(&root_bin);
        }
        interp.cache.add(
            "CMAKE_PLATFORM_INFO_INITIALIZED",
            Some("1"),
            Some("Platform information initialized"),
            CacheType::Internal,
        );
    }
    // cmGlobalGhsMultiGenerator::EnableLanguage defines the target system
    // before delegating to the common language-enabling implementation.
    if crate::generator::ghs::is_ghs_multi(interp.get_def("CMAKE_GENERATOR").unwrap_or("")) {
        crate::generator::ghs::enable_language_defs(interp);
    }
    let read_system = interp.get_def("CMAKE_SYSTEM_LOADED").is_none();
    if read_system {
        let path = format!("{root_bin}/CMakeSystem.cmake");
        if std::path::Path::new(&path).is_file() {
            read(interp, &path);
        }
    }
    if interp.get_def("CMAKE_SYSTEM").is_none() {
        #[cfg(windows)]
        interp.set_def(
            "CMAKE_HOST_SYSTEM_VERSION",
            crate::platform::windows_version_string(),
        );
        if let Some(path) = modules_file(interp, "CMakeDetermineSystem.cmake") {
            read(interp, &path);
        }
        let path = format!("{root_bin}/CMakeSystem.cmake");
        read(interp, &path);
    }
    if read_system {
        let generator = interp
            .get_def("CMAKE_GENERATOR")
            .unwrap_or(if interp.ext.multi_config {
                "Ninja Multi-Config"
            } else {
                "Ninja"
            })
            .to_owned();
        if crate::generator::visualstudio::is_visual_studio(&generator) {
            if !crate::generator::visualstudio::initialize_generator(interp) {
                return;
            }
        } else if crate::generator::ghs::is_ghs_multi(&generator) {
            if !crate::generator::ghs::initialize_generator(interp) {
                return;
            }
        } else {
            // cmGlobalGenerator::SetGeneratorInstance.
            let instance = interp.get_safe("CMAKE_GENERATOR_INSTANCE");
            if !instance.is_empty() {
                let text = format!(
                    "Generator\n  {generator}\ndoes not support instance specification, but instance\n  {instance}\nwas specified."
                );
                interp.issue(MessageType::FatalError, &text);
                interp.set_fatal();
                return;
            }
            let platform = interp.get_safe("CMAKE_GENERATOR_PLATFORM");
            if !platform.is_empty() && !crate::generator::ghs::is_ghs_multi(&generator) {
                let text = format!(
                    "Generator\n  {generator}\ndoes not support platform specification, but platform\n  {platform}\nwas specified."
                );
                interp.issue(MessageType::FatalError, &text);
                interp.set_fatal();
                return;
            }
            let toolset = interp.get_safe("CMAKE_GENERATOR_TOOLSET");
            if xcode {
                if !crate::generator::xcode::set_toolset(interp) {
                    return;
                }
            } else if !toolset.is_empty() && !crate::generator::ghs::is_ghs_multi(&generator) {
                let text = format!(
                    "Generator\n  {generator}\ndoes not support toolset specification, but toolset\n  {toolset}\nwas specified."
                );
                interp.issue(MessageType::FatalError, &text);
                interp.set_fatal();
                return;
            }
            if !find_make_program(interp) {
                return;
            }
        }
        // CMAKE_PROJECT_TOP_LEVEL_INCLUDES
        interp.ext.in_top_level_includes = true;
        let includes = interp.get_safe("CMAKE_PROJECT_TOP_LEVEL_INCLUDES");
        for setup in util::expand_list(&includes, false) {
            let mut file = setup.clone();
            if !util::is_full_path(&file) && !file.ends_with(".cmake") {
                match modules_file(interp, &format!("{file}.cmake")) {
                    Some(path) => file = path,
                    None => {
                        crate::configure::system_error(
                            Some(interp),
                            &format!("CMAKE_PROJECT_TOP_LEVEL_INCLUDES module:\n  {setup}"),
                        );
                        interp.ext.in_top_level_includes = false;
                        return;
                    }
                }
            }
            let absolute = util::collapse_full_path(&file, &interp.current_source_dir());
            let path = std::path::Path::new(&absolute);
            if !path.exists() {
                crate::configure::system_error(
                    Some(interp),
                    &format!("CMAKE_PROJECT_TOP_LEVEL_INCLUDES file does not exist: {setup}"),
                );
                interp.ext.in_top_level_includes = false;
                return;
            }
            if path.is_dir() {
                crate::configure::system_error(
                    Some(interp),
                    &format!("CMAKE_PROJECT_TOP_LEVEL_INCLUDES file is a directory: {setup}"),
                );
                interp.ext.in_top_level_includes = false;
                return;
            }
            if !read(interp, &absolute) {
                crate::configure::system_error(
                    Some(interp),
                    &format!("Failed reading CMAKE_PROJECT_TOP_LEVEL_INCLUDES file: {setup}"),
                );
                interp.ext.in_top_level_includes = false;
                return;
            }
        }
        interp.ext.in_top_level_includes = false;
    }
    // cmGlobalNinjaGenerator::CheckFortran also accepts the pre-1.10
    // Kitware Ninja branch implementing version 1 of the dyndep feature.
    if unique.contains("Fortran")
        && let Some(version) = &interp.langs.ninja_version
        && util::version_compare(util::CompareOp::Less, version, "1.10")
        && !version
            .split_once(".dyndep-")
            .is_some_and(|(_, v)| v.parse::<u64>() == Ok(1))
    {
        let message = format!(
            "The Ninja generator does not support Fortran using Ninja version\n  {version}\ndue to lack of required features.  Ninja 1.10 or higher is required."
        );
        interp.issue(MessageType::FatalError, &message);
        interp.set_fatal();
        return;
    }
    // cmGlobalNinjaGenerator::CheckLanguages: Ninja rejects multiple
    // CMAKE_OSX_ARCHITECTURES values for Swift.
    if unique.contains("Swift")
        && interp.langs.ninja_version.is_some()
        && interp
            .get_def("CMAKE_OSX_ARCHITECTURES")
            .is_some_and(|value| value.contains(';'))
    {
        interp.issue(
            MessageType::FatalError,
            "multiple values for CMAKE_OSX_ARCHITECTURES not supported with Swift",
        );
        interp.set_fatal();
        return;
    }
    if interp
        .get_def("CMAKE_SYSTEM_SPECIFIC_INITIALIZE_LOADED")
        .is_none()
    {
        match modules_file(interp, "CMakeSystemSpecificInitialize.cmake") {
            Some(path) => {
                read(interp, &path);
            }
            None => crate::configure::system_error(
                Some(interp),
                "Could not find cmake module file: CMakeSystemSpecificInitialize.cmake",
            ),
        }
    }
    let mut need_test: BTreeMap<String, bool> = BTreeMap::new();
    let mut need_maps: BTreeMap<String, bool> = BTreeMap::new();
    for lang in languages {
        need_maps.insert(lang.clone(), false);
        if lang == "NONE" {
            set_language_enabled_flag(interp, "NONE");
            continue;
        }
        let loaded = format!("CMAKE_{lang}_COMPILER_LOADED");
        if interp.get_def(&loaded).is_none() {
            let path = format!("{root_bin}/CMake{lang}Compiler.cmake");
            if std::path::Path::new(&path).is_file() {
                read(interp, &path);
                need_test.insert(lang.clone(), false);
                set_language_enabled_flag(interp, lang);
                need_maps.insert(lang.clone(), true);
            }
        }
        if !interp.langs.enabled.contains(lang) {
            let determine = format!("CMakeDetermine{lang}Compiler.cmake");
            match modules_file(interp, &determine) {
                Some(path) => {
                    read(interp, &path);
                }
                None => crate::configure::system_error(
                    Some(interp),
                    &format!("Could not find cmake module file: {determine}"),
                ),
            }
            if interp.fatal {
                return;
            }
            need_test.insert(lang.clone(), true);
            // `cmGlobalGenerator::EnableLanguage`: CMP0132 OLD/WARN exports
            // the compiler env var for user scripts.
            if matches!(
                interp.policy_status("CMP0132"),
                crate::policy::PolicyStatus::Old | crate::policy::PolicyStatus::Warn
            ) && interp.get_def("CMAKE_GENERATOR_NO_COMPILER_ENV").is_none()
            {
                let env_var = format!("CMAKE_{lang}_COMPILER_ENV_VAR");
                let compiler = format!("CMAKE_{lang}_COMPILER");
                let var = required_definition(interp, &env_var);
                let value = required_definition(interp, &compiler);
                if !var.is_empty() {
                    unsafe {
                        std::env::set_var(var, value);
                    }
                }
            }
            let path = format!("{root_bin}/CMake{lang}Compiler.cmake");
            if !read(interp, &path) {
                crate::configure::system_error(
                    Some(interp),
                    &format!("Could not find cmake module file: {path}"),
                );
            }
            set_language_enabled_flag(interp, lang);
            need_maps.insert(lang.clone(), true);
        }
    }
    if interp
        .get_def("CMAKE_SYSTEM_SPECIFIC_INFORMATION_LOADED")
        .is_none()
    {
        match modules_file(interp, "CMakeSystemSpecificInformation.cmake") {
            Some(path) => {
                read(interp, &path);
            }
            None => crate::configure::system_error(
                Some(interp),
                "Could not find cmake module file: CMakeSystemSpecificInformation.cmake",
            ),
        }
    }
    for lang in languages {
        if lang == "NONE" {
            set_language_enabled_flag(interp, "NONE");
            continue;
        }
        let compiler_name = format!("CMAKE_{lang}_COMPILER");
        let compiler_env = format!("CMAKE_{lang}_COMPILER_ENV_VAR");
        let compiler = interp.get_def(&compiler_name).map(str::to_owned);
        let mut no_compiler = String::new();
        match &compiler {
            Some(file) if !file.is_empty() && !util::is_notfound(file) => {
                if lang != "RC" && lang != "ASM_MARMASM" && lang != "ASM_MASM" {
                    if !util::is_full_path(file) {
                        no_compiler = format!(
                            "The {compiler_name}:\n  {file}\nis not a full path and was not found in the PATH.\n"
                        );
                    } else if !std::path::Path::new(file).exists() {
                        no_compiler = format!(
                            "The {compiler_name}:\n  {file}\nis not a full path to an existing compiler tool.\n"
                        );
                    }
                }
            }
            _ => no_compiler = format!("No {compiler_name} could be found.\n"),
        }
        if !no_compiler.is_empty() {
            need_test.insert(lang.clone(), false);
            if !optional {
                let _ = std::fs::remove_file(format!("{root_bin}/CMake{lang}Compiler.cmake"));
                if !interp.in_try_compile {
                    let env_var = interp.get_def(&compiler_env).map(str::to_owned);
                    // cmGlobalXCodeGenerator and cmGlobalVisualStudioGenerator
                    // override PrintCompilerAdvice to print nothing.
                    let generator = interp.get_safe("CMAKE_GENERATOR");
                    let advice = if generator == "Xcode" || generator.starts_with("Visual Studio") {
                        String::new()
                    } else {
                        compiler_advice(lang, env_var.as_deref())
                    };
                    let text = format!("{no_compiler}{advice}");
                    interp.issue(MessageType::FatalError, &text);
                    fatal_error = true;
                }
            }
        }
        let loaded = format!("CMAKE_{lang}_INFORMATION_LOADED");
        if interp.get_def(&loaded).is_none() {
            let file = format!("CMake{lang}Information.cmake");
            match modules_file(interp, &file) {
                Some(path) => {
                    if !read(interp, &path) {
                        crate::configure::system_error(
                            Some(interp),
                            &format!("Could not process cmake module file: {path}"),
                        );
                    }
                }
                None => crate::configure::system_error(
                    Some(interp),
                    &format!("Could not find cmake module file: {file}"),
                ),
            }
        }
        if need_maps.get(lang).copied().unwrap_or(false) {
            set_language_enabled_maps(interp, lang);
        }
        interp.langs.ready.insert(lang.clone());
        if need_test.get(lang).copied().unwrap_or(false) && !interp.in_try_compile {
            let file = format!("CMakeTest{lang}Compiler.cmake");
            match modules_file(interp, &file) {
                Some(path) => {
                    read(interp, &path);
                }
                None => crate::configure::system_error(
                    Some(interp),
                    &format!("Could not find cmake module file: {file}"),
                ),
            }
            if !interp.is_on(&format!("CMAKE_{lang}_COMPILER_WORKS")) {
                let _ = std::fs::remove_file(format!("{root_bin}/CMake{lang}Compiler.cmake"));
            }
        }
        if interp.is_on(&format!("CMAKE_{lang}_COMPILER_WORKS"))
            && interp.is_on(&format!("CMAKE_{lang}_USE_LINKER_INFORMATION"))
        {
            let loaded = format!("CMAKE_{lang}_LINKER_INFORMATION_LOADED");
            if interp.get_def(&loaded).is_none() {
                let file = format!("CMake{lang}LinkerInformation.cmake");
                let path = modules_file(interp, &file)
                    .or_else(|| modules_file(interp, &format!("Internal/{file}")));
                match path {
                    Some(path) => {
                        read(interp, &path);
                    }
                    None => crate::configure::system_error(
                        Some(interp),
                        &format!("Could not find cmake module file: {file}"),
                    ),
                }
            }
            if need_test.get(lang).copied().unwrap_or(false) && !interp.in_try_compile {
                let file = format!("Internal/CMakeInspect{lang}Linker.cmake");
                if let Some(path) = modules_file(interp, &file) {
                    read(interp, &path);
                } else {
                    crate::configure::system_error(
                        Some(interp),
                        &format!("Could not find cmake module file: {file}"),
                    );
                }
            }
        }
        check_compiler_id_compatibility(interp, lang);
    }
    let project_compat = format!(
        "{}/Modules/{}Compatibility.cmake",
        interp.cmake_root,
        interp.get_safe("PROJECT_NAME")
    );
    if std::path::Path::new(&project_compat).is_file() {
        read(interp, &project_compat);
    }
    if fatal_error {
        interp.set_fatal();
    }
    for lang in &unique {
        interp.langs.in_progress.remove(lang);
    }
}

/// `cmGlobalGenerator::PrintCompilerAdvice`.
fn compiler_advice(lang: &str, env_var: Option<&str>) -> String {
    let mut advice = String::from("Tell CMake where to find the compiler by setting ");
    if let Some(var) = env_var {
        advice.push_str(&format!("either the environment variable \"{var}\" or "));
    }
    advice.push_str(&format!(
        "the CMake cache entry CMAKE_{lang}_COMPILER to the full path to the compiler, or to the compiler name if it is in the PATH."
    ));
    advice
}

/// `cmGlobalGenerator::CheckCompilerIdCompatibility` (AppleClang/QCC/etc.).
fn check_compiler_id_compatibility(interp: &mut Interp, lang: &str) {
    let id_var = format!("CMAKE_{lang}_COMPILER_ID");
    let id = interp.get_safe(&id_var);
    if id == "XLClang" {
        // Handled by policies removed in 4.x; nothing to do.
    }
    let _ = id;
}

/// `cmSystemTools::FindProgram` restricted to PATH.
fn find_in_path(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in path.split(':') {
        if dir.is_empty() {
            continue;
        }
        let candidate = format!("{dir}/{name}");
        if std::path::Path::new(&candidate).is_file() {
            return Some(candidate);
        }
    }
    None
}

/// `cmGlobalGenerator::ResolveLanguageCompiler`: when the compiler found
/// differs from the cached entry, flag the cache for deletion so that
/// `cmake::HandleDeleteCacheVariables` restarts configure cleanly.
fn resolve_language_compiler(interp: &mut Interp, lang: &str, optional: bool) {
    let lang_comp = format!("CMAKE_{lang}_COMPILER");
    let Some(name) = interp.get_def(&lang_comp).map(str::to_owned) else {
        if !optional {
            crate::configure::system_error(
                Some(interp),
                &format!("{lang_comp} not set, after EnableLanguage"),
            );
        }
        return;
    };
    let path = if util::is_full_path(&name) {
        name
    } else {
        find_in_path(&name).unwrap_or_default()
    };
    if !optional && (path.is_empty() || !std::path::Path::new(&path).exists()) {
        return;
    }
    // GetInitializedCacheValue, split from its arguments.
    let cname = interp
        .cache
        .get(&lang_comp)
        .filter(|entry| entry.initialized)
        .map(|entry| entry.value.clone())
        .map(|value| {
            if value.is_empty() {
                value
            } else {
                util::expand_list(&value, false)
                    .into_iter()
                    .next()
                    .unwrap_or_default()
            }
        });
    let Some(cname) = cname else {
        return;
    };
    if optional {
        return;
    }
    let cached_path = if util::is_full_path(&cname) {
        cname.clone()
    } else {
        find_in_path(&cname).unwrap_or_default()
    };
    if util::collapse_full_path(&path, "") != util::collapse_full_path(&cached_path, "") {
        const KEY: &str = "__CMAKE_DELETE_CACHE_CHANGE_VARS_";
        let mut vars = String::new();
        if let Some(existing) = interp.global_props.get(KEY) {
            vars.push_str(existing);
            vars.push(';');
        }
        vars.push_str(&lang_comp);
        vars.push(';');
        vars.push_str(&cname);
        interp.global_props.set(KEY, vars);
    }
}
