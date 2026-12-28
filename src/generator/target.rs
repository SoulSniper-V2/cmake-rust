//! cmGeneratorTarget core: artifact naming, directories, sources, object
//! names, linker language. OWNER: generator-target worker.
//! Spec: cmGeneratorTarget.cxx (GetFullName/GetFullPath/GetDirectory/
//! GetOutputName/GetLibraryNames/GetExecutableNames/GetObjectDirectory/
//! ComputeObjectMapping/GetLinkerLanguage/GetSourceFiles...),
//! cmGeneratorTarget_Sources.cxx, cmLocalGenerator::GetObjectFileNameWithoutTarget.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::rc::Rc;

use md5::{Digest, Md5};

use super::ctx::GenCtx;
use crate::apple::{FrameworkFormat, Sdk, split_framework_path, supports_text_stubs};
use crate::messages::{self, Frame, MessageType};
use crate::policy::{self, PolicyStatus};
use crate::state::{FileSet, Target, TargetKind};
use crate::util::{
    collapse_full_path, expand_list, filename_name, filename_path, is_full_path, is_on_opt,
    is_subdirectory,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactType {
    /// Executable, shared library, module, or the archive of a static lib.
    Runtime,
    /// Import library (Windows/AIX/macOS-tbd); archive for static libs.
    Import,
}

/// `cmGeneratorTarget::Names`.
#[derive(Clone, Debug, Default)]
pub struct Names {
    pub output: String,
    pub real: String,
    pub import_output: String,
    pub import_real: String,
    pub import_library: String,
    pub pdb: String,
    pub shared_object: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// Compiled to an object file.
    ObjectSource,
    /// Included by a unity source (`SourceKindUnityBatched`).
    UnityBatched,
    Header,
    ExternalObject,
    /// Source without a build action.
    Extra,
    CustomCommandOutput,
    ModuleDefinition,
    /// `SourceKindManifest`: user-specified manifest files that become
    /// dependencies of the link step.
    Manifest,
    Resource,
    /// `SourceKindCxxModuleSource`: a `CXX_MODULES` file-set member of a
    /// synthetic (BMI-only) target; compiled to a BMI instead of an object.
    CxxModuleSource,
}

#[derive(Clone, Debug)]
pub struct SourceInfo {
    /// Full path.
    pub path: String,
    /// Language (empty when none).
    pub language: String,
    pub kind: SourceKind,
    /// Object file name relative to the target's object directory, e.g.
    /// `src/foo.c.o` (empty for non-object sources).
    pub object_name: String,
    /// Whether this source is GENERATED.
    pub generated: bool,
    /// For an object file of a linked OBJECT library
    /// (`cmSourceFile::GetObjectLibrary`), that library's name.
    pub object_library: Option<String>,
    /// `SourceAndContext::Backtrace`: the backtrace of the command that
    /// appended this source entry.
    pub backtrace: Vec<Frame>,
}

/// Prefix, configured base (including the postfix), and suffix of an artifact.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameComponents {
    pub prefix: String,
    pub base: String,
    pub suffix: String,
}

impl NameComponents {
    fn filename(&self) -> String {
        format!("{}{}{}", self.prefix, self.base, self.suffix)
    }
}

/// `cmGeneratorTarget::GetOutputTargetType`.
/// `cmGeneratorTarget::GetOutputTargetType`.
fn artifact_kind(ctx: &GenCtx, target: &Target, mut artifact: ArtifactType) -> &'static str {
    if target.is_framework_on_apple() || ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode") {
        // The import file (a .tbd file) is always beside the library.
        artifact = ArtifactType::Runtime;
    }
    match (target.kind, artifact) {
        (TargetKind::Executable, ArtifactType::Runtime) => "RUNTIME",
        (TargetKind::SharedLibrary, ArtifactType::Runtime) if target.platform.dll => "RUNTIME",
        (TargetKind::SharedLibrary | TargetKind::ModuleLibrary, ArtifactType::Runtime) => "LIBRARY",
        (TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary, _)
        | (TargetKind::StaticLibrary, _) => "ARCHIVE",
        (TargetKind::ObjectLibrary, _) => "OBJECT",
        _ => "",
    }
}

fn memo_key(query: &str, target: &Target, config: &str) -> String {
    format!(
        "target:{query}:{}:{}:{config}",
        target.makefile, target.name
    )
}

/// `cmGeneratorTarget::ClearSourcesCache`.
pub(super) fn clear_sources_cache(ctx: &GenCtx, target: &Target) {
    ctx.source_contexts
        .borrow_mut()
        .remove(&ctx.target_key(target));
    // The usage-requirement property caches (IncludeDirectoriesCache,
    // CompileOptionsCache, ...) are cleared too; SystemIncludesCache is not.
    let usage_prefix = format!("{}\0", ctx.target_key(target));
    ctx.usage.borrow_mut().retain(|key, _| {
        key.strip_prefix(&usage_prefix)
            .is_none_or(|rest| rest.starts_with("SYSTEM_INCLUDE_CACHE\0"))
    });
    // The target's own directory may use another single configuration.
    let mut configs = ctx.configs.clone();
    let local = ctx.directory_config(target.makefile);
    if !configs.contains(&local) {
        configs.push(local);
    }
    for config in &configs {
        let sources = memo_key("sources", target, config);
        ctx.sources.borrow_mut().remove(&sources);
        // The diagnostic epoch is cleared with KindedSourcesMap too;
        // otherwise nested link-item diagnostics would be suppressed in the
        // recomputation that upstream performs after ClearSourcesCache.
        ctx.interp
            .ext
            .computed_sources
            .borrow_mut()
            .remove(&sources);
        // LinkClosureMap (and so the linker language) is never cleared.
    }
    ctx.link_caches
        .borrow_mut()
        .clear_sources(&ctx.target_key(target));
    let closure_prefix = format!("{}\0", ctx.target_key(target));
    ctx.transitive_closures
        .borrow_mut()
        .retain(|key, _| !key.starts_with(&closure_prefix));
}

fn cached_string(
    ctx: &GenCtx,
    target: &Target,
    key: String,
    recursion_error: impl FnOnce() -> String,
    compute: impl FnOnce() -> String,
) -> String {
    let cached = ctx.memo.borrow().get(&key).cloned();
    if let Some(value) = cached {
        if value.is_empty() {
            let message = recursion_error();
            if !ctx
                .errors
                .borrow()
                .iter()
                .any(|error| error.text() == message)
            {
                ctx.error(target.backtrace.clone(), message);
            }
        }
        return value;
    }
    ctx.memo.borrow_mut().insert(key.clone(), String::new());
    let result = compute();
    ctx.memo.borrow_mut().insert(key, result.clone());
    result
}

pub fn output_name(ctx: &GenCtx, target: &Target, config: &str, artifact: ArtifactType) -> String {
    let kind = artifact_kind(ctx, target, artifact);
    let config_upper = config.to_ascii_uppercase();
    let key = memo_key(&format!("output-name-{artifact:?}"), target, config);
    cached_string(
        ctx,
        target,
        key,
        || format!("Target '{}' OUTPUT_NAME depends on itself.", target.name),
        || {
            let mut properties = Vec::new();
            if !kind.is_empty() {
                if !config_upper.is_empty() {
                    properties.push(format!("{kind}_OUTPUT_NAME_{config_upper}"));
                }
                properties.push(format!("{kind}_OUTPUT_NAME"));
            }
            if !config_upper.is_empty() {
                properties.push(format!("OUTPUT_NAME_{config_upper}"));
                properties.push(format!("{config_upper}_OUTPUT_NAME"));
            }
            properties.push("OUTPUT_NAME".to_owned());
            let name = properties
                .iter()
                .find_map(|property| target.props.get(property))
                .filter(|value| !value.is_empty())
                .unwrap_or(&target.name);
            ctx.genex(name, None, None)
        },
    )
}

/// `cmGeneratorTarget::GetFilePostfix`.
pub(super) fn postfix<'a>(ctx: &GenCtx, target: &'a Target, config: &str) -> &'a str {
    if config.is_empty() {
        return "";
    }
    let config = config.to_ascii_uppercase();
    let framework = target.is_framework_on_apple();
    // Frameworks of multi-config generators can have a special postfix.
    if let Some(postfix) = target
        .props
        .get(&format!("FRAMEWORK_MULTI_CONFIG_POSTFIX_{config}"))
        .filter(|_| target.imported || !framework || ctx.multi_config)
        .filter(|value| !value.is_empty())
    {
        return postfix;
    }
    // Application bundles and frameworks have no regular postfix.
    if !target.imported && (framework || target.is_app_bundle_on_apple()) {
        return "";
    }
    target
        .props
        .get(&format!("{config}_POSTFIX"))
        .unwrap_or_default()
}

fn affix(ctx: &GenCtx, target: &Target, property: &str, variable: &str, language: &str) -> String {
    if let Some(value) = target.props.get(property) {
        return value.to_owned();
    }
    if variable.is_empty() {
        return String::new();
    }
    if !language.is_empty()
        && let Some(value) = ctx.var(target.makefile, &format!("{variable}_{language}"))
    {
        return value;
    }
    ctx.var_safe(target.makefile, variable)
}

pub(super) fn file_affixes(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    artifact: ArtifactType,
) -> (String, String) {
    let language = if target.imported {
        String::new()
    } else {
        link_closure(ctx, target, config).linker_language.clone()
    };
    let import = artifact == ArtifactType::Import;
    if import && !need_import_library_name(ctx, target, config) {
        return (String::new(), String::new());
    }
    let platform = target.platform;
    let (prefix_var, suffix_var) = match (target.kind, import) {
        (TargetKind::StaticLibrary, _) => {
            ("CMAKE_STATIC_LIBRARY_PREFIX", "CMAKE_STATIC_LIBRARY_SUFFIX")
        }
        (TargetKind::SharedLibrary, false) => (
            "CMAKE_SHARED_LIBRARY_PREFIX",
            if target.is_archived_aix_shared_library() {
                "CMAKE_SHARED_LIBRARY_ARCHIVE_SUFFIX"
            } else {
                "CMAKE_SHARED_LIBRARY_SUFFIX"
            },
        ),
        (TargetKind::SharedLibrary, true) if platform.apple => (
            "CMAKE_APPLE_IMPORT_FILE_PREFIX",
            "CMAKE_APPLE_IMPORT_FILE_SUFFIX",
        ),
        (TargetKind::ModuleLibrary, false) => {
            ("CMAKE_SHARED_MODULE_PREFIX", "CMAKE_SHARED_MODULE_SUFFIX")
        }
        // Android GUI application packages store the native binary as a
        // shared library.
        (TargetKind::Executable, false) if target.is_android_gui_executable() => {
            ("CMAKE_SHARED_LIBRARY_PREFIX", "CMAKE_SHARED_LIBRARY_SUFFIX")
        }
        (TargetKind::Executable, false) => ("", "CMAKE_EXECUTABLE_SUFFIX"),
        (TargetKind::Executable, true) if platform.aix => (
            "CMAKE_AIX_IMPORT_FILE_PREFIX",
            "CMAKE_AIX_IMPORT_FILE_SUFFIX",
        ),
        (TargetKind::SharedLibrary | TargetKind::ModuleLibrary | TargetKind::Executable, true) => {
            ("CMAKE_IMPORT_LIBRARY_PREFIX", "CMAKE_IMPORT_LIBRARY_SUFFIX")
        }
        _ => return (String::new(), String::new()),
    };
    let (prefix, suffix) = if import {
        ("IMPORT_PREFIX", "IMPORT_SUFFIX")
    } else {
        ("PREFIX", "SUFFIX")
    };
    (
        affix(ctx, target, prefix, prefix_var, &language),
        affix(ctx, target, suffix, suffix_var, &language),
    )
}

/// `cmGeneratorTarget::BundleDirectoryLevel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundleLevel {
    BundleDir,
    Content,
    Full,
}

/// `cmMakefile::PlatformIsAppleEmbedded`.
pub(super) fn apple_embedded(ctx: &GenCtx, target: &Target) -> bool {
    Sdk::of(&ctx.var_safe(target.makefile, "CMAKE_OSX_SYSROOT")) != Sdk::MacOs
}

fn bundle_contents(ctx: &GenCtx, target: &Target, level: BundleLevel) -> &'static str {
    if level == BundleLevel::BundleDir || apple_embedded(ctx, target) {
        ""
    } else if level == BundleLevel::Full {
        "/Contents/MacOS"
    } else {
        "/Contents"
    }
}

/// `cmGeneratorTarget::GetAppBundleDirectory`.
pub(super) fn app_bundle_directory(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    level: BundleLevel,
) -> String {
    let name = full_name(ctx, target, config, ArtifactType::Runtime);
    let extension = target.props.get("BUNDLE_EXTENSION").unwrap_or("app");
    format!("{name}.{extension}{}", bundle_contents(ctx, target, level))
}

/// `cmGeneratorTarget::GetCFBundleDirectory`.
pub(super) fn cf_bundle_directory(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    level: BundleLevel,
) -> String {
    let name = output_name(ctx, target, config, ArtifactType::Runtime);
    let extension =
        target
            .props
            .get("BUNDLE_EXTENSION")
            .unwrap_or(if target.is_xctest_on_apple() {
                "xctest"
            } else {
                "bundle"
            });
    format!("{name}.{extension}{}", bundle_contents(ctx, target, level))
}

/// `cmGeneratorTarget::GetFrameworkVersion`.
pub(super) fn framework_version(target: &Target) -> &str {
    target
        .props
        .get("FRAMEWORK_VERSION")
        .or_else(|| target.props.get("VERSION"))
        .unwrap_or("A")
}

/// `cmGeneratorTarget::GetFrameworkDirectory`.
pub(super) fn framework_directory(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    level: BundleLevel,
) -> String {
    let name = output_name(ctx, target, config, ArtifactType::Runtime);
    let extension = target.props.get("BUNDLE_EXTENSION").unwrap_or("framework");
    let mut path = format!("{name}.{extension}");
    if level == BundleLevel::Full && !apple_embedded(ctx, target) {
        path.push_str("/Versions/");
        path.push_str(framework_version(target));
    }
    path
}

/// `cmGeneratorTarget::BuildBundleDirectory`.
pub(super) fn build_bundle_directory(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    level: BundleLevel,
) -> String {
    if target.is_app_bundle_on_apple() {
        app_bundle_directory(ctx, target, config, level)
    } else if target.is_framework_on_apple() {
        framework_directory(ctx, target, config, level)
    } else if target.is_cf_bundle_on_apple() {
        cf_bundle_directory(ctx, target, config, level)
    } else {
        String::new()
    }
}

/// `cmGeneratorTarget::GetMacContentDirectory`.
pub(super) fn mac_content_directory(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    artifact: ArtifactType,
) -> String {
    // Additional files of a framework go into the version-specific directory.
    let level = if target.is_framework_on_apple() {
        BundleLevel::Full
    } else {
        BundleLevel::Content
    };
    format!(
        "{}/{}",
        directory(ctx, target, config, artifact),
        build_bundle_directory(ctx, target, config, level)
    )
}

/// `cmGeneratorTarget::GetFullNameInternalComponents`.
pub fn full_name_components(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    artifact: ArtifactType,
) -> NameComponents {
    if !matches!(
        target.kind,
        TargetKind::Executable
            | TargetKind::StaticLibrary
            | TargetKind::SharedLibrary
            | TargetKind::ModuleLibrary
    ) {
        return NameComponents {
            base: target.name.clone(),
            ..NameComponents::default()
        };
    }
    let import = artifact == ArtifactType::Import;
    if import && !need_import_library_name(ctx, target, config) {
        return NameComponents::default();
    }
    let (mut prefix, mut suffix) = file_affixes(ctx, target, config, artifact);
    if target.is_framework_on_apple() {
        prefix = framework_directory(ctx, target, config, BundleLevel::Content) + "/";
        if !import {
            suffix.clear();
        }
    }
    if target.is_cf_bundle_on_apple() {
        prefix = cf_bundle_directory(ctx, target, config, BundleLevel::Full) + "/";
        suffix.clear();
    }
    let mut base = output_name(ctx, target, config, artifact);
    let config_postfix = postfix(ctx, target, config);
    if target.is_framework_on_apple() && ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode") {
        suffix.insert_str(0, config_postfix);
    } else {
        base.push_str(config_postfix);
    }
    if target.kind == TargetKind::SharedLibrary
        && !import
        && let Some(version) = target.props.get("SOVERSION")
    {
        let dll_name = target
            .props
            .get("DLL_NAME_WITH_SOVERSION")
            .filter(|_| target.platform.dll);
        let versioned = match dll_name {
            Some(value) => crate::util::is_on(value),
            None => is_on_opt(
                ctx.var(target.makefile, "CMAKE_SHARED_LIBRARY_NAME_WITH_VERSION")
                    .as_deref(),
            ),
        };
        if versioned {
            base.push('-');
            base.push_str(version);
        }
    }
    NameComponents {
        prefix,
        base,
        suffix,
    }
}

pub(super) fn pdb_base_name(ctx: &GenCtx, target: &Target, config: &str) -> String {
    let pdb_prop = (!config.is_empty())
        .then(|| {
            target
                .props
                .get(&format!("PDB_NAME_{}", config.to_ascii_uppercase()))
        })
        .flatten()
        .or_else(|| target.props.get("PDB_NAME"))
        .filter(|value| !value.is_empty());
    pdb_prop.map_or_else(
        || {
            format!(
                "{}{}",
                output_name(ctx, target, config, ArtifactType::Runtime),
                postfix(ctx, target, config)
            )
        },
        |value| ctx.genex(value, None, None),
    )
}

/// `cmGeneratorTarget::ComputeVersionedName`.
fn versioned_name(target: &Target, parts: &NameComponents, version: Option<&str>) -> String {
    let version = version.map_or_else(String::new, |version| format!(".{version}"));
    let NameComponents {
        prefix,
        base,
        suffix,
    } = parts;
    if target.platform.apple {
        format!("{prefix}{base}{version}{suffix}")
    } else {
        format!("{prefix}{base}{suffix}{version}")
    }
}

