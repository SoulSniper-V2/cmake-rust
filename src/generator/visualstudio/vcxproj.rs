//! `cmVisualStudio10TargetGenerator`: the `.vcxproj` and `.vcxproj.filters`
//! files of one C or C++ target.
//!
//! The functions keep upstream's names and order.  C#, CUDA, Fortran,
//! Android and Windows Store projects are not handled here.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::options::{FlagTableEntry, Options, Tool, load_flag_table};
use super::project::{
    CXX_USER_PROPS, MSBUILD_NAMESPACE, ProjectWriter, VsTarget, XML_START, add_filter_with_parents,
    batch_script, condition, escape_comment, in_directory, shell_command_line,
};
use super::xml::Elem;
use super::{windows_slashes, write_if_different};
use crate::cache::convert_to_unix_slashes;
use crate::cmregex::Regex;
use crate::generator::custom;
use crate::generator::flags;
use crate::generator::module_support::{CxxSupportLevel, ModuleSupport};
use crate::generator::pch;
use crate::generator::source_groups::{find_source_group, source_groups};
use crate::generator::target::{self, ArtifactType, SourceInfo, SourceKind};
use crate::messages::MessageType;
use crate::outconv::{FLAG_ALLOW_MAKE_VARIABLES, FLAG_VSIDE, escape_for_shell};
use crate::policy::PolicyStatus;
use crate::state::{CustomCommand, CustomCommandKind, SourceFile, Target, TargetKind};
use crate::util::{
    expand_list, filename_last_extension, filename_path, filename_without_last_extension,
    is_full_path, is_off, is_on, is_on_opt, parse_windows_command_line,
};

/// The sources whose custom commands each target's project already runs
/// (`cmLocalVisualStudioGenerator::SourcesVisited`), by target key.
pub type SourcesVisited = RefCell<HashMap<String, HashSet<String>>>;

/// `ConfigToSettings`: MSBuild item metadata of each configuration.
type Settings = Vec<(String, Vec<(String, String)>)>;

/// `cmGeneratorTarget::AllConfigSource`.
struct AllConfigSource {
    info: SourceInfo,
    /// Indices of the configurations that contain the source.
    configs: Vec<usize>,
}

struct TargetsFile {
    file: String,
    configs: Vec<String>,
}

/// Whether the target compiles sources (`GetType() <= OBJECT_LIBRARY`).
fn compiles(target: &Target) -> bool {
    matches!(
        target.kind,
        TargetKind::Executable
            | TargetKind::StaticLibrary
            | TargetKind::SharedLibrary
            | TargetKind::ModuleLibrary
            | TargetKind::ObjectLibrary
    )
}

fn links(target: &Target) -> bool {
    matches!(
        target.kind,
        TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary
    )
}

/// `cmVS10IsTargetsFile`.
fn is_targets_file(path: &str) -> bool {
    filename_last_extension(path).eq_ignore_ascii_case(".targets")
}

fn windows_paths(paths: Vec<String>) -> Vec<String> {
    paths.iter().map(|path| windows_slashes(path)).collect()
}

fn set_setting(settings: &mut Settings, config: &str, name: &str, value: String) {
    let index = settings
        .iter()
        .position(|(existing, _)| existing == config)
        .unwrap_or_else(|| {
            settings.push((config.to_owned(), Vec::new()));
            settings.len() - 1
        });
    let values = &mut settings[index].1;
    match values.iter_mut().find(|(existing, _)| existing == name) {
        Some(entry) => entry.1 = value,
        None => values.push((name.to_owned(), value)),
    }
}

/// `PropertyIsSameInAllConfigs`.
fn same_in_all_configs(settings: &Settings, name: &str) -> bool {
    let mut first: Option<&String> = None;
    settings.iter().all(|(_, values)| {
        let Some((_, value)) = values.iter().find(|(existing, _)| existing == name) else {
            return false;
        };
        *first.get_or_insert(value) == value
    })
}

pub struct TargetGenerator<'w, 'a> {
    writer: &'w ProjectWriter<'a>,
    project: &'w VsTarget<'a>,
    target: &'a Target,
    sources: Vec<AllConfigSource>,
    /// `ScanSourceForModuleDependencies`.
    scan: BTreeMap<String, bool>,
    cl: BTreeMap<String, Options>,
    rc: BTreeMap<String, Options>,
    marmasm: BTreeMap<String, Options>,
    masm: BTreeMap<String, Options>,
    nasm: BTreeMap<String, Options>,
    link: BTreeMap<String, Options>,
    lang_for_cl_compile: String,
    ipo: BTreeSet<String>,
    asan: BTreeSet<String>,
    fuzzer: BTreeSet<String>,
    spectre: BTreeMap<String, String>,
    compile_as_winrt: bool,
    managed: bool,
    targets_files: Vec<TargetsFile>,
    parsed_tool_settings: HashMap<String, Settings>,
    /// `Tools`: the item types and files of the project.
    tools: BTreeMap<String, Vec<String>>,
    resx: Vec<String>,
    xaml: Vec<String>,
    have_depfile: bool,
    /// `NeedLinkLibraryDependencies`: MSBuild links the libraries of the
    /// external projects this target depends on.
    links_external_project: bool,
}

impl<'w, 'a> TargetGenerator<'w, 'a> {
    pub fn new(writer: &'w ProjectWriter<'a>, project: &'w VsTarget<'a>) -> Self {
        let target = project.target.expect("a target of the project");
        let mut generator = Self {
            writer,
            project,
            target,
            sources: Vec::new(),
            scan: BTreeMap::new(),
            cl: BTreeMap::new(),
            rc: BTreeMap::new(),
            marmasm: BTreeMap::new(),
            masm: BTreeMap::new(),
            nasm: BTreeMap::new(),
            link: BTreeMap::new(),
            lang_for_cl_compile: String::new(),
            ipo: BTreeSet::new(),
            asan: BTreeSet::new(),
            fuzzer: BTreeSet::new(),
            spectre: BTreeMap::new(),
            compile_as_winrt: false,
            managed: false,
            targets_files: Vec::new(),
            parsed_tool_settings: HashMap::new(),
            tools: BTreeMap::new(),
            resx: Vec::new(),
            xaml: Vec::new(),
            have_depfile: false,
            links_external_project: false,
        };
        for config in writer.configs {
            let ctx = writer.ctx.for_config(config);
            let scan = match target.props.get("CXX_SCAN_FOR_MODULES") {
                Some(value) => is_on(value),
                None => ModuleSupport::new(&ctx, target, config).scans_by_default(),
            };
            generator.scan.insert(config.clone(), scan);
        }
        generator.sources = generator.all_config_sources();
        generator
    }

    /// `cmGeneratorTarget::GetAllConfigSources`.
    fn all_config_sources(&self) -> Vec<AllConfigSource> {
        let mut result: Vec<AllConfigSource> = Vec::new();
        let mut indices: HashMap<String, usize> = HashMap::new();
        for (number, config) in self.writer.configs.iter().enumerate() {
            let ctx = self.writer.ctx.for_config(config);
            for source in target::sources(&ctx, self.target, config).iter() {
                if let Some(index) = indices.get(&source.path) {
                    result[*index].configs.push(number);
                } else {
                    indices.insert(source.path.clone(), result.len());
                    result.push(AllConfigSource {
                        info: source.clone(),
                        configs: vec![number],
                    });
                }
            }
        }
        result
    }

    fn var(&self, name: &str) -> Option<String> {
        self.writer.ctx.var(self.target.makefile, name)
    }

    fn var_safe(&self, name: &str) -> String {
        self.var(name).unwrap_or_default()
    }

    fn global_property(&self, name: &str) -> bool {
        is_on_opt(self.writer.ctx.interp.global_props.get(name))
    }

