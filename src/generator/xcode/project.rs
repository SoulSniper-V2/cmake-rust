//! Project graph, build configurations and regeneration for Xcode.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io;
use std::path::Path;

use super::super::{ctx::GenCtx, flags, install_name, link, osx_bundle, target as gt};
use super::pbx::{Attributes, Graph, Index, Kind, Value, attributes, references};
use super::{CONFIGURATION, architectures, commands, escape_path, scheme, target_temp_dir};
use crate::cache::CacheType;
use crate::interp::Interp;
use crate::state::{CustomCommandKind, Target, TargetKind};
use crate::util::{expand_list, filename_name, is_on_opt, relative_if_under};

const ALL: &str = "ALL_BUILD";
const ZERO: &str = "ZERO_CHECK";
const INSTALL: &str = "install";
// cmGlobalXCodeGenerator::GetPackageTargetName and the default test target.
const PACKAGE: &str = "package";
const RUN_TESTS: &str = "RUN_TESTS";

/// AddGlobalTarget_Package: the root binary directory has CPackConfig.cmake.
fn package_enabled(ctx: &GenCtx) -> bool {
    Path::new(&format!(
        "{}/CPackConfig.cmake",
        ctx.interp.makefiles[0].binary_dir
    ))
    .exists()
}

/// AddGlobalTarget_Test: CMAKE_TESTING_ENABLED in the top directory.
fn testing_enabled(ctx: &GenCtx) -> bool {
    is_on_opt(ctx.var(0, "CMAKE_TESTING_ENABLED").as_deref())
}

fn install_enabled(ctx: &GenCtx) -> bool {
    ctx.interp.ext.misc.contains_key("install-target-enabled")
        && !is_on_opt(ctx.var(0, "CMAKE_SKIP_INSTALL_RULES").as_deref())
}

fn native(target: &Target) -> bool {
    matches!(
        target.kind,
        TargetKind::Executable
            | TargetKind::StaticLibrary
            | TargetKind::SharedLibrary
            | TargetKind::ModuleLibrary
            | TargetKind::ObjectLibrary
    )
}

fn targets<'a>(ctx: &GenCtx<'a>) -> Vec<&'a Target> {
    ctx.targets_in_order()
        .into_iter()
        .filter(|target| {
            // CreateXCodeTarget skips targets that are not IsInBuildSystem;
            // interface libraries with sources become utility targets.
            crate::generator::link::target_graph::in_build_system(target)
                && (native(target)
                    || matches!(
                        target.kind,
                        TargetKind::Utility | TargetKind::InterfaceLibrary
                    ))
        })
        .collect()
}

fn target_key(directory: &str, root: &str, name: &str, kind: Kind) -> String {
    let path = format!("{directory}/{name}");
    let path = if kind == Kind::NativeTarget {
        relative_if_under(root, &path)
    } else {
        path
    };
    format!("{}:{name}:{path}", kind.name())
}

/// GetOrCreateId persists the generated name for each project and target.
/// Other graph objects use their keyed IDs or fresh UUIDs when rendered.
pub(crate) fn prepare_guids(interp: &mut Interp) -> io::Result<()> {
    let ctx = GenCtx::new(interp);
    let project = interp.get_safe("CMAKE_PROJECT_NAME");
    let root = &interp.home_binary;
    let mut entries = vec![(format!("PROJECT_{project}"), Kind::Project, String::new())];
    for name in [INSTALL, PACKAGE, RUN_TESTS] {
        if name == INSTALL && !install_enabled(&ctx) {
            continue;
        }
        if name == PACKAGE && !package_enabled(&ctx) {
            continue;
        }
        if name == RUN_TESTS && !testing_enabled(&ctx) {
            continue;
        }
        entries.push((
            name.to_owned(),
            Kind::AggregateTarget,
            target_key(root, root, name, Kind::AggregateTarget),
        ));
    }
    for target in targets(&ctx) {
        let kind = if native(target) {
            Kind::NativeTarget
        } else {
            Kind::AggregateTarget
        };
        let directory = &interp.makefiles[target.makefile].binary_dir;
        entries.push((
            target.name.clone(),
            kind,
            target_key(directory, root, &target.name, kind),
        ));
    }
    for (name, kind, key) in entries {
        let entry = format!("{name}_GUID_CMAKE");
        if interp.cache.value(&entry).is_none() {
            let id = kind.id(&key)?;
            interp.cache.add(
                &entry,
                Some(&id),
                Some("Stored Xcode object GUID"),
                CacheType::Internal,
            );
        }
    }
    Ok(())
}

fn stored(graph: &mut Graph, ctx: &GenCtx, index: Index, name: &str) {
    if let Some(id) = ctx.interp.cache.value(&format!("{name}_GUID_CMAKE")) {
        graph.set_id(index, id.to_owned());
    }
}

fn scalar_list(values: impl IntoIterator<Item = String>) -> Value {
    Value::List(values.into_iter().map(Value::Text).collect())
}

fn group(graph: &mut Graph, name: Option<&str>, children: Vec<Index>) -> io::Result<Index> {
    let mut attrs = attributes([
        ("children", references(children)),
        ("sourceTree", "<group>".into()),
    ]);
    if let Some(name) = name {
        attrs.insert("name".to_owned(), name.into());
    }
    graph.add(Kind::Group, "", None, attrs)
}

fn file_ref(graph: &mut Graph, root: &str, path: &str, file_type: &str) -> io::Result<Index> {
    graph.add(
        Kind::FileReference,
        "",
        Some(path.to_owned()),
        attributes([
            ("explicitFileType", file_type.into()),
            ("fileEncoding", "4".into()),
            ("name", filename_name(path).into()),
            ("path", relative_if_under(root, path).into()),
            (
                "sourceTree",
                if Path::new(&relative_if_under(root, path)).is_absolute() {
                    "<absolute>".into()
                } else {
                    "SOURCE_ROOT".into()
                },
            ),
        ]),
    )
}

fn base_phase(files: Vec<Index>) -> Attributes {
    attributes([
        ("buildActionMask", "2147483647".into()),
        ("files", references(files)),
        ("runOnlyForDeploymentPostprocessing", "0".into()),
    ])
}

fn phase(graph: &mut Graph, kind: Kind, name: &str, files: Vec<Index>) -> io::Result<Index> {
    graph.add(kind, "", Some(name.to_owned()), base_phase(files))
}

pub(super) fn shell_phase(
    graph: &mut Graph,
    key: &str,
    name: Option<&str>,
    script: String,
    inputs: Vec<String>,
    outputs: Vec<String>,
    always_out_of_date: bool,
) -> io::Result<Index> {
    let mut attrs = base_phase(Vec::new());
    attrs.extend(attributes([
        ("inputPaths", scalar_list(inputs)),
        ("outputPaths", scalar_list(outputs)),
        ("shellPath", "/bin/sh".into()),
        ("shellScript", script.into()),
        ("showEnvVarsInLog", "0".into()),
    ]));
    if let Some(name) = name {
        attrs.insert("name".to_owned(), name.into());
    }
    if always_out_of_date {
        attrs.insert("alwaysOutOfDate".to_owned(), "1".into());
    }
    graph.add(Kind::ShellScript, key, name.map(str::to_owned), attrs)
}

fn add_configurations(
    graph: &mut Graph,
    ctx: &GenCtx,
    kind: Kind,
    name: &str,
    mut settings: impl FnMut(&str) -> Attributes,
) -> io::Result<Index> {
    let mut configs = Vec::new();
    for config in &ctx.configs {
        configs.push(graph.add(
            Kind::BuildConfiguration,
            "",
            Some(config.clone()),
            attributes([
                ("buildSettings", Value::Group(settings(config))),
                ("name", config.clone().into()),
            ]),
        )?);
    }
    graph.add(
        Kind::ConfigurationList,
        "",
        Some(format!(
            "Build configuration list for {} \"{name}\"",
            kind.name()
        )),
        attributes([
            ("buildConfigurations", references(configs)),
            ("defaultConfigurationIsVisible", "0".into()),
            ("defaultConfigurationName", ctx.config.clone().into()),
        ]),
    )
}

/// Append `child` to the children of `parent`.
fn append_child(graph: &mut Graph, parent: Index, child: Index) {
    let mut children = match graph.get(parent, "children") {
        Some(Value::List(children)) => children.clone(),
        _ => Vec::new(),
    };
    children.push(Value::Ref(child));
    graph.set(parent, "children", Value::List(children));
}

/// `baseConfigurationReference` of each configuration of a list.
fn set_base_configurations(
    graph: &mut Graph,
    ctx: &GenCtx,
    list: Index,
    mut reference: impl FnMut(&str) -> Option<Index>,
) {
    let Some(Value::List(configs)) = graph.get(list, "buildConfigurations").cloned() else {
        return;
    };
    for (config, object) in ctx.configs.iter().zip(configs) {
        if let (Value::Ref(object), Some(file)) = (object, reference(config)) {
            graph.set(object, "baseConfigurationReference", Value::Ref(file));
        }
    }
}

fn apply_attributes<'a>(
    ctx: &GenCtx,
    attrs: &mut Attributes,
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    prefix: &str,
    target: Option<&Target>,
) {
    for (name, value) in pairs {
        let Some(attribute) = name.strip_prefix(prefix) else {
            continue;
        };
        let attribute = if let Some((name, filter)) = attribute.split_once("[variant=") {
            if filter.strip_suffix(']') != Some(ctx.config.as_str()) {
                continue;
            }
            name
        } else {
            attribute
        };
        attrs.insert(attribute.to_owned(), ctx.genex(value, target, None).into());
    }
}

fn project_settings(ctx: &GenCtx, config: &str) -> Attributes {
    let ctx = ctx.for_config(config);
    let bin = &ctx.interp.home_binary;
    let mut attrs = attributes([("SYMROOT", format!("{bin}/build").into())]);
    if let Some(sysroot) = ctx.var(0, "CMAKE_OSX_SYSROOT") {
        attrs.insert("SDKROOT".to_owned(), sysroot.into());
    }
    let archs = architectures(&ctx, 0);
    if archs.is_empty() {
        attrs.insert("ONLY_ACTIVE_ARCH".to_owned(), "YES".into());
        if ctx.var_safe(0, "CMAKE_SYSTEM_NAME") == "Darwin"
            && crate::apple::Sdk::of(&ctx.var_safe(0, "CMAKE_OSX_SYSROOT"))
                == crate::apple::Sdk::MacOs
        {
            attrs.insert("ARCHS".to_owned(), "$(NATIVE_ARCH_ACTUAL)".into());
        }
    } else {
        attrs.insert("ARCHS".to_owned(), archs.join(" ").into());
    }
    if let Some(deployment) = ctx
        .var(0, "CMAKE_OSX_DEPLOYMENT_TARGET")
        .filter(|value| !value.is_empty())
    {
        use crate::apple::Sdk;
        let key = match Sdk::of(&ctx.var_safe(0, "CMAKE_OSX_SYSROOT")) {
            Sdk::IPhoneOs | Sdk::IPhoneSimulator => "IPHONEOS_DEPLOYMENT_TARGET",
            Sdk::AppleTvOs | Sdk::AppleTvSimulator => "TVOS_DEPLOYMENT_TARGET",
            Sdk::WatchOs | Sdk::WatchSimulator => "WATCHOS_DEPLOYMENT_TARGET",
            Sdk::XrOs | Sdk::XrSimulator => "XROS_DEPLOYMENT_TARGET",
            Sdk::MacOs => "MACOSX_DEPLOYMENT_TARGET",
        };
        attrs.insert(key.to_owned(), deployment.into());
    }
    if let Some(toolset) = ctx.var(0, "CMAKE_XCODE_PLATFORM_TOOLSET") {
        attrs.insert("GCC_VERSION".to_owned(), toolset.into());
    }
    if ctx.interp.in_try_compile {
        attrs.insert("CODE_SIGNING_ALLOWED".to_owned(), "NO".into());
    }
    if ctx.interp.langs.enabled.iter().any(|lang| lang == "Swift") {
        let version = ctx
            .var(0, "CMAKE_Swift_LANGUAGE_VERSION")
            .unwrap_or_else(|| "4.0".to_owned());
        attrs.insert("SWIFT_VERSION".to_owned(), version.into());
    }
    if !config.eq_ignore_ascii_case("Debug")
        && ctx
            .var_safe(0, "CMAKE_Swift_COMPILATION_MODE_DEFAULT")
            .is_empty()
    {
        attrs.insert("SWIFT_COMPILATION_MODE".to_owned(), "wholemodule".into());
    }
    apply_attributes(
        &ctx,
        &mut attrs,
        ctx.interp.dir_final_vars[0]
            .iter()
            .filter_map(|(key, value)| value.map(|value| (key, value))),
        "CMAKE_XCODE_ATTRIBUTE_",
        None,
    );
    attrs
}