/// `cmGeneratorTarget::GetLibraryNames` / `GetExecutableNames`.
pub fn names(ctx: &GenCtx, target: &Target, config: &str) -> Names {
    let parts = full_name_components(ctx, target, config, ArtifactType::Runtime);
    let import = full_name_components(ctx, target, config, ArtifactType::Import);
    let import_output = import.filename();
    let pdb_base = pdb_base_name(ctx, target, config);
    let pdb = format!("{}{pdb_base}.pdb", parts.prefix);
    let output = parts.filename();
    if target.kind == TargetKind::Executable {
        // This versioning is supported only when the host supports symbolic
        // links.
        let real = target
            .props
            .get("VERSION")
            .filter(|_| !is_on_opt(ctx.var(target.makefile, "XCODE").as_deref()))
            .map_or_else(|| output.clone(), |version| format!("{output}-{version}"));
        return Names {
            output,
            real,
            import_real: import_output.clone(),
            import_library: import_output.clone(),
            import_output,
            pdb,
            shared_object: String::new(),
        };
    }
    let framework = target.is_framework_on_apple();
    // Versioning is supported only when the platform supports an soname flag.
    let versioned = has_soname(ctx, target, config)
        && !framework
        && !is_on_opt(
            ctx.var(target.makefile, "CMAKE_PLATFORM_NO_VERSIONED_SONAME")
                .as_deref(),
        );
    let version = target.props.get("VERSION").filter(|_| versioned);
    let soversion = target.props.get("SOVERSION").filter(|_| versioned);
    let (version, soversion) = (version.or(soversion), soversion.or(version));
    let framework_path = |parts: &NameComponents| {
        let version = if apple_embedded(ctx, target) {
            String::new()
        } else {
            format!("Versions/{}/", framework_version(target))
        };
        format!("{}{version}", parts.prefix)
    };
    let (real, shared_object) = if framework {
        let real = format!("{}{}{}", framework_path(&parts), parts.base, parts.suffix);
        (real.clone(), real)
    } else if target.is_archived_aix_shared_library() {
        let version = soversion.map_or_else(String::new, |version| format!(".{version}"));
        (
            output.clone(),
            format!("{}{}.so{version}", parts.prefix, parts.base),
        )
    } else {
        (
            versioned_name(target, &parts, version),
            versioned_name(target, &parts, soversion),
        )
    };
    let mut names = Names {
        output,
        real,
        pdb,
        shared_object,
        ..Names::default()
    };
    if matches!(
        target.kind,
        TargetKind::SharedLibrary | TargetKind::ModuleLibrary
    ) {
        if framework && target.is_shared_library_with_exports() {
            names.import_real =
                format!("{}{}{}", framework_path(&parts), import.base, import.suffix);
            names.import_library.clone_from(&import_output);
        } else {
            names.import_library = versioned_name(target, &import, soversion);
            names.import_real = versioned_name(target, &import, version);
        }
        names.import_output = import_output;
    }
    names
}

/// `cmGeneratorTarget::GetFullPath(config, artifact, realname)`.
pub fn full_path(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    artifact: ArtifactType,
    realname: bool,
) -> String {
    if target.imported {
        return imported_full_path(ctx, target, config, artifact);
    }
    let mut path = directory(ctx, target, config, artifact) + "/";
    if target.is_app_bundle_on_apple() {
        path.push_str(&app_bundle_directory(
            ctx,
            target,
            config,
            BundleLevel::Full,
        ));
        path.push('/');
    }
    let file = match (realname, artifact) {
        (true, ArtifactType::Runtime) => names(ctx, target, config).real,
        (true, ArtifactType::Import) => names(ctx, target, config).import_real,
        (false, _) => full_name(ctx, target, config, artifact),
    };
    path + &file
}

/// `cmGeneratorTarget::GetDirectory(config, artifact)`.
pub fn directory(ctx: &GenCtx, target: &Target, config: &str, artifact: ArtifactType) -> String {
    if target.imported {
        let path = imported_full_path(ctx, target, config, artifact);
        if target.is_framework_on_apple()
            && let Some(framework) = split_framework_path(&path, FrameworkFormat::Strict)
        {
            return framework.directory;
        }
        return filename_path(&path);
    }
    output_directory(ctx, target, config, artifact, |value| {
        ctx.genex(value, Some(target), None)
    })
}

fn output_directory(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    artifact: ArtifactType,
    evaluate: impl FnOnce(&str) -> String,
) -> String {
    let kind = artifact_kind(ctx, target, artifact);
    if kind.is_empty() {
        ctx.error(
            Vec::new(),
            format!(
                "cmGeneratorTarget::GetOutputInfo called for {} which has type {}",
                target.name,
                target.kind.type_name()
            ),
        );
        return String::new();
    }
    let config_upper = config.to_ascii_uppercase();
    let key = memo_key(&format!("output-dir-{artifact:?}"), target, &config_upper);
    cached_string(
        ctx,
        target,
        key,
        || {
            format!(
                "Target '{}' OUTPUT_DIRECTORY depends on itself.",
                target.name
            )
        },
        || {
            let property = format!("{kind}_OUTPUT_DIRECTORY");
            // cmGeneratorTarget::ComputeOutputDir.
            let mut append_config = true;
            let out = if let Some(value) = target.props.get(&format!("{property}_{config_upper}")) {
                // A per-configuration directory skips the config subdirectory.
                append_config = false;
                evaluate(value)
            } else if let Some(value) = target.props.get(&property) {
                let out = evaluate(value);
                // So does a value containing a generator expression.
                if out != value {
                    append_config = false;
                }
                out
            } else {
                let legacy = match target.kind {
                    TargetKind::Executable => "EXECUTABLE_OUTPUT_PATH",
                    TargetKind::StaticLibrary
                    | TargetKind::SharedLibrary
                    | TargetKind::ModuleLibrary => "LIBRARY_OUTPUT_PATH",
                    _ => "",
                };
                ctx.var_safe(target.makefile, legacy)
            };
            let uses_default_output_dir = out.is_empty();
            let mut out =
                collapse_full_path(&out, &ctx.interp.makefiles[target.makefile].binary_dir);
            if append_config {
                append_directory_for_config(ctx, "/", config, &mut out);
                if uses_default_output_dir
                    && !config.is_empty()
                    && ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode")
                    && super::xcode::use_effective_platform_name(ctx, target.makefile)
                {
                    out.push_str("${EFFECTIVE_PLATFORM_NAME}");
                }
            }
            out
        },
    )
}

/// `cmGlobalGenerator::AppendDirectoryForConfig` for multi-config generators.
pub fn append_directory_for_config(ctx: &GenCtx, prefix: &str, config: &str, dir: &mut String) {
    if !config.is_empty() && ctx.multi_config {
        dir.push_str(prefix);
        dir.push_str(config);
    }
}

/// `cmGeneratorTarget::GetFullName(config, artifact)`.
pub fn full_name(ctx: &GenCtx, target: &Target, config: &str, artifact: ArtifactType) -> String {
    if target.imported {
        return filename_name(&imported_full_path(ctx, target, config, artifact));
    }
    full_name_components(ctx, target, config, artifact).filename()
}

/// `cmGeneratorTarget::ComputePDBOutputDir(kind, config, out)`: `None`
/// when no `<kind>_OUTPUT_DIRECTORY[_<CONFIG>]` property selects one.
fn pdb_output_dir(ctx: &GenCtx, target: &Target, config: &str, kind: &str) -> Option<String> {
    let config_upper = config.to_ascii_uppercase();
    let mut append_config = true;
    let out = if let Some(value) = target
        .props
        .get(&format!("{kind}_OUTPUT_DIRECTORY_{config_upper}"))
    {
        append_config = false;
        ctx.genex(value, None, None)
    } else if let Some(value) = target.props.get(&format!("{kind}_OUTPUT_DIRECTORY")) {
        let out = ctx.genex(value, None, None);
        if out != value {
            append_config = false;
        }
        out
    } else {
        String::new()
    };
    if out.is_empty() {
        return None;
    }
    let mut out = collapse_full_path(&out, &ctx.interp.makefiles[target.makefile].binary_dir);
    if append_config {
        append_directory_for_config(ctx, "/", config, &mut out);
    }
    Some(out)
}

/// `cmGeneratorTarget::GetPDBDirectory`.
pub fn pdb_directory(ctx: &GenCtx, target: &Target, config: &str) -> String {
    pdb_output_dir(ctx, target, config, "PDB")
        .unwrap_or_else(|| directory(ctx, target, config, ArtifactType::Runtime))
}

/// `cmGeneratorTarget::GetCompilePDBName`.
pub fn compile_pdb_name(ctx: &GenCtx, target: &Target, config: &str) -> String {
    let per_config = format!("COMPILE_PDB_NAME_{}", config.to_ascii_uppercase());
    let name = target
        .props
        .get(&per_config)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            target
                .props
                .get("COMPILE_PDB_NAME")
                .filter(|value| !value.is_empty())
        });
    match name {
        Some(name) => {
            let pdb = ctx.genex(name, Some(target), None);
            let prefix = full_name_components(ctx, target, config, ArtifactType::Runtime).prefix;
            format!("{prefix}{pdb}.pdb")
        }
        None => String::new(),
    }
}

/// `cmGeneratorTarget::GetCompilePDBPath`.
pub fn compile_pdb_path(ctx: &GenCtx, target: &Target, config: &str) -> String {
    let mut dir = pdb_output_dir(ctx, target, config, "COMPILE_PDB").unwrap_or_default();
    let name = compile_pdb_name(ctx, target, config);
    // HaveWellDefinedOutputFiles: true for every non-imported buildable
    // target type that reaches here.
    if dir.is_empty() && !name.is_empty() {
        dir = pdb_directory(ctx, target, config);
    }
    if !dir.is_empty() {
        dir.push('/');
    }
    dir + &name
}

/// `cmGeneratorTarget::GetSupportDirectory`.
pub fn support_directory(ctx: &GenCtx, target: &Target) -> String {
    let binary_dir = ctx.interp.makefiles[target.makefile]
        .binary_dir
        .trim_end_matches('/');
    if super::visualstudio::is_visual_studio(ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or("")) {
        // cmLocalVisualStudioGenerator::GetObjectOutputRoot is the current
        // binary directory rather than its CMakeFiles subdirectory.
        format!("{binary_dir}/{}.dir", target.name)
    } else {
        format!("{binary_dir}/CMakeFiles/{}.dir", target.name)
    }
}

/// `cmGeneratorTarget::GetCMFSupportDirectory`: the support directory used
/// for CMake-generated unity and precompiled-header sources.  Unlike object
/// output, Visual Studio keeps these below `CMakeFiles`.
pub fn cmf_support_directory(ctx: &GenCtx, target: &Target) -> String {
    if super::visualstudio::is_visual_studio(ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or("")) {
        let binary_dir = ctx.interp.makefiles[target.makefile]
            .binary_dir
            .trim_end_matches('/');
        format!("{binary_dir}/CMakeFiles/{}.dir", target.name)
    } else {
        support_directory(ctx, target)
    }
}

/// `cmCommonTargetGenerator::ComputeTargetCompilePDB` (single-config).
pub fn target_compile_pdb(ctx: &GenCtx, target: &Target, config: &str) -> String {
    if !matches!(
        target.kind,
        TargetKind::Executable
            | TargetKind::StaticLibrary
            | TargetKind::SharedLibrary
            | TargetKind::ModuleLibrary
            | TargetKind::ObjectLibrary
    ) {
        return String::new();
    }
    let path = compile_pdb_path(ctx, target, config);
    if !path.is_empty() {
        return path;
    }
    let mut path = support_directory(ctx, target);
    if ctx.multi_config {
        path.push('/');
        path.push_str(config);
    }
    path.push('/');
    if target.kind == TargetKind::StaticLibrary {
        path.push_str(&target.name);
        path.push_str(".pdb");
    }
    path
}

/// `cmGeneratorTarget::GetObjectDirectory` (absolute, with trailing '/').
/// The Ninja generators' `ComputeTargetObjectDirectory` appends the
/// configuration's intermediate directory: "." for a single configuration,
/// and `${CONFIGURATION}`, which `ExpandCFGIntDir` replaces, otherwise.
pub fn object_directory(ctx: &GenCtx, target: &Target, config: &str) -> String {
    if ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode") {
        return super::xcode::object_directory(ctx, target, Some(config));
    }
    if ctx.multi_config && !config.is_empty() {
        return format!("{}/{config}/", support_directory(ctx, target));
    }
    // `cmGlobalUnixMakefileGenerator3::ComputeTargetObjectDirectory` has no
    // intermediate configuration directory, while the Ninja generators use
    // `.` for their single-config `$<CONFIG>` expansion.
    let generator = ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or("");
    if super::make_flavor::is_makefile_generator(generator) || super::ghs::is_ghs_multi(generator) {
        format!("{}/", support_directory(ctx, target))
    } else {
        format!("{}/./", support_directory(ctx, target))
    }
}

/// `cmSwiftCompileMode` values selected by
/// `cmLocalGenerator::GetSwiftCompileMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwiftCompileMode {
    Wholemodule,
    Singlefile,
    Incremental,
    Unknown,
}

/// `cmLocalGenerator::IsSplitSwiftBuild`: the compiler-abstraction split
/// build model exists only when CMakeSwiftInformation.cmake set a default
/// compilation mode (CMP0157 NEW when the language was enabled).
pub fn is_split_swift_build(ctx: &GenCtx, target: &Target) -> bool {
    !ctx.var_safe(target.makefile, "CMAKE_Swift_COMPILATION_MODE_DEFAULT")
        .is_empty()
}

/// `cmLocalGenerator::GetSwiftCompileMode`: `None` when CMP0157 was not NEW
/// at Swift enablement.
pub fn swift_compile_mode(ctx: &GenCtx, target: &Target) -> Option<SwiftCompileMode> {
    let default = ctx.var_safe(target.makefile, "CMAKE_Swift_COMPILATION_MODE_DEFAULT");
    if default.is_empty() {
        return None;
    }
    let raw = target
        .props
        .get("Swift_COMPILATION_MODE")
        .unwrap_or(&default);
    match ctx.genex(raw, Some(target), None).as_str() {
        "wholemodule" => Some(SwiftCompileMode::Wholemodule),
        "singlefile" => Some(SwiftCompileMode::Singlefile),
        "incremental" => Some(SwiftCompileMode::Incremental),
        _ => Some(SwiftCompileMode::Unknown),
    }
}

/// `cmGeneratorTarget::GetSwiftModuleName`.
pub fn swift_module_name(target: &Target) -> String {
    target
        .props
        .get("Swift_MODULE_NAME")
        .filter(|name| !name.is_empty())
        .unwrap_or(&target.name)
        .to_owned()
}

/// `cmGeneratorTarget::GetSwiftModuleFileName`.
pub fn swift_module_file_name(ctx: &GenCtx, target: &Target) -> String {
    let mut filename = target
        .props
        .get("Swift_MODULE")
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{}.swiftmodule", swift_module_name(target)));
    if target_policy(ctx, target, 195) == PolicyStatus::New
        && let Some(triple) = ctx.var(target.makefile, "CMAKE_Swift_MODULE_TRIPLE")
    {
        filename.push('/');
        filename.push_str(&triple);
        filename.push_str(".swiftmodule");
    }
    filename
}

/// `cmGeneratorTarget::GetSwiftModuleDirectory`.
pub fn swift_module_directory(ctx: &GenCtx, target: &Target, config: &str) -> String {
    // Like the *_OUTPUT_DIRECTORY properties, except that multi-config
    // generators append the configuration unless a generator expression was
    // used (cmGeneratorTarget.cxx:6023).
    let mut append_config = true;
    let mut directory = String::new();
    if let Some(value) = target.props.get("Swift_MODULE_DIRECTORY") {
        directory = ctx.genex(value, Some(target), None);
        append_config = *value == directory;
    }
    if directory.is_empty() {
        directory = ctx.interp.makefiles[target.makefile].binary_dir.clone();
    }
    if append_config {
        append_directory_for_config(ctx, "/", config, &mut directory);
    }
    directory
}

/// `cmGeneratorTarget::GetSwiftModulePath`.
pub fn swift_module_path(ctx: &GenCtx, target: &Target, config: &str) -> String {
    format!(
        "{}/{}",
        swift_module_directory(ctx, target, config),
        swift_module_file_name(ctx, target)
    )
}

/// The importability test of
/// `cmNinjaTargetGenerator::WriteSwiftObjectBuildStatement`.
pub fn swift_importable(target: &Target) -> bool {
    target.kind != TargetKind::Executable || target.is_executable_with_exports()
}

/// The object directory embedded in `cmGeneratorTarget::ObjectDirectory` when
/// `$<TARGET_OBJECTS>` is evaluated for buildsystem generation.  Visual
/// Studio keeps its buildsystem configuration placeholder; generators without
/// cross-config object locations otherwise expand to the same directory as
/// [`object_directory`].
pub fn object_directory_for_buildsystem(ctx: &GenCtx, target: &Target, config: &str) -> String {
    let generator = ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or("");
    if super::visualstudio::is_visual_studio(generator) {
        format!("{}/$(Configuration)/", support_directory(ctx, target))
    } else if generator == "Xcode" {
        super::xcode::object_directory(ctx, target, None)
    } else {
        object_directory(ctx, target, config)
    }
}

/// `cmGeneratorTarget::HasSOName`.
pub fn has_soname(ctx: &GenCtx, target: &Target, config: &str) -> bool {
    if target.kind != TargetKind::SharedLibrary || is_on_opt(target.props.get("NO_SONAME")) {
        return false;
    }
    if target.is_archived_aix_shared_library() {
        return true;
    }
    let language = linker_language(ctx, target, config);
    let variable = if language.is_empty() {
        "CMAKE_SHARED_LIBRARY_SONAME_FLAG".to_owned()
    } else {
        format!("CMAKE_SHARED_LIBRARY_SONAME_{language}_FLAG")
    };
    ctx.var(target.makefile, &variable).is_some()
}

