use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::rc::Rc;

use super::{
    Flags, append, append_options, cmake_space, output_path, shell, shell_flag,
    shell_with_make_vars, unix_command_line,
};
use crate::cache::convert_to_unix_slashes as unix_slashes;
use crate::generator::{
    ctx::GenCtx,
    target::{SourceInfo, SwiftCompileMode},
};
use crate::policy::PolicyStatus;
use crate::props::Props;
use crate::state::{Target, TargetKind};
use crate::util::{collapse_full_path, expand_list, is_full_path, is_on, is_on_opt};

/// Per-object bindings for the Ninja build statement.
#[derive(Clone, Debug, Default)]
pub struct CompileVars {
    pub flags: String,
    /// FLAGS before cmGlobalNinjaGenerator::WriteVariable trims it (the
    /// value ExportObjectCompileCommand substitutes).
    pub flags_untrimmed: String,
    pub defines: String,
    pub includes: String,
}

#[cfg(test)]
pub fn compile_vars(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    source: &SourceInfo,
) -> CompileVars {
    compile_vars_with_source_props(ctx, target, config, source, &Props::default())
}

pub fn compile_target_vars(ctx: &GenCtx, target: &Target, config: &str, lang: &str) -> CompileVars {
    compile_target_vars_for_arch(ctx, target, config, lang, "")
}

/// `cmCommonTargetGenerator::GetFlags` for a target language, with the
/// per-architecture filter used for Apple universal PCH compilation.
pub fn compile_target_vars_for_arch(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
    filter_arch: &str,
) -> CompileVars {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    let dummy = SourceInfo {
        path: String::new(),
        language: lang.to_owned(),
        kind: crate::generator::target::SourceKind::ObjectSource,
        object_name: String::new(),
        generated: false,
        object_library: None,
        backtrace: Vec::new(),
    };
    // cmMakefileTargetGenerator::WriteTargetLanguageFlags computes the
    // defines, the includes, then the flags.
    let defines = defines(&inputs, &Props::default())
        .trim_matches(cmake_space)
        .to_owned();
    let includes = includes(&inputs, &dummy, &Props::default());
    let flags = target_flags(&inputs, filter_arch);
    CompileVars {
        flags_untrimmed: flags.clone(),
        flags: flags.trim_matches(cmake_space).to_owned(),
        defines,
        includes,
    }
}

/// The target's compile flags alone (`AddLanguageFlags` through
/// `AddCompileOptions`), for generators that compute them before the
/// defines and includes (cmGhsMultiTargetGenerator::SetCompilerFlags).
pub fn compile_target_flags(ctx: &GenCtx, target: &Target, config: &str, lang: &str) -> String {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    target_flags(&inputs, "")
        .trim_matches(cmake_space)
        .to_owned()
}

/// `cmLocalGenerator::GetDefines` for a target-wide Swift compile: unlike
/// per-source `ComputeDefines`, this does not inject `CMAKE_INTDIR`.
pub fn target_compile_defines(ctx: &GenCtx, target: &Target, config: &str, lang: &str) -> String {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    defines_impl(&inputs, &Props::default(), false)
        .trim_matches(cmake_space)
        .to_owned()
}

#[derive(Clone, Debug, Default)]
pub struct SourceRuleFlags {
    pub before_language: String,
    pub after_language: String,
    pub custom_flags: Option<String>,
    pub custom_options: Option<String>,
    pub pch_options: Option<String>,
    pub custom_includes: Option<String>,
    pub custom_defines: Option<String>,
    pub custom_config_defines: Option<String>,
}

pub fn source_rule_flags(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    source: &SourceInfo,
    properties: &Props,
) -> SourceRuleFlags {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang: &source.language,
    };
    let mut result = SourceRuleFlags::default();
    if let Some(language) = properties.get("LANGUAGE")
        && inputs.policy(119) == PolicyStatus::New
    {
        Flags {
            lang: language,
            ..inputs
        }
        .append_feature(&mut result.before_language, "EXPLICIT_LANGUAGE");
    }
    if inputs.lang == "Fortran" {
        let format = |value: &str| {
            value.split(';').rev().find_map(|f| match f {
                "FIXED" => Some("FORMAT_FIXED_FLAG"),
                "FREE" => Some("FORMAT_FREE_FLAG"),
                _ => None,
            })
        };
        if let Some(flag) = properties
            .get("Fortran_FORMAT")
            .and_then(format)
            .or_else(|| target.props.get("Fortran_FORMAT").and_then(format))
            .and_then(|key| inputs.lang_var(key))
        {
            append(&mut result.after_language, &flag);
        }
        if fortran_preprocess(target, properties) == Some(false) {
            append_options(
                &mut result.after_language,
                expand_list(
                    &inputs
                        .lang_var("COMPILE_OPTIONS_PREPROCESS_OFF")
                        .unwrap_or_default(),
                    false,
                ),
            );
        }
    }
    if let Some(raw) = properties.get("COMPILE_FLAGS") {
        let evaluated = inputs.eval(raw);
        append(&mut result.after_language, &evaluated);
        result.custom_flags = Some(evaluated);
    }
    if let Some(options) = properties.get("COMPILE_OPTIONS") {
        let evaluated = inputs.eval(options);
        append_options(&mut result.after_language, expand_list(&evaluated, false));
        result.custom_options = Some(evaluated);
    }
    let mut pch_sources = std::collections::HashMap::new();
    for arch in crate::generator::pch::pch_archs(ctx, target, config, &source.language) {
        let pch_source =
            crate::generator::pch::pch_source(ctx, target, config, &source.language, &arch);
        if !pch_source.is_empty() {
            pch_sources.insert(pch_source, arch);
        }
    }
    if let Some(value) = properties.get("INCLUDE_DIRECTORIES") {
        result.custom_includes = Some(inputs.eval(value));
    }
    if let Some(value) = properties.get("COMPILE_DEFINITIONS") {
        result.custom_defines = Some(inputs.eval(value));
    }
    let config_define = format!("COMPILE_DEFINITIONS_{}", config.to_ascii_uppercase());
    if let Some(value) = properties.get(&config_define) {
        result.custom_config_defines = Some(inputs.eval(value));
    }
    if !pch_sources.is_empty() && properties.get("SKIP_PRECOMPILE_HEADERS").is_none() {
        let options = match pch_sources.get(&source.path) {
            Some(arch) => crate::generator::pch::pch_create_options(
                ctx,
                target,
                config,
                &source.language,
                arch,
            ),
            None => {
                crate::generator::pch::pch_use_options(ctx, target, config, &source.language, "")
            }
        };
        let evaluated = inputs.eval(&options);
        append_options(&mut result.after_language, expand_list(&evaluated, false));
        result.pch_options = Some(evaluated);
    }
    result
}