fn inherited(value: String) -> Value {
    scalar_list([value, "$(inherited)".to_owned()])
}

fn target_settings(ctx: &GenCtx, target: Option<&Target>, name: &str, config: &str) -> Attributes {
    let ctx = ctx.for_config(config);
    let mut defs = vec![format!("'CMAKE_INTDIR=\"{CONFIGURATION}\"'")];
    let mut attrs = attributes([
        ("ALWAYS_SEARCH_USER_PATHS", "NO".into()),
        ("COMBINE_HIDPI_IMAGES", "YES".into()),
        ("GCC_GENERATE_DEBUGGING_SYMBOLS", "YES".into()),
        ("GCC_INLINES_ARE_PRIVATE_EXTERN", "NO".into()),
        ("GCC_OPTIMIZATION_LEVEL", "0".into()),
        ("GCC_SYMBOLS_PRIVATE_EXTERN", "NO".into()),
        ("INSTALL_PATH", "".into()),
        ("OTHER_LDFLAGS", "".into()),
        ("OTHER_REZFLAGS", "".into()),
        ("PRODUCT_NAME", name.into()),
        ("SECTORDER_FLAGS", "".into()),
        ("USE_HEADERMAP", "NO".into()),
        ("WARNING_CFLAGS", scalar_list(["$(inherited)".to_owned()])),
    ]);
    let directory = target.map_or(0, |target| target.makefile);
    let target_archs = target
        .and_then(|target| {
            target.props.get(&format!(
                "OSX_ARCHITECTURES_{}",
                config.to_ascii_uppercase()
            ))
        })
        .or_else(|| target.and_then(|target| target.props.get("OSX_ARCHITECTURES")));
    let archs = target_archs.map_or_else(
        || architectures(&ctx, directory),
        |value| expand_list(value, false),
    );
    if !archs.is_empty() {
        attrs.insert("ARCHS".to_owned(), archs.join(" ").into());
        attrs.insert("ONLY_ACTIVE_ARCH".to_owned(), "NO".into());
    }
    if let Some(target) = target.filter(|target| native(target)) {
        let temp_dir = target_temp_dir(&ctx, target, CONFIGURATION);
        let dir = if target.kind == TargetKind::ObjectLibrary {
            temp_dir.clone()
        } else {
            gt::directory(&ctx, target, config, gt::ArtifactType::Runtime)
        };
        let names = gt::full_name_components(&ctx, target, config, gt::ArtifactType::Runtime);
        attrs.extend(attributes([
            ("CONFIGURATION_BUILD_DIR", dir.into()),
            ("PRODUCT_NAME", names.base.clone().into()),
            ("TARGET_TEMP_DIR", temp_dir.into()),
        ]));
        if target.kind != TargetKind::ObjectLibrary {
            let prefix = if target.is_framework_on_apple() || target.is_cf_bundle_on_apple() {
                ""
            } else {
                names.prefix.as_str()
            };
            attrs.extend(attributes([
                ("EXECUTABLE_PREFIX", prefix.into()),
                ("EXECUTABLE_SUFFIX", names.suffix.as_str().into()),
            ]));
        }
        let language = gt::linker_language(&ctx, target, config);
        let languages: BTreeSet<_> = gt::sources(&ctx, target, config)
            .iter()
            .filter(|source| source.kind == gt::SourceKind::ObjectSource)
            .map(|source| source.language.clone())
            .collect();
        let uses_swift = languages.contains("Swift");
        for lang in languages {
            let compile = flags::compile_target_vars(&ctx, target, config, &lang);
            let mut parts: Vec<_> = compile.flags.split_ascii_whitespace().collect();
            if let Some((index, optimization)) =
                parts.iter().enumerate().rev().find_map(|(index, value)| {
                    value
                        .strip_prefix("-O")
                        .filter(|v| matches!(*v, "0" | "1" | "2" | "3" | "s" | "fast" | "z"))
                        .map(|v| (index, v))
                })
            {
                attrs.insert("GCC_OPTIMIZATION_LEVEL".to_owned(), optimization.into());
                parts.remove(index);
            }
            let key = match lang.as_str() {
                "CXX" | "OBJCXX" => "OTHER_CPLUSPLUSFLAGS",
                "Swift" => "OTHER_SWIFT_FLAGS",
                _ => "OTHER_CFLAGS",
            };
            let text = parts.join(" ");
            attrs.insert(key.to_owned(), inherited(text));
            if lang == "Swift" {
                swift_settings(&ctx, target, config, &mut attrs);
                continue;
            }
            for (definition, _) in flags::compile_define_items(&ctx, target, config, &lang) {
                let definition =
                    crate::outconv::escape_for_shell(&definition, crate::outconv::FLAG_IS_UNIX);
                if !defs.contains(&definition) {
                    defs.push(definition);
                }
            }
        }
        let mut extra = flags::xcode_link_options(&ctx, target, config, &language);
        // The flags creating the target type; Xcode passes -bundle and
        // -dynamiclib itself.
        let lookup = |name: &str| {
            flags::xcode_lookup_flags(&ctx, target, config, &language, &format!("CMAKE_{name}"))
        };
        let create = match target.kind {
            TargetKind::ModuleLibrary => {
                let flags = lookup(&format!("SHARED_MODULE_CREATE_{language}_FLAGS"));
                let product = target.props.get("XCODE_PRODUCT_TYPE").map_or_else(
                    || format!("com.apple.product-type.{}", product_type(target).0),
                    str::to_owned,
                );
                if product == "com.apple.product-type.app-extension" {
                    flags
                } else {
                    flags.replace("-bundle", "")
                }
            }
            TargetKind::SharedLibrary if !target.is_framework_on_apple() => {
                lookup(&format!("SHARED_LIBRARY_CREATE_{language}_FLAGS"))
                    .replace("-dynamiclib", "")
            }
            TargetKind::Executable => lookup(&format!("{language}_LINK_FLAGS")),
            _ => String::new(),
        };
        let create = create.trim();
        if !create.is_empty() {
            extra.push(' ');
            extra.push_str(create);
        }
        search_path_settings(&ctx, target, config, &language, uses_swift, &mut attrs);
        if target.kind == TargetKind::SharedLibrary {
            let library = gt::names(&ctx, target, config);
            if !target.is_framework_on_apple() && library.real != library.output {
                let product = library
                    .real
                    .strip_prefix(&names.prefix)
                    .and_then(|name| name.strip_suffix(&names.suffix))
                    .unwrap_or(&library.real);
                attrs.insert("PRODUCT_NAME".to_owned(), product.into());
            }
            let mut directory = install_name::install_name_dir_for_build_tree(&ctx, target, config);
            if library.real != library.shared_object || directory.is_empty() {
                let name = format!("{directory}{}", library.shared_object);
                extra.push_str(" -install_name ");
                extra.push_str(&escape_path(&name));
                directory.clear();
            }
            attrs.insert(
                "INSTALL_PATH".to_owned(),
                directory.strip_suffix('/').unwrap_or(&directory).into(),
            );
            for (attribute, property, fallback) in [
                ("DYLIB_CURRENT_VERSION", "MACHO_CURRENT_VERSION", "VERSION"),
                (
                    "DYLIB_COMPATIBILITY_VERSION",
                    "MACHO_COMPATIBILITY_VERSION",
                    "SOVERSION",
                ),
            ] {
                let (major, minor, patch) = gt::target_version_fallback(target, property, fallback);
                let version = if (major, minor, patch) == (0, 0, 0) {
                    String::new()
                } else {
                    format!("{major}.{minor}.{patch}")
                };
                attrs.insert(attribute.to_owned(), version.into());
            }
        }
        // Create the LD_RUNPATH_SEARCH_PATHS.
        if let Some(info) = link::xcode_link_information(&ctx, target, config, &language) {
            let mut unique = BTreeSet::new();
            let mut search_paths = String::new();
            for runpath in &info.rpath {
                let runpath = expand_cfg_int_dir(runpath, config);
                if unique.insert(runpath.clone()) {
                    if !search_paths.is_empty() {
                        search_paths.push(' ');
                    }
                    search_paths.push_str(&escape_path(&runpath));
                }
            }
            if !search_paths.is_empty() {
                attrs.insert("LD_RUNPATH_SEARCH_PATHS".to_owned(), search_paths.into());
            }
        }
        attrs.remove("OTHER_LDFLAGS");
        attrs.insert(link_flags_var(target).to_owned(), extra.into());
        if matches!(
            target.kind,
            TargetKind::ObjectLibrary | TargetKind::StaticLibrary
        ) && !target.is_framework_on_apple()
        {
            attrs.insert("LIBRARY_STYLE".to_owned(), "STATIC".into());
        }
        if target.kind == TargetKind::SharedLibrary {
            attrs.insert("LIBRARY_STYLE".to_owned(), "DYNAMIC".into());
            // Request .tbd file generation.
            if gt::has_import_library(&ctx, target, config) {
                attrs.insert("GENERATE_TEXT_BASED_STUBS".to_owned(), "YES".into());
            }
        }
        if target.kind == TargetKind::ModuleLibrary {
            attrs.insert("LIBRARY_STYLE".to_owned(), "BUNDLE".into());
            if !target.is_cf_bundle_on_apple() {
                attrs.insert("MACH_O_TYPE".to_owned(), "mh_bundle".into());
                attrs.insert("GCC_DYNAMIC_NO_PIC".to_owned(), "NO".into());
            }
        }
        if target.is_framework_on_apple() {
            attrs.insert(
                "FRAMEWORK_VERSION".to_owned(),
                gt::framework_version(target).into(),
            );
            if target.kind == TargetKind::StaticLibrary {
                attrs.insert("MACH_O_TYPE".to_owned(), "staticlib".into());
            }
        }
        if target.is_bundle_on_apple() {
            if let Some(extension) = target.props.get("BUNDLE_EXTENSION") {
                attrs.insert("WRAPPER_EXTENSION".to_owned(), extension.into());
            }
            attrs.insert("INFOPLIST_FILE".to_owned(), plist_path(&ctx, target).into());
        }
    }
    defs.push("$(inherited)".to_owned());
    attrs.insert("GCC_PREPROCESSOR_DEFINITIONS".to_owned(), scalar_list(defs));
    // Precompile Headers: GetPchHeader for the language chosen for
    // target-wide preprocessor definitions (the linker language when it is
    // one of CXX, C, OBJCXX, OBJC, else the first of those the target uses).
    if let Some(target) = target.filter(|target| native(target)) {
        const PP_LANGS: [&str; 4] = ["CXX", "C", "OBJCXX", "OBJC"];
        let linker = gt::linker_language(&ctx, target, config);
        let lang = if PP_LANGS.contains(&linker.as_str()) {
            linker
        } else {
            let languages: BTreeSet<String> = gt::sources(&ctx, target, config)
                .iter()
                .map(|source| source.language.clone())
                .collect();
            PP_LANGS
                .iter()
                .find(|lang| languages.contains(**lang))
                .map(|lang| (*lang).to_owned())
                .unwrap_or_default()
        };
        let header = super::super::pch::pch_header(&ctx, target, config, &lang, "");
        if !header.is_empty() {
            attrs.insert("GCC_PREFIX_HEADER".to_owned(), header.into());
            attrs.insert("GCC_PRECOMPILE_PREFIX_HEADER".to_owned(), "YES".into());
        }
    }
    if let Some(target) = target {
        apply_attributes(
            &ctx,
            &mut attrs,
            target
                .props
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
            "XCODE_ATTRIBUTE_",
            Some(target),
        );
    }
    // AddDependAndLinkInformation.
    let link_var = target.map_or("OTHER_LDFLAGS", link_flags_var);
    let objects = target
        .filter(|target| native(target))
        .map_or_else(Vec::new, |target| {
            gt::sources(&ctx, target, config)
                .iter()
                .filter(|source| source.object_library.is_some())
                .map(|source| escape_path(&source.path))
                .collect()
        });
    append_setting(&mut attrs, link_var, objects);
    if let Some(target) = target.filter(|target| native(target))
        && let Ok(plan) = super::linking::link_plan(&ctx, target)
        && let Some(index) = ctx.configs.iter().position(|name| name == config)
    {
        for appended in super::linking::config_settings(&ctx, target, &plan, index) {
            append_setting(&mut attrs, appended.key, appended.values);
        }
    }
    // Inherit project-wide values for any target-specific search paths.
    for key in [
        "HEADER_SEARCH_PATHS",
        "SYSTEM_HEADER_SEARCH_PATHS",
        "FRAMEWORK_SEARCH_PATHS",
        "SYSTEM_FRAMEWORK_SEARCH_PATHS",
        "LIBRARY_SEARCH_PATHS",
        "LD_RUNPATH_SEARCH_PATHS",
        "OTHER_LDFLAGS",
    ] {
        if attrs.contains_key(key) {
            append_setting(&mut attrs, key, vec!["$(inherited)".to_owned()]);
        }
    }
    attrs
}

