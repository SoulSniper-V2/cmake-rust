//! Linux single-config Ninja flag assembly (cmLocalGenerator,
//! cmCommonTargetGenerator, cmNinjaTargetGenerator).

mod compile;
mod link;
mod rule;
pub(in crate::generator) mod standard;

pub(in crate::generator) use compile::CompileVars;
pub(crate) use compile::target_response_include_flags;
#[allow(unused_imports, reason = "consumed by the file API codemodel")]
pub(crate) use compile::{
    BtFrag, check_definition, compile_definitions, define_items, flag_fragments,
    include_directories, include_items, include_items_stripped, interface_values, pch_items,
    standard_option,
};
pub(crate) use compile::{FlagCls, classified_flags_for_source};
pub use compile::{
    SourceRuleFlags, compile_target_flags, compile_target_vars, compile_target_vars_for_arch,
    compile_vars_with_source_props, evaluate_extra_object_flags, source_define_flags,
    source_include_flags, source_rule_flags, target_compile_defines, visual_studio_compile_flags,
};
pub(super) use compile::{fortran_module_dir, fortran_preprocess, fortran_source_include};
pub use link::{
    cuda_compile_language_flags, device_link_flag_vars, link_dependency_file, link_flag_vars,
    link_language_flag_vars, makefile_link_flags, visual_studio_link_flags,
    visual_studio_linker_tool, xcode_link_options, xcode_lookup_flags,
};
pub(super) use rule::expand_placeholders;
pub use rule::{compiler_launcher, compiler_launcher_list, expand_rule};

// API pending the source-property and linked-target integrations below;
// kept visible to the oracle replay tests.
#[cfg(test)]
pub use compile::{compile_vars, object_dependencies};
pub(crate) use compile::{
    define_items as compile_define_items, include_items as compile_include_items,
};
pub use rule::{RuleStep, expand_rule_for_step};

use super::ctx::GenCtx;
use crate::messages::MessageType;
use crate::outconv::{FLAG_ALLOW_MAKE_VARIABLES, FLAG_WATCOM_WMAKE, NINJA_HOST, escape_for_shell};