pub fn compile_vars_with_source_props(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    source: &SourceInfo,
    properties: &Props,
) -> CompileVars {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang: &source.language,
    };
    // Precompile headers compile options (cmNinjaTargetGenerator::
    // ComputeFlagsForObject).
    let mut filter_arch = String::new();
    let mut pch_sources = std::collections::HashMap::new();
    for arch in crate::generator::pch::pch_archs(ctx, target, config, &source.language) {
        let pch_source =
            crate::generator::pch::pch_source(ctx, target, config, &source.language, &arch);
        if pch_source == source.path {
            filter_arch = arch.clone();
        }
        if !pch_source.is_empty() {
            pch_sources.insert(pch_source, arch);
        }
    }
    // With no source properties that participate in flag assembly and no
    // precompiled-header variants, the complete CompileVars product is
    // invariant across all same-language objects of the target. Eligibility
    // also requires clean definitions because invalid ones print directly
    // to stderr rather than appearing in the generation diagnostic vector.
    let cacheable = properties.keys().next().is_none() && pch_sources.is_empty();
    let key = cacheable.then(|| (target.id, config.to_owned(), source.language.clone()));
    if let Some(key) = &key
        && let Some(cached) = ctx.compile_vars.borrow().get(key)
    {
        return cached.as_ref().clone();
    }
    let diagnostics = ctx.errors.borrow().len();
    let mut flags = String::new();
    if let Some(language) = properties.get("LANGUAGE")
        && inputs.policy(119) == PolicyStatus::New
    {
        Flags {
            lang: language,
            ..inputs
        }
        .append_feature(&mut flags, "EXPLICIT_LANGUAGE");
    }
    // ComputeFlagsForObject: the explicit language flag, a space, then the
    // target's flags as they are (possibly empty).
    if !flags.is_empty() {
        flags.push(' ');
    }
    flags.push_str(&target_flags(&inputs, &filter_arch));
    if inputs.lang == "Fortran" {
        let format = |value: &str| {
            value.split(';').rev().find_map(|f| match f {
                "FIXED" => Some("FORMAT_FIXED_FLAG"),
                "FREE" => Some("FORMAT_FREE_FLAG"),
                _ => None,
            })
        };
        if let Some(flag) = properties
            .get("Fortran_FORMAT")
            .and_then(format)
            .or_else(|| target.props.get("Fortran_FORMAT").and_then(format))
            .and_then(|key| inputs.lang_var(key))
        {
            append(&mut flags, &flag);
        }
        if fortran_preprocess(target, properties) == Some(false) {
            append_options(
                &mut flags,
                expand_list(
                    &inputs
                        .lang_var("COMPILE_OPTIONS_PREPROCESS_OFF")
                        .unwrap_or_default(),
                    false,
                ),
            );
        }
    }
    if let Some(raw) = properties.get("COMPILE_FLAGS") {
        append(&mut flags, &inputs.eval(raw));
    }
    if let Some(options) = properties.get("COMPILE_OPTIONS") {
        // Source options have neither SHELL processing nor deduplication.
        append_options(&mut flags, expand_list(&inputs.eval(options), false));
    }
    // Precompile headers compile options (cmNinjaTargetGenerator::
    // ComputeFlagsForObject).
    if !pch_sources.is_empty() && properties.get("SKIP_PRECOMPILE_HEADERS").is_none() {
        let options = match pch_sources.get(&source.path) {
            Some(arch) => crate::generator::pch::pch_create_options(
                ctx,
                target,
                config,
                &source.language,
                arch,
            ),
            None => {
                crate::generator::pch::pch_use_options(ctx, target, config, &source.language, "")
            }
        };
        append_options(&mut flags, expand_list(&inputs.eval(&options), false));
    }
    let result = CompileVars {
        flags_untrimmed: flags.clone(),
        flags: flags.trim_matches(cmake_space).to_owned(),
        defines: defines(&inputs, properties)
            .trim_matches(cmake_space)
            .to_owned(),
        includes: includes(&inputs, source, properties),
    };
    if let Some(key) = key
        && ctx.errors.borrow().len() == diagnostics
        && target_define_names(&inputs)
            .iter()
            .all(|definition| definition_invalid_reason(definition).is_none())
    {
        ctx.compile_vars
            .borrow_mut()
            .insert(key, Rc::new(result.clone()));
    }
    result
}

/// The include flags of an object's evaluated `INCLUDE_DIRECTORIES` source
/// property (`SourceRuleFlags::custom_includes`).
pub fn source_include_flags(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    source: &SourceInfo,
    evaluated: Option<&str>,
) -> String {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang: &source.language,
    };
    let system = system_include_dirs(&inputs);
    let mut source_dirs = Vec::new();
    let mut seen = HashSet::new();
    if let Some(value) = evaluated {
        for dir in expand_list(value, false) {
            if !crate::util::is_full_path(&dir) {
                let name = Path::new(&source.path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&source.path);
                inputs.local_error(format!(
                    "Found relative path while evaluating include directories of \"{name}\":\n  \"{dir}\"\n"
                ));
                break;
            }
            let dir = unix_slashes(&dir);
            if seen.insert(dir.clone()) {
                source_dirs.push(dir);
            }
        }
    }
    include_flags(&inputs, &source_dirs, &system)
}

/// The define flags of an object's evaluated `COMPILE_DEFINITIONS` and
/// `COMPILE_DEFINITIONS_<CONFIG>` source properties
/// (`SourceRuleFlags::custom_defines` and `custom_config_defines`).
pub fn source_define_flags(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    source: &SourceInfo,
    defines: Option<&str>,
    config_defines: Option<&str>,
) -> String {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang: &source.language,
    };
    let mut names: Vec<String> = Vec::new();
    if inputs.ctx.multi_config {
        names.push(format!("CMAKE_INTDIR=\"{}\"", inputs.config));
    }
    names.extend(
        [defines, config_defines]
            .into_iter()
            .flatten()
            .flat_map(|value| expand_list(value, false)),
    );
    render_defines(&inputs, &[names])
}

/// The diagnostics of `cmExtraSublimeTextGenerator::ComputeFlagsForObject`,
/// `ComputeDefines` and `ComputeIncludes` for one source of `target`.
/// Their flags are never written, but every call repeats
/// `cmLocalGenerator::AddCompileOptions`'s standard check and evaluates the
/// source's properties afresh; the target-level values are cached.
pub fn evaluate_extra_object_flags(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    source: &SourceInfo,
    properties: &Props,
) {
    let mut source = source.clone();
    if source.language.is_empty() {
        source.language = "C".to_owned();
    }
    let inputs = Flags {
        ctx,
        target,
        config,
        lang: &source.language,
    };
    // GetTargetCompileFlags -> AddCompileOptions.
    max_language_standards_hold(&inputs, false);
    for name in ["COMPILE_FLAGS", "COMPILE_OPTIONS"] {
        if let Some(value) = properties.get(name) {
            inputs.eval(value);
        }
    }
    let config_define = format!("COMPILE_DEFINITIONS_{}", config.to_ascii_uppercase());
    let defines = properties
        .get("COMPILE_DEFINITIONS")
        .map(|value| inputs.eval(value));
    let config_defines = properties
        .get(&config_define)
        .map(|value| inputs.eval(value));
    source_define_flags(
        ctx,
        target,
        config,
        &source,
        defines.as_deref(),
        config_defines.as_deref(),
    );
    let includes = properties
        .get("INCLUDE_DIRECTORIES")
        .map(|value| inputs.eval(value));
    source_include_flags(ctx, target, config, &source, includes.as_deref());
}

pub(crate) fn fortran_preprocess(target: &Target, source: &Props) -> Option<bool> {
    source
        .get("Fortran_PREPROCESS")
        .filter(|s| !s.is_empty())
        .or_else(|| {
            target
                .props
                .get("Fortran_PREPROCESS")
                .filter(|s| !s.is_empty())
        })
        .map(is_on)
}

pub(crate) fn fortran_source_include(ctx: &GenCtx, target: &Target, directory: String) -> String {
    include_flags(
        &Flags {
            ctx,
            target,
            config: &ctx.config,
            lang: "Fortran",
        },
        &[directory],
        &HashSet::new(),
    )
}

pub(crate) fn fortran_module_dir(ctx: &GenCtx, target: &Target) -> Option<String> {
    let current = &ctx.interp.makefiles[target.makefile].binary_dir;
    let ninja_generator = !crate::generator::make_flavor::is_makefile_generator(
        ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or(""),
    );
    let dir = target.props.get("Fortran_MODULE_DIRECTORY").or_else(|| {
        (ninja_generator && current != &ctx.interp.home_binary).then_some(current.as_str())
    })?;
    if dir.is_empty()
        || ctx
            .var(target.makefile, "CMAKE_Fortran_MODDIR_FLAG")
            .is_none()
    {
        return None;
    }
    let dir = if crate::util::is_full_path(dir) {
        dir.to_owned()
    } else {
        format!("{current}/{dir}")
    };
    if let Err(err) = std::fs::create_dir_all(&dir) {
        ctx.error(
            crate::generator::target::directory_backtrace(ctx, target.makefile),
            format!("Cannot create Fortran module directory {dir}: {err}"),
        );
    }
    Some(dir)
}

fn target_flags(inputs: &Flags<'_, '_>, filter_arch: &str) -> String {
    let mut flags = flags_blob(inputs, filter_arch);
    append_compile_options_tail(&mut flags, inputs);
    flags
}

fn append_directory_define_flags(flags: &mut String, inputs: &Flags<'_, '_>) {
    // cmMakefile::GetDefineFlags: add_definitions arguments that are not
    // -D/-/D definitions (initially " ").
    if let Some(raw) = inputs
        .ctx
        .interp
        .ext
        .directory_define_flags
        .get(&inputs.target.makefile)
    {
        append(flags, raw);
    }
}

/// The target-wide compile flags the Visual Studio generator parses for
/// ClCompile, separated from cmMakefile::GetDefineFlags as upstream does.
pub struct VisualStudioCompileFlags {
    pub flags: String,
    pub define_flags: String,
}