/// `cmGeneratorTarget::GetSOName`.
pub fn soname(ctx: &GenCtx, target: &Target, config: &str, artifact: ArtifactType) -> String {
    if !target.imported {
        let names = names(ctx, target, config);
        return match artifact {
            ArtifactType::Runtime => names.shared_object,
            ArtifactType::Import => names.import_library,
        };
    }
    let Some(info) = import_info(target, config) else {
        return String::new();
    };
    if info.no_soname {
        // The imported library has no builtin soname so the name searched at
        // runtime will be just the filename.
        return filename_name(info.location);
    }
    if target.is_framework_on_apple()
        && let Some(framework) = split_framework_path(info.soname, FrameworkFormat::Strict)
    {
        return framework.versioned_name();
    }
    info.soname
        .strip_prefix("@rpath/")
        .unwrap_or(info.soname)
        .to_owned()
}

/// `cmGeneratorTarget::IsCSharpOnly`: the only language compiled by the
/// target (plus an explicit LINKER_LANGUAGE) is CSharp.
fn is_csharp_only(ctx: &GenCtx, target: &Target, config: &str) -> bool {
    let mut languages: BTreeSet<String> = sources(ctx, target, config)
        .iter()
        .filter(|source| !source.language.is_empty())
        .map(|source| source.language.clone())
        .collect();
    if let Some(language) = target.props.get("LINKER_LANGUAGE") {
        let language = ctx.genex(language, Some(target), None);
        if !language.is_empty() {
            languages.insert(language);
        }
    }
    languages.len() == 1 && languages.contains("CSharp")
}

/// `cmGeneratorTarget::HasImportLibrary`.
pub fn has_import_library(ctx: &GenCtx, target: &Target, config: &str) -> bool {
    let platform = target.platform;
    // Xcode honors XCODE_ATTRIBUTE_GENERATE_TEXT_BASED_STUBS (property, then
    // the CMAKE_ variable) for Apple text stubs.
    let generate_stubs = if ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode") {
        match target
            .props
            .get("XCODE_ATTRIBUTE_GENERATE_TEXT_BASED_STUBS")
        {
            Some(value) => value == "YES",
            None => ctx
                .var(
                    target.makefile,
                    "CMAKE_XCODE_ATTRIBUTE_GENERATE_TEXT_BASED_STUBS",
                )
                .is_none_or(|value| value == "YES"),
        }
    } else {
        true
    };
    (platform.dll
        && (target.kind == TargetKind::SharedLibrary || target.is_executable_with_exports())
        // Assemblies which have only managed code do not have import
        // libraries.
        && !is_csharp_only(ctx, target, config))
        || (platform.aix && target.is_executable_with_exports())
        || (target.is_shared_library_with_exports()
            && supports_text_stubs(
                ctx.var(target.makefile, "APPLE").as_deref(),
                ctx.var(target.makefile, "CMAKE_TAPI").as_deref(),
            )
            && generate_stubs)
}

/// `cmGeneratorTarget::HasImplibGNUtoMS`.
pub fn has_implib_gnu_to_ms(ctx: &GenCtx, target: &Target, config: &str) -> bool {
    has_import_library(ctx, target, config)
        && target.props.get("GNUtoMS").is_some_and(crate::util::is_on)
}

/// `cmGeneratorTarget::NeedImportLibraryName`.
fn need_import_library_name(ctx: &GenCtx, target: &Target, config: &str) -> bool {
    has_import_library(ctx, target, config)
        // On DLL platforms we always generate the import library name just
        // in case the sources have export markup.
        || (target.platform.dll
            && matches!(
                target.kind,
                TargetKind::Executable | TargetKind::ModuleLibrary
            ))
}

/// `cmTarget::IsRuntimeBinary`.
pub fn is_runtime_binary(target: &Target) -> bool {
    matches!(
        target.kind,
        TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary
    )
}

/// `cmGeneratorTarget::ModuleDefinitionInfo`.
#[derive(Clone, Debug, Default)]
pub struct ModuleDefinitionInfo {
    /// Full paths of `MODULE_DEFINITION` sources.
    pub sources: Vec<String>,
    pub windows_export_all_symbols: bool,
    pub def_file_generated: bool,
    pub def_file: String,
}

/// `cmGeneratorTarget::GetModuleDefinitionInfo` +
/// `ComputeModuleDefinitionInfo`.  Only linked target types that can
/// export symbols consult module definition files.
pub fn module_definition_info(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
) -> Option<ModuleDefinitionInfo> {
    if target.kind != TargetKind::SharedLibrary
        && target.kind != TargetKind::ModuleLibrary
        && !target.is_executable_with_exports()
    {
        return None;
    }
    let mut module_sources: Vec<String> = Vec::new();
    for source in sources(ctx, target, config).iter() {
        if source.kind == SourceKind::ModuleDefinition {
            module_sources.push(source.path.clone());
        }
    }
    let windows_export_all_symbols = is_on_opt(
        ctx.var(target.makefile, "CMAKE_SUPPORT_WINDOWS_EXPORT_ALL_SYMBOLS")
            .as_deref(),
    ) && is_on_opt(target.props.get("WINDOWS_EXPORT_ALL_SYMBOLS"));
    let def_file_generated = windows_export_all_symbols || module_sources.len() > 1;
    let def_file = if def_file_generated {
        format!("{}exports.def", object_directory(ctx, target, config))
    } else {
        module_sources.first().cloned().unwrap_or_default()
    };
    Some(ModuleDefinitionInfo {
        sources: module_sources,
        windows_export_all_symbols,
        def_file_generated,
        def_file,
    })
}

/// `cmGeneratorTarget::GetTargetVersion` for a single property:
/// `sscanf(value, "%d.%d.%d")` semantics with defaults of 0.
fn target_version(target: &Target, property: &str) -> (i64, i64, i64) {
    let Some(version) = target.props.get(property) else {
        return (0, 0, 0);
    };
    let mut parts = version.split('.');
    let next = |parts: &mut std::str::Split<'_, char>| {
        parts.next().and_then(|part| part.parse::<i64>().ok())
    };
    let major = next(&mut parts);
    let minor = next(&mut parts);
    let patch = next(&mut parts);
    match (major, minor, patch) {
        (Some(major), Some(minor), Some(patch)) => (major, minor, patch),
        (Some(major), Some(minor), None) => (major, minor, 0),
        (Some(major), None, _) => (major, 0, 0),
        _ => (0, 0, 0),
    }
}

/// `cmGeneratorTarget::GetTargetVersionFallback`.
pub fn target_version_fallback(target: &Target, property: &str, fallback: &str) -> (i64, i64, i64) {
    if target.props.get(property).is_some() {
        target_version(target, property)
    } else {
        target_version(target, fallback)
    }
}

#[derive(Debug)]
pub struct ImportedConfig<'a> {
    /// Includes a leading underscore for a configuration-specific match.
    pub suffix: String,
    pub location: Option<&'a str>,
    pub implib: Option<&'a str>,
}

fn can_have_imported_implib(target: &Target) -> bool {
    target.kind == TargetKind::SharedLibrary
        || (target.kind == TargetKind::Executable && is_on_opt(target.props.get("ENABLE_EXPORTS")))
}

/// Select properties for `cmTarget::GetMappedConfig` in lookup order.
pub fn mapped_import_config<'a>(target: &'a Target, config: &str) -> Option<ImportedConfig<'a>> {
    let desired = if config.is_empty() {
        "NOCONFIG".to_owned()
    } else {
        config.to_ascii_uppercase()
    };
    let location_property = match target.kind {
        TargetKind::InterfaceLibrary => "IMPORTED_LIBNAME",
        TargetKind::ObjectLibrary => "IMPORTED_OBJECTS",
        _ => "IMPORTED_LOCATION",
    };
    let allow_implib = can_have_imported_implib(target);
    let lookup = |choice: &str| {
        let suffix = if choice.is_empty() {
            String::new()
        } else {
            format!("_{}", choice.to_ascii_uppercase())
        };
        let location = target.props.get(&format!("{location_property}{suffix}"));
        let implib = allow_implib
            .then(|| target.props.get(&format!("IMPORTED_IMPLIB{suffix}")))
            .flatten();
        (location.is_some() || implib.is_some()).then_some(ImportedConfig {
            suffix,
            location,
            implib,
        })
    };
    let mapping = target
        .props
        .get(&format!("MAP_IMPORTED_CONFIG_{desired}"))
        .map(|value| expand_list(value, true));
    let matched = if let Some(choices) = mapping {
        choices.iter().find_map(|choice| lookup(choice))
    } else {
        lookup(&desired).or_else(|| lookup("")).or_else(|| {
            expand_list(
                target
                    .props
                    .get("IMPORTED_CONFIGURATIONS")
                    .unwrap_or_default(),
                false,
            )
            .iter()
            .find_map(|choice| lookup(choice))
        })
    };
    matched.or_else(|| {
        (target.kind == TargetKind::InterfaceLibrary).then_some(ImportedConfig {
            suffix: format!("_{desired}"),
            location: None,
            implib: None,
        })
    })
}

fn import_prop<'a>(target: &'a Target, property: &str, suffix: &str) -> Option<&'a str> {
    target
        .props
        .get(&format!("{property}{suffix}"))
        .or_else(|| target.props.get(property))
}

/// Imported artifact metadata shared with the link generator.
#[derive(Debug)]
#[allow(
    dead_code,
    reason = "import metadata shared with link and genex consumers"
)]
pub struct ImportInfo<'a> {
    pub suffix: String,
    pub location: &'a str,
    pub implib: &'a str,
    pub libname: &'a str,
    pub soname: &'a str,
    pub no_soname: bool,
    pub link_interface: &'a str,
    pub shared_deps: &'a str,
    pub languages: &'a str,
}

pub fn import_info<'a>(target: &'a Target, config: &str) -> Option<ImportInfo<'a>> {
    if !target.imported {
        return None;
    }
    let mapped = mapped_import_config(target, config)?;
    let prop = |name| import_prop(target, name, &mapped.suffix).unwrap_or_default();
    let interface = target.kind == TargetKind::InterfaceLibrary;
    let location = if interface {
        ""
    } else {
        mapped.location.unwrap_or_else(|| prop("IMPORTED_LOCATION"))
    };
    let implib = if can_have_imported_implib(target) {
        mapped.implib.unwrap_or_else(|| prop("IMPORTED_IMPLIB"))
    } else {
        ""
    };
    if !interface && location.is_empty() && implib.is_empty() {
        return None;
    }
    let shared = target.kind == TargetKind::SharedLibrary;
    let archive = target.kind == TargetKind::StaticLibrary;
    Some(ImportInfo {
        location,
        implib,
        libname: if interface {
            mapped.location.unwrap_or_default()
        } else {
            ""
        },
        soname: if shared { prop("IMPORTED_SONAME") } else { "" },
        no_soname: shared && is_on_opt(Some(prop("IMPORTED_NO_SONAME"))),
        link_interface: target
            .props
            .get("INTERFACE_LINK_LIBRARIES")
            .unwrap_or_else(|| {
                if interface {
                    ""
                } else {
                    prop("IMPORTED_LINK_INTERFACE_LIBRARIES")
                }
            }),
        shared_deps: if interface {
            ""
        } else {
            prop("IMPORTED_LINK_DEPENDENT_LIBRARIES")
        },
        languages: if archive {
            prop("IMPORTED_LINK_INTERFACE_LANGUAGES")
        } else {
            ""
        },
        suffix: mapped.suffix,
    })
}

/// `CM_FOR_EACH_TARGET_POLICY`: policies recorded on the target when it is
/// created (cmTarget's PolicyMap).
const TARGET_POLICIES: &[usize] = &[
    3, 4, 8, 20, 21, 22, 27, 37, 38, 41, 42, 46, 52, 60, 63, 65, 68, 69, 73, 76, 81, 83, 95, 99,
    104, 105, 108, 111, 112, 113, 119, 131, 142, 154, 155, 156, 157, 160, 162, 179, 181, 182, 195,
];

/// `cmGeneratorTarget::GetPolicyStatus*`: target policies come from the
/// target's creation-time snapshot; others from its directory's final state.
pub fn target_policy(ctx: &GenCtx, target: &Target, index: usize) -> PolicyStatus {
    if crate::policy_table::POLICIES[index].removed {
        return PolicyStatus::New;
    }
    if TARGET_POLICIES.contains(&index) {
        // `cmMakefile::RecordPolicies` fills every entry at target
        // creation; a missing entry only occurs for synthetic targets.
        return target
            .policies
            .get(index)
            .unwrap_or_else(|| directory_policy(ctx, target.makefile, index));
    }
    directory_policy(ctx, target.makefile, index)
}

fn directory_policy(ctx: &GenCtx, makefile: usize, index: usize) -> PolicyStatus {
    ctx.interp.makefiles[makefile]
        .policies
        .iter()
        .rev()
        .find_map(|frame| frame.map.get(index))
        .unwrap_or(PolicyStatus::Warn)
}

fn warning(ctx: &GenCtx, kind: MessageType, text: &str, backtrace: &[Frame]) {
    // INTEGRATION: use generation's typed diagnostic queue once available.
    if kind == MessageType::AuthorWarning {
        if ctx.interp.dev_warnings_as_errors {
            ctx.error(backtrace.to_vec(), text);
            return;
        }
        if ctx.interp.suppress_dev_warnings {
            return;
        }
    }
    let rendered = messages::render(kind, text, backtrace, Some(&ctx.interp.home_source));
    messages::print_diagnostic(kind, &rendered);
}

/// The non-diagnosing part of `cmTarget::ImportedGetFullPath` (shared by
/// configure-time LOCATION reads and generation).
pub fn imported_artifact_path<'a>(
    target: &'a Target,
    config: &str,
    artifact: ArtifactType,
) -> Option<&'a str> {
    if target.kind == TargetKind::InterfaceLibrary {
        return None;
    }
    let found = mapped_import_config(target, config)?;
    let implib = || {
        can_have_imported_implib(target)
            .then(|| import_prop(target, "IMPORTED_IMPLIB", &found.suffix))
            .flatten()
    };
    match artifact {
        ArtifactType::Runtime => found.location.or(found.implib).or_else(|| {
            import_prop(target, "IMPORTED_LOCATION", &found.suffix)
                .filter(|path| !path.is_empty())
                .or_else(implib)
        }),
        ArtifactType::Import => found.implib.or_else(implib),
    }
    .filter(|value| !value.is_empty())
}

pub(crate) fn imported_full_path(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    artifact: ArtifactType,
) -> String {
    let key = memo_key(&format!("import-path-{artifact:?}"), target, config);
    if let Some(value) = ctx.memo.borrow().get(&key) {
        return value.clone();
    }
    let mut result = None;
    if let Some(found) = mapped_import_config(target, config)
        && target.kind != TargetKind::InterfaceLibrary
    {
        let implib = || {
            can_have_imported_implib(target)
                .then(|| import_prop(target, "IMPORTED_IMPLIB", &found.suffix))
                .flatten()
        };
        result = match artifact {
            ArtifactType::Runtime => found.location.or(found.implib).or_else(|| {
                import_prop(target, "IMPORTED_LOCATION", &found.suffix)
                    .filter(|path| !path.is_empty())
                    .or_else(implib)
            }),
            ArtifactType::Import => found.implib.or_else(implib),
        };
    }
    let result = if let Some(path) = result.filter(|value| !value.is_empty()) {
        if artifact == ArtifactType::Runtime && target_uses_xcframework(target, path) {
            match crate::apple::xcframework_library(
                path,
                &ctx.var_safe(target.makefile, "CMAKE_SYSTEM_NAME"),
                &ctx.var_safe(target.makefile, "CMAKE_OSX_SYSROOT"),
            ) {
                Ok(library) => library.path,
                Err(message) => {
                    ctx.error(target.backtrace.clone(), message);
                    String::new()
                }
            }
        } else {
            path.to_owned()
        }
    } else {
        if target.kind != TargetKind::InterfaceLibrary {
            let property = match (target.kind, artifact) {
                (_, ArtifactType::Import) => "IMPORTED_IMPLIB",
                (TargetKind::SharedLibrary, _) => "IMPORTED_LOCATION or IMPORTED_IMPLIB",
                _ => "IMPORTED_LOCATION",
            };
            let configuration = if config.is_empty() {
                String::new()
            } else {
                format!(" configuration \"{config}\"")
            };
            let message = format!(
                "{property} not set for imported target \"{}\"{configuration}.",
                target.name
            );
            // cmTarget::GetFullPathInternal issues through the target's
            // owning makefile: its DirectoryBacktrace at generate time.
            let backtrace = ctx.dir_backtrace(target.makefile);
            match target_policy(ctx, target, 111) {
                PolicyStatus::New => ctx.error(backtrace, message),
                PolicyStatus::Warn => warning(
                    ctx,
                    MessageType::AuthorWarning,
                    &format!("{}\n{message}", policy::policy_warning(111)),
                    &backtrace,
                ),
                PolicyStatus::Old => {}
            }
        }
        format!("{}-NOTFOUND", target.name)
    };
    ctx.memo.borrow_mut().insert(key, result.clone());
    result
}

pub(crate) fn target_uses_xcframework(target: &Target, path: &str) -> bool {
    target.platform.apple
        && matches!(
            target.kind,
            TargetKind::StaticLibrary | TargetKind::SharedLibrary | TargetKind::UnknownLibrary
        )
        && crate::apple::is_path_to_xcframework(path)
}

/// `cmLocalGenerator::FindGeneratorTargetToUse`: a target as seen from a
/// local generator's directory, including the directory-scoped imported
/// targets that `cmMakefile::GetImportedTargets` lists there.
pub(super) fn target_in_directory<'a>(
    ctx: &GenCtx<'a>,
    makefile: usize,
    name: &str,
) -> Option<&'a Target> {
    crate::state::find_target_key_at(ctx.interp, makefile, name)
        .and_then(|key| ctx.interp.ext.targets.get(&key))
}

