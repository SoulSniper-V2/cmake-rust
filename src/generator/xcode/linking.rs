//! `cmGlobalXCodeGenerator::AddDependAndLinkInformation`: the split of each
//! target's link items between the "Link Binary With Libraries" build phase
//! and the linker flags, and the search paths that go with them.

use std::collections::{BTreeMap, BTreeSet};

use super::super::{ctx::GenCtx, link, target as gt};
use super::escape_path;
use crate::apple::{FrameworkFormat, split_framework_path};
use crate::state::{Target, TargetKind};
use crate::util::{collapse_full_path, filename_name, filename_path, is_full_path};

/// A link item: the index of its configuration in `ctx.configs` and its
/// index among that configuration's `cmComputeLinkInformation` items.
pub(super) type ItemRef = (usize, usize);

/// `XCODE_LINK_BUILD_PHASE_MODE`: `(useLinkPhase, forceLinkPhase)`.
pub(super) fn link_phase_mode(target: &Target) -> Result<(bool, bool), String> {
    match target.props.get("XCODE_LINK_BUILD_PHASE_MODE") {
        None | Some("NONE") => Ok((false, false)),
        Some("BUILT_ONLY") => Ok((true, false)),
        Some("KNOWN_LOCATION") => Ok((true, true)),
        Some(other) => Err(format!(
            "Invalid value for XCODE_LINK_BUILD_PHASE_MODE: {other}"
        )),
    }
}

/// `IsLinkPhaseLibraryExtension`.
pub(super) fn is_link_phase_library_extension(ext: &str) -> bool {
    matches!(
        ext,
        ".framework" | ".xcframework" | ".a" | ".o" | ".dylib" | ".tbd" | ""
    )
}

/// `cmSystemTools::GetFilenameExtension`: from the first dot of the name.
fn filename_extension(name: &str) -> &str {
    name.find('.').map_or("", |index| &name[index..])
}

/// `cmGeneratorTarget::UsesDefaultOutputDir` for the runtime artifact.
fn uses_default_output_dir(ctx: &GenCtx, target: &Target, config: &str) -> bool {
    let kind = match target.kind {
        TargetKind::Executable => "RUNTIME",
        TargetKind::SharedLibrary if !target.platform.dll => "LIBRARY",
        TargetKind::SharedLibrary => "RUNTIME",
        TargetKind::ModuleLibrary => "LIBRARY",
        TargetKind::StaticLibrary => "ARCHIVE",
        _ => return true,
    };
    let property = format!("{kind}_OUTPUT_DIRECTORY");
    let out = if let Some(value) = target
        .props
        .get(&format!("{property}_{}", config.to_ascii_uppercase()))
    {
        ctx.for_config(config).genex(value, Some(target), None)
    } else if let Some(value) = target.props.get(&property) {
        ctx.for_config(config).genex(value, Some(target), None)
    } else {
        let legacy = match target.kind {
            TargetKind::Executable => "EXECUTABLE_OUTPUT_PATH",
            _ => "LIBRARY_OUTPUT_PATH",
        };
        ctx.var_safe(target.makefile, legacy)
    };
    out.is_empty()
}

/// `cmGeneratorTarget::GetLocationForBuild`.
fn location_for_build(ctx: &GenCtx, target: &Target) -> String {
    if target.imported {
        return gt::imported_full_path(ctx, target, "", gt::ArtifactType::Runtime);
    }
    let mut location = gt::directory(ctx, target, "", gt::ArtifactType::Runtime);
    let cfgid = ctx.var_safe(target.makefile, "CMAKE_CFG_INTDIR");
    if !cfgid.is_empty() && cfgid != "." {
        location.push('/');
        location.push_str(&cfgid);
    }
    location.push('/');
    location.push_str(&gt::full_name(ctx, target, "", gt::ArtifactType::Runtime));
    location
}

/// The configuration-wide outcome of `AddDependAndLinkInformation`.
pub(super) struct LinkPlan {
    /// `GetLinkInformation` of each configuration.
    pub infos: Vec<Option<link::XcodeLinkInformation>>,
    /// `configItemMap`: the items each configuration links with flags.
    pub flags: BTreeMap<usize, Vec<ItemRef>>,
    /// `linkPhaseTargetVector` without the items that fall back to flags.
    pub phase: Vec<ItemRef>,
    /// `linkSearchPaths`.
    pub link_search_paths: Vec<String>,
    /// `frameworkSearchPaths`.
    pub framework_search_paths: Vec<String>,
}