pub fn visual_studio_compile_flags(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
) -> VisualStudioCompileFlags {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    // cmLocalGenerator::AddLanguageFlags for cmBuildStep::Compile.  Unlike
    // GetTargetCompileFlags it does not add architecture, IPO, PIC,
    // visibility, or color-diagnostic flags.
    let mut flags = inputs.config_flags(&format!("CMAKE_{lang}_FLAGS"));
    super::standard::append_standard(&inputs, &mut flags);
    inputs.language_flags_tail(&mut flags, false);
    append_compile_options_tail(&mut flags, &inputs);
    let define_flags = inputs
        .ctx
        .interp
        .ext
        .directory_define_flags
        .get(&inputs.target.makefile)
        .cloned()
        .unwrap_or_else(|| " ".to_owned());
    VisualStudioCompileFlags {
        flags,
        define_flags,
    }
}

fn target_flags_prefix(inputs: &Flags<'_, '_>, filter_arch: &str) -> String {
    let mut flags = inputs.language_flags(false);
    inputs.add_architecture_flags(&mut flags, filter_arch);
    if inputs.lang == "Fortran" {
        append(
            &mut flags,
            &inputs.lang_var("MODOUT_FLAG").unwrap_or_default(),
        );
        let module_dir = fortran_module_dir(inputs.ctx, inputs.target)
            .map(|dir| {
                shell_with_make_vars(&crate::util::relative_if_under(
                    &inputs.ctx.interp.home_binary,
                    &dir,
                ))
            })
            .or_else(|| inputs.lang_var("MODDIR_DEFAULT"))
            .unwrap_or_default();
        if !module_dir.is_empty() {
            for key in ["MODDIR_FLAG", "MODDIR_INCLUDE_FLAG"] {
                if let Some(flag) = inputs.lang_var(key).filter(|s| !s.is_empty()) {
                    append(&mut flags, &format!("{flag}{module_dir}"));
                }
            }
        }
        if let Some(flag) = inputs.lang_var("MODPATH_FLAG") {
            for dir in target_includes(&Flags {
                lang: "C",
                ..*inputs
            }) {
                append(&mut flags, &format!("{flag}{}", shell_with_make_vars(&dir)));
            }
        }
    }
    if inputs.lang == "Swift"
        && let Some(mode) = crate::generator::target::swift_compile_mode(inputs.ctx, inputs.target)
    {
        // cmLocalGenerator::GetTargetCompileFlags: compile mode selection
        // exists only with CMP0157 NEW.
        let flag = match mode {
            SwiftCompileMode::Wholemodule => Some(
                inputs
                    .ctx
                    .var(inputs.target.makefile, "CMAKE_Swift_COMPILE_OPTIONS_WMO")
                    .unwrap_or_else(|| "-wmo".to_owned()),
            ),
            SwiftCompileMode::Incremental => Some(
                inputs
                    .ctx
                    .var(
                        inputs.target.makefile,
                        "CMAKE_Swift_COMPILE_OPTIONS_INCREMENTAL",
                    )
                    .unwrap_or_else(|| "-incremental".to_owned()),
            ),
            SwiftCompileMode::Singlefile => None,
            SwiftCompileMode::Unknown => {
                inputs.ctx.message(
                    crate::messages::MessageType::AuthorWarning,
                    inputs.ctx.dir_backtrace(inputs.target.makefile),
                    format!(
                        "Unknown Swift_COMPILATION_MODE on target '{}'",
                        inputs.target.name
                    ),
                );
                None
            }
        };
        if let Some(flag) = flag {
            append(&mut flags, &flag);
        }
    }
    if inputs.pic() == Some(true) {
        let pie = if inputs.target.kind == TargetKind::Executable {
            inputs
                .lang_var("COMPILE_OPTIONS_PIE")
                .filter(|value| !value.is_empty())
        } else {
            None
        };
        let pic = pie.or_else(|| inputs.lang_var("COMPILE_OPTIONS_PIC"));
        append_options(
            &mut flags,
            expand_list(pic.as_deref().unwrap_or_default(), false),
        );
    }
    if matches!(
        inputs.target.kind,
        TargetKind::SharedLibrary | TargetKind::ModuleLibrary
    ) {
        inputs.append_feature(&mut flags, "DLL");
    }
    let visibility = format!("{}_VISIBILITY_PRESET", inputs.lang);
    if let (Some(prefix), Some(preset)) = (
        inputs.lang_var("COMPILE_OPTIONS_VISIBILITY"),
        inputs.prop(&visibility),
    ) {
        if matches!(preset, "default" | "hidden" | "protected" | "internal") {
            append(&mut flags, &format!("{prefix}{preset}"));
        } else {
            // `cmLocalGenerator::AppendFeatureOptions`: cmSystemTools::Error
            // emits a bare single-line diagnostic.
            inputs.ctx.system_error(format!(
                "Target {} uses unsupported value \"{preset}\" for {visibility}. The supported values are: default, hidden, protected, and internal.",
                inputs.target.name
            ));
        }
    }
    if matches!(inputs.lang, "CXX" | "OBJCXX")
        && is_on_opt(inputs.prop("VISIBILITY_INLINES_HIDDEN"))
        && let Some(flag) = inputs.lang_var("COMPILE_OPTIONS_VISIBILITY_INLINES_HIDDEN")
    {
        append(&mut flags, &flag);
    }
    if let Some(color) = inputs.var("CMAKE_COLOR_DIAGNOSTICS")
        && !color.is_empty()
        && !crate::util::is_notfound(&color)
    {
        inputs.append_feature(
            &mut flags,
            if is_on(&color) {
                "COLOR_DIAGNOSTICS"
            } else {
                "COLOR_DIAGNOSTICS_OFF"
            },
        );
    }

    flags
}

/// `cmLocalGenerator::GetFrameworkFlags` and `GetXcFrameworkFlags`.
fn append_apple_link_include_flags(flags: &mut String, inputs: &Flags<'_, '_>) {
    if !inputs.target.platform.apple {
        return;
    }
    let language =
        crate::generator::target::linker_language(inputs.ctx, inputs.target, inputs.config);
    if language.is_empty() {
        return;
    }
    let Some(info) = crate::generator::link::link_information(
        inputs.ctx,
        inputs.target,
        inputs.config,
        &language,
    ) else {
        return;
    };
    if info.framework_paths.is_empty() && info.xcframework_header_paths.is_empty() {
        return;
    }
    let system_dirs = system_include_dirs(inputs);
    let mut emitted = HashSet::new();
    if cfg!(target_os = "macos") {
        emitted.insert("/System/Library/Frameworks".to_owned());
    }
    if !info.framework_paths.is_empty() {
        for (include, _, _) in
            include_directories(inputs.ctx, inputs.target, inputs.config, "C", false)
        {
            if crate::apple::is_path_to_framework(&include)
                || inputs
                    .ctx
                    .target(&include)
                    .is_some_and(Target::is_framework_on_apple)
            {
                emitted.insert(crate::util::collapse_full_path(
                    &format!("{include}/../"),
                    "",
                ));
            }
        }
    }
    let mut includes = String::new();
    for (framework, paths, normal, system) in [
        (
            true,
            &info.framework_paths,
            inputs.lang_var("FRAMEWORK_SEARCH_FLAG"),
            inputs.lang_var("SYSTEM_FRAMEWORK_SEARCH_FLAG"),
        ),
        (
            false,
            &info.xcframework_header_paths,
            inputs.var(&format!("CMAKE_INCLUDE_FLAG_{}", inputs.lang)),
            inputs.var(&format!("CMAKE_INCLUDE_SYSTEM_FLAG_{}", inputs.lang)),
        ),
    ] {
        if normal.is_none() && system.is_none() {
            continue;
        }
        for path in paths {
            if framework && !emitted.insert(path.clone()) {
                continue;
            }
            let flag = system
                .as_deref()
                .filter(|_| system_dirs.contains(path.trim_end_matches('/')))
                .or(normal.as_deref())
                .unwrap_or_default();
            includes.push_str(flag);
            includes.push_str(&shell_with_make_vars(path));
            includes.push(' ');
        }
    }
    append(flags, &includes);
}

/// `cmLocalGenerator::GetTargetCompileFlags`: the `compileFlags` blob
/// (everything before `AddCompileOptions`'s per-entry appends).
/// The File API reports this blob as the first compile command fragment,
/// so it includes `cmMakefile::GetDefineFlags`.
fn flags_blob(inputs: &Flags<'_, '_>, filter_arch: &str) -> String {
    let mut flags = target_flags_prefix(inputs, filter_arch);
    append_directory_define_flags(&mut flags, inputs);
    append_apple_link_include_flags(&mut flags, inputs);
    flags
}