/// `FileRefToBuildFileMap` and `ExternalLibRefs`.
#[derive(Default)]
struct LinkBuildFiles {
    by_file_ref: BTreeMap<Index, Index>,
    external: BTreeMap<String, Index>,
}

/// `CreateXCodeBuildFileFromPath` for a path that is not a source file.
fn link_build_file_from_path(
    graph: &mut Graph,
    embed: &mut Embedding,
    linking: &mut LinkBuildFiles,
    target: &Target,
    path: &str,
) -> io::Result<Option<Index>> {
    let Some(file_ref) = embed_file_ref(graph, embed, target, path)? else {
        return Ok(None);
    };
    if let Some(&build_file) = linking.by_file_ref.get(&file_ref) {
        return Ok(Some(build_file));
    }
    let build_file = graph.add(
        Kind::BuildFile,
        "",
        Some(filename_name(path).to_owned()),
        attributes([("fileRef", Value::Ref(file_ref))]),
    )?;
    linking.by_file_ref.insert(file_ref, build_file);
    Ok(Some(build_file))
}

/// The "Link Binary With Libraries" part of `AddDependAndLinkInformation`.
fn add_link_build_phase(
    graph: &mut Graph,
    ctx: &GenCtx,
    embed: &mut Embedding,
    linking: &mut LinkBuildFiles,
    target: &Target,
    frameworks: Option<Index>,
) -> io::Result<()> {
    let plan = match super::linking::link_plan(ctx, target) {
        Ok(plan) => plan,
        Err(message) => {
            ctx.system_error(message);
            return Ok(());
        }
    };
    let mut weak = BTreeSet::new();
    let mut files = Vec::new();
    for &item_ref in &plan.phase {
        let item = plan.item(item_ref);
        let lib = plan.item_target(ctx, item_ref).filter(|lib| !lib.imported);
        let build_file = if let Some(lib) = lib {
            let Some(&product) = embed.product_of.get(&lib.name) else {
                continue;
            };
            match linking.by_file_ref.get(&product) {
                Some(&build_file) => build_file,
                None => {
                    let build_file = graph.add(
                        Kind::BuildFile,
                        "",
                        None,
                        attributes([("fileRef", Value::Ref(product))]),
                    )?;
                    linking.by_file_ref.insert(product, build_file);
                    build_file
                }
            }
        } else {
            let path = super::linking::clean_path(&item.value);
            match linking.external.get(&path) {
                Some(&build_file) => build_file,
                None => {
                    let Some(build_file) =
                        link_build_file_from_path(graph, embed, linking, target, &path)?
                    else {
                        continue;
                    };
                    linking.external.insert(path, build_file);
                    build_file
                }
            }
        };
        let feature = item.feature_name();
        let build_file = if feature.starts_with("WEAK_") {
            let Some(Value::Ref(file_ref)) = graph.get(build_file, "fileRef").cloned() else {
                continue;
            };
            if !weak.insert((file_ref, feature.to_owned())) {
                continue;
            }
            graph.add(
                Kind::BuildFile,
                "",
                None,
                attributes([
                    ("fileRef", Value::Ref(file_ref)),
                    (
                        "settings",
                        Value::Group(attributes([(
                            "ATTRIBUTES",
                            Value::List(vec!["Weak".into()]),
                        )])),
                    ),
                ]),
            )?
        } else {
            build_file
        };
        if !files.contains(&build_file) {
            files.push(build_file);
        }
    }
    if let Some(phase) = frameworks
        && !files.is_empty()
    {
        let mut list = match graph.get(phase, "files") {
            Some(Value::List(list)) => list.clone(),
            _ => Vec::new(),
        };
        list.extend(files.into_iter().map(Value::Ref));
        graph.set(phase, "files", Value::List(list));
    }
    // Create file references for embedding imported frameworks.
    for config in 0..ctx.configs.len() {
        for path in super::linking::embedding_paths(ctx, &plan, config) {
            if !linking.external.contains_key(&path)
                && let Some(build_file) =
                    link_build_file_from_path(graph, embed, linking, target, &path)?
            {
                linking.external.insert(path, build_file);
            }
        }
    }
    Ok(())
}

/// `cmGlobalGenerator::IsExcluded(root, target)`.
fn is_excluded(ctx: &GenCtx, root: usize, target: &Target) -> bool {
    if !super::super::ninja::is_in_build_system(target) {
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
                    "The EXCLUDE_FROM_ALL property of target \"{}\" varies by configuration. This is not supported by the \"Xcode\" generator.",
                    target.name
                ),
            );
        }
        return true_count > 0;
    }
    // The target is included in its directory; check the directory.
    let mut at = Some(target.makefile);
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

/// `GetTargetLinkFlagsVar`.
fn link_flags_var(target: &Target) -> &'static str {
    if matches!(
        target.kind,
        TargetKind::StaticLibrary | TargetKind::ObjectLibrary
    ) {
        "OTHER_LIBTOOLFLAGS"
    } else {
        "OTHER_LDFLAGS"
    }
}

/// `AppendOrAddBuildSetting` with a list value (`AppendBuildSettingAttribute`).
fn append_setting(attrs: &mut Attributes, key: &str, values: Vec<String>) {
    let values = values.into_iter().map(Value::Text);
    let list = match attrs.remove(key) {
        None => values.collect(),
        Some(Value::List(mut list)) => {
            list.extend(values);
            list
        }
        Some(other) => std::iter::once(other).chain(values).collect(),
    };
    attrs.insert(key.to_owned(), Value::List(list));
}

/// `ExpandCFGIntDir`.
fn expand_cfg_int_dir(text: &str, config: &str) -> String {
    text.replace("$(CONFIGURATION)$(EFFECTIVE_PLATFORM_NAME)", config)
        .replace("$(CONFIGURATION)", config)
}

/// `NameResolvesToFramework`.
fn name_resolves_to_framework(ctx: &GenCtx, name: &str) -> bool {
    crate::apple::is_path_to_framework(name)
        || ctx
            .target(name)
            .is_some_and(|target| target.is_framework_on_apple())
}

/// The include and framework search paths of `CreateBuildSettings`.
fn search_path_settings(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
    uses_swift: bool,
    attrs: &mut Attributes,
) {
    let includes = if language.is_empty() {
        Vec::new()
    } else {
        flags::include_items(ctx, target, config, language)
    };
    let is_system =
        |dir: &str| flags::is_system_include_directory(ctx, target, config, language, dir);
    let mut emitted = BTreeSet::from(["/System/Library/Frameworks".to_owned()]);
    let (mut dirs, mut fdirs, mut sysdirs, mut sysfdirs) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (include, _, _) in includes {
        if name_resolves_to_framework(ctx, &include) {
            let framework_dir = crate::util::collapse_full_path(&format!("{include}/../"), "");
            if emitted.insert(framework_dir.clone()) {
                let path = escape_path(&framework_dir);
                if is_system(&framework_dir) {
                    sysfdirs.push(path);
                } else {
                    fdirs.push(path);
                }
            }
        } else {
            let path = escape_path(&include);
            if is_system(&include) {
                sysdirs.push(path);
            } else {
                dirs.push(path);
            }
        }
    }
    // Add framework search paths needed for linking.
    if let Some(info) = link::xcode_link_information(ctx, target, config, language) {
        for dir in &info.info.framework_paths {
            if emitted.insert(dir.clone()) {
                let path = escape_path(dir);
                if is_system(dir) {
                    sysfdirs.push(path);
                } else {
                    fdirs.push(path);
                }
            }
        }
    }
    if !fdirs.is_empty() {
        attrs.insert("FRAMEWORK_SEARCH_PATHS".to_owned(), scalar_list(fdirs));
    }
    if !dirs.is_empty() {
        if uses_swift {
            attrs.insert("SWIFT_INCLUDE_PATHS".to_owned(), scalar_list(dirs.clone()));
        }
        attrs.insert("HEADER_SEARCH_PATHS".to_owned(), scalar_list(dirs));
    }
    if !sysfdirs.is_empty() {
        attrs.insert(
            "SYSTEM_FRAMEWORK_SEARCH_PATHS".to_owned(),
            scalar_list(sysfdirs),
        );
    }
    if !sysdirs.is_empty() {
        attrs.insert(
            "SYSTEM_HEADER_SEARCH_PATHS".to_owned(),
            scalar_list(sysdirs),
        );
    }
}