impl LinkPlan {
    pub fn item(&self, (config, index): ItemRef) -> &link::information::LinkItem {
        &self.infos[config].as_ref().unwrap().info.items[index]
    }

    pub fn item_target<'i>(&self, ctx: &GenCtx<'i>, item: ItemRef) -> Option<&'i Target> {
        self.item(item)
            .target
            .as_deref()
            .and_then(|key| ctx.interp.ext.targets.get(key))
    }

    fn add_flags(&mut self, config: usize, item: ItemRef) {
        let items = self.flags.entry(config).or_default();
        if !items.contains(&item) {
            items.push(item);
        }
    }
}

/// The partition of `AddDependAndLinkInformation`, or the error for an
/// invalid `XCODE_LINK_BUILD_PHASE_MODE`.
pub(super) fn link_plan(ctx: &GenCtx, target: &Target) -> Result<LinkPlan, String> {
    let (use_link_phase, force_link_phase) = link_phase_mode(target)?;
    let infos: Vec<_> = ctx
        .configs
        .iter()
        .map(|config| {
            let ctx = ctx.for_config(config);
            let language = gt::linker_language(&ctx, target, config);
            link::xcode_link_information(&ctx, target, config, &language)
        })
        .collect();
    let mut plan = LinkPlan {
        infos,
        flags: BTreeMap::new(),
        phase: Vec::new(),
        link_search_paths: Vec::new(),
        framework_search_paths: Vec::new(),
    };
    let linkable_head = matches!(
        target.kind,
        TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary
    );
    // targetConfigMap, targetItemMap and targetProductNameMap.
    let mut config_map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut item_map: BTreeMap<String, Vec<ItemRef>> = BTreeMap::new();
    let mut product_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for config in 0..ctx.configs.len() {
        let Some(info) = &plan.infos[config] else {
            continue;
        };
        let count = info.info.items.len();
        for index in 0..count {
            let item_ref = (config, index);
            let item = plan.item(item_ref);
            let item_target = plan.item_target(ctx, item_ref);
            // OBJECT libraries are emulated as static libraries without an
            // artifact.
            if item_target.is_some_and(|t| t.kind == TargetKind::ObjectLibrary) {
                continue;
            }
            let eligible = use_link_phase
                && linkable_head
                && match item_target {
                    Some(lib) => {
                        (!lib.imported || force_link_phase)
                            && matches!(
                                lib.kind,
                                TargetKind::StaticLibrary
                                    | TargetKind::SharedLibrary
                                    | TargetKind::ModuleLibrary
                                    | TargetKind::UnknownLibrary
                            )
                    }
                    None => item.is_path && force_link_phase,
                };
            if eligible {
                let feature = item.feature_name();
                let mut can_use = !item.has_feature()
                    || matches!(
                        feature,
                        "__CMAKE_LINK_FRAMEWORK"
                            | "FRAMEWORK"
                            | "__CMAKE_LINK_XCFRAMEWORK"
                            | "XCFRAMEWORK"
                            | "WEAK_FRAMEWORK"
                            | "WEAK_LIBRARY"
                    );
                let mut lib_name = String::new();
                if can_use {
                    if let Some(lib) = item_target {
                        if lib.kind == TargetKind::UnknownLibrary {
                            can_use = force_link_phase;
                        } else {
                            // A custom output directory is not picked up by
                            // Xcode, so those go through linker flags.
                            for config in &ctx.configs {
                                can_use = can_use && uses_default_output_dir(ctx, lib, config);
                            }
                        }
                        lib_name = lib.name.clone();
                    } else {
                        lib_name = filename_name(&item.value).to_owned();
                        if !is_link_phase_library_extension(filename_extension(&lib_name)) {
                            can_use = false;
                        }
                    }
                }
                if can_use {
                    let configs = config_map.entry(lib_name.clone()).or_default();
                    if !configs.contains(&config) {
                        configs.push(config);
                    }
                    item_map.entry(lib_name.clone()).or_default().push(item_ref);
                    let product = filename_name(&item.value).to_owned();
                    let products = product_map.entry(lib_name).or_default();
                    if !products.contains(&product) {
                        products.push(product);
                    }
                    continue;
                }
            }
            plan.add_flags(config, item_ref);
        }
    }
    // Only libraries linked in all configurations with a single product go
    // through the "Link Binary With Libraries" build phase.
    let all_configs: Vec<usize> = (0..ctx.configs.len()).collect();
    let mut phase = Vec::new();
    for (lib_name, configs) in &config_map {
        let items = &item_map[lib_name];
        if *configs == all_configs && product_map[lib_name].len() == 1 {
            phase.push(items[0]);
        } else {
            for &item in items {
                plan.add_flags(item.0, item);
            }
        }
    }
    for item_ref in phase {
        let (value, is_path, framework_feature) = {
            let item = plan.item(item_ref);
            (
                item.value.clone(),
                item.is_path,
                item.feature_name().ends_with("FRAMEWORK"),
            )
        };
        let item_target = plan.item_target(ctx, item_ref);
        let mut link_dir = match item_target {
            Some(lib) => location_for_build(ctx, lib),
            None => value,
        };
        if framework_feature {
            if let Some(framework) = split_framework_path(&link_dir, FrameworkFormat::Extended)
                && !framework.directory.is_empty()
            {
                link_dir = framework.directory;
                if !plan.framework_search_paths.contains(&link_dir) {
                    plan.framework_search_paths.push(link_dir);
                }
            }
        } else {
            link_dir = filename_path(&link_dir);
            if !plan.link_search_paths.contains(&link_dir) {
                plan.link_search_paths.push(link_dir);
            }
        }
        // FindXCodeTarget finds only targets of the build system; other
        // items need a path to get a file reference.
        let has_xcode_target = item_target.is_some_and(|lib| !lib.imported);
        if !has_xcode_target && !is_path {
            let configs: Vec<usize> = plan.flags.keys().copied().collect();
            for config in configs {
                plan.add_flags(config, item_ref);
            }
            continue;
        }
        plan.phase.push(item_ref);
    }
    Ok(plan)
}