#[cfg(test)]
type TestSourceProps = Option<Box<dyn Fn(usize, &str, &str) -> Option<String>>>;

#[cfg(test)]
thread_local! {
    /// Test-only stand-in for the source-file model consulted by `source_prop`.
    pub(super) static TEST_SOURCE_PROPS: std::cell::RefCell<TestSourceProps> =
        const { std::cell::RefCell::new(None) };
}

/// A property of the cmSourceFile for `path` in directory `dir_index`
/// (including the global GENERATED registry and `$<TARGET_OBJECTS>` files).
/// `CUSTOM_COMMAND` is ON when a rule is attached to the source.
pub(crate) fn source_prop(
    ctx: &GenCtx,
    dir_index: usize,
    path: &str,
    name: &str,
) -> Option<String> {
    #[cfg(test)]
    if let Some(value) = TEST_SOURCE_PROPS.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|lookup| lookup(dir_index, path, name))
    }) {
        return value;
    }
    // cmMakefile::AddTargetObject marks only the sources it creates itself as
    // generated.
    if (name == "EXTERNAL_OBJECT"
        || name == "GENERATED"
            && crate::commands::target::find_known_source(ctx.interp, dir_index, path).is_none())
        && target_object_library(ctx, dir_index, path).is_some()
    {
        return Some("1".to_owned());
    }
    if name == "CUSTOM_COMMAND" {
        let index = crate::commands::target::find_known_source(ctx.interp, dir_index, path)?;
        return ctx.interp.ext.sources[&dir_index][index]
            .custom_command
            .as_ref()
            .map(|_| "1".to_owned());
    }
    crate::properties::get(
        ctx.interp,
        crate::properties::Object::Source(dir_index, path),
        name,
    )
}

/// `cmSourceFile::GetCompileOptions`/`GetIncludeDirectories`/
/// `GetCompileDefinitions`: the backtraced entry list for one of the three
/// source-file properties CMake stores as `BT<std::string>` vectors.
pub(crate) fn source_prop_entries(
    ctx: &GenCtx,
    dir_index: usize,
    path: &str,
    name: &str,
) -> Vec<(String, Vec<Frame>)> {
    let Some(index) = crate::commands::target::find_known_source(ctx.interp, dir_index, path)
    else {
        return Vec::new();
    };
    ctx.interp.ext.sources[&dir_index][index]
        .provenance
        .get(name)
        .cloned()
        .unwrap_or_default()
}

/// The OBJECT library whose `$<TARGET_OBJECTS>` named `path` in `dir`
/// (`cmSourceFile::GetObjectLibrary`).
pub(crate) fn target_object_library(ctx: &GenCtx, dir: usize, path: &str) -> Option<String> {
    let objects = ctx.target_objects.borrow();
    if objects.is_empty() || !is_full_path(path) {
        return None;
    }
    objects.get(&(dir, collapse_full_path(path, ""))).cloned()
}

/// Whether the source known as `path` in `dir` has `EXTERNAL_OBJECT` on
/// (by `$<TARGET_OBJECTS>`, the property, or its extension).
pub(super) fn is_external_object(ctx: &GenCtx, dir: usize, path: &str) -> bool {
    if !is_full_path(path) {
        return false;
    }
    if target_object_library(ctx, dir, path).is_some() {
        return true;
    }
    crate::commands::target::find_known_source(ctx.interp, dir, path).is_some_and(|index| {
        matches!(
            crate::util::filename_last_extension(path).as_str(),
            ".o" | ".obj" | ".lo"
        ) || is_on_opt(
            ctx.interp.ext.sources[&dir][index]
                .props
                .get("EXTERNAL_OBJECT"),
        )
    })
}

const LEGACY_SOURCE_EXTENSIONS: &[&str] = &[
    "c", "C", "c++", "cc", "cpp", "cxx", "cu", "mpp", "m", "M", "mm", "ixx", "cppm", "ccm", "cxxm",
    "c++m", "h", "hh", "h++", "hm", "hpp", "hxx", "in", "txx", "f", "F", "for", "f77", "f90",
    "f95", "f03", "hip", "ispc",
];

/// `cmSourceFile::ResolveFullPath` -> `cmSourceFile::FindFullPath` for a
/// source listed by `target`, consulting the configured source-file store
/// (`ext.sources`): locations pinned by earlier property lookups resolve
/// against their recorded directory, generated sources resolve against the
/// binary directory without a disk check, and the CMP0118/CMP0163 global
/// generated registry is consulted per directory.  `backtrace` is the
/// source entry's recorded backtrace
/// (`EvaluatedTargetPropertyEntry::Backtrace` in `processSources`).
fn resolve_source(
    ctx: &GenCtx,
    target: &Target,
    source: &str,
    backtrace: &[Frame],
    property: &impl Fn(&str, &str) -> Option<String>,
) -> Option<(String, bool)> {
    let makefile = target.makefile;
    let sf = crate::commands::target::find_source(ctx.interp, makefile, source);
    let query_location = crate::state::SourceFileLocation::new(ctx.interp, makefile, source);
    let mut location = sf.map_or_else(|| query_location.clone(), |sf| sf.location.clone());
    if sf.is_some() {
        // cmSourceFileLocation::Matches ends with Update(loc): a stored
        // ambiguous directory/extension is pinned to the looked-up name's
        // known values.  Generation cannot mutate the store, so apply the
        // same pin to the effective location.
        if location.ambiguous_directory && !query_location.ambiguous_directory {
            location.directory = query_location.directory.clone();
            location.ambiguous_directory = false;
        }
        if location.ambiguous_extension && !query_location.ambiguous_extension {
            location.name = query_location.name.clone();
            location.ambiguous_extension = false;
        }
    }
    // GetIsGenerated(CheckScope::GlobalAndLocal): the generated flag or the
    // locally stored GENERATED property (a value stored before CMP0118 /
    // CMP0163 became NEW still counts).
    let is_generated = sf.is_some_and(|sf| sf.generated)
        || is_on_opt(sf.and_then(|sf| sf.props.get("GENERATED")))
        || is_on_opt(property(source, "GENERATED").as_deref());
    // cmSourceFile::FindFullPathFailed belongs to the cmSourceFile, which
    // its directory and location identify (the stored source list can grow
    // and move while generator targets are added).
    let key = source_failure_key(makefile, &location);
    find_full_path(
        ctx,
        makefile,
        &location,
        is_generated,
        source,
        &key,
        backtrace,
    )
}

fn source_failure_key(makefile: usize, location: &crate::state::SourceFileLocation) -> String {
    format!("{makefile}:{}:{}", location.directory, location.name)
}

/// `cmSourceFile::ResolveFullPath` for a source file stored in directory
/// `makefile` (`cmMakefile::GetSourceFiles`): its full path, or "" after
/// reporting it missing in the directory's context.
pub(crate) fn resolve_stored_source(
    ctx: &GenCtx,
    makefile: usize,
    sf: &crate::state::SourceFile,
) -> String {
    let is_generated = sf.generated || is_on_opt(sf.props.get("GENERATED"));
    let key = source_failure_key(makefile, &sf.location);
    find_full_path(
        ctx,
        makefile,
        &sf.location,
        is_generated,
        &sf.location.name,
        &key,
        &directory_backtrace(ctx, makefile),
    )
    .map(|(path, _)| path)
    .unwrap_or_default()
}

/// `cmSourceFile::FindFullPath` for `location` in directory `makefile`.
/// A failure is reported once per `key` (the cmSourceFile).
fn find_full_path(
    ctx: &GenCtx,
    makefile: usize,
    location: &crate::state::SourceFileLocation,
    is_generated: bool,
    source: &str,
    key: &str,
    backtrace: &[Frame],
) -> Option<(String, bool)> {
    let mf = &ctx.interp.makefiles[makefile];
    let lpath = location.path();
    if is_generated {
        // DirectoryUseBinary for ambiguous directories.
        let mut loc = location.clone();
        if loc.ambiguous_directory {
            loc.directory = collapse_full_path(&loc.directory, &mf.binary_dir);
            loc.ambiguous_directory = false;
        }
        return Some((loc.path(), true));
    }

    let cmp0115 = directory_policy(ctx, makefile, 115);
    let cmp0163 = directory_policy(ctx, makefile, 163);
    let cmp0163new = cmp0163 != PolicyStatus::Old && cmp0163 != PolicyStatus::Warn;
    let cmp0118 = directory_policy(ctx, makefile, 118);
    let check_registry =
        cmp0163new || (cmp0118 != PolicyStatus::Old && cmp0118 != PolicyStatus::Warn);
    let generated_files = &ctx.interp.ext.generated_sources;

    let directories: &[&str] = if location.ambiguous_directory {
        &[mf.source_dir.as_str(), mf.binary_dir.as_str()]
    } else {
        &[""]
    };
    for dir in directories {
        let full = collapse_full_path(&lpath, dir);
        let generated = check_registry && generated_files.contains(&full);
        if generated || Path::new(&full).exists() {
            return Some((full, generated));
        }
        if cmp0115 != PolicyStatus::New {
            for extension in LEGACY_SOURCE_EXTENSIONS {
                let candidate = format!("{full}.{extension}");
                let generated = check_registry && generated_files.contains(&candidate);
                if generated || Path::new(&candidate).exists() {
                    if cmp0115 == PolicyStatus::Warn
                        && ctx
                            .interp
                            .ext
                            .reported_source_warnings
                            .borrow_mut()
                            .insert(format!("{makefile}:{source}"))
                    {
                        warning(
                            ctx,
                            MessageType::AuthorWarning,
                            &format!("{}\nFile:\n  {candidate}", policy::policy_warning(115)),
                            backtrace,
                        );
                    }
                    return Some((candidate, generated));
                }
            }
        }
    }

    let mut error = format!("Cannot find source file:\n  {lpath}");
    if cmp0115 != PolicyStatus::New {
        error.push_str(&format!(
            "\nTried extensions .{}",
            LEGACY_SOURCE_EXTENSIONS.join(" .")
        ));
    }
    if source == "FILE_SET" {
        error.push_str("\nHint: the FILE_SET keyword may only appear after a visibility specifier or another FILE_SET within the target_sources() command.");
    }
    // cmSourceFile::FindFullPathFailed: the failure is reported only once
    // per source for the whole generation, even though resolution runs in
    // several passes (trace, missing-sources check, ninja write).
    if ctx
        .interp
        .ext
        .reported_missing_sources
        .borrow_mut()
        .insert(key.to_owned())
    {
        ctx.error(backtrace.to_vec(), error);
    }
    None
}

fn source_extension(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .and_then(|file| file.rsplit_once('.'))
        .map_or("", |(_, extension)| extension)
}

pub(super) fn source_language(
    ctx: &GenCtx,
    path: &str,
    property: &impl Fn(&str, &str) -> Option<String>,
) -> String {
    property(path, "LANGUAGE")
        .filter(|language| !language.is_empty())
        .or_else(|| {
            ctx.interp
                .langs
                .extension_to_language
                .get(source_extension(path))
                .cloned()
        })
        .unwrap_or_default()
}

fn classify_source(
    target: &Target,
    path: &str,
    language: &str,
    file_set_kind: Option<SourceKind>,
    property: &impl Fn(&str, &str) -> Option<String>,
) -> SourceKind {
    let enabled = |name| is_on_opt(property(path, name).as_deref());
    if enabled("CUSTOM_COMMAND") {
        return SourceKind::CustomCommandOutput;
    }
    if matches!(
        target.kind,
        TargetKind::Utility | TargetKind::InterfaceLibrary
    ) {
        return SourceKind::Extra;
    }
    if target.unity_batched.contains(path) {
        return SourceKind::UnityBatched;
    }
    let extension = source_extension(path);
    if file_set_kind == Some(SourceKind::Header) || enabled("HEADER_FILE_ONLY") {
        SourceKind::Header
    } else if enabled("EXTERNAL_OBJECT") || matches!(extension, "obj" | "o" | "lo") {
        SourceKind::ExternalObject
    } else if !language.is_empty() {
        SourceKind::ObjectSource
    } else {
        // Ignored extensions have no separate kind. Known headers and
        // resources retain their classification even if the compiler ignores them.
        match extension.to_ascii_lowercase().as_str() {
            "def" => SourceKind::ModuleDefinition,
            "manifest" if !enabled("VS_DEPLOYMENT_CONTENT") => SourceKind::Manifest,
            "idl" | "resx" | "appxmanifest" | "manifest" | "pfx" | "xaml" => SourceKind::Resource,
            _ if matches!(
                extension,
                "h" | "hh" | "h++" | "hm" | "hpp" | "hxx" | "in" | "txx" | "inl"
            ) =>
            {
                SourceKind::Header
            }
            _ => SourceKind::Extra,
        }
    }
}

/// `cmSystemTools::SplitPath` for Unix paths: the root ("/") followed by the
/// remaining components (empty components are kept, as kwsys does).
fn split_path(path: &str) -> Vec<&str> {
    match path.strip_prefix('/') {
        Some("") => vec!["/"],
        Some(rest) => std::iter::once("/").chain(rest.split('/')).collect(),
        None => path.split('/').collect(),
    }
}

/// `cmSystemTools::ForceToRelativePath(local, remote)`.
pub(super) fn force_to_relative_path(local: &str, remote: &str) -> String {
    if !is_full_path(remote) {
        return remote.to_owned();
    }
    let local_parts = split_path(local);
    let remote_parts = split_path(remote);
    let common = local_parts
        .iter()
        .zip(&remote_parts)
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return remote.to_owned();
    }
    if common == remote_parts.len() && common == local_parts.len() {
        return ".".to_owned();
    }
    if common + 1 == remote_parts.len()
        && remote_parts[common].is_empty()
        && common == local_parts.len()
    {
        return "./".to_owned();
    }
    let mut relative = vec![".."; local_parts.len() - common];
    relative.extend(&remote_parts[common..]);
    relative.join("/")
}

/// `relativeIfUnder` in cmLocalGenerator.cxx.
fn relative_from_tree(top: &str, dir: &str, path: &str) -> String {
    if is_subdirectory(path, dir) || (is_subdirectory(dir, top) && is_subdirectory(path, top)) {
        force_to_relative_path(dir, path)
    } else {
        path.to_owned()
    }
}

fn object_stem(ctx: &GenCtx, target: &Target, path: &str) -> String {
    let directory = &ctx.interp.makefiles[target.makefile];
    let from_source = relative_from_tree(&ctx.interp.home_source, &directory.source_dir, path);
    let from_binary = relative_from_tree(&ctx.interp.home_binary, &directory.binary_dir, path);
    let rank = |path: &str| {
        let relative = !is_full_path(path);
        (
            relative,
            relative && !path.starts_with('.'),
            std::cmp::Reverse(path.len()),
        )
    };
    let chosen = if rank(&from_binary) > rank(&from_source) {
        from_binary
    } else {
        from_source
    };
    if is_full_path(&chosen) && ctx.interp.in_try_compile {
        filename_name(path)
    } else {
        chosen
    }
}

fn object_path_max(ctx: &GenCtx, directory: usize) -> usize {
    let Some(value) = ctx
        .var(directory, "CMAKE_OBJECT_PATH_MAX")
        .filter(|value| !value.is_empty())
    else {
        // cmLocalGenerator::ComputeObjectMaxPath: Windows object paths are
        // constrained to 250 characters unless the project overrides them.
        return if cfg!(windows) { 250 } else { 1000 };
    };
    let mut max = 0;
    let parsed = std::ffi::CString::new(value.as_str()).is_ok_and(|input| {
        // SAFETY: input is NUL terminated and %u takes a pointer to c_uint.
        unsafe { libc::sscanf(input.as_ptr(), c"%u".as_ptr(), &mut max) == 1 }
    });
    if parsed && max >= 128 {
        return max as usize;
    }
    let key = format!("target:object-max-path:{directory}");
    if ctx.memo.borrow_mut().insert(key, String::new()).is_none() {
        let why = if parsed {
            format!("{max}, which is less than the minimum of 128.")
        } else {
            format!("\"{value}\", which fails to parse as a positive integer.")
        };
        warning(
            ctx,
            MessageType::AuthorWarning,
            &format!("CMAKE_OBJECT_PATH_MAX is set to {why}  The value will be ignored."),
            &[],
        );
    }
    1000
}

fn shorten_object_name(name: &mut String, directory_len: usize, limit: usize) -> bool {
    if directory_len >= limit {
        return false;
    }
    let available = limit - directory_len;
    if name.len() <= available {
        return true;
    }
    let cutoff = name.len() - available + 32;
    let slash = name
        .bytes()
        .enumerate()
        .skip(cutoff)
        .find(|&(_, byte)| byte == b'/')
        .or_else(|| {
            name.bytes()
                .enumerate()
                .take(cutoff.saturating_add(1))
                .rfind(|&(_, byte)| byte == b'/')
        })
        .map(|(index, _)| index);
    let Some(slash) = slash.filter(|&index| index >= cutoff || index > 32) else {
        return false;
    };
    *name = format!(
        "{:x}{}",
        Md5::digest(&name.as_bytes()[..slash]),
        &name[slash..]
    );
    slash >= cutoff
}

fn cuda_object_extension(ctx: &GenCtx, target: &Target) -> Option<&'static str> {
    if ctx
        .var_safe(target.makefile, "CMAKE_CUDA_COMPILER_ID")
        .is_empty()
    {
        return None;
    }
    [
        ("CUDA_PTX_COMPILATION", ".ptx"),
        ("CUDA_CUBIN_COMPILATION", ".cubin"),
        ("CUDA_FATBIN_COMPILATION", ".fatbin"),
        ("CUDA_OPTIX_COMPILATION", ".optixir"),
    ]
    .into_iter()
    .find_map(|(property, extension)| is_on_opt(target.props.get(property)).then_some(extension))
}