/// The `AddCompileOptions` tail: COMPILE_FLAGS/regex-filtered options plus
/// COMPILE_WARNING_AS_ERROR feature flags.
fn append_compile_options_tail(flags: &mut String, inputs: &Flags<'_, '_>) {
    // GetCompileOptions already de-duplicated and split SHELL: options.
    let options = inputs.usage("COMPILE_OPTIONS");
    let raw = inputs.prop("COMPILE_FLAGS").unwrap_or_default();
    if let Some(pattern) = inputs.lang_var("FLAG_REGEX") {
        if let Ok(regex) = crate::cmregex::Regex::new(&pattern) {
            let allowed = windows_command_line(raw)
                .into_iter()
                .chain(options)
                .filter(|option| regex.find(option).is_some());
            append_options(flags, allowed);
        }
    } else {
        // Target COMPILE_FLAGS are literal. Source COMPILE_FLAGS are evaluated.
        append(flags, raw);
        append_options(flags, options);
    }
    if !max_language_standards_hold(inputs, true) {
        return;
    }
    // cmLocalGenerator::AddCompileOptions honours --compile-no-warning-as-error.
    if !inputs.ctx.interp.ignore_compile_warning_as_error
        && is_on_opt(inputs.prop("COMPILE_WARNING_AS_ERROR"))
    {
        inputs.append_feature(flags, "WARNING_AS_ERROR");
    }
}

/// `cmLocalGenerator::AddCompileOptions`: the standard a target's compile
/// features resolve to may not exceed the one `$<COMPILE_FEATURES>` saw while
/// its link implementation was computed.
/// With `once`, the generators' cached flag computation reports each
/// violation once per configuration and language.
fn max_language_standards_hold(inputs: &Flags<'_, '_>, once: bool) -> bool {
    let ctx = inputs.ctx;
    let key = ctx.target_key(inputs.target);
    for lang in ["C", "CUDA", "CXX", "HIP", "OBJC", "OBJCXX"] {
        let recorded = ctx
            .memo
            .borrow()
            .get(&crate::generator::ctx::max_language_standard_key(
                &key, lang,
            ))
            .cloned();
        let Some(recorded) = recorded else {
            continue;
        };
        let Some(standard) =
            super::standard::language_standard(ctx, inputs.target, inputs.config, lang)
        else {
            continue;
        };
        let standards = super::levels(lang);
        let later = matches!(
            (
                super::level(standards, &standard),
                super::level(standards, &recorded)
            ),
            (Some(lhs), Some(rhs)) if lhs > rhs
        );
        // The generators compute each language's target flags once per
        // configuration (cmCommonTargetGenerator::GetFlags caches them).
        let reported = format!(
            "max-language-standard-reported\0{key}\0{}\0{lang}",
            inputs.config
        );
        if later
            && once
            && ctx
                .memo
                .borrow_mut()
                .insert(reported, String::new())
                .is_some()
        {
            return false;
        }
        if later {
            ctx.message(
                crate::messages::MessageType::FatalError,
                crate::generator::target::directory_backtrace(ctx, inputs.target.makefile),
                format!(
                    "The COMPILE_FEATURES property of target \"{}\" was evaluated when computing the link implementation, and the \"{lang}_STANDARD\" was \"{recorded}\" for that computation.  Computing the COMPILE_FEATURES based on the link implementation resulted in a higher \"{lang}_STANDARD\" \"{standard}\".  This is not permitted. The COMPILE_FEATURES may not both depend on and be depended on by the link implementation.\n",
                    inputs.target.name
                ),
            );
            return false;
        }
    }
    true
}

/// cmLocalGenerator::AddCompileOptions uses Windows tokenization for the
/// legacy flag-regex path even when the generator runs on Unix.
fn windows_command_line(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut input = raw.chars().peekable();
    while input.peek().is_some() {
        while input.next_if(|c| cmake_space(*c)).is_some() {}
        if input.peek().is_none() {
            break;
        }
        let mut arg = String::new();
        let mut quoted = false;
        while let Some(c) = input.peek().copied() {
            if !quoted && cmake_space(c) {
                break;
            }
            let mut slashes = 0;
            while input.next_if_eq(&'\\').is_some() {
                slashes += 1;
            }
            if input.next_if_eq(&'"').is_some() {
                for _ in 0..slashes / 2 {
                    arg.push('\\');
                }
                if slashes % 2 == 0 {
                    quoted = !quoted;
                } else {
                    arg.push('"');
                }
            } else if slashes != 0 {
                for _ in 0..slashes {
                    arg.push('\\');
                }
            } else {
                arg.extend(input.next());
            }
        }
        args.push(arg);
    }
    args
}

/// `cmLocalGenerator::GetTargetDefines`: target-level definitions only (the
/// export macro plus `COMPILE_DEFINITIONS` usage requirements).
fn target_define_names(inputs: &Flags<'_, '_>) -> Vec<String> {
    let mut direct = inputs.usage("COMPILE_DEFINITIONS");
    if matches!(
        inputs.target.kind,
        TargetKind::SharedLibrary | TargetKind::ModuleLibrary
    ) || (inputs.target.kind == TargetKind::Executable
        && is_on_opt(inputs.prop("ENABLE_EXPORTS")))
    {
        let symbol = inputs
            .prop("DEFINE_SYMBOL")
            .map(str::to_owned)
            .unwrap_or_else(|| {
                crate::util::make_c_identifier(&format!("{}_EXPORTS", inputs.target.name))
            });
        direct.extend(expand_list(&symbol, false));
    }
    direct
}

/// `cmLocalGenerator::JoinDefines`: one group renders sorted with the
/// language's `-D` prefix.
fn render_defines(inputs: &Flags<'_, '_>, groups: &[Vec<String>]) -> String {
    let prefix = inputs
        .lang_var("DEFINE_FLAG")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "-D".to_owned());
    let mut result = String::new();
    for definitions in groups {
        let mut sorted = BTreeSet::new();
        for definition in definitions {
            if check_definition(definition) {
                sorted.insert(definition.strip_prefix("-D").unwrap_or(definition));
            }
        }
        for definition in sorted {
            if super::rule_shell_flags() & crate::outconv::FLAG_WATCOM_WMAKE != 0 {
                // cmLocalGenerator::JoinDefines: Watcom parses the complete
                // definition itself, so CMake does not shell-escape the value;
                // '$' and '#' are only protected from WMake expansion by
                // prefixing them with another '$'.
                let mut flag = prefix.clone();
                for ch in definition.chars() {
                    if matches!(ch, '$' | '#') {
                        flag.push('$');
                    }
                    flag.push(ch);
                }
                append(&mut result, &flag);
                continue;
            }
            let (name, value) = definition
                .split_once('=')
                .map_or((definition, None), |(name, value)| (name, Some(value)));
            let mut flag = format!("{prefix}{name}");
            if let Some(value) = value {
                flag.push('=');
                flag.push_str(&shell_with_make_vars(value));
            }
            append(&mut result, &flag);
        }
    }
    result
}

fn defines(inputs: &Flags<'_, '_>, properties: &Props) -> String {
    defines_impl(inputs, properties, true)
}

fn defines_impl(inputs: &Flags<'_, '_>, properties: &Props, intdir: bool) -> String {
    // CMP0043's OLD behavior was removed. Target and directory per-config
    // definitions are ignored, but Ninja still reads per-config source defs.
    // cmNinjaTargetGenerator::ComputeDefines: multi-config generators
    // define CMAKE_INTDIR in the source-level set.
    let mut source: Vec<String> = Vec::new();
    if intdir && inputs.ctx.multi_config {
        source.push(format!("CMAKE_INTDIR=\"{}\"", inputs.config));
    }
    source.extend(
        [
            "COMPILE_DEFINITIONS".to_owned(),
            format!("COMPILE_DEFINITIONS_{}", inputs.config.to_ascii_uppercase()),
        ]
        .iter()
        .filter_map(|name| properties.get(name))
        .flat_map(|value| expand_list(&inputs.eval(value), false)),
    );
    // The source properties are evaluated before the target's definitions
    // (cmCommonTargetGenerator::GetDefines), which still come first.
    let direct = target_define_names(inputs);
    render_defines(inputs, &[direct, source])
}