    fn prop(&self, name: &str) -> Option<&'a str> {
        self.target.props.get(name)
    }

    fn source_prop(&self, path: &str, name: &str) -> Option<String> {
        target::source_prop(self.writer.ctx, self.target.makefile, path, name)
    }

    fn source_prop_is_on(&self, path: &str, name: &str) -> bool {
        self.source_prop(path, name)
            .is_some_and(|value| is_on(&value))
    }

    fn known_source(&self, path: &str) -> Option<&'a SourceFile> {
        self.writer.known_source(self.target.makefile, path)
    }

    /// `cmGeneratorExpression::Evaluate(value, LocalGenerator, config)`.
    fn evaluate(&self, value: &str, config: &str) -> String {
        let ctx = self.writer.ctx.for_config(config);
        ctx.genex_full(value, self.target.makefile, None, None, true, &[])
    }

    fn condition(&self, config: &str) -> String {
        condition(config, self.writer.state.platform_name())
    }

    fn table(&self, table: &str) -> Rc<Vec<FlagTableEntry>> {
        self.writer.flag_table(self.target.makefile, table)
    }

    fn maybe_relative(&self, path: &str) -> String {
        let binary = &self.writer.ctx.interp.makefiles[self.target.makefile].binary_dir;
        custom::maybe_relative_to(self.writer.ctx, self.target.makefile, binary, path)
    }

    fn marmasm_enabled(&self) -> bool {
        self.global_property("CMAKE_ASM_MARMASM_ENABLED_BY_VS")
            || self.writer.language_enabled("ASM_MARMASM")
    }

    fn masm_enabled(&self) -> bool {
        self.writer.language_enabled("ASM_MASM")
    }

    fn nasm_enabled(&self) -> bool {
        self.writer.language_enabled("ASM_NASM")
    }

    /// `cmVisualStudio10TargetGenerator::Generate`.
    pub fn generate(
        mut self,
        references: &[VsTarget<'a>],
        visited: &SourcesVisited,
    ) -> std::io::Result<()> {
        self.links_external_project = references
            .iter()
            .any(|project| project.external().is_some());
        self.check_cxx_module_status();
        if compiles(self.target) && !self.compute_options() {
            return Ok(());
        }
        let mut xml = String::from(XML_START);
        self.write_project(&mut xml, references, visited)?;
        write_if_different(&self.project.project_path(), xml.as_bytes())?;
        self.write_groups()
    }

    /// `cmGeneratorTarget::CheckCxxModuleStatus` of every configuration.
    fn check_cxx_module_status(&self) {
        for config in self.writer.configs {
            let ctx = self.writer.ctx.for_config(config);
            let modules = ModuleSupport::new(&ctx, self.target, config);
            modules.check_status(&target::sources(&ctx, self.target, config));
        }
    }

    fn compute_options(&mut self) -> bool {
        let configs = self.writer.configs;
        if !configs.iter().all(|config| self.compute_cl_options(config)) {
            return false;
        }
        for config in configs {
            self.compute_rc_options(config);
        }
        if self.marmasm_enabled() {
            for config in configs {
                let options = self.assembler_options(config, "ASM_MARMASM", "MARMASM");
                self.marmasm.insert(config.clone(), options);
            }
        }
        if self.masm_enabled() {
            for config in configs {
                let options = self.assembler_options(config, "ASM_MASM", "MASM");
                self.masm.insert(config.clone(), options);
            }
        }
        if self.nasm_enabled() {
            for config in configs {
                let options = self.assembler_options(config, "ASM_NASM", "NASM");
                self.nasm.insert(config.clone(), options);
            }
        }
        if links(self.target)
            && !configs
                .iter()
                .all(|config| self.compute_link_options(config))
        {
            return false;
        }
        self.target.kind != TargetKind::StaticLibrary
            || configs
                .iter()
                .all(|config| self.compute_lib_options(config))
    }

    /// `GetIncludes`.
    fn includes(&self, config: &str, lang: &str) -> Vec<String> {
        self.writer.includes(self.target, config, lang)
    }

    /// `ComputeClOptions(configName)`.
    fn compute_cl_options(&mut self, config: &str) -> bool {
        let ctx = self.writer.ctx.for_config(config);
        let target = self.target;
        let mut cl = Options::new(Tool::Compiler, self.table("CL"));
        let link_language = target::linker_language(&ctx, target, config);
        if link_language.is_empty() {
            ctx.report_unknown_linker_language(target);
            return false;
        }

        // Choose a language whose flags to use for ClCompile.
        let mut languages = BTreeSet::new();
        let found = target::sources(&ctx, target, config);
        target::target_languages(&ctx, target, config, &found, &mut languages);
        let lang = ["CXX", "C", "Fortran"]
            .into_iter()
            .find(|lang| *lang == link_language)
            .or_else(|| {
                ["CXX", "C", "Fortran"]
                    .into_iter()
                    .find(|lang| languages.contains(*lang))
            })
            .unwrap_or_default();
        self.lang_for_cl_compile = lang.to_owned();
        let compile = flags::visual_studio_compile_flags(&ctx, target, config, lang);
        let mut flag_text = compile.flags;
        let define_flags = compile.define_flags;
        let cxx_with_c = lang == "CXX" && languages.contains("C");

        if flags::ipo_enabled(&ctx, target, config, &link_language) {
            self.ipo.insert(config.to_owned());
        }
        if flag_text.contains("/fsanitize=address") || flag_text.contains("-fsanitize=address") {
            self.asan.insert(config.to_owned());
        }
        if flag_text.contains("/fsanitize=fuzzer") || flag_text.contains("-fsanitize=fuzzer") {
            self.fuzzer.insert(config.to_owned());
        }

        // Precompile Headers
        let pch_header = pch::pch_header(&ctx, target, config, &link_language, "");
        if pch_header.is_empty() {
            cl.add_flag("PrecompiledHeader", "NotUsing");
        } else {
            cl.add_flag("PrecompiledHeader", "Use");
            cl.add_flag("PrecompiledHeaderFile", &pch_header);
            let pch_file = pch::pch_file(&ctx, target, config, &link_language, "");
            cl.add_flag("PrecompiledHeaderOutputFile", &pch_file);
        }

        cl.fix_exception_handling_default();
        if self.writer.state.version >= 15 {
            // There is no negative /FC option.  An explicit /FC flag
            // replaces this setting below.
            cl.add_flag("UseFullPaths", "false");
        }
        cl.add_flag("AssemblerListingLocation", "$(IntDir)");

        if [&flag_text, &define_flags]
            .iter()
            .any(|text| text.contains("/clr") || text.contains("-clr"))
            && self.writer.configs.first().is_some_and(|c| c == config)
        {
            ctx.message(
                MessageType::Warning,
                ctx.dir_backtrace(target.makefile),
                format!(
                    "For the target \"{}\" the /clr compiler flag was added manually. Set usage of C++/CLI by setting COMMON_LANGUAGE_RUNTIME target property.",
                    target.name
                ),
            );
        }
        if let Some(clr) = self.prop("COMMON_LANGUAGE_RUNTIME") {
            flag_text.push_str(" /clr");
            if !clr.is_empty() {
                flag_text.push(':');
                flag_text.push_str(clr);
            }
        }

        // Get includes for this target
        if !lang.is_empty() {
            let includes = self.includes(config, lang);
            if let Some(system_flag) = self.var(&format!("CMAKE_INCLUDE_SYSTEM_FLAG_{lang}")) {
                let system_flag = crate::util::trim_whitespace(&system_flag)
                    .replace("-external:I", "/external:I");
                let mut got_one_system = false;
                for dir in includes {
                    let dir = convert_to_unix_slashes(&dir);
                    if flags::is_system_include_directory(&ctx, target, config, lang, &dir) {
                        cl.append_flag_string(
                            "AdditionalOptions",
                            &format!("{system_flag} \"{dir}\""),
                        );
                        got_one_system = true;
                    } else {
                        cl.add_includes([dir]);
                    }
                }
                if got_one_system
                    && let Some(warning) =
                        self.var(&format!("CMAKE_INCLUDE_SYSTEM_FLAG_{lang}_WARNING"))
                {
                    flag_text.push(' ');
                    flag_text.push_str(&warning);
                }
            } else {
                cl.add_includes(includes);
            }
        }

        if cxx_with_c {
            // -clang:-std=c++23 would apply to the C sources too.
            flag_text = flag_text.replacen("-clang:-std=c++23", "-std:c++latest", 1);
        }

        cl.parse(&flag_text);
        cl.parse(&define_flags);
        if !lang.is_empty() {
            cl.add_defines(flags::compile_definitions(&ctx, target, config, lang));
        }
        if is_on_opt(self.var("CMAKE_VERBOSE_MAKEFILE").as_deref())
            && !cl.has_flag("SuppressStartupBanner")
        {
            cl.add_flag("SuppressStartupBanner", "");
        }

        // Add C-specific flags expressible in a ClCompile meant for C++.
        if cxx_with_c {
            let flags_c = flags::visual_studio_compile_flags(&ctx, target, config, "C")
                .flags
                .replacen("-clang:-std=c23", "-std:clatest", 1);
            let mut options_c = Options::new(Tool::Compiler, self.table("CL"));
            options_c.parse(&flags_c);
            if let Some(standard) = options_c.get_flag("LanguageStandard_C") {
                cl.add_flag("LanguageStandard_C", standard);
            }
        }

        // Add a definition for the configuration name.
        cl.add_define(format!("CMAKE_INTDIR=\"{config}\""));
        if matches!(
            target.kind,
            TargetKind::SharedLibrary | TargetKind::ModuleLibrary
        ) || target.is_executable_with_exports()
        {
            cl.add_define(self.prop("DEFINE_SYMBOL").map_or_else(
                || crate::util::make_c_identifier(&format!("{}_EXPORTS", target.name)),
                str::to_owned,
            ));
        }

        if is_on_opt(self.prop("VS_WINRT_COMPONENT")) {
            cl.add_flag("CompileAsWinRT", "true");
            if matches!(
                target.kind,
                TargetKind::SharedLibrary | TargetKind::ModuleLibrary
            ) {
                cl.add_define("_WINRT_DLL");
            }
        } else if is_on_opt(self.var("CMAKE_VS_WINRT_BY_DEFAULT").as_deref())
            && !cl.has_flag("CompileAsWinRT")
        {
            cl.add_flag("CompileAsWinRT", "false");
        }
        if cl.get_flag("CompileAsWinRT").is_some_and(is_on) {
            self.compile_as_winrt = true;
        }

        if cl.has_flag("CompileAsManaged") || cl.has_flag("CLRSupport") {
            self.managed = true;
            let managed_type = cl.get_flag("CompileAsManaged").unwrap_or("Mixed");
            if matches!(managed_type, "Safe" | "Pure") {
                // force empty calling convention if safe clr is used
                cl.add_flag("CallingConvention", "");
            }
            // The default values of these flags are incompatible to
            // managed assemblies.
            cl.add_flag("ExceptionHandling", "Async");
            cl.add_flag("BasicRuntimeChecks", "Default");
        }

        if let Some(value) = cl.get_flag("SpectreMitigation").map(str::to_owned) {
            self.spectre.insert(config.to_owned(), value);
            cl.remove_flag("SpectreMitigation");
        }

        // Target-wide -TC and -TP flags break the model of language selection.
        if matches!(lang, "C" | "CXX") {
            cl.remove_flag("CompileAs");
        }

        // Suppress Microsoft.Cl.Common.props default settings for which the
        // project specifies no flags.
        for (flag, value) in [
            ("BasicRuntimeChecks", "Default"),
            ("ForceConformanceInForLoopScope", ""),
            ("MinimalRebuild", ""),
            ("Optimization", ""),
            ("RemoveUnreferencedCodeData", ""),
            ("RuntimeLibrary", ""),
            ("SupportJustMyCode", ""),
            ("TreatWChar_tAsBuiltInType", ""),
        ] {
            if !cl.has_flag(flag) {
                cl.add_flag(flag, value);
            }
        }
        self.cl.insert(config.to_owned(), cl);
        true
    }

    /// `ComputeRcOptions(configName)`.
    fn compute_rc_options(&mut self, config: &str) {
        let mut rc = Options::new(Tool::ResourceCompiler, self.table("RC"));
        rc.parse(&format!(
            "{} {}",
            self.var_safe("CMAKE_RC_FLAGS"),
            self.var_safe(&format!("CMAKE_RC_FLAGS_{}", config.to_ascii_uppercase()))
        ));
        // For historical reasons, add the C preprocessor defines to RC.
        rc.add_defines(self.cl[config].defines.iter().cloned());
        rc.add_includes(self.includes(config, "RC"));
        self.rc.insert(config.to_owned(), rc);
    }

    /// `ComputeMarmasmOptions`, `ComputeMasmOptions` and
    /// `ComputeNasmOptions`.
    fn assembler_options(&self, config: &str, lang: &str, table: &str) -> Options {
        let ctx = self.writer.ctx.for_config(config);
        let mut options = Options::new(Tool::Compiler, self.table(table));
        if lang == "ASM_MASM" {
            // MSBuild enables debug information by default.
            options.add_flag("GenerateDebugInformation", "false");
        }
        let mut text = flags::visual_studio_compile_flags(&ctx, self.target, config, lang).flags;
        if lang == "ASM_NASM" {
            text.push_str(" -f");
            text.push_str(&self.var_safe("CMAKE_ASM_NASM_OBJECT_FORMAT"));
        }
        options.parse(&text);
        options.add_includes(self.includes(config, lang));
        options
    }

    /// `ComputeLinkOptions(config)`.
    fn compute_link_options(&mut self, config: &str) -> bool {
        let ctx = self.writer.ctx.for_config(config);
        let target = self.target;
        let mut link = Options::new(Tool::Linker, self.table("Link"));
        let link_language = target::linker_language(&ctx, target, config);
        if link_language.is_empty() {
            ctx.report_unknown_linker_language(target);
            return false;
        }
        let flag_text = flags::visual_studio_link_flags(&ctx, target, config, &link_language);
        let Some(info) =
            crate::generator::link::xcode_link_information(&ctx, target, config, &link_language)
        else {
            ctx.system_error(format!(
                "CMake can not compute cmComputeLinkInformation for target: {}",
                target.name
            ));
            return false;
        };

        // AddLibraries
        let mut libraries = Vec::new();
        for item in &info.info.items {
            if item.is_path {
                let path = windows_slashes(&self.maybe_relative(&item.value));
                if is_targets_file(&item.value) {
                    self.add_targets_file(path, config);
                } else {
                    libraries.push(item.formatted(&path));
                }
            } else if !item.target.as_ref().is_some_and(|key| {
                ctx.interp.ext.targets.get(key).is_some_and(|linked| {
                    matches!(
                        linked.kind,
                        TargetKind::InterfaceLibrary | TargetKind::ObjectLibrary
                    )
                })
            }) {
                libraries.push(item.value.clone());
            }
        }
        libraries.extend(parse_windows_command_line(
            &self.var_safe(&format!("CMAKE_{link_language}_STANDARD_LIBRARIES")),
        ));
        link.set_flag("AdditionalDependencies", libraries);

        let mut directories = Vec::new();
        for dir in &info.directories {
            directories.push(dir.clone());
            directories.push(format!("{dir}/$(Configuration)"));
        }
        directories.extend(expand_list(
            &self.var_safe(&format!("CMAKE_{link_language}_STANDARD_LINK_DIRECTORIES")),
            false,
        ));
        directories.push("%(AdditionalLibraryDirectories)".to_owned());
        link.set_flag("AdditionalLibraryDirectories", directories);

        if target.kind == TargetKind::Executable {
            let win32 = self
                .prop("WIN32_EXECUTABLE")
                .is_some_and(|value| is_on(&ctx.genex(value, Some(target), None)));
            link.add_flag("SubSystem", if win32 { "Windows" } else { "Console" });
        }
        if let Some(stack) = self.var(&format!("CMAKE_{link_language}_STACK_SIZE")) {
            link.add_flag("StackReserveSize", &stack);
        }
        link.add_flag("GenerateDebugInformation", "false");
        let names = target::names(&ctx, target, config);
        let pdb = format!(
            "{}/{}",
            target::pdb_directory(&ctx, target, config),
            names.pdb
        );
        if !names.import_library.is_empty() {
            link.add_flag(
                "ImportLibrary",
                &format!(
                    "{}/{}",
                    target::directory(&ctx, target, config, ArtifactType::Import),
                    names.import_library
                ),
            );
        }
        link.add_flag("ProgramDataBaseFile", &pdb);
        let (major, minor, _) = target::target_version_fallback(target, "VERSION", "VERSION");
        if major != 0 || minor != 0 {
            link.add_flag("Version", &format!("{major}.{minor}"));
        }
        if is_on_opt(self.prop("VS_WINRT_COMPONENT")) && target.kind != TargetKind::Executable {
            link.add_flag("GenerateWindowsMetadata", "true");
        }

        link.parse(&flag_text);
        link.fix_manifest_uac_flags();
        if let Some(info) = target::module_definition_info(&ctx, target, config)
            && !info.def_file.is_empty()
        {
            link.add_flag("ModuleDefinitionFile", &info.def_file);
        }
        link.append_flag(
            "IgnoreSpecificDefaultLibraries",
            "%(IgnoreSpecificDefaultLibraries)",
        );

        // VS 2015 without all updates has a v140 toolset whose
        // GenerateDebugInformation expects No/Debug instead of false/true.
        if self.writer.state.platform_toolset_needs_debug_enum {
            match link.get_flag("GenerateDebugInformation") {
                Some("false") => link.add_flag("GenerateDebugInformation", "No"),
                Some("true") => link.add_flag("GenerateDebugInformation", "Debug"),
                _ => {}
            }
        }
        // Managed code cannot be linked with /DEBUG:FASTLINK
        if self.managed && link.get_flag("GenerateDebugInformation") == Some("DebugFastLink") {
            link.add_flag("GenerateDebugInformation", "Debug");
        }
        // Suppress MSBuild default settings for which the project specifies
        // no flags.
        for flag in [
            "DataExecutionPrevention",
            "ImageHasSafeExceptionHandlers",
            "LinkErrorReporting",
            "RandomizedBaseAddress",
            "SubSystem",
        ] {
            if !link.has_flag(flag) {
                link.add_flag(flag, "");
            }
        }
        self.link.insert(config.to_owned(), link);
        true
    }

    /// `ComputeLibOptions(config)`.
    fn compute_lib_options(&mut self, config: &str) -> bool {
        let ctx = self.writer.ctx.for_config(config);
        let language = target::linker_language(&ctx, self.target, config);
        let Some(info) =
            crate::generator::link::link_information(&ctx, self.target, config, &language)
        else {
            ctx.system_error(format!(
                "CMake can not compute cmComputeLinkInformation for target: {}",
                self.target.name
            ));
            return false;
        };
        for item in &info.items {
            if item.is_path && is_targets_file(&item.value) {
                let path = windows_slashes(&self.maybe_relative(&item.value));
                self.add_targets_file(path, config);
            }
        }
        true
    }

    /// `AddTargetsFileAndConfigPair`.
    fn add_targets_file(&mut self, file: String, config: &str) {
        let index = self
            .targets_files
            .iter()
            .position(|entry| entry.file.eq_ignore_ascii_case(&file))
            .unwrap_or_else(|| {
                self.targets_files.push(TargetsFile {
                    file,
                    configs: Vec::new(),
                });
                self.targets_files.len() - 1
            });
        let configs = &mut self.targets_files[index].configs;
        if !configs.iter().any(|existing| existing == config) {
            configs.push(config.to_owned());
        }
    }

    /// `WriteClassicMsBuildProjectFile`.
    fn write_project(
        &mut self,
        xml: &mut String,
        references: &[VsTarget<'a>],
        visited: &SourcesVisited,
    ) -> std::io::Result<()> {
        let writer = self.writer;
        let mut e0 = Elem::new(xml, "Project");
        writer.write_project_start(&mut e0, &self.project.name);
        self.write_globals(&mut e0);
        writer.write_default_props(&mut e0);
        self.write_project_configuration_values(&mut e0);
        e0.child("Import")
            .attribute("Project", "$(VCTargetsPath)\\Microsoft.Cpp.props");
        {
            let mut e1 = e0.child("ImportGroup");
            e1.attribute("Label", "ExtensionSettings");
            e1.set_has_elements();
            if self.marmasm_enabled() {
                e1.child("Import").attribute(
                    "Project",
                    "$(VCTargetsPath)\\BuildCustomizations\\marmasm.props",
                );
            }
            if self.masm_enabled() {
                e1.child("Import").attribute(
                    "Project",
                    "$(VCTargetsPath)\\BuildCustomizations\\masm.props",
                );
            }
            if self.nasm_enabled() {
                let props = self.write_nasm_props()?;
                e1.child("Import").attribute("Project", props);
            }
        }
        writer.write_user_props(
            &mut e0,
            self.prop("VS_USER_PROPS").unwrap_or(CXX_USER_PROPS),
        );
        self.write_path_and_incremental_link_options(&mut e0);
        self.write_public_project_content_options(&mut e0);
        self.write_item_definition_groups(&mut e0)?;
        self.write_custom_commands(&mut e0, visited)?;
        self.write_all_sources(&mut e0);
        self.write_dot_net_references(&mut e0);
        {
            let mut e1 = e0.child("ItemGroup");
            for reference in expand_list(self.prop("VS_FRAMEWORK_REFERENCES").unwrap_or(""), false)
            {
                e1.child("FrameworkReference")
                    .attribute("Include", reference);
            }
        }
        self.write_package_references(&mut e0);
        for import in expand_list(self.prop("VS_PROJECT_IMPORT").unwrap_or(""), false) {
            e0.child("Import")
                .attribute("Project", self.source_dir_path(&import));
        }
        self.write_embedded_resource_group(&mut e0);
        self.write_xaml_files_group(&mut e0);
        let winrt = expand_list(self.prop("VS_WINRT_REFERENCES").unwrap_or(""), false);
        if !winrt.is_empty() {
            let mut e1 = e0.child("ItemGroup");
            for reference in winrt {
                let mut e2 = e1.child("Reference");
                e2.attribute("Include", reference);
                e2.element("IsWinMDFile", "true");
            }
        }
        writer.write_references(&mut e0, references);
        if let Some(sdks) = self.prop("VS_SDK_REFERENCES") {
            let mut e1 = e0.child("ItemGroup");
            for sdk in expand_list(sdks, false) {
                e1.child("SDKReference").attribute("Include", sdk);
            }
        }
        e0.child("Import")
            .attribute("Project", "$(VCTargetsPath)\\Microsoft.Cpp.targets");
        {
            let mut e1 = e0.child("ImportGroup");
            e1.attribute("Label", "ExtensionTargets");
            e1.set_has_elements();
            self.write_targets_file_references(&mut e1);
            if self.marmasm_enabled() {
                e1.child("Import").attribute(
                    "Project",
                    "$(VCTargetsPath)\\BuildCustomizations\\marmasm.targets",
                );
            }
            if self.masm_enabled() {
                e1.child("Import").attribute(
                    "Project",
                    "$(VCTargetsPath)\\BuildCustomizations\\masm.targets",
                );
            }
            if self.nasm_enabled() {
                e1.child("Import").attribute(
                    "Project",
                    writer.cmake_file_path("Templates/MSBuild/nasm.targets"),
                );
            }
        }
        if self.have_depfile {
            writer.write_depfile_import(&mut e0);
        }
        Ok(())
    }

    /// A path of a target property, relative to the source directory.
    fn source_dir_path(&self, path: &str) -> String {
        if is_full_path(path) {
            windows_slashes(path)
        } else {
            let source = &self.writer.ctx.interp.makefiles[self.target.makefile].source_dir;
            windows_slashes(&format!("{source}/{path}"))
        }
    }

    /// `ConfigureFile(nasm.props.in)`, which has `@ONLY` references to the
    /// assembler.
    fn write_nasm_props(&self) -> std::io::Result<String> {
        let root = self.writer.ctx.var_safe(0, "CMAKE_ROOT");
        let template = std::fs::read_to_string(format!("{root}/Templates/MSBuild/nasm.props.in"))?;
        let mut text = String::new();
        let mut rest = template.as_str();
        while let Some(start) = rest.find('@') {
            text.push_str(&rest[..start]);
            rest = &rest[start + 1..];
            match rest.find('@') {
                Some(end)
                    if end > 0
                        && rest[..end].bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || b"_/.+-".contains(&byte)
                        }) =>
                {
                    text.push_str(&self.var_safe(&rest[..end]).replace('"', "\\\""));
                    rest = &rest[end + 1..];
                }
                _ => text.push('@'),
            }
        }
        text.push_str(rest);
        let directory = target::support_directory(self.writer.ctx, self.target);
        write_if_different(&format!("{directory}/nasm.props"), text.as_bytes())?;
        Ok(windows_slashes(&format!("{directory}\\nasm.props")))
    }

    /// The `Globals` property group.
    fn write_globals(&self, e0: &mut Elem<'_>) {
        let state = self.writer.state;
        let mut e1 = e0.child("PropertyGroup");
        e1.attribute("Label", "Globals");
        e1.element("ProjectGuid", format!("{{{}}}", self.project.guid));
        if let Some(types) = self.prop("VS_GLOBAL_PROJECT_TYPES") {
            e1.element("ProjectTypes", types);
        }
        e1.element(
            "Keyword",
            self.prop("VS_GLOBAL_KEYWORD").unwrap_or("Win32Proj"),
        );
        if let Some(namespace) = self.prop("VS_GLOBAL_ROOTNAMESPACE") {
            e1.element("RootNamespace", namespace);
        }
        for (key, value) in self.target.props.iter() {
            let Some(global) = key.strip_prefix("VS_GLOBAL_") else {
                continue;
            };
            if !matches!(global, "" | "PROJECT_TYPES" | "ROOTNAMESPACE" | "KEYWORD") {
                e1.element(global, value);
            }
        }

        self.writer.write_platform_settings(&mut e1);
        if let Some(version) = self.prop("VS_WINDOWS_TARGET_PLATFORM_MIN_VERSION") {
            e1.element("WindowsTargetPlatformMinVersion", version);
        }
        if is_on_opt(self.prop("VS_IOT_STARTUP_TASK")) {
            e1.element("ContainsStartupTask", "true");
        }

        if let (Some(name), Some(path), Some(provider)) = (
            self.prop("VS_SCC_PROJECTNAME"),
            self.prop("VS_SCC_LOCALPATH"),
            self.prop("VS_SCC_PROVIDER"),
        ) {
            e1.element("SccProjectName", name);
            e1.element("SccLocalPath", path);
            e1.element("SccProvider", provider);
            if let Some(path) = self.prop("VS_SCC_AUXPATH") {
                e1.element("SccAuxPath", path);
            }
        }
        if is_on_opt(self.prop("VS_WINRT_COMPONENT")) {
            e1.element("WinMDAssembly", "true");
        }
        e1.element("Platform", state.platform_name());
        e1.element(
            "ProjectName",
            self.prop("PROJECT_LABEL").unwrap_or(&self.project.name),
        );
        if let Some(framework) = self.prop("DOTNET_TARGET_FRAMEWORK") {
            let tag = if framework.contains(';') {
                "TargetFrameworks"
            } else {
                "TargetFramework"
            };
            e1.element(tag, framework);
        } else if let Some(version) = self
            .prop("VS_DOTNET_TARGET_FRAMEWORK_VERSION")
            .or_else(|| self.prop("DOTNET_TARGET_FRAMEWORK_VERSION"))
        {
            e1.element("TargetFrameworkVersion", version);
        }
        self.writer.write_globals_end(e1);
    }

    /// `WriteProjectConfigurationValues` and `WriteMSToolConfigurationValues`.
    fn write_project_configuration_values(&self, e0: &mut Elem<'_>) {
        let target = self.target;
        for config in self.writer.configs {
            let mut e1 = e0.child("PropertyGroup");
            e1.attribute("Condition", self.condition(config));
            e1.attribute("Label", "Configuration");
            let kind = match self.prop("VS_CONFIGURATION_TYPE") {
                Some(value) => self.evaluate(value, config),
                None => match target.kind {
                    TargetKind::SharedLibrary | TargetKind::ModuleLibrary => "DynamicLibrary",
                    TargetKind::ObjectLibrary | TargetKind::StaticLibrary => "StaticLibrary",
                    TargetKind::Executable => "Application",
                    _ => "Utility",
                }
                .to_owned(),
            };
            e1.element("ConfigurationType", kind);

            let cl = self.cl.get(config);
            if let Some(mfc) = self.var("CMAKE_MFC_FLAG") {
                let value = match self.evaluate(&mfc, config).as_str() {
                    "1" if compiles(target) => "Static",
                    "2" if compiles(target) => "Dynamic",
                    _ => "false",
                };
                e1.element("UseOfMfc", value);
            }
            let winrt = is_on_opt(self.prop("VS_WINRT_COMPONENT"))
                || is_on_opt(self.prop("VS_WINRT_EXTENSIONS"));
            let character_set = if winrt || cl.is_some_and(|cl| cl.has_define("_UNICODE")) {
                "Unicode"
            } else if cl.is_some_and(|cl| cl.has_define("_SBCS")) {
                "NotSet"
            } else {
                "MultiByte"
            };
            e1.element("CharacterSet", character_set);

            let toolset = self
                .prop("VS_PLATFORM_TOOLSET")
                .unwrap_or_else(|| self.writer.state.platform_toolset());
            if !toolset.is_empty() {
                e1.element("PlatformToolset", toolset);
            }
            let mut use_debug = None;
            if let Some(value) = self.prop("VS_USE_DEBUG_LIBRARIES") {
                // An empty string suppresses generation of the setting.
                let value = self.evaluate(value, config);
                if !value.is_empty() {
                    use_debug = Some(is_on(&value));
                }
            } else if crate::policy::index_of("CMP0162").is_some_and(|index| {
                target::target_policy(self.writer.ctx, target, index) == PolicyStatus::New
            }) {
                use_debug = cl
                    .and_then(|cl| cl.get_flag("RuntimeLibrary"))
                    .map(|library| library.contains("Debug"))
                    .or_else(|| Some(config.eq_ignore_ascii_case("Debug")));
            }
            if let Some(value) = use_debug {
                e1.element("UseDebugLibraries", if value { "true" } else { "false" });
            }

            if winrt {
                e1.element("WindowsAppContainer", "true");
            }
            if self.ipo.contains(config) {
                e1.element("WholeProgramOptimization", "true");
            }
            if self.asan.contains(config) {
                e1.element("EnableAsan", "true");
            }
            if self.fuzzer.contains(config) {
                e1.element("EnableFuzzer", "true");
            }
            if let Some(value) = self.spectre.get(config) {
                e1.element("SpectreMitigation", value);
            }
        }
    }

    fn write_path_and_incremental_link_options(&mut self, e0: &mut Elem<'_>) {
        let target = self.target;
        if target.kind == TargetKind::GlobalTarget {
            return;
        }
        let mut e1 = e0.child("PropertyGroup");
        e1.element("_ProjectFileVersion", "10.0.20506.1");
        for config in self.writer.configs {
            let ctx = self.writer.ctx.for_config(config);
            let cond = self.condition(config);
            if !compiles(target) {
                self.writer.write_utility_directory(&mut e1, config);
            } else {
                if links(target) {
                    let linker = flags::visual_studio_linker_tool(&ctx, target, config);
                    if !linker.is_empty() {
                        e1.platform_config_tag("LinkToolExe", &cond, &windows_slashes(&linker));
                    }
                }
                let intermediate = self.maybe_relative(&format!(
                    "{}/{config}/",
                    target::support_directory(&ctx, target)
                ));
                let (out_dir, full_name) = if target.kind == TargetKind::ObjectLibrary {
                    (intermediate.clone(), format!("{}.lib", target.name))
                } else {
                    (
                        format!(
                            "{}/",
                            target::directory(&ctx, target, config, ArtifactType::Runtime)
                        ),
                        target::full_name(&ctx, target, config, ArtifactType::Runtime),
                    )
                };
                e1.platform_config_tag("OutDir", &cond, &windows_slashes(&out_dir));
                e1.platform_config_tag("IntDir", &cond, &windows_slashes(&intermediate));
                for (variable, tag) in [
                    ("CMAKE_VS_SDK_EXECUTABLE_DIRECTORIES", "ExecutablePath"),
                    ("CMAKE_VS_SDK_INCLUDE_DIRECTORIES", "IncludePath"),
                    ("CMAKE_VS_SDK_REFERENCE_DIRECTORIES", "ReferencePath"),
                    ("CMAKE_VS_SDK_LIBRARY_DIRECTORIES", "LibraryPath"),
                    ("CMAKE_VS_SDK_LIBRARY_WINRT_DIRECTORIES", "LibraryWPath"),
                    ("CMAKE_VS_SDK_SOURCE_DIRECTORIES", "SourcePath"),
                    ("CMAKE_VS_SDK_EXCLUDE_DIRECTORIES", "ExcludePath"),
                ] {
                    if let Some(value) = self.var(variable) {
                        e1.platform_config_tag(tag, &cond, &value);
                    }
                }
                e1.platform_config_tag(
                    "TargetName",
                    &cond,
                    &filename_without_last_extension(&full_name),
                );
                let mut extension = filename_last_extension(&full_name);
                if extension.is_empty() {
                    // An empty TargetExt causes a default extension to be used.
                    extension.push('.');
                }
                e1.platform_config_tag("TargetExt", &cond, &extension);
                self.output_link_incremental(&mut e1, config, &cond);
            }
            if target.kind != TargetKind::InterfaceLibrary {
                for (properties, tag) in [
                    (
                        &[
                            "VS_DEBUGGER_WORKING_DIRECTORY",
                            "DEBUGGER_WORKING_DIRECTORY",
                        ][..],
                        "LocalDebuggerWorkingDirectory",
                    ),
                    (&["VS_DEBUGGER_ENVIRONMENT"], "LocalDebuggerEnvironment"),
                    (&["VS_DEBUGGER_COMMAND"], "LocalDebuggerCommand"),
                    (
                        &["VS_DEBUGGER_COMMAND_ARGUMENTS"],
                        "LocalDebuggerCommandArguments",
                    ),
                ] {
                    if let Some(value) = properties.iter().find_map(|name| self.prop(name)) {
                        e1.platform_config_tag(tag, &cond, &self.evaluate(value, config));
                    }
                }
            }
        }
    }

    fn write_public_project_content_options(&self, e0: &mut Elem<'_>) {
        if self.target.kind != TargetKind::SharedLibrary {
            return;
        }
        let mut e1 = e0.child("PropertyGroup");
        for config in self.writer.configs {
            let ctx = self.writer.ctx.for_config(config);
            if target::have_cxx20_module_sources(self.target)
                && ModuleSupport::new(&ctx, self.target, config).level()
                    == CxxSupportLevel::Supported
            {
                // For DLL projects, we export all BMIs for now
                e1.platform_config_tag("AllProjectBMIsArePublic", &self.condition(config), "true");
            }
        }
    }

    fn output_link_incremental(&mut self, e1: &mut Elem<'_>, config: &str, cond: &str) {
        let ipo = self.ipo.contains(config);
        let Some(link) = self.link.get_mut(config) else {
            return;
        };
        // WholeProgramOptimization replaces LinkIncremental.
        let incremental = if ipo {
            ""
        } else {
            link.get_flag("LinkIncremental").unwrap_or("true")
        };
        e1.platform_config_tag("LinkIncremental", cond, incremental);
        link.remove_flag("LinkIncremental");
        e1.platform_config_tag(
            "GenerateManifest",
            cond,
            link.get_flag("GenerateManifest").unwrap_or("true"),
        );
        link.remove_flag("GenerateManifest");
        for flag in ["LinkDelaySign", "LinkKeyFile"] {
            if let Some(value) = link.get_flag(flag) {
                e1.platform_config_tag(flag, cond, value);
                link.remove_flag(flag);
            }
        }
    }

    fn write_item_definition_groups(&mut self, e0: &mut Elem<'_>) -> std::io::Result<()> {
        for config in self.writer.configs {
            let mut e1 = e0.child("ItemDefinitionGroup");
            e1.attribute("Condition", self.condition(config));
            if compiles(self.target) {
                self.write_cl_options(&mut e1, config);
                self.write_rc_options(&mut e1, config);
                self.write_assembler_options(&mut e1, config);
            }
            self.write_midl_options(&mut e1, config);
            self.write_events(&mut e1, config)?;
            self.write_link_options(&mut e1, config);
            self.write_lib_options(&mut e1, config);
            self.write_manifest_options(&mut e1, config);
        }
        Ok(())
    }

    fn write_cl_options(&mut self, e1: &mut Elem<'_>, config: &str) {
        let ctx = self.writer.ctx.for_config(config);
        let cl = self.cl.get_mut(config).expect("computed ClCompile options");
        let mut e2 = e1.child("ClCompile");
        cl.prepend_inherited_string("AdditionalOptions");
        cl.output_includes(&mut e2, &self.lang_for_cl_compile, None);
        cl.output_flag_map(&mut e2, None);
        cl.output_defines(&mut e2, &self.lang_for_cl_compile, None);

        let clang_toolset = Regex::new("v[0-9]+_clang_.*")
            .expect("a valid regular expression")
            .find(self.writer.state.platform_toolset())
            .is_some();
        let object_file =
            if clang_toolset || is_on_opt(self.target.props.get("VS_NO_COMPILE_BATCHING")) {
                "$(IntDir)%(filename).obj"
            } else {
                "$(IntDir)"
            };
        e2.element("ObjectFileName", object_file);
        // An empty DebugInformationFormat avoids useless PDB files.  Visual
        // Studio puts its tags on separate lines.
        if !cl.using_debug_info() {
            e2.child("DebugInformationFormat").set_has_elements();
        }
        let pdb = target::compile_pdb_path(&ctx, self.target, config);
        if !pdb.is_empty() {
            e2.element("ProgramDataBaseFileName", windows_slashes(&pdb));
        }
        let using = self.additional_using_directories(config);
        if !using.is_empty() {
            e2.element("AdditionalUsingDirectories", using);
        }
        e2.element(
            "ScanSourceForModuleDependencies",
            if self.scan[config] { "true" } else { "false" },
        );
    }

    /// The directories of the imported managed assemblies that a managed
    /// target links.
    fn additional_using_directories(&self, config: &str) -> String {
        let managed = |target: &Target| {
            target.kind != TargetKind::ObjectLibrary
                && target.props.get("COMMON_LANGUAGE_RUNTIME").is_some()
        };
        if !managed(self.target) || !links(self.target) {
            return String::new();
        }
        let ctx = self.writer.ctx.for_config(config);
        let language = target::linker_language(&ctx, self.target, config);
        let mut directories = BTreeSet::new();
        if let Some(info) =
            crate::generator::link::link_information(&ctx, self.target, config, &language)
        {
            for item in &info.items {
                if let Some(linked) = item
                    .target
                    .as_ref()
                    .and_then(|key| ctx.interp.ext.targets.get(key))
                    && linked.imported
                    && linked.kind != TargetKind::InterfaceLibrary
                    && managed(linked)
                {
                    let location =
                        target::imported_full_path(&ctx, linked, config, ArtifactType::Runtime);
                    if !location.is_empty() {
                        directories.insert(filename_path(&windows_slashes(&location)));
                    }
                }
            }
        }
        directories.into_iter().collect::<Vec<_>>().join(";")
    }

    fn write_rc_options(&mut self, e1: &mut Elem<'_>, config: &str) {
        let rc = self.rc.get_mut(config).expect("computed RC options");
        let mut e2 = e1.child("ResourceCompile");
        rc.output_defines(&mut e2, "RC", None);
        rc.output_includes(&mut e2, "RC", None);
        rc.prepend_inherited_string("AdditionalOptions");
        rc.output_flag_map(&mut e2, None);
    }

    fn write_assembler_options(&mut self, e1: &mut Elem<'_>, config: &str) {
        let cl = &self.cl[config];
        for (options, tag, lang) in [
            (self.marmasm.get_mut(config), "MARMASM", "ASM_MARMASM"),
            (self.masm.get_mut(config), "MASM", "ASM_MASM"),
        ] {
            if let Some(options) = options {
                let mut e2 = e1.child(tag);
                // Preprocessor definitions are shared with ClCompile.
                cl.output_defines(&mut e2, lang, None);
                options.output_includes(&mut e2, lang, None);
                options.prepend_inherited_string("AdditionalOptions");
                options.output_flag_map(&mut e2, None);
            }
        }
        if let Some(nasm) = self.nasm.get_mut(config) {
            let mut e2 = e1.child("NASM");
            nasm.output_includes(&mut e2, "ASM_NASM", None);
            nasm.output_flag_map(&mut e2, None);
            nasm.prepend_inherited_string("AdditionalOptions");
            nasm.output_defines(&mut e2, "ASM_NASM", None);
            cl.output_defines(&mut e2, "ASM_NASM", None);
        }
    }

    fn write_midl_options(&self, e1: &mut Elem<'_>, config: &str) {
        if !compiles(self.target) && self.target.kind != TargetKind::Utility {
            return;
        }
        let includes: Vec<String> = self.includes(config, "MIDL").into_iter().collect();
        self.writer.write_midl(e1, &includes);
    }

    /// `WriteEvents` and `WriteEvent`.
    fn write_events(&self, e1: &mut Elem<'_>, config: &str) -> std::io::Result<()> {
        let ctx = self.writer.ctx.for_config(config);
        for (name, kind) in [
            ("PreLinkEvent", CustomCommandKind::PreLink),
            ("PreBuildEvent", CustomCommandKind::PreBuild),
            ("PostBuildEvent", CustomCommandKind::PostBuild),
        ] {
            let commands: Vec<&CustomCommand> = self
                .target
                .custom_commands
                .iter()
                .filter(|command| command.kind == kind)
                .collect();
            let export = (kind == CustomCommandKind::PreLink)
                .then(|| target::module_definition_info(&ctx, self.target, config))
                .flatten()
                .filter(|info| info.def_file_generated);
            if commands.is_empty() && export.is_none() {
                continue;
            }
            let mut comments = Vec::new();
            let mut scripts = Vec::new();
            let mut utf8 = false;
            for command in commands {
                let spec = custom::spec_from_command(&ctx, command);
                let evaluated = custom::evaluate_spec_cfg(&ctx, &spec, config, config);
                if evaluated
                    .command_lines
                    .iter()
                    .all(|line| line.first().is_none_or(String::is_empty))
                {
                    continue;
                }
                comments.push(evaluated.description(&ctx, command.makefile, ""));
                scripts.push(self.writer.construct_script(&evaluated, command.makefile));
                utf8 |= command.std_pipes_utf8;
            }
            if let Some(info) = export {
                comments.push("Auto build dll exports".to_owned());
                scripts.push(self.symbol_export_script(config, &info)?);
                utf8 = true;
            }
            let mut e2 = e1.child(name);
            if utf8 {
                self.writer.write_utf8_encoding(&mut e2);
            }
            e2.element("Message", escape_comment(&comments.join("\n")));
            e2.element("Command", scripts.join("\n"));
        }
        Ok(())
    }

    /// `cmGlobalVisualStudioGenerator::AddSymbolExportCommand`.
    fn symbol_export_script(
        &self,
        config: &str,
        info: &target::ModuleDefinitionInfo,
    ) -> std::io::Result<String> {
        let ctx = self.writer.ctx.for_config(config);
        let object_dir = target::object_directory(&ctx, self.target, config);
        // Upstream joins the directory, which ends in a slash, with another.
        let objects_file = format!("{object_dir}/objects.txt");
        let mut list = String::new();
        if info.windows_export_all_symbols {
            let sources = target::sources(&ctx, self.target, config);
            let compiled = sources
                .iter()
                .filter(|source| source.kind == SourceKind::ObjectSource)
                .map(|source| format!("{object_dir}{}", source.object_name));
            let external = sources
                .iter()
                .filter(|source| source.kind == SourceKind::ExternalObject)
                .map(|source| source.path.clone());
            for object in compiled.chain(external) {
                let object = object.replace("$(Configuration)", config);
                if object.ends_with(".obj") {
                    list.push_str(&object);
                    list.push('\n');
                }
            }
        }
        for source in &info.sources {
            list.push_str(source);
            list.push('\n');
        }
        write_if_different(&objects_file, list.as_bytes())?;
        let command = shell_command_line(&[
            windows_slashes(&ctx.interp.cmake_command),
            "-E".to_owned(),
            "__create_def".to_owned(),
            info.def_file.clone(),
            objects_file,
        ]);
        let makefile = self.target.makefile;
        let path = self.writer.run_path(makefile);
        Ok(batch_script(&in_directory(
            &ctx.interp.makefiles[makefile].binary_dir,
            &format!("{path}{command}"),
        )))
    }

    fn write_link_options(&mut self, e1: &mut Elem<'_>, config: &str) {
        if !links(self.target) {
            return;
        }
        let link = self.link.get_mut(config).expect("computed Link options");
        {
            let mut e2 = e1.child("Link");
            link.prepend_inherited_string("AdditionalOptions");
            link.output_flag_map(&mut e2, None);
        }
        if !self.links_external_project {
            e1.child("ProjectReference")
                .element("LinkLibraryDependencies", "false");
        }
    }

    fn write_lib_options(&self, e1: &mut Elem<'_>, config: &str) {
        if !matches!(
            self.target.kind,
            TargetKind::StaticLibrary | TargetKind::ObjectLibrary
        ) {
            return;
        }
        let ctx = self.writer.ctx.for_config(config);
        let language = target::linker_language(&ctx, self.target, config);
        let text = flags::xcode_link_options(&ctx, self.target, config, &language);
        if text.is_empty() {
            return;
        }
        let mut e2 = e1.child("Lib");
        let mut lib = Options::new(Tool::Linker, self.table("LIB"));
        lib.parse(&text);
        lib.prepend_inherited_string("AdditionalOptions");
        lib.output_flag_map(&mut e2, None);
    }

    fn write_manifest_options(&self, e1: &mut Elem<'_>, config: &str) {
        if !links(self.target) {
            return;
        }
        let ctx = self.writer.ctx.for_config(config);
        let manifests: String = target::sources(&ctx, self.target, config)
            .iter()
            .filter(|source| source.kind == SourceKind::Manifest)
            .map(|source| format!("{};", windows_slashes(&source.path)))
            .collect();
        let dpi_aware = self.prop("VS_DPI_AWARE");
        if manifests.is_empty() && dpi_aware.is_none() {
            return;
        }
        let mut e2 = e1.child("Manifest");
        if !manifests.is_empty() {
            e2.element("AdditionalManifestFiles", manifests);
        }
        match dpi_aware {
            Some("PerMonitor") => e2.element("EnableDpiAwareness", "PerMonitorHighDPIAware"),
            Some(value) if is_on(value) => e2.element("EnableDpiAwareness", "true"),
            Some(value) if is_off(value) => e2.element("EnableDpiAwareness", "false"),
            Some(value) => ctx.system_error(format!("Bad parameter for VS_DPI_AWARE: {value}")),
            None => {}
        }
    }

    /// `WriteCustomCommands`.
    fn write_custom_commands(
        &mut self,
        e0: &mut Elem<'_>,
        visited: &SourcesVisited,
    ) -> std::io::Result<()> {
        let key = self.writer.ctx.target_key(self.target);
        // Rules that a dependency in the same directory runs are not
        // repeated.
        let mut mine = visited.borrow_mut().remove(&key).unwrap_or_default();
        let paths: Vec<String> = self
            .sources
            .iter()
            .map(|source| source.info.path.clone())
            .filter(|path| !self.is_build_rule_source(path))
            .collect();
        let result = paths
            .iter()
            .try_for_each(|path| self.write_custom_command(e0, &key, path, &mut mine));
        visited.borrow_mut().insert(key, mine);
        result?;

        // Add CMakeLists.txt file with rule to re-run CMake.
        let makefile = self.target.makefile;
        if self.writer.regenerates(makefile) {
            self.have_depfile |= self.writer.write_build_rule(e0, makefile)?;
            self.tools
                .entry("CustomBuild".to_owned())
                .or_default()
                .push(self.writer.list_file(makefile));
        }
        Ok(())
    }

    /// Whether `path` is the source `CreateVCProjBuildRule` returns.
    fn is_build_rule_source(&self, path: &str) -> bool {
        path == self.writer.list_file(self.target.makefile)
            && self.writer.regenerates(self.target.makefile)
    }

    fn write_custom_command(
        &mut self,
        e0: &mut Elem<'_>,
        key: &str,
        path: &str,
        visited: &mut HashSet<String>,
    ) -> std::io::Result<()> {
        if !visited.insert(path.to_owned()) {
            return Ok(());
        }
        let interp = self.writer.ctx.interp;
        if let Some(depends) = interp
            .ext
            .source_dependencies
            .get(key)
            .and_then(|sources| sources.get(path))
        {
            for depend in depends {
                self.write_custom_command(e0, key, depend, visited)?;
            }
        }
        if let Some((source, command)) = self.known_source(path).and_then(|source| {
            source
                .custom_command
                .as_ref()
                .map(|command| (source, command))
        }) {
            self.write_custom_rule(e0, source, command)?;
        }
        Ok(())
    }

    fn write_custom_rule(
        &mut self,
        e0: &mut Elem<'_>,
        source: &SourceFile,
        command: &CustomCommand,
    ) -> std::io::Result<()> {
        self.have_depfile |= self.writer.write_custom_rule(e0, source, command)?;
        self.tools
            .entry("CustomBuild".to_owned())
            .or_default()
            .push(source.location.path());
        Ok(())
    }

    /// `WriteSource`.
    fn write_source(&mut self, e2: &mut Elem<'_>, path: &str) {
        e2.attribute("Include", windows_slashes(path));
        self.tools
            .entry(e2.tag().to_owned())
            .or_default()
            .push(path.to_owned());
    }

    /// `ParseSettingsProperty`.
    fn parse_settings(&self, value: &str, settings: &mut Settings) {
        if value.is_empty() {
            return;
        }
        for config in self.writer.configs {
            for setting in expand_list(&self.evaluate(value, config), false) {
                if let Some((name, value)) = setting.split_once('=')
                    && !value.is_empty()
                {
                    set_setting(settings, config, name, value.to_owned());
                }
            }
        }
    }

    /// `FinishWritingSource`.
    fn finish_writing_source(&self, e2: &mut Elem<'_>, settings: &Settings) {
        let mut written = BTreeSet::new();
        for (config, values) in settings {
            for (name, value) in values {
                if written.contains(name) {
                    continue;
                }
                if same_in_all_configs(settings, name) {
                    e2.element(name, value);
                    written.insert(name);
                } else {
                    e2.platform_config_tag(name, &self.condition(config), value);
                }
            }
        }
    }

    /// `ExpectedXamlHeaders`, `ExpectedXamlSources` and
    /// `ExpectedResxHeaders`: whether Visual Studio generates `path` from a
    /// source with `extension` of this target.
    fn generated_from(
        &self,
        path: &str,
        generated: impl Fn(&str) -> String,
        extension: &str,
    ) -> bool {
        self.sources.iter().any(|source| {
            source.info.kind == SourceKind::Resource
                && filename_last_extension(&source.info.path).eq_ignore_ascii_case(extension)
                && generated(&source.info.path) == path
        })
    }

    fn write_header_source(&mut self, e1: &mut Elem<'_>, path: &str, settings: &Settings) {
        let mut e2 = e1.child("ClInclude");
        self.write_source(&mut e2, path);
        let stem = |path: &str| {
            path.rsplit_once('.')
                .map_or(path, |(stem, _)| stem)
                .to_owned()
        };
        if self.generated_from(path, |source| format!("{}.h", stem(source)), ".resx") {
            e2.element("FileType", "CppForm");
        } else if self.generated_from(path, |source| format!("{source}.h"), ".xaml") {
            e2.element("DependentUpon", stem(path));
        }
        self.finish_writing_source(&mut e2, settings);
    }

    /// `WriteExtraSource`.
    fn write_extra_source(&mut self, e1: &mut Elem<'_>, path: &str, mut settings: Settings) {
        let mut has_settings = false;
        let mut tool = "None".to_owned();
        let mut sub_type = "";
        let mut copy_to_out_dir = String::new();
        let mut include_in_vsix = "";
        let extension = filename_last_extension(path)
            .trim_start_matches('.')
            .to_ascii_lowercase();
        match extension.as_str() {
            "hlsl" => {
                tool = "FXCompile".to_owned();
                for (property, name) in [
                    ("VS_SHADER_TYPE", "ShaderType"),
                    ("VS_SHADER_ENTRYPOINT", "EntryPointName"),
                    ("VS_SHADER_MODEL", "ShaderModel"),
                    ("VS_SHADER_OUTPUT_HEADER_FILE", "HeaderFileOutput"),
                    ("VS_SHADER_VARIABLE_NAME", "VariableName"),
                    ("VS_SHADER_FLAGS", "AdditionalOptions"),
                    ("VS_SHADER_ENABLE_DEBUG", "EnableDebuggingInformation"),
                    ("VS_SHADER_DISABLE_OPTIMIZATIONS", "DisableOptimizations"),
                    ("VS_SHADER_OBJECT_FILE_NAME", "ObjectFileOutput"),
                ] {
                    let Some(value) = self.source_prop(path, property) else {
                        continue;
                    };
                    for config in self.writer.configs {
                        let value = match property {
                            "VS_SHADER_FLAGS" => self.evaluate(&value, config),
                            "VS_SHADER_ENABLE_DEBUG" | "VS_SHADER_DISABLE_OPTIMIZATIONS" => {
                                match self.evaluate(&value, config).as_str() {
                                    "" => String::new(),
                                    value if is_on(value) => "true".to_owned(),
                                    _ => "false".to_owned(),
                                }
                            }
                            _ => {
                                set_setting(&mut settings, config, name, value.clone());
                                continue;
                            }
                        };
                        if !value.is_empty() {
                            set_setting(&mut settings, config, name, value);
                        }
                    }
                }
            }
            "jpg" | "png" => tool = "Image".to_owned(),
            "resw" => tool = "PRIResource".to_owned(),
            "xml" => tool = "XML".to_owned(),
            "natvis" => tool = "Natvis".to_owned(),
            "vsixmanifest" => sub_type = "Designer",
            _ => {}
        }
        if let Some(value) = self.source_prop(path, "VS_COPY_TO_OUT_DIR") {
            tool = "Content".to_owned();
            copy_to_out_dir = value;
            has_settings = true;
        }
        if self.source_prop_is_on(path, "VS_INCLUDE_IN_VSIX") {
            include_in_vsix = "True";
            tool = "Content".to_owned();
            has_settings = true;
        }
        if let Some(value) = self
            .source_prop(path, "VS_TOOL_OVERRIDE")
            .filter(|value| !value.is_empty())
        {
            tool = value;
        }

        if !self.parsed_tool_settings.contains_key(&tool) {
            let mut parsed = Settings::new();
            if let Some(value) = self.prop(&format!("VS_SOURCE_SETTINGS_{tool}")) {
                self.parse_settings(value, &mut parsed);
            }
            self.parsed_tool_settings.insert(tool.clone(), parsed);
        }
        for (config, values) in &self.parsed_tool_settings[&tool] {
            for (name, value) in values {
                set_setting(&mut settings, config, name, value.clone());
            }
        }
        // The settings have an entry for each configuration.
        has_settings |= !settings.is_empty();

        let mut e2 = e1.child(&tool);
        self.write_source(&mut e2, path);
        if has_settings {
            e2.set_has_elements();
            self.finish_writing_source(&mut e2, &settings);
            for (name, value) in [
                ("SubType", sub_type),
                ("CopyToOutputDirectory", copy_to_out_dir.as_str()),
                ("IncludeInVSIX", include_in_vsix),
            ] {
                if !value.is_empty() {
                    e2.element(name, value);
                }
            }
        }
    }

    /// `WriteAllSources`.
    fn write_all_sources(&mut self, e0: &mut Elem<'_>) {
        let state = self.writer.state;
        let configs = self.writer.configs;
        let have_unity = is_on_opt(self.prop("UNITY_BUILD"));
        if have_unity && state.supports_unity_builds {
            e0.child("PropertyGroup")
                .element("EnableUnitySupport", "true");
        }
        let toolset = state.platform_toolset().replace('v', "");
        let native_unity = have_unity
            && state.supports_unity_builds
            && (toolset.is_empty()
                || crate::util::version_compare(
                    crate::util::CompareOp::GreaterEqual,
                    &toolset,
                    "141",
                ));
        let module_files = {
            let ctx = self.writer.ctx.for_config(&configs[0]);
            ModuleSupport::new(&ctx, self.target, &configs[0])
                .files()
                .to_vec()
        };

        let mut e1 = e0.child("ItemGroup");
        e1.set_has_elements();
        let sources = std::mem::take(&mut self.sources);
        self.sources = Vec::new();
        let expected: Vec<AllConfigSource> = sources
            .iter()
            .filter(|source| source.info.kind == SourceKind::Resource)
            .map(|source| AllConfigSource {
                info: source.info.clone(),
                configs: Vec::new(),
            })
            .collect();
        self.sources = expected;
        for source in &sources {
            let info = &source.info;
            let path = info.path.as_str();
            if self.is_build_rule_source(path) {
                // Skip explicit reference to CMakeLists.txt source.
                continue;
            }
            let mut settings: Settings = configs
                .iter()
                .map(|config| (config.clone(), Vec::new()))
                .collect();
            if let Some(value) = self.source_prop(path, "VS_SETTINGS") {
                self.parse_settings(&value, &mut settings);
            }
            let extension = filename_last_extension(path).to_ascii_lowercase();
            let mut tool = None;
            if self
                .source_prop(path, "VS_TOOL_OVERRIDE")
                .is_some_and(|value| !value.is_empty())
            {
                // The file will be built in a user-defined way.
                self.write_extra_source(&mut e1, path, settings.clone());
            } else {
                match info.kind {
                    SourceKind::CustomCommandOutput | SourceKind::Manifest => {}
                    SourceKind::ExternalObject => tool = Some("Object"),
                    SourceKind::Extra => {
                        self.write_extra_source(&mut e1, path, settings.clone());
                    }
                    SourceKind::Header => self.write_header_source(&mut e1, path, &settings),
                    SourceKind::ModuleDefinition => tool = Some("None"),
                    SourceKind::Resource => match extension.as_str() {
                        ".idl" => tool = Some("Midl"),
                        ".appxmanifest" => tool = Some("AppxManifest"),
                        ".pfx" => tool = Some("None"),
                        ".resx" => self.resx.push(path.to_owned()),
                        ".xaml" => self.xaml.push(path.to_owned()),
                        _ => self.write_extra_source(&mut e1, path, settings.clone()),
                    },
                    SourceKind::CxxModuleSource
                    | SourceKind::UnityBatched
                    | SourceKind::ObjectSource => {
                        tool = Some(match info.language.as_str() {
                            "C" | "CXX" => "ClCompile",
                            "ASM_MARMASM" if self.marmasm_enabled() => "MARMASM",
                            "ASM_MASM" if self.masm_enabled() => "MASM",
                            "ASM_NASM" if self.nasm_enabled() => "NASM",
                            "RC" => "ResourceCompile",
                            _ => "None",
                        });
                    }
                }
            }

            let in_module_set = module_files.iter().any(|file| file == path);
            let not_scheduled = || {
                let ctx = self.writer.ctx;
                ctx.error(
                    ctx.dir_backtrace(self.target.makefile),
                    format!(
                        "Target \"{}\" has source file\n  {path}\nin a \"FILE_SET TYPE CXX_MODULES\" but it is not scheduled for compilation.",
                        self.target.name
                    ),
                );
            };
            let Some(tool) = tool else {
                if in_module_set {
                    not_scheduled();
                }
                continue;
            };
            let mut exclude: Vec<usize> = (0..configs.len())
                .filter(|index| !source.configs.contains(index))
                .collect();
            let mut e2 = e1.child(tool);
            self.write_source(&mut e2, path);
            if have_unity
                && tool == "ClCompile"
                && let Some(unity) = self.source_prop(path, "UNITY_SOURCE_FILE")
            {
                let skip = self.source_prop_is_on(path, "SKIP_UNITY_BUILD_INCLUSION");
                if native_unity {
                    e2.attribute("IncludeInUnityFile", if skip { "false" } else { "true" })
                        .attribute("CustomUnityFile", "true")
                        .attribute("UnityFilesDirectory", filename_path(&unity));
                } else if !skip {
                    // Exclude the files that are part of unity sources.
                    exclude = (0..configs.len()).collect();
                }
            }
            if matches!(
                info.kind,
                SourceKind::ObjectSource | SourceKind::UnityBatched
            ) {
                self.output_source_specific_flags(&mut e2, info, in_module_set);
            } else if in_module_set {
                not_scheduled();
            }
            if self.source_prop_is_on(path, "SKIP_PRECOMPILE_HEADERS") {
                e2.element("PrecompiledHeader", "NotUsing");
            }
            for index in exclude {
                e2.platform_config_tag(
                    "ExcludedFromBuild",
                    &self.condition(&configs[index]),
                    "true",
                );
            }
            self.finish_writing_source(&mut e2, &settings);
        }
        drop(e1);
        self.sources = sources;
    }

    /// `OutputSourceSpecificFlags`.
    fn output_source_specific_flags(
        &self,
        e2: &mut Elem<'_>,
        source: &SourceInfo,
        in_module_set: bool,
    ) {
        let target = self.target;
        let path = source.path.as_str();
        let lang = source.language.as_str();
        // `HasExplicitObjectName`: several sources have this base name.
        let object_name = if source.object_name.contains('/')
            || !source.object_name.is_empty()
                && source.object_name != target::short_object_name(self.writer.ctx, path, lang)
        {
            source.object_name.as_str()
        } else {
            ""
        };
        let property = |name: &str| self.source_prop(path, name).unwrap_or_default();
        let flag_text = property("COMPILE_FLAGS");
        let option_text = property("COMPILE_OPTIONS");
        let define_text = property("COMPILE_DEFINITIONS");
        let include_text = property("INCLUDE_DIRECTORIES");

        // Force language if the file extension does not match.  MSVC treats
        // the upper-case '.C' extension as C and not C++.
        let extension = filename_last_extension(path);
        let extension = extension.trim_start_matches('.');
        let extension_lang = if extension == "C" {
            "C"
        } else {
            self.writer
                .ctx
                .interp
                .langs
                .extension_to_language
                .get(extension)
                .map_or("", String::as_str)
        };
        let compile_as = match lang {
            "CXX" if lang != extension_lang => Some("CompileAsCpp"),
            "C" if lang != extension_lang => Some("CompileAsC"),
            _ => None,
        };
        let no_winrt = self.compile_as_winrt && lang == "C";
        if !object_name.is_empty() {
            e2.element("ObjectFileName", format!("$(IntDir)/{object_name}"));
        }
        if lang == "ASM_NASM"
            && let Some(depends) = self.source_prop(path, "OBJECT_DEPENDS")
        {
            let depends = windows_paths(expand_list(&depends, false));
            e2.element("AdditionalDependencies", depends.join(";"));
        }

        let is_module = in_module_set && lang == "CXX";
        for config in self.writer.configs {
            let ctx = self.writer.ctx.for_config(config);
            let upper = config.to_ascii_uppercase();
            let mut config_defines = define_text.clone();
            if let Some(value) = self.source_prop(path, &format!("COMPILE_DEFINITIONS_{upper}")) {
                if !config_defines.is_empty() {
                    config_defines.push(';');
                }
                config_defines.push_str(&value);
            }
            let scan = lang == "CXX"
                && ModuleSupport::new(&ctx, target, config).need_dyndep_for_source(source);
            let mut compile_as = compile_as;
            if is_module {
                compile_as = Some(if scan && self.writer.scan_dependencies_supported() {
                    // 'cl /scanDependencies' distinguishes module interface
                    // units and internal partitions.
                    "CompileAsCpp"
                } else {
                    "CompileAsCppModule"
                });
            } else if in_module_set {
                ctx.error(
                    ctx.dir_backtrace(target.makefile),
                    format!(
                        "Target \"{}\" contains the source\n  {path}\nin a file set of type \"CXX_MODULES\" but the source is not classified as a \"CXX\" source.",
                        target.name
                    ),
                );
            }

            let link_language = target::linker_language(&ctx, target, config);
            let pch_source = pch::pch_source(&ctx, target, config, lang, "");
            let skip_pch =
                pch_source.is_empty() || self.source_prop_is_on(path, "SKIP_PRECOMPILE_HEADERS");
            let make_pch = path == pch_source;
            let use_shared_pch = !skip_pch && lang == link_language;
            let use_different_lang_pch = !skip_pch && lang != link_language;
            let use_no_pch = skip_pch
                && lang != link_language
                && !pch::pch_header(&ctx, target, config, &link_language, "").is_empty();
            let needs_pch = make_pch || use_shared_pch || use_different_lang_pch || use_no_pch;
            let scan_differs = scan != self.scan[config];
            if flag_text.is_empty()
                && option_text.is_empty()
                && config_defines.is_empty()
                && include_text.is_empty()
                && compile_as.is_none()
                && !no_winrt
                && !needs_pch
                && !scan_differs
            {
                continue;
            }

            let table = match lang {
                "C" | "CXX" => self.table("CL"),
                "ASM_MARMASM" if self.marmasm_enabled() => self.table("MARMASM"),
                "ASM_MASM" if self.masm_enabled() => self.table("MASM"),
                "ASM_NASM" if self.nasm_enabled() => self.table("NASM"),
                "RC" => self.table("RC"),
                _ => Rc::default(),
            };
            // These are not for the build system, so they name the objects of a
            // configuration without a placeholder.
            let key = ctx.target_key(target);
            let evaluate = |text: &str| {
                ctx.genex_full(text, target.makefile, Some(&key), Some(lang), false, &[])
            };
            let mut options = Options::new(Tool::Compiler, table);
            if let Some(compile_as) = compile_as {
                options.add_flag("CompileAs", compile_as);
            }
            if scan_differs {
                options.add_flag(
                    "ScanSourceForModuleDependencies",
                    if scan { "true" } else { "false" },
                );
            }
            if no_winrt {
                options.add_flag("CompileAsWinRT", "false");
            }
            options.parse(&evaluate(&flag_text));
            if needs_pch {
                let header = || pch::pch_header(&ctx, target, config, lang, "");
                if make_pch {
                    options.add_flag("PrecompiledHeader", "Create");
                } else if use_no_pch {
                    options.add_flag("PrecompiledHeader", "NotUsing");
                } else if use_different_lang_pch && !use_shared_pch {
                    options.add_flag("PrecompiledHeader", "Use");
                }
                if make_pch || use_different_lang_pch && !use_no_pch {
                    options.add_flag("PrecompiledHeaderFile", &header());
                    let file = pch::pch_file(&ctx, target, config, lang, "");
                    options.add_flag("PrecompiledHeaderOutputFile", &file);
                }
                if make_pch || !use_no_pch {
                    options.add_flag("ForcedIncludeFiles", &header());
                }
            }
            if !option_text.is_empty() {
                let mut expanded = String::new();
                for option in expand_list(&evaluate(&option_text), false) {
                    flags::append(&mut expanded, &flags::shell_flag(&option));
                }
                options.parse(&expanded);
            }
            for flag in ["DisableSpecificWarnings", "ForcedIncludeFiles"] {
                if options.has_flag(flag) {
                    options.append_flag(flag, &format!("%({flag})"));
                }
            }
            options.add_defines(expand_list(&evaluate(&config_defines), false));
            options.add_includes(self.source_includes(&ctx, path, &evaluate(&include_text)));
            let cond = self.condition(config);
            options.prepend_inherited_string("AdditionalOptions");
            options.output_includes(e2, lang, Some(&cond));
            options.output_flag_map(e2, Some(&cond));
            options.output_defines(e2, lang, Some(&cond));
        }

        if is_module && !object_name.is_empty() {
            let base = object_name.strip_suffix(".obj").unwrap_or(object_name);
            e2.element("ModuleOutputFile", format!("$(IntDir)/{base}.ifc"));
            e2.element(
                "ModuleDependenciesFile",
                format!("$(IntDir)/{base}.module.json"),
            );
        }
        if self.generated_from(path, |source| format!("{source}.cpp"), ".xaml") {
            e2.element(
                "DependentUpon",
                path.rsplit_once('.').map_or(path, |(stem, _)| stem),
            );
        }
    }

    /// `cmLocalGenerator::AppendIncludeDirectories` for one source.
    fn source_includes(
        &self,
        ctx: &crate::generator::ctx::GenCtx<'_>,
        path: &str,
        list: &str,
    ) -> Vec<String> {
        let mut includes: Vec<String> = Vec::new();
        for include in expand_list(list, false) {
            if !include.starts_with("$<") && !is_full_path(&include) {
                ctx.error(
                    ctx.dir_backtrace(self.target.makefile),
                    format!(
                        "Found relative path while evaluating include directories of \"{}\":\n  \"{include}\"\n",
                        crate::util::filename_name(path)
                    ),
                );
                break;
            }
            let include = if is_off(&include) {
                include
            } else {
                convert_to_unix_slashes(&include)
            };
            if !includes.contains(&include) {
                includes.push(include);
            }
        }
        includes
    }

    /// `WriteDotNetReferences`.
    fn write_dot_net_references(&self, e0: &mut Elem<'_>) {
        let mut hints: Vec<(String, String)> = Vec::new();
        for (key, value) in self.target.props.iter() {
            if let Some(name) = key.strip_prefix("VS_DOTNET_REFERENCE_") {
                hints.push((name.to_owned(), self.source_dir_path(value)));
            }
        }
        let references = expand_list(self.prop("VS_DOTNET_REFERENCES").unwrap_or(""), false);
        if references.is_empty() && hints.is_empty() {
            return;
        }
        let mut e1 = e0.child("ItemGroup");
        for reference in references {
            if std::path::Path::new(&reference).is_file() {
                hints.push((
                    filename_without_last_extension(&reference),
                    windows_slashes(&reference),
                ));
            } else {
                self.write_dot_net_reference(&mut e1, &reference, "");
            }
        }
        for (name, path) in &hints {
            self.write_dot_net_reference(&mut e1, name, path);
        }
    }

    fn write_dot_net_reference(&self, e1: &mut Elem<'_>, reference: &str, hint: &str) {
        let mut e2 = e1.child("Reference");
        e2.attribute("Include", reference);
        e2.element("CopyLocalSatelliteAssemblies", "true");
        e2.element("ReferenceOutputAssembly", "true");
        if !hint.is_empty() {
            let private = !self
                .prop("VS_DOTNET_REFERENCES_COPY_LOCAL")
                .is_some_and(is_off);
            e2.element("Private", if private { "True" } else { "False" });
            e2.element("HintPath", hint);
        }
        let prefix = format!("VS_DOTNET_REFERENCEPROP_{reference}_TAG_");
        let tags: BTreeMap<&str, &String> = self
            .target
            .props
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .filter_map(|(key, value)| Some((key.strip_prefix(&prefix)?, value)))
            .collect();
        for (tag, value) in tags {
            e2.element(tag, value);
        }
    }

    /// `WritePackageReferences`.
    fn write_package_references(&self, e0: &mut Elem<'_>) {
        let packages = expand_list(self.prop("VS_PACKAGE_REFERENCES").unwrap_or(""), false);
        if packages.is_empty() {
            return;
        }
        let mut e1 = e0.child("ItemGroup");
        for package in packages {
            if let Some((name, version)) = package.rsplit_once('_') {
                e1.child("PackageReference")
                    .attribute("Include", name)
                    .attribute("Version", version);
            }
        }
    }

    /// `WriteEmbeddedResourceGroup`.
    fn write_embedded_resource_group(&self, e0: &mut Elem<'_>) {
        if self.resx.is_empty() {
            return;
        }
        let namespace = if self.prop("VS_GLOBAL_ROOTNAMESPACE").is_some()
            || self.prop("VS_GLOBAL_RootNamespace").is_some()
        {
            "$(RootNamespace)."
        } else {
            ""
        };
        let mut e1 = e0.child("ItemGroup");
        for path in &self.resx {
            let path = windows_slashes(path);
            let mut e2 = e1.child("EmbeddedResource");
            e2.attribute("Include", &path);
            let stem = path
                .rsplit_once('.')
                .map_or(path.as_str(), |(stem, _)| stem);
            e2.element("DependentUpon", format!("{stem}.h"));
            for config in self.writer.configs {
                e2.platform_config_tag(
                    "LogicalName",
                    &self.condition(config),
                    &format!("{namespace}%(Filename).resources"),
                );
            }
        }
    }

    /// `WriteXamlFilesGroup`.
    fn write_xaml_files_group(&mut self, e0: &mut Elem<'_>) {
        if self.xaml.is_empty() {
            return;
        }
        let mut e1 = e0.child("ItemGroup");
        for path in self.xaml.clone() {
            let kind = self
                .source_prop(&path, "VS_XAML_TYPE")
                .unwrap_or_else(|| "Page".to_owned());
            let mut e2 = e1.child(&kind);
            self.write_source(&mut e2, &path);
            e2.element("SubType", "Designer");
        }
    }

    /// `WriteTargetsFileReferences`.
    fn write_targets_file_references(&self, e1: &mut Elem<'_>) {
        for entry in &self.targets_files {
            let configs = entry
                .configs
                .iter()
                .map(|config| format!("'$(Configuration)'=='{config}'"))
                .collect::<Vec<_>>()
                .join(" Or ");
            let mut condition = format!("Exists('{}')", entry.file);
            if !configs.is_empty() {
                condition.push_str(&format!(" And ({configs})"));
            }
            e1.child("Import")
                .attribute("Project", &entry.file)
                .attribute("Condition", condition);
        }
    }

    /// `WriteGroups`: the `.vcxproj.filters` file.
    fn write_groups(&self) -> std::io::Result<()> {
        let writer = self.writer;
        let makefile = self.target.makefile;
        let groups = source_groups(writer.ctx, makefile);
        let object_libraries: BTreeSet<&str> = self
            .sources
            .iter()
            .filter(|source| source.info.object_library.is_some())
            .map(|source| source.info.path.as_str())
            .collect();
        let filter_of = |path: &str| {
            if object_libraries.contains(path) {
                "Object Libraries".to_owned()
            } else {
                find_source_group(&groups, path).full_name.clone()
            }
        };
        let list_file = writer
            .regenerates(makefile)
            .then(|| writer.list_file(makefile));
        let mut used = BTreeSet::new();
        for path in self
            .sources
            .iter()
            .map(|source| &source.info.path)
            .chain(&list_file)
        {
            add_filter_with_parents(&mut used, &filter_of(path));
        }

        let mut xml = String::from(XML_START);
        {
            let mut e0 = Elem::new(&mut xml, "Project");
            e0.attribute("ToolsVersion", writer.state.ide_version())
                .attribute("xmlns", MSBUILD_NAMESPACE);
            for (tool, paths) in &self.tools {
                let mut e1 = e0.child("ItemGroup");
                e1.set_has_elements();
                for path in paths {
                    let mut e2 = e1.child(tool);
                    e2.attribute("Include", windows_slashes(path));
                    let filter = filter_of(path);
                    if !filter.is_empty() {
                        e2.element("Filter", filter);
                    }
                }
            }
            if !self.resx.is_empty() {
                let mut e1 = e0.child("ItemGroup");
                for path in &self.resx {
                    let mut e2 = e1.child("EmbeddedResource");
                    e2.attribute("Include", windows_slashes(path));
                    e2.element("Filter", "Resource Files");
                }
            }
            {
                let mut e1 = e0.child("ItemGroup");
                e1.set_has_elements();
                for filter in &used {
                    let mut e2 = e1.child("Filter");
                    e2.attribute("Include", filter);
                    e2.element("UniqueIdentifier", writer.filter_guid(filter));
                }
                if !self.resx.is_empty() {
                    let mut e2 = e1.child("Filter");
                    e2.attribute("Include", "Resource Files");
                    e2.element("UniqueIdentifier", writer.filter_guid("Resource Files"));
                    e2.element(
                        "Extensions",
                        "rc;ico;cur;bmp;dlg;rc2;rct;bin;rgs;gif;jpg;jpeg;jpe;resx;tiff;tif;png;wav;mfcribbon-ms",
                    );
                }
            }
            if let Some(props) = self
                .prop("VS_FILTER_PROPS")
                .filter(|props| !props.is_empty())
            {
                let props = windows_slashes(props);
                e0.child("Import")
                    .attribute("Project", &props)
                    .attribute("Condition", format!("exists('{props}')"))
                    .attribute("Label", "LocalAppDataPlatform");
            }
        }
        xml.push('\n');
        write_if_different(
            &format!("{}.filters", self.project.project_path()),
            xml.as_bytes(),
        )
    }
}