fn object_file_name(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    path: &str,
    language: &str,
    property: &impl Fn(&str, &str) -> Option<String>,
) -> String {
    if ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode") {
        return format!("{}.o", crate::util::filename_without_last_extension(path));
    }
    let mut name = object_stem(ctx, target, path);
    let pch = property(path, "PCH_EXTENSION");
    if property(path, "UNITY_SOURCE_FILE").is_some() || pch.is_some() || name.contains("cmake_pch")
    {
        let regex = crate::cmregex::Regex::new("(CMakeFiles/[^/]+.dir/)")
            .expect("static regular expression");
        if let Some((start, end)) = regex.find(&name).and_then(|found| found.groups[0]) {
            name.replace_range(start..end, "");
        }
    }
    let custom_extension = pch
        .as_deref()
        .or_else(|| cuda_object_extension(ctx, target));
    if !is_on_opt(property(path, "KEEP_EXTENSION").as_deref()) {
        let variable = format!("CMAKE_{language}_OUTPUT_EXTENSION_REPLACE");
        if (custom_extension.is_some() || is_on_opt(ctx.var(target.makefile, &variable).as_deref()))
            && let Some(dot) = name.rfind('.')
        {
            name.truncate(dot);
        }
        let extension = custom_extension.or_else(|| {
            ctx.interp
                .langs
                .output_extension
                .get(language)
                .map(String::as_str)
        });
        if let Some(extension) = extension {
            name.push_str(extension);
        }
    }

    let prefix = format!("target:object-name:{}:", target.makefile);
    let key = format!("{prefix}{name}");
    if let Some(cached) = ctx.memo.borrow().get(&key) {
        return cached.clone();
    }
    name = name
        .trim_start_matches('/')
        .replace([':', ' '], "_")
        .replace("../", "__/");
    if is_on_opt(
        ctx.var(target.makefile, "CMAKE_MANGLE_OBJECT_FILE_NAMES")
            .as_deref(),
    ) {
        name = name.replace('+', "_p_");
        let mut index = 0;
        while name.contains("_p_")
            && ctx
                .memo
                .borrow()
                .iter()
                .any(|(key, existing)| key.starts_with(&prefix) && *existing == name)
        {
            name = name.replace("_p_", &format!("_p{index}_"));
            index += 1;
        }
    }

    let directory = object_directory(ctx, target, config);
    let max = object_path_max(ctx, target.makefile);
    if !shorten_object_name(&mut name, directory.len(), max) {
        let warning_key = format!("target:object-path-violation:{directory}");
        if ctx
            .memo
            .borrow_mut()
            .insert(warning_key, String::new())
            .is_none()
        {
            warning(
                ctx,
                MessageType::Warning,
                &format!(
                    "The object file directory\n  {directory}\nhas {} characters.  The maximum full path to an object file is {max} characters (see CMAKE_OBJECT_PATH_MAX).  Object file\n  {name}\ncannot be safely placed under this directory.  The build may not work correctly.",
                    directory.len()
                ),
                &[],
            );
        }
    }
    ctx.memo.borrow_mut().insert(key, name.clone());
    name
}

#[derive(Default)]
struct SourceLinkClosure<'a> {
    entries: Vec<(&'a Target, Vec<Frame>)>,
    context_dependent: bool,
}

fn link_closure_entries<'a>(
    ctx: &GenCtx<'a>,
    target: &Target,
    config: &str,
) -> SourceLinkClosure<'a> {
    // GetSourceFilePaths consumes the memoized compile-use link
    // implementation.  In particular it must not evaluate LINK_LIBRARIES
    // again: generator-expression diagnostics are emitted by the real
    // implementation computation, while the closure walk below only reads
    // the memoized items and interfaces (cmEvaluatedTargetProperty.cxx's
    // AddInterfaceEntries).  The backtrace inherited by transitive entries
    // is that of the implementation item through which the first dependency
    // was reached.
    let query = super::link::Query::with_usage(ctx, config, "", true);
    let mut seen = HashSet::from([(target.makefile, target.name.as_str())]);
    let mut pending: Vec<_> = super::link::implementation(&query, target)
        .into_iter()
        .filter_map(|item| item.target.map(|dep| (dep, item.backtrace.to_vec())))
        .collect();
    pending.reverse();
    let mut closure = Vec::new();
    while let Some((dep, backtrace)) = pending.pop() {
        if !seen.insert((dep.makefile, &dep.name)) {
            continue;
        }
        let items = super::link::interface(&query, dep, target).libraries;
        pending.extend(
            items
                .into_iter()
                .rev()
                .filter_map(|item| item.target.map(|provider| (provider, backtrace.clone()))),
        );
        closure.push((dep, backtrace));
    }
    SourceLinkClosure {
        entries: closure,
        context_dependent: super::link::implementation_context_sensitive(&query, target),
    }
}

pub(super) fn evaluated_links(
    ctx: &GenCtx,
    provider: &Target,
    head: &Target,
    property: &str,
) -> Vec<String> {
    expand_list(
        &ctx.genex_with_dag(
            provider.props.get(property).unwrap_or_default(),
            provider,
            head,
            property,
            None,
        ),
        false,
    )
}

/// `EvaluateTargetPropertyEntries`: one evaluated entry per recorded
/// provenance entry, each carrying the appending command's backtrace.
/// Falls back to a single entry without a backtrace when the property was
/// written without provenance tracking.
fn evaluated_entries_meta(
    ctx: &GenCtx,
    provider: &Target,
    head: &Target,
    property: &str,
) -> Vec<(Vec<String>, Vec<Frame>, bool)> {
    match provider.provenance.get(property) {
        Some(entries) if !entries.is_empty() => entries
            .iter()
            .map(|(value, backtrace)| {
                let outcome = ctx.genex_with_dag_bt_outcome(
                    value,
                    provider,
                    head,
                    property,
                    property,
                    (None, false),
                    backtrace,
                );
                (
                    expand_list(&outcome.value, false),
                    backtrace.clone(),
                    outcome.context_sensitive,
                )
            })
            .collect(),
        _ => vec![(
            evaluated_links(ctx, provider, head, property),
            Vec::new(),
            false,
        )],
    }
}

pub(crate) fn evaluated_entries(
    ctx: &GenCtx,
    provider: &Target,
    head: &Target,
    property: &str,
) -> Vec<(Vec<String>, Vec<Frame>)> {
    evaluated_entries_meta(ctx, provider, head, property)
        .into_iter()
        .map(|(sources, backtrace, _)| (sources, backtrace))
        .collect()
}

/// `cmLocalGenerator::DirectoryBacktrace`: the makefile's persistent
/// file-scope frame, used for diagnostics issued through the local generator.
pub(crate) fn directory_backtrace(ctx: &GenCtx, makefile: usize) -> Vec<Frame> {
    let makefile_index = makefile;
    let makefile = &ctx.interp.makefiles[makefile];
    let file = makefile
        .list_files
        .first()
        .cloned()
        .unwrap_or_else(|| format!("{}/CMakeLists.txt", makefile.source_dir));
    vec![Frame::directory(Rc::from(file.as_str()), makefile_index)]
}

/// `(full_path, set, entry_backtrace)` for every file-set member,
/// in `cmFileSet` file-entry order so each file keeps the `target_sources`
/// call-site backtrace of its `FILES` entry.
pub(crate) fn file_sets<'t>(
    ctx: &GenCtx,
    target: &'t Target,
) -> Vec<(String, &'t FileSet, Vec<Frame>)> {
    let mut files = Vec::new();
    for names in ["HEADER_SETS", "CXX_MODULE_SETS"] {
        for name in expand_list(target.props.get(names).unwrap_or_default(), false) {
            if let Some(set) = target.file_sets.get(&name) {
                files.extend(
                    evaluate_file_set(ctx, target, set)
                        .into_iter()
                        .map(|(file, _, backtrace)| (file, set, backtrace)),
                );
            }
        }
    }
    files
}

/// `cmFileSet::EvaluateDirectoryEntries` and `EvaluateFileEntry`: preserve
/// original path spellings for diagnostics and use collapsed paths for lookup.
pub(super) fn evaluate_file_set(
    ctx: &GenCtx,
    target: &Target,
    set: &FileSet,
) -> Vec<(String, String, Vec<Frame>)> {
    let source = &ctx.interp.makefiles[target.makefile].source_dir;
    let key = ctx.target_key(target);
    let resolve = |path: String| {
        if is_full_path(&path) {
            path
        } else {
            format!("{source}/{path}")
        }
    };
    let evaluate = |value: &str, backtrace: &[Frame]| -> Vec<_> {
        expand_list(value, false)
            .into_iter()
            .flat_map(|entry| {
                expand_list(
                    &ctx.genex_full(&entry, target.makefile, Some(&key), None, false, backtrace),
                    false,
                )
            })
            .map(resolve)
            .collect()
    };
    let mut directories: Vec<(String, String)> = Vec::new();
    for (entry, backtrace) in &set.base_dirs {
        for dir in evaluate(entry, backtrace) {
            let collapsed = collapse_full_path(&dir, source);
            if let Some((prior, _)) = directories.iter().find(|(prior, prior_collapsed)| {
                (is_subdirectory(&collapsed, prior_collapsed)
                    || is_subdirectory(prior_collapsed, &collapsed))
                    && std::fs::canonicalize(&dir)
                        .ok()
                        .zip(std::fs::canonicalize(prior).ok())
                        .is_none_or(|(a, b)| a != b)
            }) {
                ctx.error(
                    backtrace.clone(),
                    format!("Base directories in file set cannot be subdirectories of each other:\n  {prior}\n  {dir}"),
                );
                return Vec::new();
            }
            directories.push((dir, collapsed));
        }
    }
    let mut files = Vec::new();
    for (entry, backtrace) in &set.files {
        for file in evaluate(entry, backtrace) {
            let collapsed = collapse_full_path(&file, source);
            if let Some((_, base)) = directories
                .iter()
                .find(|(_, base)| is_subdirectory(&collapsed, base))
            {
                let relative = crate::util::relative_if_under(base, &collapsed);
                files.push((collapsed, relative, backtrace.clone()));
            } else {
                let mut error =
                    format!("File:\n  {file}\nmust be in one of the file set's base directories:");
                for (dir, _) in &directories {
                    error.push_str("\n  ");
                    error.push_str(dir);
                }
                ctx.error(backtrace.clone(), error);
            }
        }
    }
    files
}

/// One evaluated item of `GetSourceFilePaths`.
enum Listed {
    /// A source path and, for INTERFACE_SOURCES, the providing target.
    Path {
        path: String,
        provider: Option<String>,
        /// `EvaluatedTargetPropertyEntry::Backtrace`: the backtrace of the
        /// command that appended the containing source entry.
        backtrace: Vec<Frame>,
    },
    /// `$<TARGET_OBJECTS:lib>` of a directly linked OBJECT library.
    Object {
        path: String,
        library: String,
        backtrace: Vec<Frame>,
    },
}

/// `cmGeneratorTarget::GetSourceFilePaths` + `ComputeKindedSources`.
fn collect_sources<'a>(
    ctx: &GenCtx<'a>,
    target: &Target,
    config: &str,
    compile_closure: impl FnOnce() -> SourceLinkClosure<'a>,
    property: &impl Fn(&str, &str) -> Option<String>,
) -> (Vec<SourceInfo>, bool) {
    let mut context_dependent = false;
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    let debug_sources = expand_list(
        &ctx.var_safe(target.makefile, "CMAKE_DEBUG_TARGET_PROPERTIES"),
        false,
    )
    .iter()
    .any(|prop| prop == "SOURCES");
    // GetSourceFilePaths processes each group's entries before evaluating
    // the next group. For example, an invalid direct source is diagnosed
    // before AddInterfaceEntries resolves any deprecated link items.
    let mut process_sources = |entries: Vec<Vec<Listed>>| {
        for entry in entries {
            // Resolve the whole entry first; an unresolvable source drops the
            // entry and ends this processSources call.
            let mut resolved = Vec::new();
            for item in entry {
                let (path, generated, listed, object_library, backtrace) = match item {
                    Listed::Object {
                        path,
                        library,
                        backtrace,
                    } => (path.clone(), true, path, Some(library), backtrace),
                    Listed::Path {
                        path: source,
                        provider,
                        backtrace,
                    } => {
                        let Some((path, generated)) =
                            resolve_source(ctx, target, &source, &backtrace, property)
                        else {
                            return;
                        };
                        if let Some(provider) = provider
                            && !is_full_path(&source)
                        {
                            ctx.error(
                            directory_backtrace(ctx, target.makefile),
                            format!(
                                "Target \"{provider}\" contains relative path in its INTERFACE_SOURCES:\n  \"{source}\""
                            ),
                        );
                            return;
                        }
                        (path, generated, source, None, backtrace)
                    }
                };
                resolved.push((path, generated, listed, object_library, backtrace));
            }
            let mut used_sources = String::new();
            let mut log_backtrace = Vec::new();
            for (path, generated, listed, object_library, backtrace) in resolved {
                if !seen.insert(path.clone()) {
                    continue;
                }
                if debug_sources {
                    if used_sources.is_empty() {
                        log_backtrace.clone_from(&backtrace);
                    }
                    used_sources.push_str(&format!(" * {path}\n"));
                }
                paths.push((path, generated, listed, object_library, backtrace));
            }
            if !used_sources.is_empty() {
                ctx.message(
                    MessageType::Log,
                    log_backtrace,
                    format!("Used sources for target {}:\n{used_sources}", target.name),
                );
            }
        }
    };
    process_sources(
        evaluated_entries_meta(ctx, target, target, "SOURCES")
            .into_iter()
            .map(|(sources, backtrace, sensitive)| {
                context_dependent |= sensitive;
                sources
                    .into_iter()
                    .map(|path| Listed::Path {
                        path,
                        provider: None,
                        backtrace: backtrace.clone(),
                    })
                    .collect()
            })
            .collect(),
    );
    // AddInterfaceEntries(INTERFACE_SOURCES) over the compile closure.
    let mut interface_entries = Vec::new();
    let compile_closure = compile_closure();
    context_dependent |= compile_closure.context_dependent;
    for (provider, backtrace) in compile_closure.entries {
        for (sources, _, sensitive) in
            evaluated_entries_meta(ctx, provider, target, "INTERFACE_SOURCES")
        {
            context_dependent |= sensitive;
            interface_entries.push(
                sources
                    .into_iter()
                    .map(|path| Listed::Path {
                        path,
                        provider: Some(provider.name.clone()),
                        backtrace: backtrace.clone(),
                    })
                    .collect::<Vec<Listed>>(),
            );
        }
    }
    process_sources(interface_entries);
    // AddObjectEntries: objects of OBJECT libraries in the link
    // implementation, each carrying its link item's backtrace.
    if target.kind != TargetKind::ObjectLibrary {
        let link_query = super::link::Query::new(ctx, config, "");
        let link_implementation = super::link::implementation(&link_query, target);
        context_dependent |= super::link::implementation_context_sensitive(&link_query, target);
        let mut entries = Vec::new();
        for item in &link_implementation {
            {
                let Some(library) = item.target.filter(|dep| {
                    dep.kind == TargetKind::ObjectLibrary && !std::ptr::eq(*dep, target)
                }) else {
                    continue;
                };
                let backtrace = item.backtrace.to_vec();
                let objects = if library.imported {
                    let list = mapped_import_config(library, config).and_then(|info| info.location);
                    expand_list(list.unwrap_or_default(), false)
                } else {
                    let object_dir = collapse_full_path(
                        &object_directory_for_buildsystem(ctx, library, config),
                        "",
                    );
                    sources(ctx, library, config)
                        .iter()
                        .filter(|source| source.kind == SourceKind::ObjectSource)
                        .map(|source| format!("{object_dir}/{}", source.object_name))
                        .collect()
                };
                // AddObjectEntries evaluates $<TARGET_OBJECTS:lib> in the
                // consumer's directory: cmMakefile::AddTargetObject files
                // each object there.
                {
                    let mut registry = ctx.target_objects.borrow_mut();
                    for object in &objects {
                        registry.insert(
                            (target.makefile, collapse_full_path(object, "")),
                            library.name.clone(),
                        );
                    }
                }
                // TargetObjectsNode with EvaluateForBuildsystem: imported
                // objects and per-config object directories (generators
                // supporting cross-config builds) are context sensitive;
                // otherwise the object library's own
                // HasContextDependentSources decides.
                if library.imported
                    || ctx
                        .interp
                        .get_def("CMAKE_GENERATOR")
                        .is_some_and(|generator| generator == "Ninja Multi-Config")
                    || ctx
                        .source_contexts
                        .borrow()
                        .get(&ctx.target_key(library))
                        .and_then(|state| state.context_dependent)
                        == Some(true)
                {
                    context_dependent = true;
                }
                entries.push(
                    objects
                        .into_iter()
                        .map(|path| Listed::Object {
                            path: collapse_full_path(&path, ""),
                            library: library.name.clone(),
                            backtrace: backtrace.clone(),
                        })
                        .collect(),
                );
            }
        }
        process_sources(entries);
    }
    let mut header_set = HashSet::new();
    let mut cxx_module_sets = HashSet::new();
    let mut set_files = Vec::new();
    for (file, set, backtrace) in file_sets(ctx, target) {
        if set.kind == "HEADERS" {
            // addFileSetEntry marks HEADERS members HEADER_FILE_ONLY.
            header_set.insert(file.clone());
        } else if set.kind == "CXX_MODULES" {
            cxx_module_sets.insert(file.clone());
        }
        set_files.push(Listed::Path {
            path: file,
            provider: None,
            backtrace,
        });
    }
    if target
        .file_sets
        .values()
        .flat_map(|set| set.base_dirs.iter().chain(set.files.iter()))
        .any(|(value, _)| value.contains("$<"))
    {
        context_dependent = true;
    }
    process_sources(vec![set_files]);

    let mut found = Vec::new();
    let mut bad_objects = Vec::new();
    for (path, generated, listed, object_library, backtrace) in paths {
        let object_library =
            object_library.or_else(|| target_object_library(ctx, target.makefile, &path));
        if object_library.is_some() {
            found.push(SourceInfo {
                path,
                language: String::new(),
                kind: SourceKind::ExternalObject,
                object_name: String::new(),
                generated,
                object_library,
                backtrace,
            });
            continue;
        }
        let language = source_language(ctx, &path, property);
        let set_kind = header_set.contains(&path).then_some(SourceKind::Header);
        let mut kind = classify_source(target, &path, &language, set_kind, property);
        // `cmGeneratorTarget::GetKindedSources`: CXX_MODULES members
        // of a synthetic (non-normal, non-imported) target are
        // BMI-only C++ module sources.
        if cxx_module_sets.contains(&path) && target.synthetic && !target.imported {
            kind = SourceKind::CxxModuleSource;
        }
        if target.kind == TargetKind::ObjectLibrary
            && (kind == SourceKind::ModuleDefinition
                || (kind == SourceKind::Resource
                    && source_extension(&path).eq_ignore_ascii_case("idl")))
        {
            bad_objects.push(filename_name(&listed));
        }
        let object_name = if kind == SourceKind::ObjectSource {
            object_file_name(ctx, target, config, &path, &language, property)
        } else {
            String::new()
        };
        found.push(SourceInfo {
            path,
            language,
            kind,
            object_name,
            generated,
            object_library: None,
            backtrace,
        });
    }
    let ghs =
        crate::generator::ghs::is_ghs_multi(ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or(""));
    if ghs || ctx.interp.ext.visual_studio.is_some() {
        use_short_object_names(ctx, &mut found, ghs);
    }
    if !bad_objects.is_empty() {
        ctx.error(target.backtrace.clone(), format!(
            "OBJECT library \"{}\" contains:\n  {}\nbut may contain only sources that compile, header files, and other files that would not affect linking of a normal library.",
            target.name, bad_objects.join("\n  ")
        ));
    }
    (found, context_dependent)
}