fn swift_settings(ctx: &GenCtx, target: &Target, config: &str, attrs: &mut Attributes) {
    let conditions = flags::compile_define_items(ctx, target, config, "Swift")
        .into_iter()
        .map(|(definition, _)| match definition.split_once('=') {
            Some((name, _)) => name.to_owned(),
            None => definition,
        })
        // InheritBuildSettingAttribute(t, "SWIFT_ACTIVE_COMPILATION_CONDITIONS")
        .chain(["$(inherited)".to_owned()]);
    attrs.insert(
        "SWIFT_ACTIVE_COMPILATION_CONDITIONS".to_owned(),
        scalar_list(conditions),
    );
    let default = ctx.var_safe(target.makefile, "CMAKE_Swift_COMPILATION_MODE_DEFAULT");
    if !default.is_empty() {
        let mode = target
            .props
            .get("Swift_COMPILATION_MODE")
            .unwrap_or(&default);
        match ctx.genex(mode, Some(target), Some("Swift")).as_str() {
            "wholemodule" => {
                attrs.insert("SWIFT_COMPILATION_MODE".to_owned(), "wholemodule".into());
            }
            "incremental" | "singlefile" => {}
            _ => ctx.message(
                crate::messages::MessageType::AuthorWarning,
                ctx.dir_backtrace(target.makefile),
                format!("Unknown Swift_COMPILATION_MODE on target '{}'", target.name),
            ),
        }
    }
}

fn plist_path(ctx: &GenCtx, target: &Target) -> String {
    format!(
        "{}/CMakeFiles/{}.dir/Info.plist",
        ctx.interp.makefiles[target.makefile].binary_dir, target.name
    )
}

fn product_type(target: &Target) -> (&str, &str) {
    let (product, file_type) = match target.kind {
        TargetKind::Executable if is_on_opt(target.props.get("MACOSX_BUNDLE")) => {
            ("application", "compiled.mach-o.executable")
        }
        TargetKind::StaticLibrary | TargetKind::SharedLibrary if target.is_framework_on_apple() => {
            ("framework", "wrapper.framework")
        }
        TargetKind::ObjectLibrary | TargetKind::StaticLibrary => ("library.static", "archive.ar"),
        TargetKind::SharedLibrary => ("library.dynamic", "compiled.mach-o.dylib"),
        TargetKind::ModuleLibrary if target.is_xctest_on_apple() => {
            ("bundle.unit-test", "wrapper.cfbundle")
        }
        TargetKind::ModuleLibrary if target.is_cf_bundle_on_apple() => {
            ("bundle", "wrapper.plug-in")
        }
        _ => ("tool", "compiled.mach-o.executable"),
    };
    (
        product,
        target
            .props
            .get("XCODE_EXPLICIT_FILE_TYPE")
            .unwrap_or(file_type),
    )
}

struct GeneratedTarget {
    node: Index,
    group: Option<Index>,
    product: Option<Index>,
    product_name: String,
    /// The PBXFrameworksBuildPhase.
    frameworks: Option<Index>,
    /// The file references of the target's sources by full path.
    file_refs: BTreeMap<String, Index>,
}

/// The setting group of cmGlobalXCodeGenerator::CreateXCodeSourceFile.
/// The `AddPchDependencies` rule for Xcode: when a language among C, CXX,
/// OBJC and OBJCXX has sources but no precompiled header while another
/// language has one, sources of the languages without one get
/// `SKIP_PRECOMPILE_HEADERS`.  Returns the precompiled-header language sets
/// of the configurations where the rule applies.
fn pch_skip_language_sets(ctx: &GenCtx, target: &Target) -> Vec<BTreeSet<String>> {
    const LANGS: [&str; 4] = ["C", "CXX", "OBJC", "OBJCXX"];
    let mut result = Vec::new();
    for config in &ctx.configs {
        let ctx = ctx.for_config(config);
        let pch_langs: BTreeSet<String> = LANGS
            .iter()
            .filter(|lang| {
                !super::super::pch::pch_header(&ctx, target, config, lang, "").is_empty()
            })
            .map(|lang| (*lang).to_owned())
            .collect();
        if pch_langs.is_empty() {
            continue;
        }
        let sources = gt::sources(&ctx, target, config);
        let triggers = LANGS.iter().any(|lang| {
            !pch_langs.contains(*lang)
                && sources.iter().any(|source| {
                    source.language == *lang
                        && gt::source_prop(
                            &ctx,
                            target.makefile,
                            &source.path,
                            "SKIP_PRECOMPILE_HEADERS",
                        )
                        .is_none()
                })
        });
        if triggers {
            result.push(pch_langs);
        }
    }
    result
}

fn source_settings(
    ctx: &GenCtx,
    target: &Target,
    source: &gt::SourceInfo,
    package: &osx_bundle::SourceFileFlags,
    pch_skip: &[BTreeSet<String>],
) -> Attributes {
    use osx_bundle::SourceFileType::{PrivateHeader, PublicHeader};
    let mut settings = Attributes::new();
    let mut compiler_flags = String::new();
    let mut defines: Vec<String> = Vec::new();
    let mut includes: Option<String> = None;
    let specific = ctx.for_config("NO-PER-CONFIG-SUPPORT-IN-XCODE");
    let directory = target.makefile;
    let target_key = ctx.target_key(target);
    for name in [
        "COMPILE_FLAGS",
        "COMPILE_OPTIONS",
        "COMPILE_DEFINITIONS",
        "INCLUDE_DIRECTORIES",
    ] {
        let Some(value) = gt::source_prop(ctx, directory, &source.path, name) else {
            continue;
        };
        let evaluated = specific.genex_eval(
            &value,
            directory,
            Some(&target_key),
            (!source.language.is_empty()).then_some(source.language.as_str()),
            true,
            &source.backtrace,
        );
        if evaluated.context_sensitive {
            ctx.error(
                ctx.dir_backtrace(directory),
                format!("Xcode does not support per-config per-source {name}:\n  {value}\nspecified for source:\n  {}\n", source.path),
            );
            continue;
        }
        match name {
            "COMPILE_FLAGS" => flags::append(&mut compiler_flags, &evaluated.value),
            "COMPILE_OPTIONS" => {
                for value in expand_list(&evaluated.value, false) {
                    flags::append(&mut compiler_flags, &flags::shell(&value));
                }
            }
            "COMPILE_DEFINITIONS" => {
                for value in expand_list(&evaluated.value, false) {
                    let stripped = value.strip_prefix("-D").unwrap_or(&value);
                    defines.push(format!("-D{}", flags::shell(stripped)));
                }
            }
            _ => includes = Some(evaluated.value),
        }
    }
    if is_on_opt(
        gt::source_prop(ctx, directory, &source.path, "SKIP_PRECOMPILE_HEADERS").as_deref(),
    ) || (!source.language.is_empty()
        && pch_skip
            .iter()
            .any(|langs| !langs.contains(&source.language)))
    {
        defines.push("-DCMAKE_SKIP_PRECOMPILE_HEADERS".to_owned());
    }
    // The per-source definitions follow the flags; the per-source include
    // directories come last.
    if !defines.is_empty() {
        flags::append(&mut compiler_flags, &defines.join(" "));
    }
    if let Some(includes) = includes {
        let include_flags =
            flags::source_include_flags(ctx, target, &ctx.config, source, Some(&includes));
        flags::append(&mut compiler_flags, &include_flags);
    }
    if !compiler_flags.is_empty() {
        settings.insert("COMPILER_FLAGS".to_owned(), compiler_flags.into());
    }
    let mut attrs = Vec::new();
    if target.is_framework_on_apple() {
        match package.kind {
            PrivateHeader => attrs.push("Private".to_owned()),
            PublicHeader => attrs.push("Public".to_owned()),
            _ => {}
        }
    }
    attrs.extend(expand_list(
        &gt::source_prop(ctx, directory, &source.path, "XCODE_FILE_ATTRIBUTES").unwrap_or_default(),
        false,
    ));
    if !attrs.is_empty() {
        settings.insert("ATTRIBUTES".to_owned(), scalar_list(attrs));
    }
    settings
}