fn definition_invalid_reason(definition: &str) -> Option<&'static str> {
    if definition
        .find(['(', '='])
        .is_some_and(|pos| definition.as_bytes()[pos] == b'(')
    {
        Some(
            "Function-style preprocessor definitions may not be passed on the compiler command line because many compilers do not support it.",
        )
    } else if definition.contains('#') {
        Some(
            "Preprocessor definitions containing '#' may not be passed on the compiler command line because many compilers do not support it.",
        )
    } else {
        None
    }
}

pub(crate) fn check_definition(definition: &str) -> bool {
    let Some(reason) = definition_invalid_reason(definition) else {
        return true;
    };
    eprintln!(
        "WARNING: {reason}\nCMake is dropping a preprocessor definition: {definition}\nConsider defining the macro in a (configured) header file.\n"
    );
    false
}

/// The `system` set `cmTarget::GetSystemIncludeDirectories` and
/// `FinalizeTargetConfiguration` produce; it is independent of the source.
fn system_include_dirs(inputs: &Flags<'_, '_>) -> HashSet<String> {
    let mut system: HashSet<_> = inputs
        .usage("SYSTEM_INCLUDE_DIRECTORIES")
        .iter()
        .map(|dir| unix_slashes(dir))
        .collect();
    system.extend(standard_include_directories(inputs));
    // cmTarget::GetSystemIncludeDirectories: include_directories(SYSTEM) and
    // target_include_directories(SYSTEM) entries of the target itself.
    for entry in &inputs.target.system_include_directories {
        for dir in expand_list(&inputs.eval(entry), false) {
            system.insert(unix_slashes(&dir));
        }
    }
    // System classification from usage requirements
    // (INTERFACE_SYSTEM_INCLUDE_DIRECTORIES, imported targets, SYSTEM and
    // their frameworks): cmGeneratorTarget::IsSystemIncludeDirectory.
    system.extend(inputs.system_include_cache().iter().cloned());
    system
}

/// `cmGlobalGenerator::FinalizeTargetConfiguration` marks the standard
/// include paths for every enabled language as system paths.
pub(super) fn standard_include_directories(inputs: &Flags<'_, '_>) -> Vec<String> {
    let mut dirs = Vec::new();
    for language in &inputs.ctx.interp.langs.enabled {
        if let Some(value) = inputs.var(&format!("CMAKE_{language}_STANDARD_INCLUDE_DIRECTORIES")) {
            dirs.extend(
                expand_list(&value, false)
                    .iter()
                    .map(|dir| unix_slashes(dir)),
            );
        }
    }
    dirs
}

fn includes(inputs: &Flags<'_, '_>, source: &SourceInfo, properties: &Props) -> String {
    let system = system_include_dirs(inputs);
    let mut source_dirs = Vec::new();
    let mut seen = HashSet::new();
    if let Some(value) = properties.get("INCLUDE_DIRECTORIES") {
        for dir in expand_list(&inputs.eval(value), false) {
            if !crate::util::is_full_path(&dir) {
                let name = Path::new(&source.path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&source.path);
                inputs.local_error(format!(
                    "Found relative path while evaluating include directories of \"{name}\":\n  \"{dir}\"\n"
                ));
                break;
            }
            let dir = unix_slashes(&dir);
            if seen.insert(dir.clone()) {
                source_dirs.push(dir);
            }
        }
    }
    let mut flags = include_flags(inputs, &source_dirs, &system);
    append(
        &mut flags,
        &include_flags(inputs, &target_includes(inputs), &system),
    );
    flags
}

/// The target's include flags in the RESPONSE format, as
/// cmMakefileTargetGenerator::AddIncludeFlags writes them to
/// `includes_<LANG>.rsp`.
pub fn target_response_include_flags(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
) -> String {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    let system = system_include_dirs(&inputs);
    include_flags_in(&inputs, &target_includes(&inputs), &system, true)
}

fn real_path(path: &str) -> String {
    std::fs::canonicalize(path).map_or_else(
        |_| path.to_owned(),
        |path| path.to_string_lossy().into_owned(),
    )
}

/// `cmGlobalGenerator::GetRealPath`: [`real_path`] memoized for the
/// generator's lifetime.
fn global_real_path(ctx: &GenCtx<'_>, path: &str) -> String {
    if let Some(real) = ctx.interp.ext.real_paths.borrow().get(path) {
        return real.clone();
    }
    let real = real_path(path);
    ctx.interp
        .ext
        .real_paths
        .borrow_mut()
        .insert(path.to_owned(), real.clone());
    real
}

/// Compiler search paths used by cmLocalGenerator::GetIncludeDirectoriesImplicit.
struct IncludeSearch {
    standard: Vec<String>,
    implicit_dirs: Vec<String>,
    implicit_paths: HashSet<String>,
    exclude_usr_include: bool,
    cpath: HashSet<String>,
}

impl IncludeSearch {
    fn new(inputs: &Flags<'_, '_>) -> Self {
        let read_dirs = |suffix| {
            expand_list(&inputs.lang_var(suffix).unwrap_or_default(), false)
                .iter()
                .map(|dir| unix_slashes(dir))
                .collect::<Vec<_>>()
        };
        let standard = read_dirs("STANDARD_INCLUDE_DIRECTORIES");
        let mut implicit_dirs = standard.clone();
        if inputs.lang != "Fortran" {
            implicit_dirs.extend(read_dirs("IMPLICIT_INCLUDE_DIRECTORIES"));
        }
        let exclude_usr_include = !implicit_dirs.iter().any(|dir| dir == "/usr/include")
            && ((inputs.lang == "HIP" && implicit_dirs.len() == standard.len())
                || (matches!(inputs.lang, "C" | "CXX" | "CUDA")
                    && implicit_dirs
                        .iter()
                        .any(|dir| dir.ends_with("/usr/include"))));

        let mut implicit_paths = HashSet::new();
        implicit_dirs.retain(|dir| implicit_paths.insert(global_real_path(inputs.ctx, dir)));
        let cpath = if matches!(inputs.lang, "C" | "CXX") {
            std::env::var_os("CPATH")
                .iter()
                .flat_map(std::env::split_paths)
                .map(|path| unix_slashes(&path.to_string_lossy()))
                .filter(|dir| is_full_path(dir))
                .map(|dir| global_real_path(inputs.ctx, &collapse_full_path(&dir, "")))
                .collect()
        } else {
            HashSet::new()
        };
        Self {
            standard,
            implicit_dirs,
            implicit_paths,
            exclude_usr_include,
            cpath,
        }
    }

    fn excludes(&self, ctx: &GenCtx<'_>, dir: &str) -> bool {
        let real = global_real_path(ctx, dir);
        (self.implicit_paths.contains(&real) || (self.exclude_usr_include && dir == "/usr/include"))
            && !self.cpath.contains(&real)
    }
}

fn target_includes(inputs: &Flags<'_, '_>) -> Vec<String> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let mut emit = |dir: &str| {
        if seen.insert(dir.to_owned()) {
            result.push(dir.to_owned());
        }
    };
    if is_on_opt(inputs.var("CMAKE_INCLUDE_CURRENT_DIR").as_deref()) {
        let directory = &inputs.ctx.interp.makefiles[inputs.target.makefile];
        emit(&directory.binary_dir);
        emit(&directory.source_dir);
    }
    let search = IncludeSearch::new(inputs);

    let mut directories = Vec::new();
    for item in inputs.usage_items("INCLUDE_DIRECTORIES") {
        // The target's own ISPC header directory is used verbatim.
        if item.raw {
            if !search.excludes(inputs.ctx, &item.value) {
                directories.push(item.value);
            }
            continue;
        }
        let dir = item.value;
        if !crate::util::is_full_path(&dir) && !crate::util::is_off(&dir) {
            inputs.local_error(format!(
                "Found relative path while evaluating include directories of \"{}\":\n  \"{dir}\"\n",
                inputs.target.name
            ));
            break;
        }
        let dir = unix_slashes(&dir);
        if !search.excludes(inputs.ctx, &dir) {
            directories.push(dir);
        }
    }
    // The framework include directories end the target's list.
    for dir in framework_includes(inputs) {
        if !directories.contains(&dir) && !search.excludes(inputs.ctx, &dir) {
            directories.push(dir);
        }
    }
    if is_on_opt(
        inputs
            .var("CMAKE_INCLUDE_DIRECTORIES_PROJECT_BEFORE")
            .as_deref(),
    ) {
        for dir in &directories {
            let path = Path::new(dir);
            if path.starts_with(&inputs.ctx.interp.home_source)
                || path.starts_with(&inputs.ctx.interp.home_binary)
            {
                emit(dir);
            }
        }
    }
    for dir in &directories {
        emit(dir);
    }
    for dir in &search.standard {
        emit(dir);
    }
    result
}