impl<'a> ProjectWriter<'a> {
    fn language_enabled(&self, language: &str) -> bool {
        self.ctx
            .interp
            .langs
            .enabled
            .iter()
            .any(|name| name == language)
    }

    /// `IsScanDependenciesSupported`.
    fn scan_dependencies_supported(&self) -> bool {
        self.state.version > 17
            || self.state.version == 17
                && !self.state.instance_version.is_empty()
                && crate::util::version_compare(
                    crate::util::CompareOp::GreaterEqual,
                    &self.state.instance_version,
                    "17.6.33706.43",
                )
    }

    /// `cmGlobalVisualStudio10Generator::LoadFlagTable`.
    fn flag_table(&self, makefile: usize, table: &str) -> Rc<Vec<FlagTableEntry>> {
        if let Some(loaded) = self.flag_tables.borrow().get(table) {
            return loaded.clone();
        }
        let loaded = Rc::new(match load_flag_table(self.ctx, self.state, table) {
            Ok(loaded) => loaded,
            Err(message) => {
                self.ctx.error(self.ctx.dir_backtrace(makefile), message);
                Vec::new()
            }
        });
        self.flag_tables
            .borrow_mut()
            .insert(table.to_owned(), loaded.clone());
        loaded
    }

    pub(super) fn known_source(&self, makefile: usize, path: &str) -> Option<&'a SourceFile> {
        crate::commands::target::find_known_source(self.ctx.interp, makefile, path)
            .map(|index| &self.ctx.interp.ext.sources[&makefile][index])
    }

    /// The line that adds `CMAKE_MSVCIDE_RUN_PATH` to a script's `PATH`.
    fn run_path(&self, makefile: usize) -> String {
        self.ctx
            .var(makefile, "CMAKE_MSVCIDE_RUN_PATH")
            .map(|path| format!("set PATH={path};%PATH%\n"))
            .unwrap_or_default()
    }

    /// `cmLocalVisualStudioGenerator::ConstructScript`.
    fn construct_script(&self, evaluated: &custom::EvaluatedCommand, makefile: usize) -> String {
        const CHECK: &str = "\nif %errorlevel% neq 0 goto :cmEnd\n";
        let shell = |text: &str| {
            escape_for_shell(
                &windows_slashes(text),
                FLAG_VSIDE | FLAG_ALLOW_MAKE_VARIABLES,
            )
        };
        let directory = &evaluated.working_directory;
        let mut script = String::from("setlocal\n");
        if !directory.is_empty() {
            script.push_str(&format!("cd {}{CHECK}", shell(directory)));
            if directory.as_bytes().get(1) == Some(&b':') {
                script.push_str(&format!("{}{CHECK}", &directory[..2]));
            }
        }
        script.push_str(&self.run_path(makefile));
        for (index, argv) in evaluated.command_lines.iter().enumerate() {
            let Some(command) = argv.first().filter(|command| !command.is_empty()) else {
                continue;
            };
            if command.len() > 4
                && matches!(
                    filename_last_extension(command)
                        .to_ascii_lowercase()
                        .as_str(),
                    ".bat" | ".cmd"
                )
            {
                script.push_str("call ");
            }
            if directory.is_empty() {
                let binary = &self.ctx.interp.makefiles[makefile].binary_dir;
                let relative = custom::maybe_relative_to(self.ctx, makefile, binary, command);
                script.push_str(&shell(&relative));
            } else {
                script.push_str(&shell(command));
            }
            evaluated.append_arguments(self.ctx, index, FLAG_VSIDE, &mut script);
            script.push_str(CHECK);
        }
        script.push_str(
            ":cmEnd\nendlocal & call :cmErrorLevel %errorlevel% & goto :cmDone\n:cmErrorLevel\nexit /b %1\n:cmDone\nif %errorlevel% neq 0 goto :VCEnd",
        );
        script
    }

    /// `WriteCustomRule`: a `CustomBuild` item for the command attached to
    /// `source`.  Returns whether it has a dependency file.
    pub(super) fn write_custom_rule(
        &self,
        e0: &mut Elem<'_>,
        source: &SourceFile,
        command: &CustomCommand,
    ) -> std::io::Result<bool> {
        let path = source.location.path();
        // Visual Studio always runs a custom command attached to a file that
        // does not exist.
        if is_on_opt(source.props.get("__CMAKE_RULE")) && !std::path::Path::new(&path).exists() {
            std::fs::create_dir_all(filename_path(&path))?;
            crate::platform::write_text(&path, "# generated from CMake\n")?;
            // ForceOld: a very old time prevents dependent rebuilds.
            let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(978_307_200);
            std::fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(old)?;
        }
        let policy =
            crate::policy::index_of("CMP0147").and_then(|index| command.policies.get(index));
        let generated = source.generated || is_on_opt(source.props.get("GENERATED"));
        let parallel = policy == Some(PolicyStatus::New)
            && !command.uses_terminal
            && (command.main_dependency.is_empty() || !generated)
            && !is_on_opt(source.props.get("VS_CUSTOM_COMMAND_DISABLE_PARALLEL_BUILD"))
            && self.state.build_in_parallel_supported();
        let mut e1 = e0.child("ItemGroup");
        let mut e2 = e1.child("CustomBuild");
        e2.attribute("Include", windows_slashes(&path));
        e2.set_has_elements();
        if command.std_pipes_utf8 {
            self.write_utf8_encoding(&mut e2);
        }
        let mut have_depfile = false;
        for config in self.configs {
            let ctx = self.ctx.for_config(config);
            let spec = custom::spec_from_command(&ctx, command);
            let evaluated = custom::evaluate_spec_cfg(&ctx, &spec, config, config);
            let mut symbolic = false;
            let mut check_symbolic = |path: &str| {
                symbolic |= self
                    .known_source(command.makefile, path)
                    .is_some_and(|source| is_on_opt(source.props.get("SYMBOLIC")));
            };
            // Avoid listing an input more than once.
            let mut unique = HashSet::from([path.clone()]);
            let mut inputs = String::new();
            for depend in &evaluated.depends {
                if unique.insert(depend.clone()) {
                    inputs.push_str(&windows_slashes(depend));
                    inputs.push(';');
                    check_symbolic(depend);
                }
            }
            inputs.push_str("%(AdditionalInputs)");
            evaluated
                .outputs
                .iter()
                .for_each(|path| check_symbolic(path));

            let cond = condition(config, self.state.platform_name());
            if parallel {
                e2.platform_config_tag("BuildInParallel", &cond, "true");
            }
            let comment = evaluated.description(&ctx, command.makefile, "");
            e2.platform_config_tag("Message", &cond, &escape_comment(&comment));
            let script = self.construct_script(&evaluated, command.makefile);
            e2.platform_config_tag("Command", &cond, &script);
            e2.platform_config_tag("AdditionalInputs", &cond, &inputs);
            let outputs = windows_paths(evaluated.outputs.clone());
            e2.platform_config_tag("Outputs", &cond, &outputs.join(";"));
            // Turn off linking of custom command outputs.
            e2.platform_config_tag("LinkObjects", &cond, "false");
            if symbolic && self.state.version >= 16 {
                // MSBuild warns about outputs that are not created.
                e2.platform_config_tag("VerifyInputsAndOutputsExist", &cond, "false");
            }
            if !evaluated.full_depfile.is_empty() {
                have_depfile = true;
                let internal = custom::internal_depfile_name(&ctx, &evaluated.full_depfile);
                e2.platform_config_tag(
                    "DepFileAdditionalInputsFile",
                    &cond,
                    &windows_slashes(&internal),
                );
            }
        }
        Ok(have_depfile)
    }
}