fn file_sources(
    graph: &mut Graph,
    ctx: &GenCtx,
    target: &Target,
    phases: &mut Vec<Index>,
    file_refs: &mut BTreeMap<String, Index>,
) -> io::Result<(Index, Vec<Index>)> {
    // RelativeToSource: the current root generator's source directory.
    let root = &ctx.interp.makefiles[super::project_root()].source_dir;
    let source_dir = &ctx.interp.makefiles[target.makefile].source_dir;
    let cmakelists = ctx.interp.project_list_file(source_dir);
    let list_ref = file_ref(graph, root, &cmakelists, "sourcecode.text")?;
    let sources = gt::sources(ctx, target, &ctx.config);
    // CreateGroups: the target's source groups, in the order of the first
    // source of each (the directory's CMakeLists.txt last).
    let group_of = |path: &str| super::super::ghs::find_source_group(ctx, target.makefile, path);
    let mut group_order: Vec<String> = Vec::new();
    for path in sources
        .iter()
        .filter(|source| source.object_library.is_none())
        .map(|source| source.path.as_str())
        .chain([cmakelists.as_str()])
    {
        let name = group_of(path);
        if !name.is_empty() && !group_order.contains(&name) {
            group_order.push(name);
        }
    }
    let mut grouped: BTreeMap<String, Vec<(String, Index)>> = BTreeMap::new();
    grouped
        .entry(group_of(&cmakelists))
        .or_default()
        .push((cmakelists.clone(), list_ref));
    let mut found = BTreeSet::new();
    let pch_skip = pch_skip_language_sets(ctx, target);
    let enabled_langs = expand_list(
        ctx.interp
            .global_props
            .get("ENABLED_LANGUAGES")
            .unwrap_or_default(),
        false,
    );
    let mut objects = Vec::new();
    let mut external_objects = Vec::new();
    let mut headers = Vec::new();
    let mut resources = Vec::new();
    let mut mac_content = BTreeMap::<String, Vec<Index>>::new();
    let mut deep_resources = BTreeMap::<String, Vec<Index>>::new();
    use osx_bundle::SourceFileType::{
        DeepResource, MacContent, PrivateHeader, PublicHeader, Resource,
    };
    for source in sources.iter() {
        // CreateUtilityTarget references only the non-generated sources.
        if !found.insert(&source.path)
            || source.path == cmakelists
            || source.object_library.is_some()
            || source.kind == gt::SourceKind::CustomCommandOutput
            || (!native(target) && source.generated)
        {
            continue;
        }
        let (file_type, last_known) = source_file_type(ctx, target, source, &enabled_langs);
        let file = file_ref(graph, root, &source.path, &file_type)?;
        file_refs.insert(source.path.clone(), file);
        if last_known {
            graph.remove_attribute(file, "explicitFileType");
            graph.set(file, "lastKnownFileType", file_type.clone().into());
        }
        grouped
            .entry(group_of(&source.path))
            .or_default()
            .push((source.path.clone(), file));
        let package = osx_bundle::target_source_file_flags(ctx, target, &source.path, None);
        let is_bundle = target.is_bundle_on_apple();
        let build_files = match (package.kind, source.kind) {
            (MacContent, _) if is_bundle => {
                Some(mac_content.entry(package.mac_folder.clone()).or_default())
            }
            (DeepResource, _) if is_bundle => Some(
                deep_resources
                    .entry(package.mac_folder.clone())
                    .or_default(),
            ),
            (PrivateHeader | PublicHeader, _) | (_, gt::SourceKind::Header)
                if target.is_framework_on_apple() =>
            {
                Some(&mut headers)
            }
            (Resource, _) | (_, gt::SourceKind::Resource) if is_bundle => Some(&mut resources),
            (_, gt::SourceKind::ObjectSource) => Some(&mut objects),
            (_, gt::SourceKind::ExternalObject) => Some(&mut external_objects),
            _ => None,
        };
        // CreateXCodeSourceFile creates the PBXBuildFile for every common
        // source, whether or not a build phase lists it.
        let mut attrs = attributes([("fileRef", Value::Ref(file))]);
        let settings = source_settings(ctx, target, source, &package, &pch_skip);
        if !settings.is_empty() {
            attrs.insert("settings".to_owned(), Value::Group(settings));
        }
        // Utility targets only get file references (CreateUtilityTarget).
        if build_files.is_some() || native(target) {
            let build_file = graph.add(Kind::BuildFile, "", Some(source.path.clone()), attrs)?;
            if let Some(files) = build_files {
                files.push(build_file);
            }
        }
    }
    // AddXCodeProjBuildRule: the directory's CMakeLists.txt joins the common
    // sources once, so it gets a PBXBuildFile too.
    if native(target) {
        graph.add(
            Kind::BuildFile,
            "",
            Some(cmakelists.clone()),
            attributes([("fileRef", Value::Ref(list_ref))]),
        )?;
    }
    if !headers.is_empty() {
        phases.push(phase(graph, Kind::Headers, "Headers", headers)?);
    }
    if !resources.is_empty() {
        phases.push(phase(graph, Kind::Resources, "Resources", resources)?);
    }
    let embedded = crate::apple::Sdk::of(&ctx.var_safe(target.makefile, "CMAKE_OSX_SYSROOT"))
        != crate::apple::Sdk::MacOs;
    for (folder, files, spec) in mac_content
        .into_iter()
        .map(|(folder, files)| (folder, files, "6"))
        .chain(
            deep_resources
                .into_iter()
                .map(|(folder, files)| (folder, files, "7")),
        )
    {
        let destination = if spec == "7" || embedded || target.is_framework_on_apple() {
            folder
        } else if folder == "MacOS" {
            String::new()
        } else {
            format!("../{folder}")
        };
        let mut attrs = base_phase(files);
        attrs.extend(attributes([
            ("dstSubfolderSpec", spec.into()),
            ("dstPath", destination.into()),
        ]));
        phases.push(graph.add(Kind::CopyFiles, "", Some("Copy files".to_owned()), attrs)?);
    }
    if !objects.is_empty() {
        phases.push(phase(graph, Kind::Sources, "Sources", objects)?);
    }
    // CreateOrGetPBXGroup: nested groups ("A\\B") in creation order,
    // each followed by its files in sorted path order.
    struct Node {
        name: String,
        groups: Vec<Node>,
        files: Vec<(String, Index)>,
    }
    fn node_at<'n>(mut node: &'n mut Node, path: &[&str]) -> &'n mut Node {
        for part in path {
            let index = match node.groups.iter().position(|group| group.name == *part) {
                Some(index) => index,
                None => {
                    node.groups.push(Node {
                        name: (*part).to_owned(),
                        groups: Vec::new(),
                        files: Vec::new(),
                    });
                    node.groups.len() - 1
                }
            };
            node = &mut node.groups[index];
        }
        node
    }
    fn render(graph: &mut Graph, node: Node) -> io::Result<Index> {
        let mut children = Vec::new();
        for child in node.groups {
            children.push(render(graph, child)?);
        }
        let mut files = node.files;
        files.sort_by(|a, b| a.0.cmp(&b.0));
        children.extend(files.into_iter().map(|(_, file)| file));
        group(graph, Some(&node.name), children)
    }
    let mut top = Node {
        name: target.name.clone(),
        groups: Vec::new(),
        files: Vec::new(),
    };
    for name in &group_order {
        let path: Vec<&str> = name.split('\\').collect();
        node_at(&mut top, &path);
    }
    for (name, files) in grouped {
        let path: Vec<&str> = if name.is_empty() {
            Vec::new()
        } else {
            name.split('\\').collect()
        };
        node_at(&mut top, &path).files.extend(files);
    }
    Ok((render(graph, top)?, external_objects))
}