/// `cmGlobalGenerator::IsExcluded(root, target)`.
/// Only for multi-config generators that cannot vary it by configuration.
pub fn is_excluded(ctx: &GenCtx, root: usize, target: &Target) -> bool {
    if !super::ninja::is_in_build_system(target) {
        return true;
    }
    if let Some(value) = target.props.get("EXCLUDE_FROM_ALL") {
        // Expand the property value per configuration.
        let (mut true_count, mut false_count) = (0, 0);
        for config in &ctx.configs {
            let evaluated = ctx.for_config(config).for_directory(root).genex_with_dag(
                value,
                target,
                target,
                "EXCLUDE_FROM_ALL",
                None,
            );
            if crate::util::is_on(&evaluated) {
                true_count += 1;
            } else {
                false_count += 1;
            }
        }
        if true_count > 0 && false_count > 0 {
            ctx.error(
                ctx.dir_backtrace(root),
                format!(
                    "The EXCLUDE_FROM_ALL property of target \"{}\" varies by configuration. This is not supported by the \"{}\" generator.",
                    target.name,
                    ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or_default()
                ),
            );
        }
        return true_count > 0;
    }
    // The target is included in its directory; check the directory.
    directory_is_excluded(ctx, root, target.makefile)
}

/// `cmGlobalGenerator::IsExcluded` for a directory below a project's root.
pub fn directory_is_excluded(ctx: &GenCtx, root: usize, dir: usize) -> bool {
    let mut at = Some(dir);
    while let Some(dir) = at {
        if dir == root {
            return false;
        }
        if ctx.interp.makefiles[dir]
            .props
            .get("EXCLUDE_FROM_ALL")
            .is_some_and(crate::util::is_on)
        {
            return true;
        }
        at = ctx.interp.makefiles[dir].parent;
    }
    false
}

/// The `GLOBAL_TARGET` `cmGlobalGenerator::CreateGlobalTarget` adds to
/// `dir`: a Normal target whose INCLUDE_DIRECTORIES start from the
/// directory property, as `cmTarget`'s constructor initializes it.
pub fn global_target(interp: &crate::interp::Interp, dir: usize, name: &str) -> Target {
    let mut target = Target::new(name, TargetKind::GlobalTarget, dir);
    if let Some(value) = interp.makefiles[dir].props.get("INCLUDE_DIRECTORIES") {
        target.props.set("INCLUDE_DIRECTORIES", value.to_owned());
        target.provenance.insert(
            "INCLUDE_DIRECTORIES".to_owned(),
            crate::commands::target::directory_entries(interp, dir, "INCLUDE_DIRECTORIES"),
        );
    }
    if let Some(system) = interp.ext.directory_system_includes.get(&dir) {
        target.system_include_directories.clone_from(system);
    }
    target
}

/// The object name `cmLocalVisualStudioGenerator` gives a source that has a
/// unique base name in its target.
pub fn short_object_name(ctx: &GenCtx, path: &str, language: &str) -> String {
    let extensions = &ctx.interp.langs.output_extension;
    crate::util::filename_without_last_extension(path)
        + extensions.get(language).map_or(".o", String::as_str)
}

/// `ComputeObjectFilenames` of the Visual Studio and Green Hills MULTI
/// generators: object names are the base name of the source.  Only a
/// case-insensitive collision uses the target-relative object path, which
/// MULTI flattens.
fn use_short_object_names(ctx: &GenCtx, sources: &mut [SourceInfo], flatten: bool) {
    let mut counts = std::collections::HashMap::<String, usize>::new();
    let compiled = |source: &&mut SourceInfo| source.kind == SourceKind::ObjectSource;
    for source in sources.iter_mut().filter(compiled) {
        let name = short_object_name(ctx, &source.path, &source.language);
        *counts.entry(name.to_ascii_lowercase()).or_default() += 1;
    }
    for source in sources.iter_mut().filter(compiled) {
        let name = short_object_name(ctx, &source.path, &source.language);
        if counts[&name.to_ascii_lowercase()] == 1 {
            source.object_name = name;
        } else if flatten {
            source.object_name = source.object_name.replace('/', "_");
        }
    }
}

/// `GetSourceFiles` and `ComputeObjectMapping`.
pub fn sources(ctx: &GenCtx, target: &Target, config: &str) -> std::rc::Rc<Vec<SourceInfo>> {
    let target_key = ctx.target_key(target);
    if let Some(state) = ctx.source_contexts.borrow().get(&target_key)
        && state.context_dependent == Some(false)
        && let Some((_, first)) = state.configs.iter().next()
    {
        return first.clone();
    }
    let key = memo_key("sources", target, config);
    if let Some(cached) = ctx.sources.borrow().get(&key) {
        return cached.clone();
    }
    // GetKindedSources: an uninitialized entry means the SOURCES depend on
    // themselves (e.g. $<TARGET_OBJECTS:self>).
    let pending = format!("{key}:pending");
    if ctx
        .memo
        .borrow_mut()
        .insert(pending.clone(), String::new())
        .is_some()
    {
        ctx.error(
            target.backtrace.clone(),
            format!(
                "The SOURCES of \"{}\" use a generator expression that depends on the SOURCES themselves.",
                target.name
            ),
        );
        return std::rc::Rc::new(Vec::new());
    }
    // cmGeneratorTarget::KindedSourcesMap memoizes (target, config) sources
    // globally, so diagnostics from this computation are reported only on
    // its first evaluation of the generation.
    let first = ctx
        .interp
        .ext
        .computed_sources
        .borrow_mut()
        .insert(key.clone());
    let diagnostics = ctx.errors.borrow().len();
    let (computed, context_dependent) = collect_sources(
        ctx,
        target,
        config,
        || link_closure_entries(ctx, target, config),
        &|path, name| source_prop(ctx, target.makefile, path, name),
    );
    // ComputeKindedSources creates the resolved sources on the makefile.
    // Kate is the consumer of this directory-wide view in this port.
    if ctx.interp.ext.extra_generator.as_deref() == Some("Kate") {
        let mut makefile_sources = ctx.makefile_sources.borrow_mut();
        let files = makefile_sources.entry(target.makefile).or_default();
        for source in &computed {
            // AddTargetObject owns its generated source separately from a
            // source explicitly listed in the directory with the same path.
            if source.object_library.is_none() {
                *files.entry(source.path.clone()).or_default() |= source.generated;
            }
        }
    }
    let computed = std::rc::Rc::new(computed);
    if !first {
        ctx.errors.borrow_mut().truncate(diagnostics);
    }
    ctx.sources.borrow_mut().insert(key, computed.clone());
    {
        let mut states = ctx.source_contexts.borrow_mut();
        let state = states.entry(target_key).or_default();
        state
            .configs
            .insert(config.to_ascii_uppercase(), computed.clone());
        state.context_dependent = match (state.context_dependent, context_dependent) {
            (None, sensitive) => Some(sensitive),
            (Some(false), true) => Some(true),
            (Some(true), false) if state.configs.len() == 1 => Some(false),
            (prior, _) => prior,
        };
    }
    ctx.memo.borrow_mut().remove(&pending);
    computed
}

/// `cmGeneratorTarget::HaveCxx20ModuleSources`: whether any of the target's
/// file sets is a `CXX_MODULES` set.  This is a property of the target's
/// file sets (upstream iterates `GetAllFileSetNames`), not of its compiled
/// sources, so it holds for IMPORTED and synthetic targets as well.
pub fn have_cxx20_module_sources(target: &Target) -> bool {
    target
        .file_sets
        .values()
        .any(|set| set.kind == "CXX_MODULES")
}

/// `cmTarget::CanCompileSources`.
pub fn can_compile_sources(target: &Target) -> bool {
    // `cmTarget::CanCompileSources`: synthetic (imported C++ module)
    // targets compile their BMIs.
    if target.synthetic && !target.imported {
        return true;
    }
    !target.imported
        && matches!(
            target.kind,
            TargetKind::Executable
                | TargetKind::StaticLibrary
                | TargetKind::SharedLibrary
                | TargetKind::ModuleLibrary
                | TargetKind::ObjectLibrary
        )
}

/// `cmGlobalGenerator::CheckTargetsForMissingSources`. Returns true when an
/// error was reported (generation must stop). Source resolution happens
/// first (it runs during `ComputeTargetCompileFeatures` and the other
/// pre-generation target computations), so all "Cannot find source file"
/// diagnostics precede the "No SOURCES" diagnostics.
pub fn check_targets_for_missing_sources(ctx: &GenCtx) -> bool {
    // cmLocalGenerator::TraceDependencies resolves the sources of every
    // target in the build system (including utility targets) before
    // CheckTargetsForMissingSources runs, so "Cannot find source file"
    // diagnostics are emitted for all of them even though only compilable
    // targets get the "No SOURCES" check.  sources() records the diagnostics;
    // evaluation files are still written afterwards (cmGlobalGenerator::
    // Generate runs ProcessEvaluationFiles even when the fatal flag is set).
    let mut failed = false;
    for makefile in 0..ctx.interp.makefiles.len() {
        for key in &ctx.interp.makefiles[makefile].targets {
            let Some(target) = ctx.interp.ext.targets.get(key) else {
                continue;
            };
            if target.kind == TargetKind::GlobalTarget || !super::ninja::is_in_build_system(target)
            {
                continue;
            }
            let local = ctx.for_directory(makefile);
            if !can_compile_sources(target) || is_on_opt(target.props.get("ghs_integrity_app")) {
                sources(&local, target, &local.config);
                continue;
            }
            // GetAllConfigSources: ComputeAllConfigSources computes (and
            // diagnoses) the sources of every configuration of the target's
            // own directory, one target at a time, and the target's error
            // follows its own computation.
            let mut empty = true;
            for config in &local.configs {
                let configured = if *config == local.config {
                    sources(&local, target, config)
                } else {
                    sources(&local.for_config(config), target, config)
                };
                empty &= configured.is_empty();
            }
            if empty {
                ctx.error(
                    target.backtrace.clone(),
                    format!("No SOURCES given to target: {}", target.name),
                );
                failed = true;
            }
        }
    }
    failed
}

/// `cmLinkImplementation::Languages`: sorted languages of the target's own
/// compiled sources, including `$<TARGET_OBJECTS>` libraries.
pub(super) fn link_implementation_languages(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
) -> Vec<String> {
    let found = sources(ctx, target, config);
    let mut languages = BTreeSet::new();
    target_languages(ctx, target, config, &found, &mut languages);
    languages.into_iter().collect()
}

/// `cmGeneratorTarget::GetLanguages`: languages of all sources plus those of
/// OBJECT libraries whose objects are among them.
pub(crate) fn target_languages(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    sources_found: &[SourceInfo],
    languages: &mut BTreeSet<String>,
) {
    if !can_compile_sources(target) {
        return;
    }
    let mut libraries = BTreeSet::new();
    for source in sources_found {
        if !source.language.is_empty() {
            languages.insert(source.language.clone());
        }
        if let Some(library) = &source.object_library {
            libraries.insert(library.clone());
        }
    }
    for library in libraries {
        if let Some(library) = target_in_directory(ctx, target.makefile, &library) {
            let found = sources(ctx, library, config);
            target_languages(ctx, library, config, &found, languages);
        }
    }
}

/// The iteration order of a `std::unordered_set<std::string>` with the given
/// insertions, as libstdc++ implements it: the order that CMake visits the
/// languages of a link closure in.
fn unordered_set_order(insertions: &[String]) -> Vec<String> {
    const MUL: u64 = 0xc6a4_a793_5bd1_e995;
    fn mix(value: u64) -> u64 {
        value ^ (value >> 47)
    }
    fn hash(text: &str) -> u64 {
        let load = |bytes: &[u8]| {
            bytes
                .iter()
                .rev()
                .fold(0u64, |value, byte| (value << 8) | u64::from(*byte))
        };
        let mut hash = 0xc70f_6907 ^ (text.len() as u64).wrapping_mul(MUL);
        let chunks = text.as_bytes().chunks_exact(8);
        let rest = chunks.remainder();
        for chunk in chunks {
            hash ^= mix(load(chunk).wrapping_mul(MUL)).wrapping_mul(MUL);
            hash = hash.wrapping_mul(MUL);
        }
        if !rest.is_empty() {
            hash ^= load(rest);
            hash = hash.wrapping_mul(MUL);
        }
        mix(mix(hash).wrapping_mul(MUL))
    }
    // The first insertion allocates 13 buckets, which hold every language
    // set. A node goes to the front of its bucket, and a new bucket goes to
    // the front of the list.
    let mut order: Vec<(u64, &String)> = Vec::new();
    for text in insertions {
        if order.iter().any(|(_, other)| *other == text) {
            continue;
        }
        let bucket = hash(text) % 13;
        let position = order
            .iter()
            .position(|(other, _)| *other == bucket)
            .unwrap_or(0);
        order.insert(position, (bucket, text));
    }
    order.into_iter().map(|(_, text)| text.clone()).collect()
}

#[derive(Default)]
pub(super) struct LinkClosure {
    languages: Vec<String>,
    linker_language: String,
}

/// `cmGeneratorTarget::GetLinkClosure(config)->Languages`.
pub(super) fn closure_languages(ctx: &GenCtx, target: &Target, config: &str) -> Vec<String> {
    link_closure(ctx, target, config).languages.clone()
}

/// `cmTargetSelectLinker`.
fn select_linker_language(
    ctx: &GenCtx,
    target: &Target,
    own: &[String],
    languages: &[String],
) -> String {
    let preference = |language: &str| {
        ctx.interp
            .langs
            .linker_preference
            .get(language)
            .copied()
            .unwrap_or(0)
    };
    let mut best = 0;
    let mut preferred = BTreeSet::new();
    let mut consider = |language: &str| {
        let value = preference(language);
        if value > best {
            best = value;
            preferred.clear();
        }
        if value == best {
            preferred.insert(language.to_owned());
        }
    };
    for language in own {
        consider(language);
    }
    for language in languages {
        let variable = format!("CMAKE_{language}_LINKER_PREFERENCE_PROPAGATES");
        if is_on_opt(ctx.var(target.makefile, &variable).as_deref()) {
            consider(language);
        }
    }
    if preferred.len() > 1 {
        let list: Vec<_> = preferred.iter().map(String::as_str).collect();
        ctx.error(target.backtrace.clone(), format!(
            "Target {} contains multiple languages with the highest linker preference ({best}):\n  {}\nSet the LINKER_LANGUAGE property for this target.",
            target.name, list.join("\n  ")
        ));
    }
    preferred.into_iter().next().unwrap_or_default()
}

pub(super) fn fixed_linker_language(target: &Target) -> Option<&str> {
    if target.props.contains("HAS_CXX") {
        Some("CXX")
    } else {
        target
            .props
            .get("LINKER_LANGUAGE")
            .filter(|language| !language.is_empty())
    }
}

/// Select a linker using the supplied evaluated sources and link usage closure.
#[cfg(test)]
fn linker_language_with_link_closure(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    sources: &[SourceInfo],
    link_closure: &[&Target],
) -> String {
    if let Some(language) = fixed_linker_language(target) {
        return language.to_owned();
    }
    let mut own = BTreeSet::new();
    target_languages(ctx, target, config, sources, &mut own);
    let own: Vec<_> = own.into_iter().collect();
    let mut languages = own.clone();
    for provider in link_closure {
        if provider.kind == TargetKind::StaticLibrary {
            if provider.imported {
                if let Some(import) = import_info(provider, config) {
                    languages.extend(expand_list(import.languages, false));
                }
            } else {
                languages.extend(link_implementation_languages(ctx, provider, config));
            }
        }
    }
    select_linker_language(ctx, target, &own, &languages)
}

/// The current value of the mutable `cmGeneratorTarget::LinkerLanguage`
/// member: `HAS_CXX`/`LINKER_LANGUAGE` from the constructor, then the
/// language of the last link closure computed.  Link-library evaluation
/// (`ComputeLinkImplementationLibraries`) reads it without computing a
/// closure.
pub fn linker_language_member(ctx: &GenCtx, target: &Target) -> String {
    let member_key = format!("linker-language-member\0{}", ctx.target_key(target));
    ctx.memo
        .borrow()
        .get(&member_key)
        .cloned()
        .or_else(|| fixed_linker_language(target).map(str::to_owned))
        .unwrap_or_default()
}