thread_local! {
    static RULE_SHELL_FLAGS: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    static RULE_WINDOWS_SHELL: std::cell::Cell<bool> = const { std::cell::Cell::new(cfg!(windows)) };
    static RULE_MSYS_SHELL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Install the Makefile flavor's cmOutputConverter shell flags while a
/// Makefile generator expands its rules. Ninja keeps the NINJA_UNIX default.
pub(crate) fn set_rule_shell_flags(flags: u32, windows_shell: bool, msys_shell: bool) {
    RULE_SHELL_FLAGS.with(|cell| cell.set(Some(flags)));
    RULE_WINDOWS_SHELL.with(|cell| cell.set(windows_shell));
    RULE_MSYS_SHELL.with(|cell| cell.set(msys_shell));
}

fn rule_shell_flags() -> u32 {
    RULE_SHELL_FLAGS
        .with(|cell| cell.get())
        .unwrap_or(NINJA_HOST)
}

fn rule_windows_shell() -> bool {
    RULE_WINDOWS_SHELL.with(|cell| cell.get())
}

fn rule_msys_shell() -> bool {
    RULE_MSYS_SHELL.with(|cell| cell.get())
}
use crate::policy::PolicyStatus;
use crate::state::Target;
use crate::util::expand_list;

/// `cmLocalGenerator::ComputeTargetCompileFeatures` for every directory:
/// `cmGeneratorTarget::ComputeCompileFeatures` for each target and then each
/// configuration, resolving the entries before emitting build rules
/// (including targets that have no object rules).
pub(super) fn validate_compile_features(shared: &GenCtx) -> bool {
    for (index, makefile) in shared.interp.makefiles.iter().enumerate() {
        // The configurations of each directory (GetGeneratorConfigs).
        let local = shared.for_directory(index);
        let contexts: Vec<GenCtx> = local
            .configs
            .iter()
            .map(|config| local.for_config(config))
            .collect();
        for key in &makefile.targets {
            for ctx in &contexts {
                if !compute_compile_features(ctx, &shared.interp.ext.targets[key]) {
                    return false;
                }
            }
        }
    }
    true
}

/// `cmGeneratorTarget::ComputeCompileFeatures(config)`.
fn compute_compile_features(ctx: &GenCtx, target: &Target) -> bool {
    {
        // GetCompileFeatures uses AddInterfaceEntries with
        // IncludeRuntimeInterface::Yes even when no feature or interface
        // feature exists.  That is a full compile-use implementation lookup:
        // its language phase computes sources and therefore also touches the
        // link-use implementation.
        if super::target::can_compile_sources(target) {
            let query = super::link::Query::with_usage(ctx, &ctx.config, "", true);
            super::link::implementation_full(&query, target, false);
        }
        let items = usage_item_fragments(ctx, target, &ctx.config, "", "COMPILE_FEATURES");
        let debug = expand_list(
            &ctx.var_safe(target.makefile, "CMAKE_DEBUG_TARGET_PROPERTIES"),
            false,
        )
        .iter()
        .any(|prop| prop == "COMPILE_FEATURES");
        if debug {
            for group in items.chunk_by(|a, b| a.1 == b.1) {
                let mut text = format!("Used compile features for target {}:\n", target.name);
                for (feature, _) in group {
                    text.push_str(&format!(" * {feature}\n"));
                }
                ctx.message(MessageType::Log, group[0].1.clone(), text);
            }
        }
        for (feature, _) in items {
            let Some((lang, _)) = crate::commands::targets::compile_feature_language(&feature)
            else {
                ctx.error(
                    super::target::directory_backtrace(ctx, target.makefile),
                    format!(
                        "Specified unknown feature \"{feature}\" for target \"{}\".",
                        target.name
                    ),
                );
                return false;
            };
            // cmStandardLevelResolver::CheckCompileFeaturesAvailable, as
            // used by cmGeneratorTarget::ComputeCompileFeatures: features of
            // a language that is not enabled are permitted, but an enabled
            // compiler must advertise both a feature list and this feature.
            if !ctx
                .interp
                .langs
                .enabled
                .iter()
                .any(|enabled| enabled == lang)
            {
                continue;
            }
            let available = ctx.var(target.makefile, &format!("CMAKE_{lang}_COMPILE_FEATURES"));
            let id = ctx.var_safe(target.makefile, &format!("CMAKE_{lang}_COMPILER_ID"));
            let version = ctx.var_safe(target.makefile, &format!("CMAKE_{lang}_COMPILER_VERSION"));
            if available.as_deref().unwrap_or_default().is_empty() {
                ctx.error(
                    super::target::directory_backtrace(ctx, target.makefile),
                    format!("No known features for {lang} compiler\n\"{id}\"\nversion {version}."),
                );
                return false;
            }
            if !expand_list(&available.unwrap_or_default(), false)
                .iter()
                .any(|item| item == &feature)
            {
                ctx.error(
                    super::target::directory_backtrace(ctx, target.makefile),
                    format!(
                        "The compiler feature \"{feature}\" is not known to {lang} compiler\n\"{id}\"\nversion {version}."
                    ),
                );
                return false;
            }
        }
    }
    standard::record_language_standards(ctx, target, &ctx.config);
    // Source-resolution and usage-requirement diagnostics raised while
    // GetCompileFeatures evaluates its implementation are generation errors,
    // but they do not make cmGeneratorTarget::ComputeCompileFeatures itself
    // return false.  That result is reserved for the standard resolver's
    // feature errors (reported above).
    true
}

struct Flags<'a, 'i> {
    ctx: &'a GenCtx<'i>,
    target: &'a Target,
    config: &'a str,
    lang: &'a str,
}

impl Flags<'_, '_> {
    fn var(&self, name: &str) -> Option<String> {
        self.ctx.var(self.target.makefile, name)
    }

    fn lang_var(&self, suffix: &str) -> Option<String> {
        self.var(&format!("CMAKE_{}_{}", self.lang, suffix))
    }

    fn prop(&self, name: &str) -> Option<&str> {
        self.target.props.get(name)
    }

    fn eval(&self, value: &str) -> String {
        self.ctx.genex(value, Some(self.target), Some(self.lang))
    }

    fn usage(&self, property: &str) -> Vec<String> {
        match property {
            "INCLUDE_DIRECTORIES"
            | "COMPILE_DEFINITIONS"
            | "COMPILE_OPTIONS"
            | "COMPILE_FEATURES"
            | "LINK_OPTIONS"
            | "LINK_DIRECTORIES" => self
                .usage_items(property)
                .into_iter()
                .map(|item| item.value)
                .collect(),
            _ => self
                .prop(property)
                .map(|value| expand_list(&self.eval(value), false))
                .unwrap_or_default(),
        }
    }

    /// Direct entries plus linked targets' INTERFACE_* entries
    /// (cmGeneratorTarget::Get*Directories/Definitions/Options).
    fn usage_items(&self, property: &str) -> Vec<crate::genex::UsageItem> {
        if self.target.kind == crate::state::TargetKind::GlobalTarget {
            // A generator-created global target (only modelled transiently,
            // e.g. for the Eclipse include paths) links nothing: its own
            // property entries are the whole list.
            return self
                .target
                .provenance
                .get(property)
                .into_iter()
                .flatten()
                .flat_map(|entry| {
                    expand_list(&self.eval(&entry.0), false)
                        .into_iter()
                        .map(|value| crate::genex::UsageItem {
                            value,
                            link_item: None,
                            backtrace: None,
                            system: false,
                            raw: false,
                        })
                })
                .collect();
        }
        let key = self.ctx.target_key(self.target);
        let memo = format!("{key}\u{0}{property}\u{0}{}\u{0}{}", self.config, self.lang);
        if let Some(items) = self.ctx.usage.borrow().get(&memo) {
            return items.as_ref().clone();
        }
        let mut host = super::genex_host::CtxHost::new(self.ctx, self.target.makefile);
        let items =
            match crate::genex::target_usage(&mut host, &key, property, self.config, self.lang) {
                Ok(items) => items,
                Err(error) => {
                    if !error.quiet {
                        let mut backtrace = self.ctx.backtrace(error.backtrace);
                        if backtrace.is_empty() && error.expression.is_empty() {
                            // Usage-requirement diagnostics (e.g. relative
                            // INTERFACE_INCLUDE_DIRECTORIES) are issued by the
                            // head target's cmLocalGenerator::IssueMessage.
                            backtrace =
                                super::target::directory_backtrace(self.ctx, self.target.makefile);
                        }
                        self.ctx.genex_error(backtrace, &error);
                    }
                    Vec::new()
                }
            };
        let items = if property == "INCLUDE_DIRECTORIES" {
            self.add_swift_include_directories(self.add_ispc_include_directories(items))
        } else {
            items
        };
        if property == "INCLUDE_DIRECTORIES"
            && expand_list(
                &self
                    .ctx
                    .var_safe(self.target.makefile, "CMAKE_DEBUG_TARGET_PROPERTIES"),
                false,
            )
            .iter()
            .any(|item| item == "INCLUDE_DIRECTORIES")
        {
            // `processIncludeDirectories`: the LOG message groups each
            // property entry's newly used includes at the entry's backtrace.
            for group in items.chunk_by(|a, b| a.backtrace == b.backtrace) {
                let mut text = format!("Used includes for target {}:\n", self.target.name);
                for item in group {
                    text.push_str(&format!(" * {}\n", item.value));
                }
                self.ctx.message(
                    MessageType::Log,
                    self.ctx.backtrace(group[0].backtrace),
                    text,
                );
            }
        }
        self.ctx
            .usage
            .borrow_mut()
            .insert(memo, std::rc::Rc::new(items.clone()));
        items
    }

    /// The Swift part of `cmGeneratorTarget::GetIncludeDirectories`:
    /// directly linked Swift targets contribute their module directories
    /// after the ordinary include entries.
    fn add_swift_include_directories(
        &self,
        items: Vec<crate::genex::UsageItem>,
    ) -> Vec<crate::genex::UsageItem> {
        if self.lang != "Swift" {
            return items;
        }
        let mut items = items;
        for (link, dirs, backtrace) in
            super::link::swift_dependency_module_dirs(self.ctx, self.target, self.config)
        {
            let backtrace = (!backtrace.is_empty()).then(|| self.ctx.intern_backtrace(backtrace));
            for dir in dirs {
                items.push(crate::genex::UsageItem {
                    value: dir,
                    link_item: Some(link.clone()),
                    backtrace,
                    system: false,
                    raw: false,
                });
            }
        }
        items
    }

    /// The ISPC parts of `cmGeneratorTarget::GetIncludeDirectories` (for
    /// languages other than Swift and Fortran): a target compiling ISPC
    /// sources sees its own header directory first (not deduplicated), and
    /// each directly linked ISPC target's header directories come after the
    /// target's own entries, deduplicated with everything else.
    fn add_ispc_include_directories(
        &self,
        items: Vec<crate::genex::UsageItem>,
    ) -> Vec<crate::genex::UsageItem> {
        // Upstream runs this for every target that compiles sources, ISPC
        // enabled or not: the all-config compile languages, the compile-use
        // link implementation and the ISPC_HEADER_DIRECTORY DAG checker are
        // real (memoized, diagnosed) computations.
        if !super::target::can_compile_sources(self.target)
            || matches!(self.lang, "Swift" | "Fortran")
        {
            return items;
        }
        let compiles_ispc = {
            let configs = if self.ctx.multi_config {
                self.ctx.configs.clone()
            } else {
                vec![self.ctx.config.clone()]
            };
            configs.iter().any(|config| {
                super::target::sources(&self.ctx.for_config(config), self.target, config)
                    .iter()
                    .any(|source| source.language == "ISPC")
            })
        };
        let deps = super::link::ispc_dependency_include_dirs(self.ctx, self.target, self.config);
        if !compiles_ispc && deps.is_empty() {
            return items;
        }
        let item = |value: String, link_item: Option<String>| crate::genex::UsageItem {
            value,
            link_item,
            backtrace: None,
            system: false,
            raw: false,
        };
        let mut result = Vec::new();
        if compiles_ispc {
            let dir = match self.target.props.get("ISPC_HEADER_DIRECTORY") {
                Some(dir) => dir.to_owned(),
                None => super::target::object_directory(self.ctx, self.target, self.config),
            };
            let mut own = item(dir, None);
            own.raw = true;
            result.push(own);
        }
        let own_end = items
            .iter()
            .position(|entry| entry.link_item.is_some())
            .unwrap_or(items.len());
        let mut seen: std::collections::HashSet<String> =
            items[..own_end].iter().map(|e| e.value.clone()).collect();
        let mut rest = Vec::new();
        for (link, dirs) in deps {
            for dir in dirs {
                if seen.insert(dir.clone()) {
                    rest.push(item(dir, Some(link.clone())));
                }
            }
        }
        let mut items = items;
        let tail = items.split_off(own_end);
        result.extend(items);
        result.extend(rest);
        result.extend(
            tail.into_iter()
                .filter(|entry| seen.insert(entry.value.clone())),
        );
        result
    }

    /// `cmGeneratorTarget::IsSystemIncludeDirectory`'s sorted cache
    /// (`AddSystemIncludeCacheKey`) for this target, configuration and
    /// language.
    fn system_include_cache(&self) -> std::rc::Rc<Vec<String>> {
        let key = self.ctx.target_key(self.target);
        let memo = format!(
            "{key}\u{0}SYSTEM_INCLUDE_CACHE\u{0}{}\u{0}{}",
            self.config, self.lang
        );
        if let Some(items) = self.ctx.usage.borrow().get(&memo) {
            return std::rc::Rc::new(items.iter().map(|item| item.value.clone()).collect());
        }
        let mut host = super::genex_host::CtxHost::new(self.ctx, self.target.makefile);
        let dirs =
            crate::genex::system_include_directories(&mut host, &key, self.config, self.lang)
                .unwrap_or_default();
        let items: Vec<crate::genex::UsageItem> = dirs
            .iter()
            .map(|value| crate::genex::UsageItem {
                value: value.clone(),
                link_item: None,
                backtrace: None,
                system: true,
                raw: false,
            })
            .collect();
        self.ctx
            .usage
            .borrow_mut()
            .insert(memo, std::rc::Rc::new(items));
        std::rc::Rc::new(dirs)
    }

    fn policy(&self, index: usize) -> PolicyStatus {
        super::target::target_policy(self.ctx, self.target, index)
    }

    /// `cmake::IssueMessage(FATAL_ERROR, text)` without a backtrace.
    fn error(&self, text: impl Into<String>) {
        self.ctx.error(Vec::new(), text);
    }

    /// `cmLocalGenerator::IssueMessage`: at the target directory's backtrace.
    fn local_error(&self, text: impl Into<String>) {
        self.ctx.error(
            super::target::directory_backtrace(self.ctx, self.target.makefile),
            text,
        );
    }

    /// `local_error`, unless an error came before it
    /// (`cmSystemTools::GetErrorOccurredFlag`).
    fn first_error(&self, text: impl Into<String>) {
        if !self.ctx.interp.ext.generate_failed && !self.ctx.has_error() {
            self.local_error(text);
        }
    }

    fn config_flags(&self, name: &str) -> String {
        let mut result = self.var(name).unwrap_or_default();
        if result.trim_matches(cmake_space).is_empty() {
            result.clear();
        }
        if !self.config.is_empty()
            && let Some(value) = self.var(&format!("{name}_{}", self.config.to_ascii_uppercase()))
        {
            append(&mut result, &value);
        }
        result
    }

    fn language_flags(&self, linking: bool) -> String {
        let mut flags = self.config_flags(&format!("CMAKE_{}_FLAGS", self.lang));
        if !linking
            || self
                .lang_var("LINK_WITH_STANDARD_COMPILE_OPTION")
                .is_some_and(|value| crate::util::is_on(&value))
        {
            standard::append_standard(self, &mut flags);
        }
        self.language_flags_tail(&mut flags, linking);
        if self.ipo_enabled() {
            self.append_feature(&mut flags, "IPO");
        }
        flags
    }

    /// The `AddLanguageFlags` tail after the language standard option:
    /// compiler-ABI flag additions (Clang VFS overlay, MSVC runtime
    /// library/checks/debug format, Watcom runtime library).
    fn language_flags_tail(&self, flags: &mut String, linking: bool) {
        let mut compiler_id = self.lang_var("COMPILER_ID").unwrap_or_default();
        let mut simulate_id = self.lang_var("SIMULATE_ID").unwrap_or_default();
        if self.lang == "RC"
            && self
                .var("CMAKE_RC_COMPILER")
                .is_some_and(|rc| rc.contains("llvm-rc"))
        {
            let c_id = self.var("CMAKE_C_COMPILER_ID").unwrap_or_default();
            if !c_id.is_empty() {
                compiler_id = c_id;
                simulate_id = self.var("CMAKE_C_SIMULATE_ID").unwrap_or_default();
            } else {
                compiler_id = self.var("CMAKE_CXX_COMPILER_ID").unwrap_or_default();
                simulate_id = self.var("CMAKE_CXX_SIMULATE_ID").unwrap_or_default();
            }
        }
        let msvc_abi = compiler_id == "MSVC" || simulate_id == "MSVC";
        let watcom_abi = compiler_id == "OpenWatcom" || simulate_id == "OpenWatcom";

        if self.lang == "Swift" {
            // cmLocalGenerator::AddLanguageFlags: the version flag is added
            // for both compile and link steps with compilers new enough.
            if let Some(version) = self.prop("Swift_LANGUAGE_VERSION") {
                let compiler_version = self.var("CMAKE_Swift_COMPILER_VERSION").unwrap_or_default();
                if crate::util::version_compare(
                    crate::util::CompareOp::GreaterEqual,
                    &compiler_version,
                    "4.2",
                ) {
                    append(flags, &format!("-swift-version {version}"));
                }
            }
        }
        if self.lang == "CUDA" {
            self.add_cuda_architecture_flags(flags, linking);
            self.add_cuda_toolkit_flags(flags);
        } else if self.lang == "HIP" {
            self.add_hip_architecture_flags(flags, linking);
        } else if self.lang == "ISPC" {
            self.add_ispc_target_flags(flags);
        }

        // CMAKE_CLANG_VFS_OVERLAY for Clang compilers.
        if compiler_id == "Clang"
            && let Some(overlay) = self.var("CMAKE_CLANG_VFS_OVERLAY")
        {
            if simulate_id == "MSVC" {
                append_options(
                    flags,
                    [
                        "-Xclang".to_owned(),
                        "-ivfsoverlay".to_owned(),
                        "-Xclang".to_owned(),
                        overlay,
                    ],
                );
            } else {
                append_options(flags, ["-ivfsoverlay".to_owned(), overlay]);
            }
        }

        // MSVC runtime library selection, activated by a default.
        if self
            .var("CMAKE_MSVC_RUNTIME_LIBRARY_DEFAULT")
            .is_some_and(|value| !value.is_empty())
        {
            let value = self
                .prop("MSVC_RUNTIME_LIBRARY")
                .map(str::to_owned)
                .or_else(|| self.var("CMAKE_MSVC_RUNTIME_LIBRARY_DEFAULT"))
                .unwrap_or_default();
            let value = self.eval(&value);
            if !value.is_empty() {
                if let Some(options) =
                    self.lang_var(&format!("COMPILE_OPTIONS_MSVC_RUNTIME_LIBRARY_{value}"))
                {
                    append_options(flags, expand_list(&options, false));
                } else if msvc_abi {
                    self.first_error(format!(
                        "MSVC_RUNTIME_LIBRARY value '{value}' not known for this {} compiler.",
                        self.lang
                    ));
                }
            }
        }

        // Watcom runtime library selection, activated by a default.
        if self
            .var("CMAKE_WATCOM_RUNTIME_LIBRARY_DEFAULT")
            .is_some_and(|value| !value.is_empty())
        {
            let value = self
                .prop("WATCOM_RUNTIME_LIBRARY")
                .map(str::to_owned)
                .or_else(|| self.var("CMAKE_WATCOM_RUNTIME_LIBRARY_DEFAULT"))
                .unwrap_or_default();
            let value = self.eval(&value);
            if !value.is_empty() {
                if let Some(options) =
                    self.lang_var(&format!("COMPILE_OPTIONS_WATCOM_RUNTIME_LIBRARY_{value}"))
                {
                    append_options(flags, expand_list(&options, false));
                } else if watcom_abi {
                    self.first_error(format!(
                        "WATCOM_RUNTIME_LIBRARY value '{value}' not known for this {} compiler.",
                        self.lang
                    ));
                }
            }
        }

        // MSVC runtime checks, activated by a default.
        if self
            .var("CMAKE_MSVC_RUNTIME_CHECKS_DEFAULT")
            .is_some_and(|value| !value.is_empty())
        {
            let value = self
                .prop("MSVC_RUNTIME_CHECKS")
                .map(str::to_owned)
                .or_else(|| self.var("CMAKE_MSVC_RUNTIME_CHECKS_DEFAULT"))
                .unwrap_or_default();
            let mut checks = expand_list(&self.eval(&value), false);
            checks.sort_unstable();
            checks.dedup();
            // RTC1/RTCsu VS GUI workaround.
            if checks.iter().any(|c| c == "RTCsu")
                || (checks.iter().any(|c| c == "StackFrameErrorCheck")
                    && checks.iter().any(|c| c == "UninitializedVariable"))
            {
                checks.retain(|c| {
                    !matches!(
                        c.as_str(),
                        "StackFrameErrorCheck" | "UninitializedVariable" | "RTCsu"
                    )
                });
                checks.push("RTCsu".to_owned());
            }
            for check in checks {
                if let Some(options) =
                    self.lang_var(&format!("COMPILE_OPTIONS_MSVC_RUNTIME_CHECKS_{check}"))
                {
                    append_options(flags, expand_list(&options, false));
                } else if msvc_abi {
                    self.first_error(format!(
                        "MSVC_RUNTIME_CHECKS value '{check}' not known for this {} compiler.",
                        self.lang
                    ));
                }
            }
        }

        // MSVC debug information format (CMP0141-activated by a default).
        if let Some(format_name) = self.msvc_debug_format_name()
            && !format_name.is_empty()
        {
            if let Some(options) = self.lang_var(&format!(
                "COMPILE_OPTIONS_MSVC_DEBUG_INFORMATION_FORMAT_{format_name}"
            )) {
                append_options(flags, expand_list(&options, false));
            } else if msvc_abi {
                self.first_error(format!(
                    "MSVC_DEBUG_INFORMATION_FORMAT value '{format_name}' not known for this {} compiler.",
                    self.lang
                ));
            }
        }
    }

    /// `cmGeneratorTarget::AddCUDAArchitectureFlags`.
    fn add_cuda_architecture_flags(&self, flags: &mut String, linking: bool) {
        let arch = self.prop("CUDA_ARCHITECTURES").unwrap_or_default();
        if arch.is_empty() {
            let policy = crate::policy::index_of("CMP0104")
                .map(|index| self.policy(index))
                .unwrap_or(PolicyStatus::Warn);
            match policy {
                PolicyStatus::Warn => {
                    if !self.ctx.interp.in_try_compile {
                        self.ctx.warning(
                            super::target::directory_backtrace(self.ctx, self.target.makefile),
                            format!(
                                "{}\nCUDA_ARCHITECTURES is empty for target \"{}\".",
                                crate::policy::policy_warning(
                                    crate::policy::index_of("CMP0104").unwrap()
                                ),
                                self.target.name
                            ),
                        );
                    }
                }
                PolicyStatus::Old => {}
                PolicyStatus::New => {
                    self.local_error(format!(
                        "CUDA_ARCHITECTURES is empty for target \"{}\".",
                        self.target.name
                    ));
                }
            }
        }
        if crate::util::is_off(arch) {
            return;
        }
        self.add_cuda_architecture_flags_impl(flags, linking, "CUDA", arch.to_owned());
    }

    /// `cmGeneratorTarget::AddCUDAArchitectureFlagsImpl` (shared by CUDA and
    /// HIP on the NVIDIA platform).
    fn add_cuda_architecture_flags_impl(
        &self,
        flags: &mut String,
        linking: bool,
        lang: &str,
        mut arch: String,
    ) {
        let compiler = self
            .var(&format!("CMAKE_{lang}_COMPILER_ID"))
            .unwrap_or_default();
        let version = self
            .var(&format!("CMAKE_{lang}_COMPILER_VERSION"))
            .unwrap_or_default();
        let ipo = self.ipo_enabled();
        let nvidia_at_least =
            |minimum: &str| compiler == "NVIDIA" && version_at_least(&version, minimum);

        if arch == "all" || arch == "all-major" {
            if nvidia_at_least("11.5") {
                flags.push_str(&format!(" -arch={arch}"));
                return;
            }
            let key = if arch == "all" {
                format!("CMAKE_{lang}_ARCHITECTURES_ALL")
            } else {
                format!("CMAKE_{lang}_ARCHITECTURES_ALL_MAJOR")
            };
            arch = self.var(&key).unwrap_or_default();
        } else if arch == "native" {
            let native = self
                .var(&format!("CMAKE_{lang}_ARCHITECTURES_NATIVE"))
                .unwrap_or_default();
            if native.is_empty() {
                self.local_error(format!(
                    "{lang}_ARCHITECTURES is set to \"native\", but no NVIDIA GPU was detected."
                ));
            }
            if nvidia_at_least("11.6") {
                flags.push_str(" -arch=native");
                return;
            }
            arch = native;
        }

        #[derive(Default)]
        struct CudaArchitecture {
            name: String,
            real: bool,
            virtual_: bool,
        }
        let mut architectures = Vec::new();
        for option in expand_list(&arch, false) {
            let mut architecture = CudaArchitecture {
                real: true,
                virtual_: true,
                ..CudaArchitecture::default()
            };
            let (name, specifier) = option
                .split_once('-')
                .map_or((option.as_str(), None), |(name, specifier)| {
                    (name, Some(specifier))
                });
            architecture.name = name.to_owned();
            if let Some(specifier) = specifier {
                match specifier {
                    "real" => {
                        architecture.real = true;
                        architecture.virtual_ = false;
                    }
                    "virtual" => {
                        architecture.real = false;
                        architecture.virtual_ = true;
                    }
                    _ => self.local_error(format!(
                        "Unknown CUDA architecture specifier \"{specifier}\"."
                    )),
                }
            }
            architectures.push(architecture);
        }

        if compiler == "NVIDIA" {
            if ipo
                && linking
                && let Some(ipo_flags) = self.var(&format!("CMAKE_{lang}_LINK_OPTIONS_IPO"))
            {
                flags.push_str(&ipo_flags);
            }
            for architecture in architectures {
                flags.push_str(&format!(
                    " \"--generate-code=arch=compute_{},code=[",
                    architecture.name
                ));
                if architecture.virtual_ {
                    flags.push_str(&format!("compute_{}", architecture.name));
                    if ipo || architecture.real {
                        flags.push(',');
                    }
                }
                if ipo {
                    if linking {
                        flags.push_str(&format!("sm_{}", architecture.name));
                    } else {
                        flags.push_str(&format!("lto_{}", architecture.name));
                    }
                } else if architecture.real {
                    flags.push_str(&format!("sm_{}", architecture.name));
                }
                flags.push_str("]\"");
            }
        } else if compiler == "Clang" && !linking {
            for architecture in architectures {
                flags.push_str(&format!(" --cuda-gpu-arch=sm_{}", architecture.name));
                if !architecture.real {
                    self.ctx.warning(
                        super::target::directory_backtrace(self.ctx, self.target.makefile),
                        "Clang doesn't support disabling CUDA real code generation.",
                    );
                }
                if !architecture.virtual_ {
                    flags.push_str(&format!(" --no-cuda-include-ptx=sm_{}", architecture.name));
                }
            }
        }
    }

    /// `cmGeneratorTarget::AddCUDAToolkitFlags`.
    fn add_cuda_toolkit_flags(&self, flags: &mut String) {
        if self.var("CMAKE_CUDA_COMPILER_ID").as_deref() == Some("Clang") {
            let root = self
                .var("CMAKE_CUDA_COMPILER_LIBRARY_ROOT")
                .unwrap_or_default();
            if !root.is_empty() {
                flags.push_str(" --cuda-path=");
                flags.push_str(&shell_with_make_vars(&root));
            }
        }
    }

    /// `cmGeneratorTarget::AddISPCTargetFlags`.
    fn add_ispc_target_flags(&self, flags: &mut String) {
        let arch = self.prop("ISPC_INSTRUCTION_SETS").unwrap_or_default();
        // If ISPC_INSTRUCTION_SETS is false no architectures are added.
        if crate::util::is_off(arch) {
            return;
        }
        if self.var("CMAKE_ISPC_COMPILER_ID").as_deref() == Some("Intel") {
            let targets = expand_list(arch, false);
            if !targets.is_empty() {
                flags.push_str(&format!(" --target={}", targets.join(",")));
            }
        }
    }

    /// `cmGeneratorTarget::AddHIPArchitectureFlags`.
    fn add_hip_architecture_flags(&self, flags: &mut String, linking: bool) {
        let arch = self.prop("HIP_ARCHITECTURES").unwrap_or_default();
        if arch.is_empty() {
            self.local_error(format!(
                "HIP_ARCHITECTURES is empty for target \"{}\".",
                self.target.name
            ));
        }
        if crate::util::is_off(arch) {
            return;
        }
        if self.var("CMAKE_HIP_PLATFORM").as_deref() == Some("nvidia") {
            self.add_cuda_architecture_flags_impl(flags, linking, "HIP", arch.to_owned());
            return;
        }
        for option in expand_list(arch, false) {
            flags.push_str(&format!(" --offload-arch={option}"));
        }
    }

    /// `cmLocalGenerator::GetMSVCDebugFormatName`.
    fn msvc_debug_format_name(&self) -> Option<String> {
        let default = self.var("CMAKE_MSVC_DEBUG_INFORMATION_FORMAT_DEFAULT")?;
        if default.is_empty() {
            return None;
        }
        let value = self
            .prop("MSVC_DEBUG_INFORMATION_FORMAT")
            .map(str::to_owned)
            .unwrap_or(default);
        Some(self.eval(&value))
    }

    /// `cmGeneratorTarget::GetAppleArchs` (EmitUniversalBinaryFlags is
    /// always on for the Ninja generators).
    fn apple_archs(&self) -> Vec<String> {
        if !self.target.platform.apple {
            return Vec::new();
        }
        let archs = if self.config.is_empty() {
            self.prop("OSX_ARCHITECTURES")
        } else {
            self.prop(&format!(
                "OSX_ARCHITECTURES_{}",
                self.config.to_ascii_uppercase()
            ))
            .or_else(|| self.prop("OSX_ARCHITECTURES"))
        };
        let archs = archs
            .map(|archs| expand_list(archs, false))
            .unwrap_or_default();
        // Fall back to a default architecture if no compiler target is set.
        if !archs.is_empty()
            || self
                .lang_var("COMPILER_TARGET")
                .is_some_and(|target| !target.is_empty())
        {
            return archs;
        }
        self.var("_CMAKE_APPLE_ARCHS_DEFAULT")
            .map(|archs| expand_list(&archs, false))
            .unwrap_or_default()
    }

    /// `cmLocalGenerator`'s `AppleArchSysroots` map from its constructor.
    fn apple_arch_sysroots(&self) -> std::collections::BTreeMap<String, String> {
        let mut map = std::collections::BTreeMap::new();
        let Some(sysroots) = self.var("CMAKE_APPLE_ARCH_SYSROOTS") else {
            return map;
        };
        let archs_text = self.var("CMAKE_OSX_ARCHITECTURES").unwrap_or_default();
        let archs = expand_list(&archs_text, false);
        let roots = expand_list(&sysroots, true);
        if archs.len() == roots.len() {
            for (arch, root) in archs.into_iter().zip(roots) {
                map.insert(arch, root);
            }
        } else {
            // The constructor issues this once per directory.
            let key = format!("apple-arch-sysroots:{}", self.target.makefile);
            if self
                .ctx
                .memo
                .borrow_mut()
                .insert(key, String::new())
                .is_none()
            {
                self.local_error(format!(
                    "CMAKE_APPLE_ARCH_SYSROOTS:\n  {sysroots}\nis not the same length as CMAKE_OSX_ARCHITECTURES:\n  {archs_text}"
                ));
            }
        }
        map
    }

    /// `cmLocalGenerator::AllAppleArchSysrootsAreTheSame`.
    fn all_apple_arch_sysroots_same(
        sysroots: &std::collections::BTreeMap<String, String>,
        archs: &[String],
        sysroot: Option<&str>,
    ) -> bool {
        let Some(sysroot) = sysroot else {
            return false;
        };
        archs.iter().all(|arch| {
            let arch_sysroot = sysroots.get(arch.as_str()).map_or("", String::as_str);
            crate::util::is_off(arch_sysroot) || sysroot == arch_sysroot
        })
    }

    /// `cmLocalGenerator::AddArchitectureFlags`.
    fn add_architecture_flags(&self, flags: &mut String, filter_arch: &str) {
        // Xcode supplies the architecture, SDK and deployment target itself.
        if !self.target.platform.apple
            || self.ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode")
        {
            return;
        }
        let archs = self.apple_archs();
        if !archs.is_empty() && matches!(self.lang, "C" | "CXX" | "OBJC" | "OBJCXX" | "ASM") {
            for arch in &archs {
                if filter_arch.is_empty() || filter_arch == arch {
                    flags.push_str(" -arch ");
                    flags.push_str(arch);
                }
            }
        }

        let mut sysroot = self.var("CMAKE_OSX_SYSROOT");
        if sysroot.as_deref().is_none_or(str::is_empty)
            && self
                .lang_var("COMPILER_APPLE_SYSROOT_REQUIRED")
                .is_some_and(|value| crate::util::is_on(&value))
        {
            sysroot = self.var("_CMAKE_OSX_SYSROOT_PATH");
        }
        if sysroot.as_deref() == Some("/") {
            sysroot = None;
        }
        if let Some(sysroot_flag) = self
            .lang_var("SYSROOT_FLAG")
            .filter(|flag| !flag.is_empty())
        {
            let arch_sysroots = self.apple_arch_sysroots();
            if !arch_sysroots.is_empty()
                && !Self::all_apple_arch_sysroots_same(&arch_sysroots, &archs, sysroot.as_deref())
            {
                for arch in &archs {
                    let arch_sysroot = arch_sysroots.get(arch.as_str()).map_or("", String::as_str);
                    if crate::util::is_off(arch_sysroot) {
                        continue;
                    }
                    if filter_arch.is_empty() || filter_arch == arch {
                        flags.push_str(&format!(" -Xarch_{arch} "));
                        // Combine sysroot flag and path to work with -Xarch.
                        flags.push_str(&shell_with_make_vars(&format!(
                            "{sysroot_flag}{arch_sysroot}"
                        )));
                    }
                }
            } else if let Some(sysroot) = sysroot.as_deref().filter(|value| !value.is_empty()) {
                flags.push(' ');
                flags.push_str(&sysroot_flag);
                flags.push(' ');
                flags.push_str(&shell_with_make_vars(sysroot));
            }
        }

        if let Some(deployment_target) = self
            .var("CMAKE_OSX_DEPLOYMENT_TARGET")
            .filter(|value| !value.is_empty())
            && let Some(flag) = self
                .lang_var("OSX_DEPLOYMENT_TARGET_FLAG")
                .filter(|value| !value.is_empty())
            // CMAKE_<LANG>_COMPILER_TARGET overrides a --target= for
            // CMAKE_OSX_DEPLOYMENT_TARGET, e.g., for visionOS.
            && (!deployment_target.starts_with("--target=")
                || self
                    .lang_var("COMPILER_TARGET")
                    .is_none_or(|value| value.is_empty()))
        {
            let mut flag = flag;
            // Add the deployment target architecture to the flag, if needed.
            // This placeholder is meant for visionOS, so default to arm64
            // unless only non-arm64 archs are given.
            if let Some(pos) = flag.find("<ARCH>") {
                let arch = if archs.is_empty() || archs.iter().any(|arch| arch == "arm64") {
                    "arm64"
                } else {
                    archs[0].as_str()
                };
                flag = format!("{}{arch}{}", &flag[..pos], &flag[pos + "<ARCH>".len()..]);
            }
            // Add the deployment target version to the flag.
            if let Some(pos) = flag.find("<VERSION_MIN>") {
                flag = format!(
                    "{}{deployment_target}{}",
                    &flag[..pos],
                    &flag[pos + "<VERSION_MIN>".len()..]
                );
            } else {
                flag.push_str(&deployment_target);
            }
            flags.push(' ');
            flags.push_str(&flag);
        }
    }

    fn append_feature(&self, flags: &mut String, feature: &str) {
        if let Some(options) = self.lang_var(&format!("COMPILE_OPTIONS_{feature}")) {
            append_options(flags, expand_list(&options, false));
        }
    }

    /// `cmGeneratorTarget::IsIPOOn`: CMP0069 gating with the same
    /// warn-once and error diagnostics as upstream.
    fn ipo_enabled(&self) -> bool {
        let configured = format!(
            "INTERPROCEDURAL_OPTIMIZATION_{}",
            self.config.to_ascii_uppercase()
        );
        let enabled = self
            .prop(&configured)
            .filter(|_| !self.config.is_empty())
            .or_else(|| self.prop("INTERPROCEDURAL_OPTIMIZATION"));
        if !crate::util::is_on_opt(enabled)
            || !matches!(self.lang, "C" | "CXX" | "CUDA" | "Fortran")
        {
            return false;
        }
        let memo_key = format!("cmp0069:{}:{}", self.target.makefile, self.target.name);
        match self.policy(69) {
            PolicyStatus::Old | PolicyStatus::Warn => {
                if self
                    .var(&format!("_CMAKE_{}_IPO_LEGACY_BEHAVIOR", self.lang))
                    .is_some_and(|value| crate::util::is_on(&value))
                {
                    return true;
                }
                if self.ctx.memo.borrow().contains_key(&memo_key) {
                    return false;
                }
                if self.policy(69) == PolicyStatus::Warn && !self.ctx.interp.in_try_compile {
                    self.ctx.memo.borrow_mut().insert(memo_key, String::new());
                    self.ctx.warning(
                        self.target.backtrace.clone(),
                        format!(
                            "{}\nINTERPROCEDURAL_OPTIMIZATION property will be ignored for target '{}'.",
                            crate::commands::target::policy_warning("CMP0069"),
                            self.target.name,
                        ),
                    );
                }
                false
            }
            PolicyStatus::New => {
                // The Ninja generator is always IPO-capable
                // (`cmGlobalNinjaGenerator::IsIPOSupported`).
                let message = if !self
                    .var(&format!("_CMAKE_{}_IPO_SUPPORTED_BY_CMAKE", self.lang))
                    .is_some_and(|value| crate::util::is_on(&value))
                {
                    Some("CMake doesn't support IPO for current compiler")
                } else if !self
                    .var(&format!(
                        "_CMAKE_{}_IPO_MAY_BE_SUPPORTED_BY_COMPILER",
                        self.lang
                    ))
                    .is_some_and(|value| crate::util::is_on(&value))
                {
                    Some("Compiler doesn't support IPO")
                } else {
                    None
                };
                let Some(message) = message else {
                    return true;
                };
                if self.ctx.memo.borrow().contains_key(&memo_key) {
                    return false;
                }
                self.ctx.memo.borrow_mut().insert(memo_key, String::new());
                self.ctx
                    .error(self.target.backtrace.clone(), message.to_owned());
                false
            }
        }
    }

    fn pic(&self) -> Option<bool> {
        super::compatible::pic(self.ctx, self.target, self.config).or_else(|| {
            matches!(
                self.target.kind,
                crate::state::TargetKind::SharedLibrary | crate::state::TargetKind::ModuleLibrary
            )
            .then_some(true)
        })
    }
}

fn version_at_least(version: &str, minimum: &str) -> bool {
    let parse = |text: &str| {
        text.split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let mut actual = parse(version);
    let mut required = parse(minimum);
    let len = actual.len().max(required.len());
    actual.resize(len, 0);
    required.resize(len, 0);
    actual >= required
}

fn cmake_space(ch: char) -> bool {
    ch.is_ascii_whitespace() || ch == '\u{b}'
}

pub(crate) fn append(flags: &mut String, text: &str) {
    // cmLocalUnixMakefileGenerator3::AppendFlags: WMake needs escaped
    // double quotes in flags collapsed before they are appended.  The
    // Makefile generator installs its flavor flags in RULE_SHELL_FLAGS;
    // Ninja and the other generators keep their own flags and are unaffected.
    let watcom_unescaped;
    let text = if rule_shell_flags() & FLAG_WATCOM_WMAKE != 0 && text.contains("\\\"") {
        watcom_unescaped = text.replace("\\\"", "\"");
        watcom_unescaped.as_str()
    } else {
        text
    };
    if !text.trim_matches(cmake_space).is_empty() {
        if !flags.is_empty() {
            flags.push(' ');
        }
        flags.push_str(text);
    }
}

pub(crate) fn shell(text: &str) -> String {
    escape_for_shell(text, rule_shell_flags())
}

fn shell_with_make_vars(text: &str) -> String {
    escape_for_shell(text, rule_shell_flags() | FLAG_ALLOW_MAKE_VARIABLES)
}

/// Shell conversion for a path-like rule replacement. Escaping alone does
/// not rewrite directory separators; cmOutputConverter performs that step
/// only when converting a path to the shell output format.
pub(super) fn shell_path_with_make_vars(text: &str) -> String {
    output_path(text, false, true)
}

/// `cmOutputConverter::ConvertToOutputFormat`, or with `existing`
/// `ConvertToOutputForExisting`, in the SHELL format, or with `response` the
/// RESPONSE format used for include response files: no directory separator
/// conversion, no make variables, and hyphens are quoted
/// (Shell_Flag_IsResponse).
pub(super) fn output_path(text: &str, response: bool, existing: bool) -> String {
    let mut converted = text.to_owned();
    // ConvertDirectorySeparatorsForShell applies to the SHELL format only.
    if !response && rule_msys_shell() && converted.len() > 2 && converted.as_bytes()[1] == b':' {
        let drive = converted[..1].to_owned();
        converted.replace_range(..2, &format!("/{drive}"));
    }
    if rule_windows_shell() && !response {
        converted = converted.replace('/', "\\");
    }
    if existing
        && rule_windows_shell()
        && converted.contains([' ', '#'])
        && crate::platform::file_exists(&converted)
    {
        converted = crate::platform::short_path(&converted);
    }
    if response {
        return escape_for_shell(
            &converted,
            rule_shell_flags() | crate::outconv::FLAG_IS_RESPONSE,
        );
    }
    shell_with_make_vars(&converted)
}

/// `cmLocalGenerator::AppendFlagEscape`'s escaping.
pub(crate) fn shell_flag(text: &str) -> String {
    escape_for_shell(text, rule_shell_flags() | unescape_configuration())
}

/// `IsNinjaMulti`: a Multi-Config command line may refer to the
/// configuration through `${CONFIGURATION}`.
pub(crate) fn unescape_configuration() -> u32 {
    if super::ninja::MULTI_CONFIG.get() {
        crate::outconv::FLAG_UNESCAPE_NINJA_CONFIGURATION
    } else {
        0
    }
}

fn append_options(flags: &mut String, options: impl IntoIterator<Item = String>) {
    for option in options {
        append(flags, &shell_flag(&option));
    }
}

fn target_options(options: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    options
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .flat_map(|item| match item.strip_prefix("SHELL:") {
            Some(shell) => unix_command_line(shell),
            None => vec![item],
        })
        .collect()
}

/// kwsys SystemTools::ParseUnixCommandLine uses the process argument parser.
pub(crate) fn unix_command_line(text: &str) -> Vec<String> {
    // kwsys accepts unfinished quotes and treats backslash as an escape
    // in every quote context.
    let mut args = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (None, ch) if cmake_space(ch) => {
                if started {
                    args.push(std::mem::take(&mut word));
                    started = false;
                }
                continue;
            }
            (None, '\'' | '"') => quote = Some(ch),
            (Some(active), ch) if active == ch => quote = None,
            (_, '\\') => {
                let Some(next) = chars.next() else {
                    break;
                };
                word.push(next);
            }
            _ => word.push(ch),
        }
        started = true;
    }
    if started {
        args.push(word);
    }
    args
}