/// `CollapseFullPath` of full paths only: some arguments reported as paths
/// are not, and relative paths cannot be collapsed.
pub(super) fn clean_path(value: &str) -> String {
    if is_full_path(value) {
        collapse_full_path(value, "")
    } else {
        value.to_owned()
    }
}

/// A build setting value appended by `AppendBuildSettingAttribute`.
pub(super) struct Appended {
    pub key: &'static str,
    pub values: Vec<String>,
}

/// The per-configuration settings `AddDependAndLinkInformation` appends:
/// `.xcframework` include and framework search paths, then for linking
/// targets the library and framework search paths and the leftover link
/// items.
pub(super) fn config_settings(
    ctx: &GenCtx,
    target: &Target,
    plan: &LinkPlan,
    config: usize,
) -> Vec<Appended> {
    let mut result = Vec::new();
    let Some(info) = &plan.infos[config] else {
        return result;
    };
    let sysroot = ctx.var_safe(0, "CMAKE_OSX_SYSROOT");
    let system = ctx.var_safe(0, "CMAKE_SYSTEM_NAME");
    let flags: &[ItemRef] = plan.flags.get(&config).map_or(&[], Vec::as_slice);
    // Add .xcframework include paths.
    {
        let mut emitted: BTreeSet<String> = info.info.framework_paths_emitted.clone();
        let mut include_paths = Vec::new();
        let mut framework_paths = Vec::new();
        for &item_ref in flags {
            let item = plan.item(item_ref);
            if !item.is_path || !item.feature_name().ends_with("XCFRAMEWORK") {
                continue;
            }
            let clean = clean_path(&item.value);
            let library = match crate::apple::xcframework_library(&clean, &system, &sysroot) {
                Ok(library) => library,
                Err(message) => {
                    ctx.error(Vec::new(), message);
                    return result;
                }
            };
            if let Some(framework) = split_framework_path(&library.path, FrameworkFormat::Relaxed) {
                if !framework.directory.is_empty() && emitted.insert(framework.directory.clone()) {
                    framework_paths.push(escape_path(&framework.directory));
                }
            } else if let Some(headers) = library.headers {
                include_paths.push(escape_path(&headers));
            }
        }
        if !include_paths.is_empty() {
            result.push(Appended {
                key: "HEADER_SEARCH_PATHS",
                values: include_paths,
            });
        }
        if !framework_paths.is_empty() {
            result.push(Appended {
                key: "FRAMEWORK_SEARCH_PATHS",
                values: framework_paths,
            });
        }
    }
    // Skip link information for object libraries.
    if matches!(
        target.kind,
        TargetKind::ObjectLibrary | TargetKind::StaticLibrary
    ) {
        return result;
    }
    // The library search paths.
    {
        let mut paths = Vec::new();
        let old_policy = crate::policy::index_of("CMP0142").is_some_and(|index| {
            matches!(
                gt::target_policy(ctx, target, index),
                crate::policy::PolicyStatus::Old | crate::policy::PolicyStatus::Warn
            )
        });
        for dir in &info.directories {
            if !dir.is_empty() && dir != "/usr/lib" {
                if old_policy {
                    paths.push(escape_path(&format!(
                        "{dir}/$(CONFIGURATION)$(EFFECTIVE_PLATFORM_NAME)"
                    )));
                }
                paths.push(escape_path(dir));
            }
        }
        for dir in &plan.link_search_paths {
            paths.push(escape_path(dir));
        }
        let standard = ctx.var_safe(
            0,
            &format!("CMAKE_{}_STANDARD_LINK_DIRECTORIES", info.language),
        );
        for dir in crate::util::expand_list(&standard, false) {
            paths.push(escape_path(&dir));
        }
        if !paths.is_empty() {
            result.push(Appended {
                key: "LIBRARY_SEARCH_PATHS",
                values: paths,
            });
        }
    }
    // The framework search paths of "Link Binary With Libraries".
    if !plan.framework_search_paths.is_empty() {
        result.push(Appended {
            key: "FRAMEWORK_SEARCH_PATHS",
            values: plan
                .framework_search_paths
                .iter()
                .map(|dir| escape_path(dir))
                .collect(),
        });
    }
    // The left-over link libraries.
    let mut emitted: BTreeSet<String> = info.info.framework_paths_emitted.clone();
    let mut lib_paths = Vec::new();
    let mut framework_paths = Vec::new();
    for &item_ref in flags {
        let item = plan.item(item_ref);
        if item.is_path {
            let clean = clean_path(&item.value);
            let feature = item.feature_name();
            let is_xcframework = feature.ends_with("XCFRAMEWORK");
            let is_framework = !is_xcframework && feature.ends_with("FRAMEWORK");
            if is_framework {
                let Some(framework) = split_framework_path(&clean, FrameworkFormat::Extended)
                else {
                    continue;
                };
                if !framework.directory.is_empty() && emitted.insert(framework.directory.clone()) {
                    framework_paths.push(escape_path(&framework.directory));
                }
                if feature == "__CMAKE_LINK_FRAMEWORK" {
                    lib_paths.push(item.formatted(&escape_path(&clean)));
                } else {
                    lib_paths.push(item.formatted(&escape_path(&framework.link_name())));
                }
            } else if is_xcframework {
                let library = match crate::apple::xcframework_library(&clean, &system, &sysroot) {
                    Ok(library) => library,
                    Err(message) => {
                        ctx.error(Vec::new(), message);
                        return result;
                    }
                };
                if let Some(framework) =
                    split_framework_path(&library.path, FrameworkFormat::Relaxed)
                {
                    lib_paths.push(format!(
                        "-framework {}",
                        escape_path(&framework.link_name())
                    ));
                } else {
                    lib_paths.push(item.formatted(&escape_path(&library.path)));
                }
            } else {
                lib_paths.push(item.formatted(&escape_path(&clean)));
            }
        } else if plan
            .item_target(ctx, item_ref)
            .is_none_or(|lib| lib.kind != TargetKind::InterfaceLibrary)
        {
            lib_paths.push(item.value.clone());
        }
    }
    if !lib_paths.is_empty() {
        result.push(Appended {
            key: "OTHER_LDFLAGS",
            values: lib_paths,
        });
    }
    if !framework_paths.is_empty() {
        result.push(Appended {
            key: "FRAMEWORK_SEARCH_PATHS",
            values: framework_paths,
        });
    }
    result
}

/// The leftover items of `config` that get a file reference for embedding:
/// imported or non-target framework and `.xcframework` paths.
pub(super) fn embedding_paths(ctx: &GenCtx, plan: &LinkPlan, config: usize) -> Vec<String> {
    let mut paths = Vec::new();
    for &item_ref in plan.flags.get(&config).map_or(&[][..], Vec::as_slice) {
        let item = plan.item(item_ref);
        if !item.is_path {
            continue;
        }
        let clean = clean_path(&item.value);
        let feature = item.feature_name();
        let is_xcframework = feature.ends_with("XCFRAMEWORK");
        let is_framework = !is_xcframework && feature.ends_with("FRAMEWORK");
        // Upstream passes the whole path to IsLinkPhaseLibraryExtension.
        if plan
            .item_target(ctx, item_ref)
            .is_none_or(|lib| lib.imported)
            && (is_framework || is_xcframework || is_link_phase_library_extension(&clean))
        {
            paths.push(clean);
        }
    }
    paths
}