/// `cmGeneratorTarget::GetLinkClosure` memoizes both the selected linker
/// and the languages propagated by the same implementation/interface pass.
fn link_closure(ctx: &GenCtx, target: &Target, config: &str) -> Rc<LinkClosure> {
    if !can_compile_sources(target) {
        return Rc::default();
    }
    let target_key = ctx.target_key_rc(target);
    let key = (target_key.clone(), GenCtx::link_config_key(config));
    if let Some(closure) = ctx.link_caches.borrow().link_closures.get(&key) {
        return closure.clone();
    }
    ctx.link_caches
        .borrow_mut()
        .link_closures
        .insert(key.clone(), Rc::default());

    let (own, languages, sensitive) =
        super::link::collect_link_languages(ctx, target, config, false);
    let mut language = linker_language_member(ctx, target);
    if language.is_empty() {
        language = select_linker_language(ctx, target, &own, &languages);
    }
    let member_key = format!("linker-language-member\0{target_key}");
    ctx.memo.borrow_mut().insert(member_key, language.clone());

    let closure = if sensitive && fixed_linker_language(target).is_none() {
        let (own, languages, _) = super::link::collect_link_languages(ctx, target, config, true);
        let second = select_linker_language(ctx, target, &own, &languages);
        if second != language {
            // cmSystemTools::Error emits a bare, unwrapped diagnostic.
            ctx.system_error(format!(
                "Evaluation of $<LINK_LANGUAGE:...> or $<LINK_LAND_AND_ID:...> changes\nthe linker language for target \"{}\" (from '{language}' to '{second}') which is invalid.",
                target.name
            ));
        }
        LinkClosure {
            languages: unordered_set_order(&languages),
            linker_language: second,
        }
    } else {
        LinkClosure {
            languages: unordered_set_order(&languages),
            linker_language: language,
        }
    };
    let closure = Rc::new(closure);
    ctx.link_caches
        .borrow_mut()
        .link_closures
        .insert(key, closure.clone());
    closure
}

/// `cmGeneratorTarget::GetLinkerLanguage(config)` (empty if none). Like
/// upstream this never reports an error; the Ninja target generator reports
/// "CMake can not determine linker language for target: ...".
pub fn linker_language(ctx: &GenCtx, target: &Target, config: &str) -> String {
    link_closure(ctx, target, config).linker_language.clone()
}

#[cfg(test)]
mod corpus_tests {
    //! Replays the oracle ground truth in tests/data/generator/target/*.json.
    //! Each fixture describes a small project as a model; this harness rebuilds
    //! that model in memory and compares artifact paths, object files, external
    //! objects, linker languages, custom-command lines and diagnostics.

    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::fs;

    use serde_json::Value;

    use super::*;
    use crate::generator::custom::{CustomCommandSpec, evaluate_spec};
    use crate::interp::{Interp, Makefile, Mode};
    use crate::props::Props;

    /// Stands in for the oracle's CMAKE_COMMAND (fixtures record `<CMAKE>`).
    const CMAKE: &str = "/opt/cmake-oracle/bin/cmake";