/// `cmGeneratorTarget::GetIncludeDirectories`: the framework include
/// directories appended on Apple platforms.
fn framework_includes(inputs: &Flags<'_, '_>) -> Vec<String> {
    if !inputs.target.platform.apple {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    for (text, lib_target) in
        crate::generator::link::implementation_items(inputs.ctx, inputs.target, inputs.config, "")
    {
        let lib_dir = match lib_target {
            None => crate::util::collapse_full_path(&text, &inputs.ctx.interp.home_binary),
            // The C++ asks the head target whether it is an imported
            // framework folder.
            Some(lib_target)
                if lib_target.is_framework_on_apple()
                    || is_imported_framework_folder(inputs, inputs.target) =>
            {
                crate::generator::target::full_path(
                    inputs.ctx,
                    lib_target,
                    inputs.config,
                    crate::generator::target::ArtifactType::Runtime,
                    false,
                )
            }
            Some(_) => continue,
        };
        let Some(fw) =
            crate::apple::split_framework_path(&lib_dir, crate::apple::FrameworkFormat::Relaxed)
        else {
            continue;
        };
        dirs.push(fw.framework_path());
    }
    dirs
}

/// `cmGeneratorTarget::IsImportedFrameworkFolderOnApple`.
fn is_imported_framework_folder(inputs: &Flags<'_, '_>, target: &Target) -> bool {
    target.platform.apple
        && target.imported
        && matches!(
            target.kind,
            TargetKind::StaticLibrary | TargetKind::SharedLibrary | TargetKind::UnknownLibrary
        )
        && crate::apple::is_path_to_framework(&crate::generator::target::full_path(
            inputs.ctx,
            target,
            inputs.config,
            crate::generator::target::ArtifactType::Runtime,
            false,
        ))
}

fn include_flags(inputs: &Flags<'_, '_>, dirs: &[String], system: &HashSet<String>) -> String {
    include_flags_in(inputs, dirs, system, false)
}

/// `cmLocalGenerator::GetIncludeFlags(..., forResponseFile)`.
fn include_flags_in(
    inputs: &Flags<'_, '_>,
    dirs: &[String],
    system: &HashSet<String>,
    response: bool,
) -> String {
    if inputs.lang.is_empty() {
        return String::new();
    }
    let system_dir = |dir: &str| system.contains(dir.trim_end_matches('/'));
    let prefix = inputs
        .var(&format!("CMAKE_INCLUDE_FLAG_{}", inputs.lang))
        .unwrap_or_default();
    let separator = inputs.var(&format!("CMAKE_INCLUDE_FLAG_SEP_{}", inputs.lang));
    let repeat = separator.is_none();
    let separator = separator.as_deref().unwrap_or(" ");
    let system_prefix = repeat
        .then(|| inputs.var(&format!("CMAKE_INCLUDE_SYSTEM_FLAG_{}", inputs.lang)))
        .flatten();
    let quote_paths = inputs.var("CMAKE_QUOTE_INCLUDE_PATHS").is_some();
    // cmLocalNinjaGenerator::ConvertToIncludeReference does not shorten
    // paths with spaces.
    let ninja = inputs
        .ctx
        .interp
        .get_def("CMAKE_GENERATOR")
        .is_none_or(|generator| generator.starts_with("Ninja"));
    let include_reference = |dir: &str| output_path(dir, response, !ninja);
    let fw_flag = if is_on_opt(inputs.var("APPLE").as_deref()) {
        inputs
            .lang_var("FRAMEWORK_SEARCH_FLAG")
            .filter(|flag| !flag.is_empty())
    } else {
        None
    };
    let sys_fw_flag = fw_flag
        .as_ref()
        .and_then(|_| inputs.lang_var("SYSTEM_FRAMEWORK_SEARCH_FLAG"));

    let mut flags = String::new();
    let mut flag_used = false;
    let mut used_system = false;
    let mut emitted = HashSet::new();
    let sorted = dirs
        .iter()
        .filter(|dir| !system_dir(dir))
        .chain(dirs.iter().filter(|dir| system_dir(dir)));
    for dir in sorted {
        if let Some(fw_flag) = fw_flag.as_deref()
            && crate::apple::is_path_to_framework(dir)
        {
            let fw_dir = crate::util::filename_path(dir);
            if emitted.insert(fw_dir.clone()) {
                if let Some(sys_fw) = sys_fw_flag.as_deref().filter(|_| system_dir(&fw_dir)) {
                    flags.push_str(sys_fw);
                } else {
                    flags.push_str(fw_flag);
                }
                flags.push_str(&include_reference(&fw_dir));
                flags.push(' ');
            }
            continue;
        }
        if !flag_used || repeat {
            if let Some(flag) = system_prefix.as_ref().filter(|_| system_dir(dir)) {
                used_system = true;
                flags.push_str(flag);
            } else {
                flags.push_str(&prefix);
            }
            flag_used = true;
        }
        let path = include_reference(dir);
        if quote_paths && !path.starts_with('"') {
            flags.push('"');
            flags.push_str(&path);
            flags.push('"');
        } else {
            flags.push_str(&path);
        }
        flags.push_str(separator);
    }
    if used_system
        && let Some(warning) = inputs.var(&format!(
            "CMAKE_INCLUDE_SYSTEM_FLAG_{}_WARNING",
            inputs.lang
        ))
    {
        flags.push_str(&warning);
    }
    if let Some(first) = separator.chars().next()
        && first != ' '
        && flags.ends_with(first)
    {
        flags.pop();
    }
    flags.trim_matches(cmake_space).to_owned()
}

/// Implicit dependencies from OBJECT_DEPENDS, before mapping to Ninja paths.
/// INTEGRATION: wire into ninja.rs once SourceInfo carries source props.
#[cfg(test)]
pub fn object_dependencies(properties: &Props) -> Vec<String> {
    expand_list(properties.get("OBJECT_DEPENDS").unwrap_or_default(), false)
        .into_iter()
        .map(|path| {
            if crate::util::is_full_path(&path) {
                crate::util::collapse_full_path(&path, "")
            } else {
                path
            }
        })
        .collect()
}

// ---------------------------------------------------------------------
// File API codemodel data (cmFileAPICodemodel.cxx CompileData fields).
// These mirror the target-level portions of GetTargetCompileFlags,
// GetTargetDefines, GetIncludeDirectories and GetPrecompileHeaders while
// preserving per-fragment backtraces.

/// One backtraced codemodel fragment: (value, backtrace).
pub(crate) type BtFrag = (String, Vec<crate::messages::Frame>);

/// `GetTargetCompileFlags` as codemodel "compileCommandFragments".
pub(crate) fn flag_fragments(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
) -> Vec<BtFrag> {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    let mut out = Vec::new();
    let blob = flags_blob(&inputs, "");
    if !blob.is_empty() {
        out.push((blob, Vec::new()));
    }
    let raw = inputs.prop("COMPILE_FLAGS").unwrap_or_default();
    if let Some(pattern) = inputs.lang_var("FLAG_REGEX") {
        if let Ok(regex) = crate::cmregex::Regex::new(&pattern) {
            for option in windows_command_line(raw)
                .into_iter()
                .filter(|option| regex.find(option).is_some())
            {
                out.push((option, Vec::new()));
            }
            for item in inputs.usage_items("COMPILE_OPTIONS") {
                if regex.find(&item.value).is_some() {
                    out.push((shell_flag(&item.value), ctx.backtrace(item.backtrace)));
                }
            }
        }
    } else {
        if !raw.trim_matches(cmake_space).is_empty() {
            out.push((raw.to_owned(), Vec::new()));
        }
        for item in inputs.usage_items("COMPILE_OPTIONS") {
            out.push((shell_flag(&item.value), ctx.backtrace(item.backtrace)));
        }
    }
    // cmLocalGenerator::AddCompileOptions honours --compile-no-warning-as-error.
    if !inputs.ctx.interp.ignore_compile_warning_as_error
        && is_on_opt(inputs.prop("COMPILE_WARNING_AS_ERROR"))
    {
        let mut w = String::new();
        inputs.append_feature(&mut w, "WARNING_AS_ERROR");
        if !w.is_empty() {
            out.push((w, Vec::new()));
        }
    }
    out
}

/// `GetTargetDefines` as codemodel "defines" (export macro first, then
/// usage definitions; std::set<BT> sorts by value, first insertion wins).
/// `cmGeneratorTarget::GetCompileDefinitions(result, config, language)`:
/// the evaluated COMPILE_DEFINITIONS usage requirements, in order, without
/// the generator-added export symbol and without de-duplication.
pub(crate) fn compile_definitions(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
) -> Vec<String> {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    inputs
        .usage_items("COMPILE_DEFINITIONS")
        .into_iter()
        .map(|item| item.value)
        .collect()
}

/// `AddInterfaceEntries(INTERFACE_<property>)` values of the linked targets.
pub(crate) fn interface_values(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    property: &str,
    lang: &str,
) -> Vec<String> {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    inputs
        .usage_items(property)
        .into_iter()
        .filter(|item| item.link_item.is_some())
        .map(|item| item.value)
        .collect()
}

/// The value of `cmStandardLevelResolver::GetCompileOptionDef`'s variable.
pub(crate) fn standard_option(ctx: &GenCtx, target: &Target, lang: &str) -> String {
    super::standard::compile_option(&Flags {
        ctx,
        target,
        config: "",
        lang,
    })
    .unwrap_or_default()
}

pub(crate) fn define_items(ctx: &GenCtx, target: &Target, config: &str, lang: &str) -> Vec<BtFrag> {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    let mut items: Vec<BtFrag> = Vec::new();
    if matches!(
        inputs.target.kind,
        TargetKind::SharedLibrary | TargetKind::ModuleLibrary
    ) || (inputs.target.kind == TargetKind::Executable
        && is_on_opt(inputs.prop("ENABLE_EXPORTS")))
    {
        let symbol = inputs
            .prop("DEFINE_SYMBOL")
            .map(str::to_owned)
            .unwrap_or_else(|| {
                crate::util::make_c_identifier(&format!("{}_EXPORTS", inputs.target.name))
            });
        for define in expand_list(&symbol, false) {
            items.push((define, Vec::new()));
        }
    }
    for item in inputs.usage_items("COMPILE_DEFINITIONS") {
        let value = item
            .value
            .strip_prefix("-D")
            .unwrap_or(&item.value)
            .to_owned();
        items.push((value, ctx.backtrace(item.backtrace)));
    }
    items.retain(|(d, _)| check_definition(d));
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items.dedup_by(|a, b| a.0 == b.0);
    items
}

/// `cmLocalGenerator::GetIncludeDirectories` as codemodel
/// "includes"/"frameworks" entries: (path, is_system, backtrace). The
/// defaults strip implicit directories, user-requested ones included.
pub(crate) fn include_items(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
) -> Vec<(String, bool, Vec<crate::messages::Frame>)> {
    include_directories_impl(ctx, target, config, lang, false, false)
}

/// `cmLocalGenerator::GetIncludeDirectories` with implicit directories
/// stripped, as used directly by extra generators.
pub(crate) fn include_items_stripped(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
) -> Vec<(String, bool, Vec<crate::messages::Frame>)> {
    include_directories_impl(ctx, target, config, lang, false, false)
}

/// `cmLocalGenerator::GetIncludeDirectoriesImplicit` without
/// `stripImplicitDirs`.
pub(crate) fn include_directories(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
    append_implicit: bool,
) -> Vec<(String, bool, Vec<crate::messages::Frame>)> {
    include_directories_impl(ctx, target, config, lang, append_implicit, true)
}

fn include_directories_impl(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
    append_implicit: bool,
    reemit_user_implicit: bool,
) -> Vec<(String, bool, Vec<crate::messages::Frame>)> {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    let search = IncludeSearch::new(&inputs);
    let system_dirs = system_include_dirs(&inputs);

    let mut users: Vec<(String, bool, Vec<crate::messages::Frame>)> = Vec::new();
    for item in inputs.usage_items("INCLUDE_DIRECTORIES") {
        if !item.raw && !crate::util::is_full_path(&item.value) && !crate::util::is_off(&item.value)
        {
            break;
        }
        let dir = if item.raw {
            item.value.clone()
        } else {
            unix_slashes(&item.value)
        };
        let system = item.system || system_dirs.contains(&dir);
        users.push((dir, system, ctx.backtrace(item.backtrace)));
    }
    // The framework include directories end the target's list.
    for dir in framework_includes(&inputs) {
        if !users.iter().any(|entry| entry.0 == dir) {
            let system = system_dirs.contains(&dir);
            users.push((dir, system, Vec::new()));
        }
    }

    let mut result: Vec<(String, bool, Vec<crate::messages::Frame>)> = Vec::new();
    let mut seen = HashSet::new();
    let mut emit =
        |entry: (String, bool, Vec<crate::messages::Frame>),
         result: &mut Vec<(String, bool, Vec<crate::messages::Frame>)>| {
            if seen.insert(entry.0.clone()) {
                result.push(entry);
            }
        };
    if is_on_opt(inputs.var("CMAKE_INCLUDE_CURRENT_DIR").as_deref()) {
        // MoveSystemIncludesToEnd asks IsSystemIncludeDirectory about these
        // entries too.
        let directory = &ctx.interp.makefiles[target.makefile];
        for dir in [&directory.binary_dir, &directory.source_dir] {
            emit(
                (dir.clone(), system_dirs.contains(dir), Vec::new()),
                &mut result,
            );
        }
    }
    if is_on_opt(
        inputs
            .var("CMAKE_INCLUDE_DIRECTORIES_PROJECT_BEFORE")
            .as_deref(),
    ) {
        for entry in &users {
            if !search.excludes(inputs.ctx, &entry.0)
                && (Path::new(&entry.0).starts_with(&ctx.interp.home_source)
                    || Path::new(&entry.0).starts_with(&ctx.interp.home_binary))
            {
                emit(entry.clone(), &mut result);
            }
        }
    }
    for entry in &users {
        if !search.excludes(inputs.ctx, &entry.0) {
            emit(entry.clone(), &mut result);
        }
    }
    // MoveSystemIncludesToEnd: non-system directories first, order kept.
    let (non_system, system): (Vec<_>, Vec<_>) = result.into_iter().partition(|e| !e.1);
    let mut result = non_system;
    result.extend(system);
    for dir in &search.standard {
        emit(
            (dir.clone(), system_dirs.contains(dir), Vec::new()),
            &mut result,
        );
    }
    // Re-emit user-requested dirs that are implicit when the caller wants
    // the unstripped codemodel view.  GetIncludeDirectories itself strips
    // these entries unless appendAllImplicitDirs is requested.
    if reemit_user_implicit {
        for entry in &users {
            if search.implicit_paths.contains(&real_path(&entry.0)) {
                emit(entry.clone(), &mut result);
            }
        }
    }
    if append_implicit {
        for dir in search.implicit_dirs {
            let system = system_dirs.contains(&dir);
            emit((dir, system, Vec::new()), &mut result);
        }
    }
    result
}

/// `cmGeneratorTarget::GetPrecompileHeaders` as codemodel
/// "precompileHeaders" entries.
pub(crate) fn pch_items(ctx: &GenCtx, target: &Target, config: &str, lang: &str) -> Vec<BtFrag> {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    inputs
        .usage_items("PRECOMPILE_HEADERS")
        .into_iter()
        .map(|item| (item.value, ctx.backtrace(item.backtrace)))
        .collect()
}

/// `cmGeneratorTarget::FlagClassification`. `FlagKind` only affects
/// classification upstream, not the build-database output.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlagCls {
    Execution,
    Private,
    Baseline,
    Location,
}