fn add_target(
    graph: &mut Graph,
    ctx: &GenCtx,
    target: Option<&Target>,
    name: &str,
    source_commands: &[commands::SourceCommand<'_>],
) -> io::Result<GeneratedTarget> {
    // Global targets live in the project's root directory.
    let tree = &ctx.interp.makefiles[super::project_root()].binary_dir;
    let dir = target.map_or(tree.as_str(), |target| {
        ctx.interp.makefiles[target.makefile].binary_dir.as_str()
    });
    let mut phases = Vec::new();
    let mut frameworks = None;
    let mut file_refs = BTreeMap::new();
    let mut product = None;
    let mut product_name = name.to_owned();
    // CreateXCodeTarget: CheckCxxModuleStatus for every configuration; the
    // Xcode generator has no C++ module support.
    if let Some(target) = target {
        for config in &ctx.configs {
            let modules = super::super::module_support::ModuleSupport::new(ctx, target, config);
            let scannable = gt::have_cxx20_module_sources(target)
                || gt::sources(ctx, target, config).iter().any(|source| {
                    source.language == "CXX" && modules.need_dyndep_for_source(source)
                });
            if scannable {
                ctx.error(
                    ctx.dir_backtrace(target.makefile),
                    format!(
                        "The target named \"{}\" has C++ sources that may use modules, but modules are not supported by this generator:\n  Xcode\nModules are supported only by Ninja, Ninja Multi-Config, and Visual Studio generators for VS 17.4 and newer.  See the cmake-cxxmodules(7) manual for details.  Use the CMAKE_CXX_SCAN_FOR_MODULES variable to enable or disable scanning.",
                        target.name
                    ),
                );
            }
        }
    }
    let source_group = if let Some(target) = target {
        phases.extend(commands::target_phase(
            graph,
            ctx,
            target,
            CustomCommandKind::PreBuild,
        )?);
        phases.extend(commands::source_phases(
            graph,
            ctx,
            target,
            source_commands,
        )?);
        // CreateGroups and CreateUtilityTarget give ZERO_CHECK no sources.
        let check_target = target.generator_provided && target.name == ZERO;
        let (group, external_objects) = if check_target {
            (None, Vec::new())
        } else {
            let (group, objects) = file_sources(graph, ctx, target, &mut phases, &mut file_refs)?;
            (Some(group), objects)
        };
        phases.extend(commands::target_phase(
            graph,
            ctx,
            target,
            CustomCommandKind::PreLink,
        )?);
        if native(target) {
            let index = phase(graph, Kind::Frameworks, "Frameworks", external_objects)?;
            frameworks = Some(index);
            phases.push(index);
        }
        phases.extend(commands::target_phase(
            graph,
            ctx,
            target,
            CustomCommandKind::PostBuild,
        )?);
        group
    } else {
        None
    };
    let kind = if target.is_some_and(native) {
        Kind::NativeTarget
    } else {
        Kind::AggregateTarget
    };
    if kind == Kind::AggregateTarget {
        shell_phase(
            graph,
            name,
            None,
            "# shell script goes here\nexit 0".to_owned(),
            Vec::new(),
            Vec::new(),
            false,
        )?;
    }
    if target.is_none() && name == INSTALL {
        phases.push(commands::install_phase(graph, ctx)?);
    } else if target.is_none() && (name == PACKAGE || name == RUN_TESTS) {
        phases.push(commands::global_target_phase(graph, ctx, name == PACKAGE)?);
    }
    let mut attrs = attributes([
        ("buildPhases", references(phases)),
        ("dependencies", references([])),
        ("name", name.into()),
        ("productName", name.into()),
    ]);
    if let Some(target) = target.filter(|target| native(target)) {
        let (product_type, file_type) = product_type(target);
        let kind = target.props.get("XCODE_PRODUCT_TYPE").map_or_else(
            || format!("com.apple.product-type.{product_type}"),
            str::to_owned,
        );
        product_name = if target.kind == TargetKind::ObjectLibrary {
            format!("lib{name}.a")
        } else {
            gt::full_name(ctx, target, &ctx.config, gt::ArtifactType::Runtime)
        };
        let file = graph.add(
            Kind::FileReference,
            "",
            Some(name.to_owned()),
            attributes([
                ("explicitFileType", file_type.into()),
                ("path", product_name.clone().into()),
                ("sourceTree", "BUILT_PRODUCTS_DIR".into()),
            ]),
        )?;
        product = Some(file);
        attrs.extend(attributes([
            ("buildRules", references([])),
            ("productReference", Value::Ref(file)),
            ("productType", kind.into()),
        ]));
        let plist = plist_path(ctx, target);
        if target.is_framework_on_apple() {
            osx_bundle::generate_framework_info_plist(ctx, target, "$(EXECUTABLE_NAME)", &plist);
        } else if target.is_app_bundle_on_apple() || target.is_cf_bundle_on_apple() {
            osx_bundle::generate_apple_info_plist(ctx, target, "$(EXECUTABLE_NAME)", &plist);
        }
    }
    let config = add_configurations(graph, ctx, kind, name, |config| {
        target_settings(ctx, target, name, config)
    })?;
    // CreateTargetXCConfigSettings.
    if let Some(target) = target {
        let source_dir = &ctx.interp.makefiles[target.makefile].source_dir;
        set_base_configurations(graph, ctx, config, |config| {
            let xcconfig = ctx.for_config(config).genex(
                target.props.get("XCODE_XCCONFIG").unwrap_or_default(),
                None,
                None,
            );
            if xcconfig.is_empty() {
                return None;
            }
            let path = crate::util::collapse_full_path(&xcconfig, source_dir);
            let found = file_refs.get(&path).copied();
            if found.is_none() {
                ctx.system_error(format!(
                    "target sources for target {} do not contain xcconfig file: '{xcconfig}' (configuration: {config})",
                    target.name
                ));
            }
            found
        });
    }
    attrs.insert("buildConfigurationList".to_owned(), Value::Ref(config));
    let node = graph.add(
        kind,
        &target_key(dir, tree, name, kind),
        Some(name.to_owned()),
        attrs,
    )?;
    stored(graph, ctx, node, name);
    Ok(GeneratedTarget {
        node,
        group: source_group,
        product,
        product_name,
        frameworks,
        file_refs,
    })
}

fn add_dependency(
    graph: &mut Graph,
    root: Index,
    dependee: Index,
    name: &str,
) -> io::Result<Index> {
    let proxy = graph.add(
        Kind::ContainerItemProxy,
        "",
        Some("PBXContainerItemProxy".to_owned()),
        attributes([
            ("containerPortal", Value::Ref(root)),
            ("proxyType", "1".into()),
            ("remoteGlobalIDString", Value::Ref(dependee)),
            ("remoteInfo", name.into()),
        ]),
    )?;
    graph.add(
        Kind::TargetDependency,
        "",
        Some("PBXTargetDependency".to_owned()),
        attributes([
            ("target", Value::Ref(dependee)),
            ("targetProxy", Value::Ref(proxy)),
        ]),
    )
}

fn makefile_path(path: &str) -> String {
    let mut result = String::new();
    for character in path.chars() {
        if matches!(character, '\\' | ' ' | '#') {
            result.push('\\');
        }
        result.push(character);
    }
    result
}

/// `CreateReRunCMakeFile(root, gens)`.
fn regeneration(ctx: &GenCtx, project_root: usize, dirs: &[usize]) -> io::Result<()> {
    let root = &ctx.interp.home_binary;
    let files = dirs
        .iter()
        .flat_map(|&dir| &ctx.interp.makefiles[dir].list_files)
        .cloned()
        .chain(expand_list(
            ctx.interp
                .ext
                .misc
                .get("cmake-depend-files")
                .map_or("", String::as_str),
            false,
        ))
        .chain(
            ctx.cmake_depend_files
                .borrow()
                .iter()
                .map(|(_, file)| file.clone()),
        )
        .collect::<BTreeSet<_>>();
    let mut text = String::from(
        "# Generated by CMake, DO NOT EDIT\n\nTARGETS:= \nempty:= \nspace:= $(empty) $(empty)\nspaceplus:= $(empty)\\ $(empty)\n\n",
    );
    let glob_verify = ctx.interp.ext.glob_verify.as_ref();
    for path in files.iter().chain(glob_verify.map(|(_, stamp)| stamp)) {
        writeln!(
            text,
            "TARGETS += $(subst $(space),$(spaceplus),$(wildcard {}))",
            makefile_path(path)
        )
        .unwrap();
    }
    text.push('\n');
    let check_cache = makefile_path(&format!("{root}/CMakeFiles/cmake.check_cache"));
    let cmake = makefile_path(&ctx.interp.cmake_command);
    if let Some((script, _)) = glob_verify {
        writeln!(
            text,
            ".NOTPARALLEL:\n\n.PHONY: all VERIFY_GLOBS\n\nall: VERIFY_GLOBS {check_cache}\n\nVERIFY_GLOBS:\n\t{cmake} -P {}\n",
            makefile_path(script)
        )
        .unwrap();
    }
    write!(
        text,
        "{check_cache}: $(TARGETS)\n\t{cmake} -S{} -B{}",
        makefile_path(&ctx.interp.home_source),
        makefile_path(root)
    )
    .unwrap();
    if ctx.interp.ignore_compile_warning_as_error {
        text.push_str(" --compile-no-warning-as-error");
    }
    if ctx.interp.ignore_link_warning_as_error {
        text.push_str(" --link-no-warning-as-error");
    }
    text.push('\n');
    let path = Path::new(&ctx.interp.makefiles[project_root].binary_dir)
        .join("CMakeScripts/ReRunCMake.make");
    crate::fsutil::write_if_different(&path, &text)
}

fn supported(ctx: &GenCtx, target: &Target) -> bool {
    // cmGeneratorTarget::GetConfigCommonSourceFilesForXcode.
    let source_paths = |config: &str| {
        gt::sources(&ctx.for_config(config), target, config)
            .iter()
            .filter(|source| source.object_library.is_none())
            .map(|source| source.path.clone())
            .collect::<Vec<_>>()
    };
    if let Some((first, others)) = ctx.configs.split_first() {
        let common = source_paths(first);
        for config in others {
            let paths = source_paths(config);
            if paths != common {
                ctx.error(
                    ctx.dir_backtrace(target.makefile),
                    format!(
                        "Target \"{}\" has source files which vary by configuration. This is not supported by the \"Xcode\" generator.\nConfig \"{first}\":\n  {}\nConfig \"{config}\":\n  {}\n",
                        target.name,
                        common.join("\n  "),
                        paths.join("\n  "),
                    ),
                );
                return false;
            }
        }
    }
    let error = if gt::sources(ctx, target, &ctx.config).iter().any(|source| {
        (source.kind == gt::SourceKind::ObjectSource
            && !matches!(
                source.language.as_str(),
                "C" | "CXX" | "OBJC" | "OBJCXX" | "Swift"
            ))
            || source.kind == gt::SourceKind::CxxModuleSource
    }) {
        Some("this source language or generated source")
    } else {
        None
    };
    if let Some(error) = error {
        ctx.error(
            target.backtrace.clone(),
            format!(
                "The cmake-rust Xcode generator does not support {error} on target \"{}\".",
                target.name
            ),
        );
        false
    } else {
        true
    }
}

/// `cmGlobalXCodeGenerator::Generate`: one project per `ProjectMap` entry.
pub(crate) fn generate(ctx: &GenCtx) -> io::Result<()> {
    let map = project_map(ctx);
    for dirs in map.values() {
        let root = dirs[0];
        if ctx.interp.makefiles[root].parent.is_some()
            && is_on_opt(
                ctx.var(root, "CMAKE_XCODE_GENERATE_TOP_LEVEL_PROJECT_ONLY")
                    .as_deref(),
            )
        {
            continue;
        }
        super::set_project_root(root);
        let result = generate_project(ctx, root, dirs);
        super::set_project_root(0);
        result?;
    }
    Ok(())
}

/// `cmGlobalXCodeGenerator::AddExtraIDETargets`: `AddExtraTargets` for
/// every `ProjectMap` root creates ALL_BUILD (with the CMAKE_XCODE_XCCONFIG
/// files as sources) and ZERO_CHECK, makes every target depend on
/// ZERO_CHECK, and ALL_BUILD on every target the root builds by default.
pub(crate) fn add_extra_targets(interp: &mut Interp) {
    let regenerate = !interp.is_on("CMAKE_SUPPRESS_REGENERATION");
    let projects: Vec<Vec<usize>> = {
        let ctx = GenCtx::new(interp);
        project_map(&ctx).into_values().collect()
    };
    for dirs in projects {
        let root = dirs[0];
        let xcconfigs: Vec<String> = {
            let ctx = GenCtx::new(interp);
            let value = ctx.var_safe(root, "CMAKE_XCODE_XCCONFIG");
            ctx.configs
                .iter()
                .map(|config| ctx.for_config(config).genex(&value, None, None))
                .filter(|file| !file.is_empty())
                .collect()
        };
        let scheme = interp.with_final_directory(root, |interp| {
            interp
                .get_def("CMAKE_XCODE_GENERATE_SCHEME")
                .map(str::to_owned)
        });
        let mut command = super::super::ghs::generator_command(root);
        command.command_lines = vec![vec!["echo".to_owned(), "Build all projects".to_owned()]];
        let all = super::super::ghs::create_utility(interp, root, ALL, command);
        let backtrace = interp.makefiles[root].backtrace.clone();
        let base = interp.makefiles[root].source_dir.clone();
        if let Some(target) = interp.ext.targets.get_mut(&all) {
            target.props.set("EXCLUDE_FROM_ALL", "TRUE".to_owned());
            if let Some(value) = &scheme {
                target.props.set("XCODE_GENERATE_SCHEME", value.clone());
            }
            for file in &xcconfigs {
                let path = crate::util::collapse_full_path(file, &base);
                target.insert_entry("SOURCES", &path, &backtrace, false);
            }
        }
        let top_level_only = interp.with_final_directory(root, |interp| {
            interp.is_on("CMAKE_XCODE_GENERATE_TOP_LEVEL_PROJECT_ONLY")
        });
        let is_top = interp.makefiles[root].parent.is_none();
        if regenerate && (is_top || !top_level_only) {
            let file = format!(
                "{}/CMakeScripts/ReRunCMake.make",
                interp.makefiles[root].binary_dir
            );
            let mut command = super::super::ghs::generator_command(root);
            command.command_lines = vec![vec!["make".to_owned(), "-f".to_owned(), file]];
            let check = super::super::ghs::create_utility(interp, root, ZERO, command);
            if let Some(target) = interp.ext.targets.get_mut(&check) {
                target.props.set("EXCLUDE_FROM_ALL", "TRUE".to_owned());
                if let Some(value) = &scheme {
                    target.props.set("XCODE_GENERATE_SCHEME", value.clone());
                }
            }
        }
        // Make ALL_BUILD depend on the targets the project builds by
        // default, and every target on ZERO_CHECK.
        let (decisions, diagnostics) = {
            let ctx = GenCtx::new(interp);
            let decisions: Vec<(String, String, bool)> = dirs
                .iter()
                .flat_map(|&dir| ctx.interp.makefiles[dir].targets.clone())
                .filter_map(|key| {
                    let target = ctx.interp.ext.targets.get(&key)?;
                    (target.kind != TargetKind::GlobalTarget && !target.imported).then(|| {
                        (
                            key.clone(),
                            target.name.clone(),
                            is_excluded(&ctx, root, target),
                        )
                    })
                })
                .collect();
            let diagnostics = std::mem::take(&mut *ctx.errors.borrow_mut());
            (decisions, diagnostics)
        };
        super::super::issue_diagnostics(interp, diagnostics);
        for (key, name, excluded) in decisions {
            if regenerate
                && name != ZERO
                && let Some(target) = interp.ext.targets.get_mut(&key)
            {
                target.add_utility_dependency(ZERO, &[]);
            }
            if !excluded && let Some(target) = interp.ext.targets.get_mut(&all) {
                target.add_utility_dependency(&name, &[]);
            }
        }
    }
}

/// `cmGlobalGenerator::FillProjectMap`.
fn project_map(ctx: &GenCtx) -> BTreeMap<String, Vec<usize>> {
    let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for dir in 0..ctx.interp.makefiles.len() {
        let mut name = None;
        let mut current = Some(dir);
        while let Some(index) = current {
            let level = directory_project_name(ctx, index);
            if name.as_ref() != Some(&level) {
                map.entry(level.clone()).or_default().push(dir);
                name = Some(level);
            }
            current = ctx.interp.makefiles[index].parent;
        }
    }
    map
}

/// `cmStateSnapshot::GetProjectName`.
fn directory_project_name(ctx: &GenCtx, dir: usize) -> String {
    let mut current = Some(dir);
    while let Some(index) = current {
        if let Some(name) = ctx.interp.makefiles[index].props.get("PROJECT_NAME") {
            return name.to_owned();
        }
        current = ctx.interp.makefiles[index].parent;
    }
    String::new()
}

/// `OutputXCodeProject(root, generators)`.
fn generate_project(ctx: &GenCtx, project_root: usize, dirs: &[usize]) -> io::Result<()> {
    let source = &ctx.interp.makefiles[project_root].source_dir;
    let directory = &ctx.interp.makefiles[project_root].binary_dir;
    let mut name = directory_project_name(ctx, project_root);
    let top = project_root == 0;
    if top && name.is_empty() {
        name = ctx.interp.get_safe("CMAKE_PROJECT_NAME");
    }
    // SpecialTargetEmitted: ALL_BUILD and ZERO_CHECK only once, the root's.
    let targets: Vec<&Target> = targets(ctx)
        .into_iter()
        .filter(|target| {
            dirs.contains(&target.makefile)
                && (!(target.generator_provided && matches!(target.name.as_str(), ALL | ZERO))
                    || target.makefile == project_root)
        })
        .collect();
    if targets.iter().any(|target| !supported(ctx, target)) {
        return Ok(());
    }
    let Some(source_commands) = commands::plan_sources(ctx, &targets) else {
        return Ok(());
    };
    let install = install_enabled(ctx);
    let mut graph = Graph::default();
    let mut styles = Vec::new();
    for config in &ctx.configs {
        styles.push(graph.add(
            Kind::BuildStyle,
            "",
            Some(config.clone()),
            attributes([
                (
                    "buildSettings",
                    Value::Group(attributes([("COPY_PHASE_STRIP", "NO".into())])),
                ),
                ("name", config.clone().into()),
            ]),
        )?);
    }
    let root_configs = add_configurations(&mut graph, ctx, Kind::Project, &name, |config| {
        project_settings(ctx, config)
    })?;
    let version = ctx.var_safe(0, "XCODE_VERSION");
    let mut parts = version.split('.');
    let major = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or_default();
    let minor = parts
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .unwrap_or_default();
    let upgrade = format!("{:04}", major * 100 + minor * 10);
    let root = graph.add(
        Kind::Project,
        "",
        Some("Project object".to_owned()),
        attributes([
            (
                "attributes",
                Value::Group(attributes([
                    ("BuildIndependentTargetsInParallel", "YES".into()),
                    ("LastUpgradeCheck", upgrade.clone().into()),
                ])),
            ),
            ("buildConfigurationList", Value::Ref(root_configs)),
            ("buildSettings", Value::Group(Attributes::new())),
            ("buildStyles", references(styles)),
            ("compatibilityVersion", "Xcode 3.2".into()),
            ("hasScannedForEncodings", "0".into()),
            (
                "projectDirPath",
                relative_if_under(directory, source).into(),
            ),
            ("projectRoot", "".into()),
        ]),
    )?;
    stored(&mut graph, ctx, root, &format!("PROJECT_{name}"));

    let project = Path::new(directory).join(format!("{name}.xcodeproj"));
    let mut nodes = BTreeMap::new();
    let mut ordered = Vec::new();
    let mut groups = Vec::new();
    let mut products = Vec::new();
    let mut generated_schemes = false;
    let mut schemes: Vec<(String, Option<String>, Index, Option<&Target>)> = Vec::new();
    let mut product_of: BTreeMap<String, Index> = BTreeMap::new();
    let mut frameworks_of: BTreeMap<String, Index> = BTreeMap::new();
    let mut all_file_refs: BTreeMap<String, Index> = BTreeMap::new();
    let mut folder_groups: BTreeMap<String, Index> = BTreeMap::new();
    // cmGlobalGenerator::UseFolderProperty.
    let use_folders = match ctx.interp.global_props.get("USE_FOLDERS") {
        Some(value) => crate::util::is_on(value),
        None => ctx.interp.policy_status_at(0, "CMP0143") == crate::policy::PolicyStatus::New,
    };
    for (target_name, target) in targets
        .iter()
        .map(|target| (target.name.as_str(), Some(*target)))
        .chain(install.then_some((INSTALL, None)))
        .chain(package_enabled(ctx).then_some((PACKAGE, None)))
        .chain(testing_enabled(ctx).then_some((RUN_TESTS, None)))
    {
        let commands = target
            .and_then(|target| source_commands.get(&ctx.target_key(target)))
            .map_or(&[][..], Vec::as_slice);
        let target_node = add_target(&mut graph, ctx, target, target_name, commands)?;
        // XCODE_GENERATE_SCHEME; generator-created targets take it from
        // CMAKE_XCODE_GENERATE_SCHEME of the project's root directory.
        let generate_scheme = match target {
            Some(target) => is_on_opt(target.props.get("XCODE_GENERATE_SCHEME")),
            None => is_on_opt(
                ctx.var(project_root, "CMAKE_XCODE_GENERATE_SCHEME")
                    .as_deref(),
            ),
        };
        if ctx.interp.in_try_compile || generate_scheme {
            schemes.push((
                target_name.to_owned(),
                target_node
                    .product
                    .as_ref()
                    .map(|_| target_node.product_name.clone()),
                target_node.node,
                target,
            ));
        }
        // CreateOrGetPBXGroup: the target group under its FOLDER groups.
        if let Some(target_group) = target_node.group {
            let folder = target
                .filter(|_| use_folders)
                .and_then(|target| target.props.get("FOLDER"))
                .unwrap_or_default();
            let mut parent: Option<Index> = None;
            let mut path = String::new();
            for part in folder.split('/').filter(|part| !part.is_empty()) {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(part);
                if let Some(&existing) = folder_groups.get(&path) {
                    parent = Some(existing);
                    continue;
                }
                let created = group(&mut graph, Some(part), Vec::new())?;
                match parent {
                    Some(parent) => append_child(&mut graph, parent, created),
                    None => groups.push(created),
                }
                folder_groups.insert(path.clone(), created);
                parent = Some(created);
            }
            match parent {
                Some(parent) => append_child(&mut graph, parent, target_group),
                None => groups.push(target_group),
            }
        }
        if target_name == ALL {
            all_file_refs = target_node.file_refs.clone();
        }
        if let Some(frameworks) = target_node.frameworks {
            frameworks_of.insert(target_name.to_owned(), frameworks);
        }
        if let Some(product) = target_node.product {
            product_of.insert(target_name.to_owned(), product);
        }
        products.extend(target_node.product);
        ordered.push((target_name.to_owned(), target_node.node));
        nodes.insert(target_name, target_node.node);
    }
    // CreateGlobalXCConfigSettings: from ALL_BUILD's sources.
    set_base_configurations(&mut graph, ctx, root_configs, |config| {
        let xcconfig = ctx.for_config(config).genex(
            &ctx.var_safe(project_root, "CMAKE_XCODE_XCCONFIG"),
            None,
            None,
        );
        if xcconfig.is_empty() {
            return None;
        }
        let path = crate::util::collapse_full_path(&xcconfig, source);
        all_file_refs.get(&path).copied()
    });
    // OutputXCodeSharedSchemes: XCTEST_TESTEE collects each target's tests.
    for (name, product, node, target) in &schemes {
        let tests: Vec<(String, String, String)> = targets
            .iter()
            .filter(|test| {
                native(test)
                    && test.is_xctest_on_apple()
                    && test.props.get("XCTEST_TESTEE") == Some(name.as_str())
            })
            .filter_map(|test| {
                let node = *nodes.get(test.name.as_str())?;
                let product = gt::full_name(ctx, test, "", gt::ArtifactType::Runtime);
                Some((graph.id(node).to_owned(), product, test.name.clone()))
            })
            .collect();
        let tests: Vec<scheme::Buildable<'_>> = tests
            .iter()
            .map(|(id, product, name)| scheme::Buildable { id, product, name })
            .collect();
        scheme::write(
            ctx,
            &project,
            &upgrade,
            name,
            product.as_deref(),
            graph.id(*node),
            *target,
            &tests,
        )?;
        generated_schemes = true;
    }
    let framework_group = group(&mut graph, Some("Frameworks"), Vec::new())?;
    let product_group = group(&mut graph, Some("Products"), products)?;
    let resource_group = group(&mut graph, Some("Resources"), Vec::new())?;
    groups.extend([product_group, framework_group, resource_group]);
    let main = group(&mut graph, None, groups)?;
    graph.set(root, "mainGroup", Value::Ref(main));
    // CreateXCodeTargets sorts with cmCompareTargets: ALL_BUILD first, then
    // case-insensitively by name, ties by exact name.
    ordered.sort_by(|(a, _), (b, _)| {
        use std::cmp::Ordering;
        if a == b {
            Ordering::Equal
        } else if a == ALL {
            Ordering::Less
        } else if b == ALL {
            Ordering::Greater
        } else {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        }
    });
    graph.set(
        root,
        "targets",
        references(ordered.iter().map(|(_, node)| *node)),
    );
    let mut embed = Embedding {
        source: source.clone(),
        product_of,
        build_files: BTreeMap::new(),
        file_refs: BTreeMap::new(),
        framework_children: Vec::new(),
        resource_children: Vec::new(),
        names: targets.iter().map(|target| target.name.clone()).collect(),
    };
    let mut linking = LinkBuildFiles::default();
    for target in &targets {
        let mut dependencies = Vec::new();
        for dependency in link::target_depends(ctx, target).iter() {
            let dep = &ctx.interp.ext.targets[&dependency.key];
            if let Some(&node) = nodes.get(dep.name.as_str()) {
                dependencies.push(add_dependency(&mut graph, root, node, &dep.name)?);
            }
        }
        graph.set(
            nodes[target.name.as_str()],
            "dependencies",
            references(dependencies),
        );
        if native(target) {
            add_link_build_phase(
                &mut graph,
                ctx,
                &mut embed,
                &mut linking,
                target,
                frameworks_of.get(&target.name).copied(),
            )?;
        }
        // AddEmbeddedFrameworks, ...PlugIns, ...AppExtensions,
        // ...ExtensionKitExtensions, ...Resources, ...XPCServices.
        for (phase_name, property, spec, remove_headers, default_path) in EMBED_KINDS {
            add_embedded_objects(
                &mut graph,
                &mut embed,
                target,
                nodes[target.name.as_str()],
                phase_name,
                property,
                spec,
                remove_headers,
                default_path,
            )?;
        }
    }
    graph.set(
        framework_group,
        "children",
        references(embed.framework_children.iter().copied()),
    );
    graph.set(
        resource_group,
        "children",
        references(embed.resource_children.iter().copied()),
    );
    if nodes.contains_key(ZERO) {
        regeneration(ctx, project_root, dirs)?;
    }
    if install {
        let dependency = if crate::util::is_off_opt(
            ctx.var(0, "CMAKE_SKIP_INSTALL_ALL_DEPENDENCY").as_deref(),
        ) {
            Some(ALL)
        } else {
            nodes.contains_key(ZERO).then_some(ZERO)
        };
        if let Some(dependency) = dependency.filter(|name| nodes.contains_key(name)) {
            let edge = add_dependency(&mut graph, root, nodes[dependency], dependency)?;
            graph.set(nodes[INSTALL], "dependencies", references([edge]));
        }
    }
    // AddGlobalTarget_Package depends on ALL_BUILD unless
    // CMAKE_SKIP_PACKAGE_ALL_DEPENDENCY; AddGlobalTarget_Test only when
    // CMAKE_SKIP_TEST_ALL_DEPENDENCY is explicitly off.
    if let Some(&package) = nodes.get(PACKAGE)
        && crate::util::is_off_opt(ctx.var(0, "CMAKE_SKIP_PACKAGE_ALL_DEPENDENCY").as_deref())
    {
        let edge = add_dependency(&mut graph, root, nodes[ALL], ALL)?;
        graph.set(package, "dependencies", references([edge]));
    }
    if let Some(&tests) = nodes.get(RUN_TESTS)
        && ctx
            .var(0, "CMAKE_SKIP_TEST_ALL_DEPENDENCY")
            .is_some_and(|value| crate::util::is_off(&value))
    {
        let edge = add_dependency(&mut graph, root, nodes[ALL], ALL)?;
        graph.set(tests, "dependencies", references([edge]));
    }
    let text = graph.render(root)?;
    crate::fsutil::write_if_different(&project.join("project.pbxproj"), &text)?;
    scheme::workspace(&project, generated_schemes)?;

    if !top {
        return Ok(());
    }
    let mut dirs = String::new();
    for target in self::targets(ctx) {
        writeln!(dirs, "{}", gt::support_directory(ctx, target)).unwrap();
    }
    crate::fsutil::write_if_different(
        &Path::new(directory).join("CMakeFiles/TargetDirectories.txt"),
        &dirs,
    )
}

/// The embed build phases: (phase name, property, dstSubfolderSpec,
/// RemoveHeadersOnCopy by default, default dstPath).
const EMBED_KINDS: [(&str, &str, &str, bool, &str); 6] = [
    (
        "Embed Frameworks",
        "XCODE_EMBED_FRAMEWORKS",
        "10",
        false,
        "",
    ),
    ("Embed PlugIns", "XCODE_EMBED_PLUGINS", "13", false, ""),
    (
        "Embed App Extensions",
        "XCODE_EMBED_APP_EXTENSIONS",
        "13",
        true,
        "",
    ),
    (
        "Embed App Extensions",
        "XCODE_EMBED_EXTENSIONKIT_EXTENSIONS",
        "16",
        true,
        "$(EXTENSIONS_FOLDER_PATH)",
    ),
    ("Embed Resources", "XCODE_EMBED_RESOURCES", "7", false, ""),
    (
        "Embed XPC Services",
        "XCODE_EMBED_XPC_SERVICES",
        "16",
        false,
        "$(CONTENTS_FOLDER_PATH)/XPCServices",
    ),
];

/// Project-wide state of the embed phases: `FileRefToEmbedBuildFileMap`,
/// `FileRefs`/`GroupMap` for path references, and the Frameworks and
/// Resources group children.
struct Embedding {
    source: String,
    product_of: BTreeMap<String, Index>,
    build_files: BTreeMap<Index, Index>,
    file_refs: BTreeMap<String, Index>,
    framework_children: Vec<Index>,
    resource_children: Vec<Index>,
    names: BTreeSet<String>,
}

/// `IsLibraryType`.
fn is_library_type(file_type: &str) -> bool {
    matches!(
        file_type,
        "wrapper.framework"
            | "wrapper.xcframework"
            | "archive.ar"
            | "compiled.mach-o.objfile"
            | "compiled.mach-o.dylib"
            | "compiled.mach-o.executable"
            | "sourcecode.text-based-dylib-definition"
    )
}

/// `GetSourcecodeValueFromFileExtension`: (file type, keepLastKnownFileType).
fn sourcecode_value(ext: &str, lang: &str, enabled_langs: &[String]) -> (&'static str, bool) {
    let ext = ext.to_ascii_lowercase();
    let enabled = |lang: &str| enabled_langs.iter().any(|enabled| enabled == lang);
    match ext.as_str() {
        "o" => return ("compiled.mach-o.objfile", true),
        "xctest" => return ("wrapper.cfbundle", false),
        "xib" => return ("file.xib", true),
        "storyboard" => return ("file.storyboard", true),
        "mm" if !enabled("OBJCXX") => return ("sourcecode.cpp.objcpp", false),
        "m" if !enabled("OBJC") => return ("sourcecode.c.objc", false),
        "swift" => return ("sourcecode.swift", false),
        "plist" => return ("sourcecode.text.plist", false),
        "h" => return ("sourcecode.c.h", false),
        "hxx" | "hpp" | "txx" | "pch" | "hh" | "inl" => return ("sourcecode.cpp.h", false),
        "png" | "gif" | "jpg" => return ("image", true),
        "txt" => return ("sourcecode.text", false),
        _ => {}
    }
    match lang {
        "CXX" => return ("sourcecode.cpp.cpp", false),
        "C" => return ("sourcecode.c.c", false),
        "OBJCXX" => return ("sourcecode.cpp.objcpp", false),
        "OBJC" => return ("sourcecode.c.objc", false),
        "Fortran" => return ("sourcecode.fortran.f90", false),
        "ASM" => return ("sourcecode.asm", false),
        _ => {}
    }
    match ext.as_str() {
        "metal" => ("sourcecode.metal", false),
        "mig" => ("sourcecode.mig", false),
        "tbd" => ("sourcecode.text-based-dylib-definition", false),
        "a" => ("archive.ar", true),
        "dylib" => ("compiled.mach-o.dylib", true),
        "framework" => ("wrapper.framework", true),
        "xcassets" => ("folder.assetcatalog", true),
        "xcconfig" => ("text.xcconfig", true),
        _ => ("default", false),
    }
}

/// The file type `CreateXCodeFileReferenceFromPath` gives a source file:
/// (type, whether it is a `lastKnownFileType`).
fn source_file_type(
    ctx: &GenCtx,
    target: &Target,
    source: &gt::SourceInfo,
    enabled_langs: &[String],
) -> (String, bool) {
    if let Some(value) = gt::source_prop(
        ctx,
        target.makefile,
        &source.path,
        "XCODE_EXPLICIT_FILE_TYPE",
    ) {
        return (value, false);
    }
    if let Some(value) = gt::source_prop(
        ctx,
        target.makefile,
        &source.path,
        "XCODE_LAST_KNOWN_FILE_TYPE",
    ) {
        return (value, true);
    }
    let name = filename_name(&source.path);
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    if Path::new(&source.path).is_dir() {
        let directory = match ext.to_ascii_lowercase().as_str() {
            "framework" => "wrapper.framework",
            "xcframework" => "wrapper.xcframework",
            "xcassets" => "folder.assetcatalog",
            _ => "folder",
        };
        return (directory.to_owned(), true);
    }
    let (value, last_known) = sourcecode_value(ext, &source.language, enabled_langs);
    (value.to_owned(), last_known)
}

/// `GetSourcecodeValueFromFileExtension` without a source language, as used
/// for paths that are not source files.
fn path_file_type(ext: &str) -> (&'static str, bool) {
    match ext.to_ascii_lowercase().as_str() {
        "o" => ("compiled.mach-o.objfile", true),
        "xctest" => ("wrapper.cfbundle", false),
        "xib" => ("file.xib", true),
        "storyboard" => ("file.storyboard", true),
        "mm" => ("sourcecode.cpp.objcpp", false),
        "m" => ("sourcecode.c.objc", false),
        "swift" => ("sourcecode.swift", false),
        "plist" => ("sourcecode.text.plist", false),
        "h" => ("sourcecode.c.h", false),
        "hxx" | "hpp" | "txx" | "pch" | "hh" | "inl" => ("sourcecode.cpp.h", false),
        "png" | "gif" | "jpg" => ("image", true),
        "txt" => ("sourcecode.text", false),
        "metal" => ("sourcecode.metal", false),
        "mig" => ("sourcecode.mig", false),
        "tbd" => ("sourcecode.text-based-dylib-definition", false),
        "a" => ("archive.ar", true),
        "dylib" => ("compiled.mach-o.dylib", true),
        "framework" => ("wrapper.framework", true),
        "xcassets" => ("folder.assetcatalog", true),
        "xcconfig" => ("text.xcconfig", true),
        _ => ("default", false),
    }
}

/// `CreateXCodeFileReferenceFromPath(fullpath, target, "", nullptr)`.
fn embed_file_ref(
    graph: &mut Graph,
    embed: &mut Embedding,
    target: &Target,
    fullpath: &str,
) -> io::Result<Option<Index>> {
    let mut path = crate::util::collapse_full_path(fullpath, "");
    if let Some(framework) =
        crate::apple::split_framework_path(&path, crate::apple::FrameworkFormat::Relaxed)
    {
        path = framework.framework_path();
    }
    let name = filename_name(&path).to_owned();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext).to_owned();
    let (file_type, last_known) = if Path::new(&path).is_dir() {
        let directory = match ext.to_ascii_lowercase().as_str() {
            "framework" => "wrapper.framework",
            "xcframework" => "wrapper.xcframework",
            "xcassets" => "folder.assetcatalog",
            _ => "folder",
        };
        (directory, true)
    } else if ext.is_empty() {
        ("compiled.mach-o.executable", true)
    } else {
        path_file_type(&ext)
    };
    let key = format!("{}-{path}", target.name);
    let shown = if is_library_type(file_type) {
        path.clone()
    } else {
        relative_if_under(&embed.source, &path)
    };
    let source_tree = if Path::new(&shown).is_absolute() {
        "<absolute>"
    } else {
        "SOURCE_ROOT"
    };
    let attrs = attributes([
        ("fileEncoding", "4".into()),
        (
            if last_known {
                "lastKnownFileType"
            } else {
                "explicitFileType"
            },
            file_type.into(),
        ),
        ("name", filename_name(&shown).into()),
        ("path", shown.clone().into()),
        ("sourceTree", source_tree.into()),
    ]);
    if let Some(&existing) = embed.file_refs.get(&key) {
        for (name, value) in attrs {
            graph.set(existing, &name, value);
        }
        return Ok(Some(existing));
    }
    let children = if is_library_type(file_type) {
        &mut embed.framework_children
    } else if file_type == "folder" {
        &mut embed.resource_children
    } else {
        return Ok(None);
    };
    let file = graph.add(Kind::FileReference, "", Some(path.clone()), attrs)?;
    children.push(file);
    embed.file_refs.insert(key, file);
    Ok(Some(file))
}