#[cfg(test)]
mod oracle_tests;

/// `cmGeneratorTarget::IsIPOEnabled` for the file API codemodel.
pub(crate) fn ipo_enabled(ctx: &GenCtx, target: &Target, config: &str, lang: &str) -> bool {
    Flags {
        ctx,
        target,
        config,
        lang,
    }
    .ipo_enabled()
}

/// `target->GetLinkDirectories` usage entries for the codemodel
/// `libraryPath` backtraces: (dir, backtrace).
pub(crate) fn link_dir_items(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
) -> Vec<(String, Vec<crate::messages::Frame>)> {
    Flags {
        ctx,
        target,
        config,
        lang,
    }
    .usage_items("LINK_DIRECTORIES")
    .into_iter()
    .map(|item| (item.value, ctx.backtrace(item.backtrace)))
    .collect()
}

pub(crate) use link::{codemodel_link_flags, resolve_linker_wrapper_joined};
pub(crate) use standard::{features_computed, level, levels};

/// `usage_items` values + backtraces for File API consumers (e.g. the
/// `COMPILE_FEATURES` entries behind `languageStandard.backtraces`).
pub(crate) fn usage_item_fragments(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
    property: &str,
) -> Vec<(String, Vec<crate::messages::Frame>)> {
    Flags {
        ctx,
        target,
        config,
        lang,
    }
    .usage_items(property)
    .into_iter()
    .map(|item| (item.value, ctx.backtrace(item.backtrace)))
    .collect()
}

/// `cmGeneratorTarget::GetAppleArchs` for a single language, used by the
/// per-architecture PCH machinery.
pub(crate) fn apple_archs(ctx: &GenCtx, target: &Target, config: &str, lang: &str) -> Vec<String> {
    Flags {
        ctx,
        target,
        config,
        lang,
    }
    .apple_archs()
}

/// `cmGeneratorTarget::IsSystemIncludeDirectory`.
pub(crate) fn is_system_include_directory(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    lang: &str,
    dir: &str,
) -> bool {
    let inputs = Flags {
        ctx,
        target,
        config,
        lang,
    };
    inputs
        .system_include_cache()
        .binary_search_by(|probe| probe.as_str().cmp(dir))
        .is_ok()
        || compile::standard_include_directories(&inputs)
            .iter()
            .any(|standard| standard == dir)
}

/// `cmLocalGenerator::GetMSVCDebugFormatName`.
pub(crate) fn msvc_debug_format_name(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
) -> Option<String> {
    Flags {
        ctx,
        target,
        config,
        lang: "",
    }
    .msvc_debug_format_name()
}