    fn fixtures() -> Vec<(String, Value)> {
        let dir = format!("{}/tests/data/generator/target", env!("CARGO_MANIFEST_DIR"));
        let mut out = Vec::new();
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            if json.get("case").is_some() {
                out.push((json["case"]["name"].as_str().unwrap().to_owned(), json));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn kind_from(name: &str) -> TargetKind {
        match name {
            "EXECUTABLE" => TargetKind::Executable,
            "STATIC_LIBRARY" => TargetKind::StaticLibrary,
            "SHARED_LIBRARY" => TargetKind::SharedLibrary,
            "MODULE_LIBRARY" => TargetKind::ModuleLibrary,
            "OBJECT_LIBRARY" => TargetKind::ObjectLibrary,
            "INTERFACE_LIBRARY" => TargetKind::InterfaceLibrary,
            "UNKNOWN_LIBRARY" => TargetKind::UnknownLibrary,
            other => panic!("unknown kind {other}"),
        }
    }

    fn strings(value: &Value) -> Vec<String> {
        value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|v| v.as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    type SourceProps = Vec<(Vec<String>, BTreeMap<String, String>)>;

    struct Project {
        interp: Interp,
        dirs: HashMap<String, usize>,
        root: String,
        source_props: SourceProps,
    }

    fn build_project(name: &str, json: &Value) -> Project {
        let case = &json["case"];
        let expected = &json["expected"];
        // The oracle ran under a root of the same length, so object path length
        // limits reproduce exactly.
        let root_len = json["root_len"].as_u64().unwrap() as usize;
        let prefix = format!("/tmp/gtr-{}", std::process::id());
        let suffix = format!("/{name}");
        assert!(
            prefix.len() + suffix.len() <= root_len,
            "root too long for {name}"
        );
        let root = format!(
            "{prefix}{}{suffix}",
            "x".repeat(root_len - prefix.len() - suffix.len())
        );
        let _ = fs::remove_dir_all(&root);
        for file in strings(&case["files"]) {
            let path = format!("{root}/{file}");
            fs::create_dir_all(filename_path(&path)).unwrap();
            fs::write(&path, "").unwrap();
        }
        fs::create_dir_all(format!("{root}/build")).unwrap();
        let subst = |text: &str| text.replace("<ROOT>", &root);

        let mut interp = Interp::new(
            Mode::Project,
            &format!("{root}/src"),
            &format!("{root}/build"),
            "",
        );
        interp.cmake_command = CMAKE.to_owned();
        let config = case["config"].as_str().unwrap_or("Debug");
        interp.set_def("CMAKE_BUILD_TYPE", config);

        let mut paths: Vec<String> = case["dirs"].as_object().unwrap().keys().cloned().collect();
        paths.sort();
        let mut dirs = HashMap::new();
        for path in &paths {
            let index = if path.is_empty() {
                0
            } else {
                let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                let parent = dirs[parent];
                interp.makefiles.push(Makefile {
                    source_dir: format!("{root}/src/{path}"),
                    binary_dir: format!("{root}/build/{path}"),
                    parent: Some(parent),
                    props: Props::default(),
                    project_name: String::new(),
                    policies: interp.makefiles[0].policies.clone(),
                    list_files: Vec::new(),
                    output_files: Vec::new(),
                    targets: Vec::new(),
                    children: Vec::new(),
                    exclude_from_all: false,
                    deferred: Vec::new(),
                    defer_counter: 0,
                    backtrace: Vec::new(),
                });
                let index = interp.makefiles.len() - 1;
                interp.makefiles[parent].children.push(index);
                index
            };
            dirs.insert(path.clone(), index);
            let recorded = &expected["dirs"][path.as_str()];
            let frame = interp.makefiles[index].policies.last_mut().unwrap();
            for (id, status) in recorded["policies"].as_object().unwrap() {
                let status = match status.as_str().unwrap() {
                    "NEW" => PolicyStatus::New,
                    "OLD" => PolicyStatus::Old,
                    _ => PolicyStatus::Warn,
                };
                frame.map.set(policy::index_of(id).unwrap(), status);
            }
            if interp.dir_final_vars.len() <= index {
                interp.dir_final_vars.resize(index + 1, Default::default());
            }
            interp.dir_final_vars[index] = recorded["vars"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), Some(subst(value.as_str().unwrap()))))
                .collect();
        }

        let root_vars = &expected["dirs"][""]["vars"];
        let languages = case["languages"].as_str().unwrap_or("C CXX");
        for language in languages.split_whitespace() {
            let var = |suffix: &str| root_vars[format!("CMAKE_{language}_{suffix}")].as_str();
            for extension in expand_list(var("SOURCE_FILE_EXTENSIONS").unwrap_or_default(), false) {
                interp
                    .langs
                    .extension_to_language
                    .insert(extension, language.to_owned());
            }
            for extension in expand_list(var("IGNORE_EXTENSIONS").unwrap_or_default(), false) {
                interp.langs.ignore_extensions.insert(extension);
            }
            if let Some(extension) = var("OUTPUT_EXTENSION") {
                interp
                    .langs
                    .output_extension
                    .insert(language.to_owned(), extension.to_owned());
            }
            if let Some(preference) = var("LINKER_PREFERENCE") {
                interp
                    .langs
                    .linker_preference
                    .insert(language.to_owned(), preference.parse().unwrap_or(0));
            }
        }

        for target in case["targets"].as_array().unwrap() {
            let mut props = Props::default();
            for field in ["props", "rust_props"] {
                if let Some(map) = target[field].as_object() {
                    for (key, value) in map {
                        props.set(key, subst(value.as_str().unwrap()));
                    }
                }
            }
            let name = target["name"].as_str().unwrap().to_owned();
            let makefile = dirs[target["dir"].as_str().unwrap_or("")];
            if target["imported"].as_bool().unwrap_or(false)
                && !target["global"].as_bool().unwrap_or(false)
            {
                // Directory-scoped: visible from its directory and below.
                for dir in 0..interp.makefiles.len() {
                    let mut at = Some(dir);
                    while let Some(index) = at {
                        if index == makefile {
                            interp
                                .ext
                                .scoped_targets
                                .insert((dir, name.clone()), name.clone());
                            break;
                        }
                        at = interp.makefiles[index].parent;
                    }
                }
            }
            interp.makefiles[makefile].targets.push(name.clone());
            interp.ext.target_order.push(name.clone());
            interp.ext.targets.insert(
                name.clone(),
                Target {
                    name,
                    kind: kind_from(target["kind"].as_str().unwrap()),
                    makefile,
                    imported: target["imported"].as_bool().unwrap_or(false),
                    imported_global: target["global"].as_bool().unwrap_or(false),
                    alias_of: None,
                    props,
                    provenance: Default::default(),
                    backtrace: Vec::new(),
                    ..crate::state::Target::new("", crate::state::TargetKind::Executable, 0)
                },
            );
        }

        let mut source_props = Vec::new();
        for entry in case["source_props"].as_array().into_iter().flatten() {
            let makefile = &interp.makefiles[dirs[entry["dir"].as_str().unwrap_or("")]];
            let props: BTreeMap<String, String> = entry["props"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                .collect();
            for file in strings(&entry["files"]) {
                // cmSourceFileLocation: a relative name matches in either tree.
                let candidates = vec![
                    collapse_full_path(&file, &makefile.source_dir),
                    collapse_full_path(&file, &makefile.binary_dir),
                    file.clone(),
                ];
                source_props.push((candidates, props.clone()));
            }
        }
        Project {
            interp,
            dirs,
            root,
            source_props,
        }
    }

    fn install_source_props(props: &SourceProps) {
        let props = props.clone();
        TEST_SOURCE_PROPS.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |_dir, path, name| {
                props
                    .iter()
                    .find(|(candidates, _)| candidates.iter().any(|c| c == path))
                    .and_then(|(_, props)| props.get(name).cloned())
            }));
        });
    }

    /// Bodies of "CMake Error" diagnostics (the indented lines after the header).
    fn error_bodies(stderr: &str) -> BTreeSet<String> {
        let mut bodies = BTreeSet::new();
        let lines: Vec<&str> = stderr.lines().collect();
        let mut index = 0;
        while index < lines.len() {
            if let Some(text) = lines[index].strip_prefix("CMake Error: ") {
                // cmSystemTools::Error: a single unindented line.
                bodies.insert(text.to_owned());
                index += 1;
            } else if lines[index].starts_with("CMake Error") {
                let mut body = Vec::new();
                index += 1;
                while index < lines.len()
                    && (lines[index].starts_with("  ") || lines[index].is_empty())
                {
                    if lines[index].is_empty()
                        && lines
                            .get(index + 1)
                            .is_none_or(|next| !next.starts_with("  "))
                    {
                        break;
                    }
                    body.push(lines[index]);
                    index += 1;
                }
                bodies.insert(body.join("\n"));
            } else {
                index += 1;
            }
        }
        bodies
    }

    fn check_case(name: &str, json: &Value) -> Vec<String> {
        let project = build_project(name, json);
        install_source_props(&project.source_props);
        let root = project.root.clone();
        let subst = |text: &str| text.replace("<ROOT>", &root).replace("<CMAKE>", CMAKE);
        let interp = &project.interp;
        let ctx = GenCtx::new(interp);
        let config = ctx.config.clone();
        let expected = &json["expected"];
        let mut failures = Vec::new();
        let mut check = |what: String, got: String, want: String| {
            if got != want {
                failures.push(format!("{name}: {what}\n    got:  {got}\n    want: {want}"));
            }
        };

        for (target_name, want) in expected["targets"].as_object().unwrap() {
            let target = &interp.ext.targets[target_name];
            let found = sources(&ctx, target, &config);
            let object_dir = object_directory(&ctx, target, &config).replace("/./", "/");
            let objects: Vec<String> = found
                .iter()
                .filter(|source| source.kind == SourceKind::ObjectSource)
                .map(|source| {
                    format!(
                        "{object_dir}{} <- {} [{}]",
                        source.object_name, source.path, source.language
                    )
                })
                .collect();
            let want_objects: Vec<String> = want["objects"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| {
                    subst(&format!(
                        "{} <- {} [{}]",
                        o["object"].as_str().unwrap(),
                        o["source"].as_str().unwrap(),
                        o["language"].as_str().unwrap()
                    ))
                })
                .collect();
            check(
                format!("{target_name} objects"),
                objects.join("\n          "),
                want_objects.join("\n          "),
            );
            if let Some(output) = want["link_output"].as_str() {
                let externals: Vec<String> = found
                    .iter()
                    .filter(|source| source.kind == SourceKind::ExternalObject)
                    .map(|source| source.path.clone())
                    .collect();
                let want_externals: Vec<String> = strings(&want["externals"])
                    .iter()
                    .map(|e| subst(e))
                    .collect();
                check(
                    format!("{target_name} externals"),
                    externals.join(" "),
                    want_externals.join(" "),
                );
                check(
                    format!("{target_name} linker language"),
                    linker_language(&ctx, target, &config),
                    want["linker_language"].as_str().unwrap().to_owned(),
                );
                check(
                    format!("{target_name} link output"),
                    full_path(&ctx, target, &config, ArtifactType::Runtime, true),
                    subst(output),
                );
            }
        }

        for (target_name, want) in expected["artifacts"].as_object().unwrap() {
            let target = &interp.ext.targets[target_name];
            if let Some(file) = want["file"].as_str() {
                check(
                    format!("{target_name} TARGET_FILE"),
                    full_path(&ctx, target, &config, ArtifactType::Runtime, true),
                    subst(file),
                );
            }
            if let Some(file) = want["linker"].as_str() {
                check(
                    format!("{target_name} TARGET_LINKER_FILE"),
                    full_path(&ctx, target, &config, ArtifactType::Runtime, false),
                    subst(file),
                );
            }
            if let Some(file) = want["soname"].as_str() {
                let soname = if target.imported {
                    import_info(target, &config)
                        .map_or("", |info| info.soname)
                        .to_owned()
                } else {
                    names(&ctx, target, &config).shared_object
                };
                check(
                    format!("{target_name} TARGET_SONAME_FILE"),
                    format!(
                        "{}/{soname}",
                        directory(&ctx, target, &config, ArtifactType::Runtime)
                    ),
                    subst(file),
                );
            }
        }

        let case = &json["case"];
        let customs = expected["custom"].as_array().unwrap();
        for spec_json in case["custom"].as_array().into_iter().flatten() {
            let makefile = project.dirs[spec_json["dir"].as_str().unwrap_or("")];
            let list = |field: &str| {
                strings(&spec_json[field])
                    .iter()
                    .map(|v| subst(v))
                    .collect::<Vec<_>>()
            };
            let mut depends = list("depends");
            if let Some(main) = spec_json["main_dependency"].as_str() {
                depends.insert(0, subst(main));
            }
            let spec = CustomCommandSpec {
                makefile,
                target: None,
                command_lines: spec_json["commands"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|line| {
                        strings(line)
                            .iter()
                            .map(|arg| subst(&arg.replace("${CMAKE_COMMAND}", CMAKE)))
                            .collect()
                    })
                    .collect(),
                outputs: list("outputs"),
                byproducts: list("byproducts"),
                depends,
                working_directory: subst(spec_json["working_directory"].as_str().unwrap_or("")),
                comment: spec_json["comment"].as_str().map(&subst),
                depfile: subst(spec_json["depfile"].as_str().unwrap_or("")),
                verbatim: spec_json["verbatim"].as_bool().unwrap_or(false),
                command_expand_lists: spec_json["command_expand_lists"].as_bool().unwrap_or(false),
                ..CustomCommandSpec::default()
            };
            let result = evaluate_spec(&ctx, &spec);
            let first = result.outputs.first().cloned().unwrap_or_default();
            let Some(want) = customs
                .iter()
                .find(|c| c["outputs"][0].as_str().map(&subst).as_deref() == Some(first.as_str()))
            else {
                check(
                    "custom command output".to_owned(),
                    first,
                    "<none in oracle>".to_owned(),
                );
                continue;
            };
            let outputs: Vec<String> = result
                .outputs
                .iter()
                .chain(&result.byproducts)
                .cloned()
                .collect();
            let want_list = |field: &str| {
                strings(&want[field])
                    .iter()
                    .map(|v| subst(v))
                    .collect::<Vec<_>>()
            };
            check(
                format!("{first} outputs"),
                outputs.join(" "),
                want_list("outputs").join(" "),
            );
            check(
                format!("{first} depends"),
                result.depends.join(" "),
                want_list("inputs").join(" "),
            );
            check(
                format!("{first} COMMAND"),
                result.shell_lines(&ctx, makefile).join(" && "),
                subst(want["command"].as_str().unwrap()),
            );
            check(
                format!("{first} DESC"),
                result.description(&ctx, makefile, ""),
                subst(want["desc"].as_str().unwrap()),
            );
        }

        if expected["exit"].as_i64() == Some(0) {
            let errors = format!("{:?}", ctx.errors.borrow());
            check("errors".to_owned(), errors, "[]".to_owned());
        } else {
            // Drive the queries generation performs for every target:
            // cmGlobalGenerator::Compute, then the Ninja target generators.
            let mut generator_errors = String::new();
            let compute_failed = check_targets_for_missing_sources(&ctx);
            for target in ctx.targets_in_order() {
                if compute_failed {
                    break;
                }
                if target.imported {
                    continue;
                }
                sources(&ctx, target, &config);
                if matches!(
                    target.kind,
                    TargetKind::Executable
                        | TargetKind::StaticLibrary
                        | TargetKind::SharedLibrary
                        | TargetKind::ModuleLibrary
                ) {
                    if linker_language(&ctx, target, &config).is_empty() {
                        // cmNinjaNormalTargetGenerator::Generate.
                        generator_errors.push_str(&format!(
                            "CMake Error: CMake can not determine linker language for target: {}\n",
                            target.name
                        ));
                        continue;
                    }
                    full_path(&ctx, target, &config, ArtifactType::Runtime, true);
                    for dep in expand_list(
                        target.props.get("LINK_LIBRARIES").unwrap_or_default(),
                        false,
                    ) {
                        if let Some(dep) = target_in_directory(&ctx, target.makefile, &dep)
                            && dep.imported
                        {
                            full_path(&ctx, dep, &config, ArtifactType::Runtime, true);
                        }
                    }
                }
            }
            let rendered: String = generator_errors
                + &ctx
                    .errors
                    .borrow()
                    .iter()
                    .map(|diagnostic| {
                        crate::messages::render(
                            MessageType::FatalError,
                            diagnostic.text(),
                            &[],
                            None,
                        )
                    })
                    .collect::<String>();
            let want = error_bodies(&subst(expected["stderr"].as_str().unwrap()));
            let got = error_bodies(&rendered);
            check("errors".to_owned(), format!("{got:?}"), format!("{want:?}"));
        }
        TEST_SOURCE_PROPS.with(|slot| slot.borrow_mut().take());
        drop(ctx);
        let _ = fs::remove_dir_all(filename_path(&project.root));
        failures
    }

    // Linux-host oracle recording: skipped on Windows because upstream selects shell syntax at compile time.
    #[cfg_attr(windows, ignore)]
    #[test]
    fn oracle_corpus() {
        let fixtures = fixtures();
        assert!(
            fixtures.len() >= 40,
            "corpus has {} projects",
            fixtures.len()
        );
        let mut failures = Vec::new();
        for (name, json) in &fixtures {
            failures.extend(check_case(name, json));
        }
        assert!(
            failures.is_empty(),
            "{} mismatches:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs;

    use serde_json::Value;

    use super::*;
    use crate::interp::{Interp, Makefile, Mode};
    use crate::props::Props;

    pub(in crate::generator) fn test_target(
        name: &str,
        kind: TargetKind,
        makefile: usize,
        properties: &[(&str, &str)],
    ) -> Target {
        let mut props = Props::default();
        for &(name, value) in properties {
            props.set(name, value.to_owned());
        }
        Target {
            name: name.to_owned(),
            kind,
            makefile,
            imported: false,
            imported_global: false,
            alias_of: None,
            props,
            provenance: Default::default(),
            backtrace: Vec::new(),
            ..crate::state::Target::new("", crate::state::TargetKind::Executable, 0)
        }
    }

    pub(in crate::generator) fn oracle_fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../tests/data/generator/target/linux-ninja.json"
        ))
        .unwrap()
    }

    pub(in crate::generator) fn fixture_interp(root: &str) -> Interp {
        let mut interp = Interp::new(
            Mode::Project,
            &format!("{root}/src"),
            &format!("{root}/build"),
            "",
        );
        interp.set_def("CMAKE_BUILD_TYPE", "RelWithDebInfo");
        interp.record_directory_vars();
        interp.makefiles.push(Makefile {
            source_dir: format!("{root}/src/nested"),
            binary_dir: format!("{root}/build/nested"),
            parent: Some(0),
            props: Props::default(),
            project_name: String::new(),
            policies: interp.makefiles[0].policies.clone(),
            list_files: Vec::new(),
            output_files: Vec::new(),
            targets: Vec::new(),
            children: Vec::new(),
            exclude_from_all: false,
            deferred: Vec::new(),
            defer_counter: 0,
            backtrace: Vec::new(),
        });
        interp.dir_final_vars.push(
            [
                ("CMAKE_OBJECT_PATH_MAX", "128"),
                ("CMAKE_STATIC_LIBRARY_PREFIX", "lib"),
                ("CMAKE_STATIC_LIBRARY_SUFFIX", ".a"),
                ("CMAKE_STATIC_LIBRARY_PREFIX_C", "lang-"),
                ("CMAKE_STATIC_LIBRARY_SUFFIX_C", ".arc"),
                ("CMAKE_SHARED_LIBRARY_PREFIX", "lib"),
                ("CMAKE_SHARED_LIBRARY_SUFFIX", ".so"),
                ("CMAKE_SHARED_LIBRARY_SONAME_C_FLAG", "-Wl,-soname,"),
                ("LIBRARY_OUTPUT_PATH", "oldlib"),
                ("EXECUTABLE_OUTPUT_PATH", "oldbin"),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), Some(value.to_owned())))
            .collect(),
        );
        interp
            .langs
            .extension_to_language
            .insert("c".to_owned(), "C".to_owned());
        interp
            .langs
            .output_extension
            .insert("C".to_owned(), ".o".to_owned());
        interp.langs.linker_preference.insert("C".to_owned(), 10);
        interp
    }

    #[test]
    fn oracle_ninja_artifacts_and_objects() {
        let fixture = oracle_fixture();
        let root = std::env::temp_dir().join(format!("cmake-rust-objects-{}", std::process::id()));
        let root_str = &root.to_str().unwrap().replace('\\', "/");
        let long_source = fixture["objects"]["long"][0]["source"].as_str().unwrap();
        for path in [
            "src/nested/local.c",
            "src/common.c",
            "src/nested/asset.data",
            long_source,
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let mut interp = fixture_interp(root_str);
        interp.makefiles[1].policies[0]
            .map
            .set(115, PolicyStatus::New);
        let ctx = GenCtx::new(&interp);

        type Case<'a> = (&'a str, TargetKind, &'a [(&'a str, &'a str)]);
        let cases: &[Case<'_>] = &[
            (
                "statik",
                TargetKind::StaticLibrary,
                &[
                    ("SOURCES", "local.c;../common.c;gen/generated.c"),
                    ("HEADER_SETS", "HEADERS"),
                    ("OUTPUT_NAME_RELWITHDEBINFO", "ignored"),
                    ("ARCHIVE_OUTPUT_NAME", "core"),
                    ("RELWITHDEBINFO_POSTFIX", "_rw"),
                ],
            ),
            (
                "shared",
                TargetKind::SharedLibrary,
                &[
                    ("LIBRARY_OUTPUT_NAME_RELWITHDEBINFO", "actual"),
                    ("OUTPUT_NAME", "alternate"),
                    ("PREFIX", "pre-"),
                    ("SUFFIX", ".plugin"),
                    ("VERSION", "3.4"),
                    ("SOVERSION", "3"),
                    ("LIBRARY_OUTPUT_DIRECTORY", "ignored"),
                    ("LIBRARY_OUTPUT_DIRECTORY_RELWITHDEBINFO", "../products"),
                ],
            ),
            ("only_so", TargetKind::SharedLibrary, &[("SOVERSION", "8")]),
            (
                "no_so",
                TargetKind::SharedLibrary,
                &[("VERSION", "3.4"), ("NO_SONAME", "TRUE")],
            ),
            (
                "tool",
                TargetKind::Executable,
                &[
                    ("VERSION", "2"),
                    ("OUTPUT_NAME_RELWITHDEBINFO", "runner"),
                    ("SUFFIX", ".bin"),
                ],
            ),
            (
                "gendir",
                TargetKind::Executable,
                &[("RUNTIME_OUTPUT_DIRECTORY", "bin/$<LOWER_CASE:$<CONFIG>>")],
            ),
            ("long", TargetKind::StaticLibrary, &[]),
        ];
        for &(name, kind, properties) in cases {
            let mut target = test_target(name, kind, 1, properties);
            if name == "long" {
                target
                    .props
                    .set("SOURCES", format!("{root_str}/{long_source}"));
            } else if name != "statik" {
                target.props.set("SOURCES", "local.c".to_owned());
            }
            if name == "gendir" {
                // The production call uses GenCtx::genex. Supply its result
                // here while the generator-expression engine is integrated.
                output_directory(&ctx, &target, &ctx.config, ArtifactType::Runtime, |text| {
                    assert_eq!(text, "bin/$<LOWER_CASE:$<CONFIG>>");
                    "bin/relwithdebinfo".to_owned()
                });
            }
            if name == "statik" {
                target.file_sets.insert(
                    "HEADERS".to_owned(),
                    FileSet {
                        kind: "HEADERS".to_owned(),
                        scope: crate::state::Scope::Private,
                        base_dirs: vec![(format!("{root_str}/src/nested"), Vec::new())],
                        files: vec![("asset.data".to_owned(), Vec::new())],
                    },
                );
                // The production accessor will obtain this property from SourceFile.
                let (source_info, _) = collect_sources(
                    &ctx,
                    &target,
                    &ctx.config,
                    SourceLinkClosure::default,
                    &|path, property| {
                        (property == "GENERATED" && path == "gen/generated.c")
                            .then(|| "1".to_owned())
                    },
                );
                assert_eq!(source_info[3].kind, SourceKind::Header);
                assert!(source_info[2].generated);
                assert_objects(&ctx, &target, source_info, &fixture, root_str);
                fs::create_dir_all(root.join("build/nested/gen")).unwrap();
                fs::write(root.join("build/nested/gen/generated.c"), "").unwrap();
            } else {
                assert_objects(
                    &ctx,
                    &target,
                    sources(&ctx, &target, &ctx.config).as_ref().clone(),
                    &fixture,
                    root_str,
                );
            }
            assert_eq!(linker_language(&ctx, &target, &ctx.config), "C");
            let artifact = &fixture["artifacts"][name];
            for (field, real) in [("real", true), ("output", false)] {
                let path = full_path(&ctx, &target, &ctx.config, ArtifactType::Runtime, real);
                let path = path.strip_prefix(&format!("{root_str}/build/")).unwrap();
                assert_eq!(path, artifact[field].as_str().unwrap(), "target {name}");
            }
            if let Some(soname) = artifact["soname"].as_str() {
                assert_eq!(names(&ctx, &target, &ctx.config).shared_object, soname);
            }
        }
        assert!(ctx.errors.borrow().is_empty(), "{:?}", ctx.errors.borrow());
        fs::remove_dir_all(root).unwrap();
    }

    fn assert_objects(
        ctx: &GenCtx,
        target: &Target,
        result: Vec<SourceInfo>,
        fixture: &Value,
        root: &str,
    ) {
        let directory = object_directory(ctx, target, &ctx.config).replace("/./", "/");
        let object_dir = directory.strip_prefix(&format!("{root}/build/")).unwrap();
        let objects: Vec<_> = result
            .into_iter()
            .filter(|source| source.kind == SourceKind::ObjectSource)
            .collect();
        let expected = fixture["objects"][&target.name].as_array().unwrap();
        assert_eq!(objects.len(), expected.len(), "target {}", target.name);
        for (source, expected) in objects.iter().zip(expected) {
            assert_eq!(
                format!("{object_dir}{}", source.object_name),
                expected["object"].as_str().unwrap()
            );
            assert_eq!(
                source.path.strip_prefix(&format!("{root}/")).unwrap(),
                expected["source"].as_str().unwrap()
            );
        }
    }

    #[test]
    fn oracle_import_config_and_missing_location() {
        let mut interp = fixture_interp("/project");
        interp.makefiles[0].policies[0]
            .map
            .set(111, PolicyStatus::New);
        let ctx = GenCtx::new(&interp);
        let mut imported = test_target(
            "dependency",
            TargetKind::StaticLibrary,
            0,
            &[
                ("IMPORTED_CONFIGURATIONS", "DEBUG;RELEASE"),
                ("IMPORTED_LOCATION_DEBUG", "/project/src/import-debug.a"),
                ("IMPORTED_LOCATION_RELEASE", "/project/src/import-release.a"),
                ("IMPORTED_LOCATION", "/project/src/import-generic.a"),
                ("MAP_IMPORTED_CONFIG_RELWITHDEBINFO", "missing;release"),
            ],
        );
        imported.imported = true;
        let fixture = oracle_fixture();
        assert_eq!(
            full_path(&ctx, &imported, &ctx.config, ArtifactType::Runtime, true),
            format!(
                "/project/{}",
                fixture["imported_location"].as_str().unwrap()
            )
        );
        assert_eq!(
            full_name(&ctx, &imported, "Debug", ArtifactType::Runtime),
            "import-debug.a"
        );
        assert_eq!(
            full_name(&ctx, &imported, "MinSizeRel", ArtifactType::Runtime),
            "import-generic.a"
        );
        imported.props.remove("IMPORTED_LOCATION");
        assert_eq!(
            full_name(&ctx, &imported, "", ArtifactType::Runtime),
            "import-debug.a"
        );
        imported
            .props
            .set("MAP_IMPORTED_CONFIG_RELEASE", String::new());
        assert!(mapped_import_config(&imported, "Release").is_none());

        let fixture: Value = serde_json::from_str(include_str!(
            "../../tests/data/generator/target/import-errors.json"
        ))
        .unwrap();
        for (name, kind) in [
            ("missing_shared", TargetKind::SharedLibrary),
            ("missing_static", TargetKind::StaticLibrary),
        ] {
            let mut missing = test_target(name, kind, 0, &[]);
            missing.imported = true;
            if kind == TargetKind::SharedLibrary {
                missing
                    .props
                    .set("MAP_IMPORTED_CONFIG_DEBUG", "MISSING".to_owned());
                missing
                    .props
                    .set("IMPORTED_LOCATION_RELEASE", "/fallback.so".to_owned());
            }
            assert_eq!(
                full_name(&ctx, &missing, "Debug", ArtifactType::Runtime),
                format!("{name}-NOTFOUND")
            );
            assert_eq!(
                ctx.errors.borrow().last().unwrap().text(),
                fixture[name].as_str().unwrap()
            );
        }

        let mut shared = test_target(
            "shim",
            TargetKind::SharedLibrary,
            0,
            &[
                ("IMPORTED_IMPLIB_RELEASE", "/sdk/libshim.so"),
                ("IMPORTED_SONAME_RELEASE", "libshim.so.4"),
            ],
        );
        shared.imported = true;
        let info = import_info(&shared, "Release").unwrap();
        assert_eq!(info.soname, "libshim.so.4");
        assert_eq!(info.suffix, "_RELEASE");
        for artifact in [ArtifactType::Runtime, ArtifactType::Import] {
            assert_eq!(
                full_path(&ctx, &shared, "Release", artifact, true),
                "/sdk/libshim.so"
            );
        }
    }

    #[test]
    fn source_properties_and_link_language() {
        let mut interp = fixture_interp("/project");
        let vars = &mut interp.dir_final_vars[1];
        vars.insert(
            "CMAKE_CXX_OUTPUT_EXTENSION_REPLACE".to_owned(),
            Some("ON".to_owned()),
        );
        vars.insert(
            "CMAKE_CXX_LINKER_PREFERENCE_PROPAGATES".to_owned(),
            Some("ON".to_owned()),
        );
        interp
            .langs
            .output_extension
            .insert("CXX".to_owned(), ".o".to_owned());
        interp.langs.linker_preference.insert("CXX".to_owned(), 30);
        let ctx = GenCtx::new(&interp);
        let interface = test_target(
            "headers",
            TargetKind::InterfaceLibrary,
            1,
            &[("INTERFACE_SOURCES", "/project/build/nested/shared.h")],
        );
        let mut dep = test_target(
            "cpp",
            TargetKind::StaticLibrary,
            1,
            &[
                ("IMPORTED_LOCATION", "/project/libcpp.a"),
                ("IMPORTED_LINK_INTERFACE_LANGUAGES", "CXX"),
            ],
        );
        dep.imported = true;
        let mut consumer = test_target(
            "consumer",
            TargetKind::Executable,
            1,
            &[(
                "SOURCES",
                "foo.data;ext.o;symbols.def;attached.rule;ignored.c",
            )],
        );
        let properties = |path: &str, prop: &str| match (path.rsplit('/').next().unwrap(), prop) {
            (_, "GENERATED")
            | ("attached.rule", "CUSTOM_COMMAND")
            | ("ignored.c", "HEADER_FILE_ONLY") => Some("ON".to_owned()),
            ("foo.data", "LANGUAGE") => Some("CXX".to_owned()),
            _ => None,
        };
        let result = collect_sources(
            &ctx,
            &consumer,
            &ctx.config,
            || SourceLinkClosure {
                entries: vec![(&interface, Vec::new()), (&dep, Vec::new())],
                ..SourceLinkClosure::default()
            },
            &properties,
        );
        let (result, _) = result;
        let kinds: Vec<_> = result.iter().map(|source| source.kind).collect();
        assert_eq!(
            kinds,
            [
                SourceKind::ObjectSource,
                SourceKind::ExternalObject,
                SourceKind::ModuleDefinition,
                SourceKind::CustomCommandOutput,
                SourceKind::Header,
                SourceKind::Header,
            ]
        );
        assert_eq!(result[0].object_name, "foo.o");
        assert_eq!(
            linker_language_with_link_closure(&ctx, &consumer, &ctx.config, &result[1..], &[&dep]),
            "CXX"
        );
        consumer.props.set("LINKER_LANGUAGE", "C".to_owned());
        assert_eq!(
            linker_language_with_link_closure(&ctx, &consumer, &ctx.config, &result, &[&dep]),
            "C"
        );
        assert!(ctx.errors.borrow().is_empty());
    }
}