/// `cmGlobalXCodeGenerator::AddEmbeddedObjects`.
#[allow(clippy::too_many_arguments)]
fn add_embedded_objects(
    graph: &mut Graph,
    embed: &mut Embedding,
    target: &Target,
    node: Index,
    phase_name: &str,
    property: &str,
    spec: &str,
    remove_headers_default: bool,
    default_path: &str,
) -> io::Result<()> {
    if !(target.is_framework_on_apple()
        || is_on_opt(target.props.get("MACOSX_BUNDLE"))
        || target.is_cf_bundle_on_apple())
    {
        return Ok(());
    }
    let Some(files) = target.props.get(property) else {
        return Ok(());
    };
    let destination = target
        .props
        .get(&format!("{property}_PATH"))
        .unwrap_or(default_path)
        .to_owned();
    let mut build_files: Vec<Index> = Vec::new();
    for file in expand_list(files, false) {
        let build_file = if embed.names.contains(&file) {
            let Some(&product) = embed.product_of.get(&file) else {
                eprintln!("CMake Error: Target {file} is missing product reference");
                continue;
            };
            if let Some(&existing) = embed.build_files.get(&product) {
                existing
            } else {
                let build_file = graph.add(
                    Kind::BuildFile,
                    "",
                    None,
                    attributes([("fileRef", Value::Ref(product))]),
                )?;
                embed.build_files.insert(product, build_file);
                build_file
            }
        } else if crate::apple::is_path_to_framework(&file)
            || file.ends_with(".dylib")
            || Path::new(&file).is_dir()
        {
            let Some(file_ref) = embed_file_ref(graph, embed, target, &file)? else {
                eprintln!("CMake Error: Can't create build file for {file}");
                continue;
            };
            graph.add(
                Kind::BuildFile,
                "",
                Some(crate::util::collapse_full_path(&file, "")),
                attributes([("fileRef", Value::Ref(file_ref))]),
            )?
        } else {
            eprintln!("CMake Error: Can't find a build file for {file}");
            continue;
        };
        let mut actions = Vec::new();
        let remove_headers = target
            .props
            .get(&format!("{property}_REMOVE_HEADERS_ON_COPY"))
            .map_or(remove_headers_default, crate::util::is_on);
        if remove_headers {
            actions.push(Value::from("RemoveHeadersOnCopy"));
        }
        if target
            .props
            .get(&format!("{property}_CODE_SIGN_ON_COPY"))
            .is_some_and(crate::util::is_on)
        {
            actions.push(Value::from("CodeSignOnCopy"));
        }
        if !actions.is_empty() {
            graph.set(
                build_file,
                "settings",
                Value::Group(attributes([("ATTRIBUTES", Value::List(actions))])),
            );
        }
        if !build_files.contains(&build_file) {
            build_files.push(build_file);
        }
    }
    let phase = graph.add(
        Kind::CopyFiles,
        "",
        Some(phase_name.to_owned()),
        attributes([
            ("buildActionMask", "2147483647".into()),
            ("dstPath", destination.into()),
            ("dstSubfolderSpec", spec.into()),
            ("files", references(build_files)),
            ("name", phase_name.into()),
            ("runOnlyForDeploymentPostprocessing", "0".into()),
        ]),
    )?;
    // Before the post-build phase, which is expected to be last.
    if let Some(Value::List(phases)) = graph.get(node, "buildPhases") {
        let mut phases = phases.clone();
        let at = phases.len().saturating_sub(1);
        phases.insert(at, Value::Ref(phase));
        graph.set(node, "buildPhases", Value::List(phases));
    }
    Ok(())
}