/// `cmGeneratorTarget::GetClassifiedFlagsForSource`. Only CXX is a supported
/// classified-flags language; other sources get an empty flag list.
///
/// `object_dir` is `gg->ConvertToOutputPath(support_dir + configdir)` — the
/// Ninja-relative object directory.
pub(crate) fn classified_flags_for_source(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    source: &SourceInfo,
    properties: &Props,
    object_dir: &str,
) -> Vec<(FlagCls, String)> {
    let lang = source.language.as_str();
    if lang != "CXX" {
        return Vec::new();
    }
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    let mut flags: Vec<(FlagCls, String)> = Vec::new();
    let mut define_flags: Vec<(FlagCls, String)> = Vec::new();
    let mut incl_flags: Vec<(FlagCls, String)> = Vec::new();
    let mut compile_flags: Vec<(FlagCls, String)> = Vec::new();

    // Compiler launchers are all execution flags.
    let launcher = super::rule::compiler_launcher_list(ctx, target, lang);
    for flag in unix_command_line(&launcher) {
        flags.push((FlagCls::Execution, flag));
    }

    // SourceVariables: object and dependency paths.
    let object_file_path = format!("{object_dir}/{}", source.object_name);
    let object_dir_shell = shell(object_dir);
    let object_file_dir = shell(&object_file_path);
    let (dependency_flags, dependency_file, dependency_target) = {
        let format = inputs
            .var(&format!("CMAKE_{lang}_DEPFILE_FORMAT"))
            .unwrap_or_default();
        let dep_flags = inputs
            .var(&format!("CMAKE_DEPFILE_FLAGS_{lang}"))
            .unwrap_or_default();
        if format != "msvc" && !dep_flags.is_empty() {
            let replace_ext = inputs
                .var(&format!("CMAKE_{lang}_DEPFILE_EXTENSION_REPLACE"))
                .is_some_and(|value| is_on(&value));
            let dep_path = if replace_ext {
                let name = source
                    .object_name
                    .rsplit_once('/')
                    .map_or(source.object_name.as_str(), |(_, name)| name);
                let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
                format!("{object_dir}/{stem}.d")
            } else {
                format!("{object_file_path}.d")
            };
            (dep_flags, shell(&dep_path), object_file_dir.clone())
        } else {
            (String::new(), String::new(), String::new())
        }
    };

    // Explicit language flags (AddExplicitLanguageFlags, CMP0119 NEW).
    let mut mf_flags = String::new();
    if let Some(language) = properties.get("LANGUAGE")
        && inputs.policy(119) == PolicyStatus::New
    {
        Flags {
            lang: language,
            ..inputs
        }
        .append_feature(&mut mf_flags, "EXPLICIT_LANGUAGE");
    }
    for flag in unix_command_line(&mf_flags) {
        flags.push((FlagCls::Baseline, flag));
    }

    // The PCH sources per architecture; the target flags of a PCH source
    // are filtered to its architecture.
    let mut pch_sources: Vec<(String, String)> = Vec::new();
    let mut filter_arch = String::new();
    for arch in crate::generator::pch::pch_archs(ctx, target, config, lang) {
        let pch_source = crate::generator::pch::pch_source(ctx, target, config, lang, &arch);
        if pch_source == source.path {
            filter_arch = arch.clone();
        }
        if !pch_source.is_empty() && !pch_sources.iter().any(|(path, _)| *path == pch_source) {
            pch_sources.push((pch_source, arch));
        }
    }

    // Target compile flags.
    for flag in unix_command_line(&target_flags(&inputs, &filter_arch)) {
        compile_flags.push((FlagCls::Baseline, flag));
    }
    // Define flags.
    for flag in unix_command_line(&render_defines(&inputs, &[target_define_names(&inputs)])) {
        define_flags.push((FlagCls::Baseline, flag));
    }
    // Include flags.
    for flag in unix_command_line(&include_flags(
        &inputs,
        &target_includes(&inputs),
        &system_include_dirs(&inputs),
    )) {
        incl_flags.push((FlagCls::Baseline, flag));
    }

    // Source-specific flags.
    let mut source_flags = String::new();
    if let Some(raw) = properties.get("COMPILE_FLAGS") {
        append(&mut source_flags, &inputs.eval(raw));
    }
    if let Some(options) = properties.get("COMPILE_OPTIONS") {
        append_options(&mut source_flags, expand_list(&inputs.eval(options), false));
    }
    for flag in unix_command_line(&source_flags) {
        compile_flags.push((FlagCls::Private, flag));
    }

    // Dependency tracking flags.
    if !dependency_flags.is_empty() {
        let expanded = super::rule::expand_rule_for_step(
            ctx,
            target,
            lang,
            super::rule::RuleStep::Compile,
            &dependency_flags,
            &[
                ("DEP_FILE", dependency_file.clone()),
                ("DEP_TARGET", dependency_target.clone()),
            ],
        );
        for flag in unix_command_line(&expanded) {
            compile_flags.push((FlagCls::Location, flag));
        }
    }

    // Precompiled headers.
    {
        let mut pch_flags = String::new();
        if !pch_sources.is_empty() && properties.get("SKIP_PRECOMPILE_HEADERS").is_none() {
            let options = match pch_sources.iter().find(|(path, _)| *path == source.path) {
                Some((_, arch)) => {
                    crate::generator::pch::pch_create_options(ctx, target, config, lang, arch)
                }
                None => crate::generator::pch::pch_use_options(ctx, target, config, lang, ""),
            };
            append_options(&mut pch_flags, expand_list(&inputs.eval(&options), false));
        }
        for flag in unix_command_line(&pch_flags) {
            compile_flags.push((FlagCls::Private, flag));
        }
    }

    // C++ module flags (BMI-only sources on non-normal targets).
    if target.synthetic || target.imported {
        let mut bmi_flags = String::new();
        if file_set_contains(ctx, target, config, &source.path, "CXX_MODULES") {
            if let Some(flag) = inputs
                .ctx
                .var(target.makefile, "CMAKE_CXX_MODULE_BMI_ONLY_FLAG")
            {
                let expanded = super::rule::expand_rule_for_step(
                    ctx,
                    target,
                    lang,
                    super::rule::RuleStep::Compile,
                    &flag,
                    &[("OBJECT", object_file_dir.clone())],
                );
                append_options(&mut bmi_flags, expand_list(&expanded, false));
            }
        }
        for flag in unix_command_line(&bmi_flags) {
            compile_flags.push((FlagCls::Location, flag));
        }
    }

    // The base compiler command line: placeholders mark where the flag
    // groups are spliced in.
    const PLACEHOLDER_DEFINES: &str = "__CMAKE_DEFINES";
    const PLACEHOLDER_INCLUDES: &str = "__CMAKE_INCLUDES";
    const PLACEHOLDER_FLAGS: &str = "__CMAKE_FLAGS";
    const PLACEHOLDER_SOURCE: &str = "__CMAKE_SOURCE";
    let source_path = shell(&source.path);
    let rule = inputs
        .var(&format!("CMAKE_{lang}_COMPILE_OBJECT"))
        .unwrap_or_default();
    let command = expand_list(&rule, false)
        .into_iter()
        .next()
        .unwrap_or_default();
    let expanded = super::rule::expand_rule_for_step(
        ctx,
        target,
        lang,
        super::rule::RuleStep::Compile,
        &command,
        &[
            ("TARGET_NAME", target.name.clone()),
            ("TARGET_TYPE", target.kind.type_name().to_owned()),
            ("TARGET_LABELS", target_labels(target)),
            ("LANGUAGE", lang.to_owned()),
            ("CONFIG", ctx.config.clone()),
            ("DEFINES", PLACEHOLDER_DEFINES.to_owned()),
            ("INCLUDES", PLACEHOLDER_INCLUDES.to_owned()),
            ("FLAGS", PLACEHOLDER_FLAGS.to_owned()),
            ("SOURCE", PLACEHOLDER_SOURCE.to_owned()),
            ("TARGET_PDB", String::new()),
            ("TARGET_COMPILE_PDB", String::new()),
            ("OBJECT", object_file_dir.clone()),
            ("OBJECT_DIR", object_dir_shell),
            ("OBJECT_FILE_DIR", object_file_dir),
            ("DEP_FILE", dependency_file),
            ("DEP_TARGET", dependency_target),
        ],
    );
    for flag in unix_command_line(&expanded) {
        match flag.as_str() {
            PLACEHOLDER_DEFINES => flags.extend(define_flags.iter().cloned()),
            PLACEHOLDER_INCLUDES => flags.extend(incl_flags.iter().cloned()),
            PLACEHOLDER_FLAGS => flags.extend(compile_flags.iter().cloned()),
            PLACEHOLDER_SOURCE => flags.push((FlagCls::Location, source_path.clone())),
            _ => {
                flags.push((FlagCls::Execution, flag));
            }
        }
    }

    flags
}

/// `cmGeneratorTarget::GetTargetLabelsString`.
fn target_labels(target: &Target) -> String {
    target
        .props
        .get("LABELS")
        .map_or_else(String::new, |v| v.replace(';', ","))
}

/// Whether the source's full path is a member of a file set of `kind`.
pub(crate) fn file_set_contains(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    path: &str,
    kind: &str,
) -> bool {
    let _ = config;
    for set in target.file_sets.values() {
        if set.kind != kind {
            continue;
        }
        for (file, _relative, _backtrace) in
            crate::generator::target::evaluate_file_set(ctx, target, set)
        {
            if crate::util::collapse_full_path(&file, "") == path {
                return true;
            }
        }
    }
    false
}
