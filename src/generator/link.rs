//! CMake's link implementation, link dependency ordering, and Ninja link line.

mod dependencies;
mod directories;
pub(crate) mod information;
pub(crate) mod target_graph;

pub(super) use directories::DirectoryContents;
pub(super) use information::{LinkInformation, link_information};

pub use target_graph::TargetDepend;
pub(crate) use target_graph::{compute_target_depends, in_build_system};

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use super::ctx::{
    GenCtx, GenexOutcome, LinkCacheSlot, StoredLinkImplementation, StoredLinkInterface,
    StoredLinkItem,
};
#[cfg(test)]
use super::target::SourceInfo;
use super::target::{self, ArtifactType};
use crate::messages::{Frame, MessageType};
use crate::policy::{PolicyStatus, index_of};
use crate::state::{Target, TargetKind};
use crate::util::{expand_list, is_on, is_on_opt};

const DEFAULT: &str = "DEFAULT";

/// Values for a Ninja link statement.
#[derive(Clone, Debug, Default)]
pub struct LinkLine {
    /// The formatted `LINK_LIBRARIES` value, including rpath flags.
    pub libraries: String,
    /// The formatted `LINK_PATH` value.
    pub link_path: String,
    /// The formatted framework search flags.
    pub framework_path: String,
    /// Files the link step depends on (implicit deps `|`).
    pub depends: Vec<String>,
    /// The LINK_DEPENDS of the target.
    pub link_depends: Vec<String>,
    /// Extra order-only dependencies, appended after target artifacts.
    pub shared_symlinks: Vec<String>,
    /// ELF rpath substitution for an installed target, before shell escaping.
    pub rpath_change: Option<(String, String)>,
    /// Build-tree and install-tree runtime directories for
    /// `install_name_tool -delete_rpath`/`-add_rpath` install rules on
    /// `CMAKE_PLATFORM_HAS_INSTALLNAME` platforms (`GetRPath` pairs).
    pub rpath_dirs: Option<(Vec<String>, Vec<String>)>,
    /// `GetSharedLibrariesLinked`: `ext.targets` keys of linked shared
    /// library targets, for install-name remaps.
    pub shared_libraries_linked: Vec<String>,
    /// Codemodel "libraries" fragments: each emitted string paired with the
    /// link item's backtrace (empty for generated fragments such as rpath).
    pub lib_fragments: Vec<(String, Vec<Frame>)>,
    /// Codemodel "libraryPath" fragments: the flag and the search directory
    /// it names, if that is a link directory.
    pub path_fragments: Vec<(String, Option<String>)>,
}

/// The link line of `target` with the base `cmLinkLineComputer`, as
/// `cmake::FindPackage` computes it for its dummy executable and the File
/// API for non-Ninja generators, from the target's memoized
/// `GetLinkInformation(config)`.
pub(crate) fn base_link_line(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) -> LinkLine {
    base_line(ctx, target, config, language, None)
}

/// The link line that the File API reports: the generator's
/// `CreateLinkLineComputer`.
pub(crate) fn codemodel_link_line(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) -> LinkLine {
    let generator = ctx.interp.get_def("CMAKE_GENERATOR").unwrap_or_default();
    if generator.starts_with("Ninja") {
        return link_line(ctx, target, config, language);
    }
    let shell = if generator.starts_with("Visual Studio ") {
        Some(crate::outconv::FLAG_VSIDE)
    } else {
        super::makefile::windows_shell_flags()
    };
    base_line(ctx, target, config, language, shell)
}

fn base_line(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
    windows_shell: Option<u32>,
) -> LinkLine {
    let query = Query {
        base_computer: true,
        local_binary: Some(target.makefile),
        windows_shell,
        ..Query::new(ctx, config, language)
    };
    link_information(ctx, target, config, language)
        .map(|info| information::line(&query, target, &info))
        .unwrap_or_default()
}

/// `cmGeneratorTarget::GetLinkInformation(config)` for its side effects:
/// `cmLocalGenerator::GetTargetFlags` computes it first for every target
/// kind, static libraries included.
pub(crate) fn compute_link_information(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) {
    link_information(ctx, target, config, language);
}

/// The link line written to a Unix Makefiles `link.txt` shell script.
pub(crate) fn makefile_link_line(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
    for_response: bool,
    use_watcom_quote: bool,
) -> LinkLine {
    let query = Query {
        base_computer: true,
        local_binary: Some(target.makefile),
        link_script_shell: true,
        windows_shell: super::makefile::windows_shell_flags(),
        for_response,
        use_watcom_quote,
        ..Query::new(ctx, config, language)
    };
    link_information(ctx, target, config, language)
        .map(|info| information::line(&query, target, &info))
        .unwrap_or_default()
}

pub(crate) fn link_depends(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) -> Vec<String> {
    let query = Query::new(ctx, config, language);
    information::link_depends(&query, target)
}

/// The `cmComputeLinkInformation` of `target` as the Xcode generator's
/// `AddDependAndLinkInformation` and `CreateBuildSettings` read it.
pub(in crate::generator) struct XcodeLinkInformation {
    pub info: Rc<information::LinkInformation>,
    /// `GetDirectories`.
    pub directories: Vec<String>,
    /// `GetRPath(runtimeDirs, false)`.
    pub rpath: Vec<String>,
    /// `GetLinkLanguage`.
    pub language: String,
}

pub(in crate::generator) fn xcode_link_information(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) -> Option<XcodeLinkInformation> {
    let query = Query::new(ctx, config, language);
    let info = link_information(ctx, target, config, language)?;
    let reporter = directories::Reporter {
        query: &query,
        target,
    };
    let directories = info.linker_search_path.ordered(&reporter).to_vec();
    let rpath = info.rpath(&reporter, false);
    Some(XcodeLinkInformation {
        info,
        directories,
        rpath,
        language: language.to_owned(),
    })
}

pub fn link_line(ctx: &GenCtx, target: &Target, config: &str, language: &str) -> LinkLine {
    let query = Query::new(ctx, config, language);
    link_information(ctx, target, config, language)
        .map(|info| information::line(&query, target, &info))
        .unwrap_or_default()
}

/// `requireDeviceLinking` from `cmLinkLineDeviceComputer.cxx`.
pub(super) fn requires_device_linking(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) -> bool {
    if target.kind == TargetKind::ObjectLibrary
        || !is_on(&ctx.var_safe(target.makefile, "CMAKE_CUDA_COMPILER_HAS_DEVICE_LINK_PHASE"))
    {
        return false;
    }
    if let Some(resolve) = target.props.get("CUDA_RESOLVE_DEVICE_SYMBOLS") {
        return is_on(resolve);
    }
    if !target::closure_languages(ctx, target, config)
        .iter()
        .any(|language| language == "CUDA")
    {
        return false;
    }
    if target
        .props
        .get("CUDA_SEPARABLE_COMPILATION")
        .is_some_and(is_on)
    {
        return matches!(
            target.kind,
            TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary
        );
    }
    link_information(ctx, target, config, language).is_some_and(|info| {
        info.items.iter().any(|item| {
            item.target
                .as_deref()
                .and_then(|key| ctx.interp.ext.targets.get(key))
                .is_some_and(|dependency| {
                    dependency.kind == TargetKind::StaticLibrary
                        && !dependency
                            .props
                            .get("CUDA_RESOLVE_DEVICE_SYMBOLS")
                            .is_some_and(is_on)
                        && dependency
                            .props
                            .get("CUDA_SEPARABLE_COMPILATION")
                            .is_some_and(is_on)
                })
        })
    })
}

/// The device-link line with Unix Makefiles link-script path conversion.
pub(crate) fn makefile_device_link_line(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) -> LinkLine {
    let query = Query {
        base_computer: true,
        local_binary: Some(target.makefile),
        link_script_shell: true,
        windows_shell: super::makefile::windows_shell_flags(),
        ..Query::new(ctx, config, language)
    };
    link_information(ctx, target, config, language)
        .map(|info| information::device_line(&query, target, &info))
        .unwrap_or_default()
}

/// The device-link line (`cmLinkLineDeviceComputer`) for `target`.
pub(super) fn device_link_line(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    language: &str,
) -> LinkLine {
    let query = Query::new(ctx, config, language);
    link_information(ctx, target, config, language)
        .map(|info| information::device_line(&query, target, &info))
        .unwrap_or_default()
}

/// The targets among the link items of `target`, and the providers of the
/// object files among them, whose modules are forwarded.
pub(super) fn module_link_targets<'i>(
    ctx: &GenCtx<'i>,
    target: &Target,
    language: &str,
) -> Vec<(&'i Target, bool)> {
    let Some(info) = link_information(ctx, target, &ctx.config, language) else {
        return Vec::new();
    };
    info.items
        .iter()
        .filter_map(|item| match &item.target {
            Some(key) => ctx.interp.ext.targets.get(key).map(|dep| (dep, false)),
            None => target::target_object_library(ctx, target.makefile, &item.value)
                .and_then(|name| ctx.target(&name))
                .map(|dep| (dep, true)),
        })
        .collect()
}

/// `AddLangSpecificImplicitIncludeDirectories(target, "ISPC", config,
/// "ISPC_HEADER_DIRECTORY", OBJECT, ...)`: for each directly linked
/// (UseTo::Compile) in-build-system target that compiles ISPC, its header
/// directory, then those of its link interface's ISPC targets. Returns
/// (link item text, directories) per library.
pub(crate) fn ispc_dependency_include_dirs(
    ctx: &GenCtx,
    head: &Target,
    config: &str,
) -> Vec<(String, Vec<String>)> {
    let query = Query {
        compile_usage: true,
        ..Query::new(ctx, config, "")
    };
    let compiles_ispc = |target: &Target| {
        let configs = if ctx.multi_config {
            ctx.configs.clone()
        } else {
            vec![ctx.config.clone()]
        };
        configs.iter().any(|config| {
            target::sources(&ctx.for_config(config), target, config)
                .iter()
                .any(|source| source.language == "ISPC")
        })
    };
    let mut result = Vec::new();
    let libraries = implementation(&query, head);
    // The ISPC_HEADER_DIRECTORY DAG checker: its constructor's
    // IsTransitiveProperty builds the head's custom transitive build
    // property map (both link implementation closures) for `config`.
    ctx.genex_with_dag("", head, head, "ISPC_HEADER_DIRECTORY", None);
    for item in libraries {
        let Some(dependency) = item.target else {
            continue;
        };
        if !target_graph::in_build_system(dependency) || !compiles_ispc(dependency) {
            continue;
        }
        let mut dirs = vec![match dependency.props.get("ISPC_HEADER_DIRECTORY") {
            Some(dir) => dir.to_owned(),
            None => target::object_directory(ctx, dependency, config),
        }];
        for lib in interface(&query, dependency, head).libraries {
            if let Some(inner) = lib.target
                && compiles_ispc(inner)
            {
                let value = inner.props.get("ISPC_HEADER_DIRECTORY").unwrap_or_default();
                dirs.push(if value.is_empty() {
                    target::support_directory(ctx, inner)
                } else {
                    value.to_owned()
                });
            }
        }
        result.push((item.text.to_string(), dirs));
    }
    result
}

/// The Swift module directories that
/// `AddLangSpecificImplicitIncludeDirectories` adds to a Swift consumer:
/// each directly linked target using Swift contributes its evaluated module
/// directory, followed by the raw `Swift_MODULE_DIRECTORY`/binary-directory
/// fallbacks of Swift targets in its compile interface.
pub(crate) fn swift_dependency_module_dirs(
    ctx: &GenCtx,
    head: &Target,
    config: &str,
) -> Vec<(String, Vec<String>, Vec<crate::messages::Frame>)> {
    let query = Query {
        compile_usage: true,
        ..Query::new(ctx, config, "")
    };
    let compiles_swift = |target: &Target| {
        let configs = if ctx.multi_config {
            ctx.configs.clone()
        } else {
            vec![ctx.config.clone()]
        };
        configs.iter().any(|config| {
            target::sources(&ctx.for_config(config), target, config)
                .iter()
                .any(|source| source.language == "Swift")
        })
    };
    let mut result = Vec::new();
    for item in implementation(&query, head) {
        let Some(dependency) = item.target else {
            continue;
        };
        if !target_graph::in_build_system(dependency) || !compiles_swift(dependency) {
            continue;
        }
        let mut dirs = vec![target::swift_module_directory(ctx, dependency, config)];
        for lib in interface(&query, dependency, head).libraries {
            if let Some(inner) = lib.target
                && compiles_swift(inner)
            {
                // AddLangSpecificInterfaceIncludeDirectories uses the raw
                // property here, not GetSwiftModuleDirectory's evaluated and
                // configuration-suffixed form (cmGeneratorTarget_IncludeDirectories.cxx:79).
                let value = inner
                    .props
                    .get("Swift_MODULE_DIRECTORY")
                    .unwrap_or_default();
                dirs.push(if value.is_empty() {
                    ctx.interp.makefiles[inner.makefile].binary_dir.clone()
                } else {
                    value.to_owned()
                });
            }
        }
        result.push((item.text.to_string(), dirs, item.backtrace.to_vec()));
    }
    result
}

/// The targets of `GetLinkImplementationLibraries(config, UseTo::Link)`.
pub(super) fn implementation_library_targets<'i>(
    ctx: &GenCtx<'i>,
    target: &Target,
    config: &str,
) -> Vec<&'i Target> {
    if !target::can_compile_sources(target) {
        return Vec::new();
    }
    implementation(&Query::new(ctx, config, ""), target)
        .into_iter()
        .filter_map(|item| item.target)
        .collect()
}

/// `GetLinkImplementationLibraries(config)` entries for compile-side
/// consumers (framework include directories, -F flags): each item's raw
/// text and resolved target, so non-target items remain visible.
pub(super) fn implementation_items<'i>(
    ctx: &GenCtx<'i>,
    target: &'i Target,
    config: &str,
    language: &str,
) -> Vec<(String, Option<&'i Target>)> {
    implementation(&Query::new(ctx, config, language), target)
        .into_iter()
        .map(|item| (item.text.to_string(), item.target))
        .collect()
}

/// The targets of `ComputeLinkImplementationLibraries(config, UseTo::Link)`,
/// for any kind of head target.
pub(super) fn implementation_targets<'i>(
    ctx: &GenCtx<'i>,
    target: &Target,
    config: &str,
    language: &str,
) -> Vec<&'i Target> {
    // DiscoverSyntheticTargets uses a local cmOptionalLinkImplementation:
    // the top-level implementation is deliberately not memoized. Interface
    // computations followed inside it still use the persistent target caches.
    compute_implementation(&Query::new(ctx, config, language), target)
        .items
        .into_iter()
        .filter_map(|item| item.target)
        .collect()
}

/// Direct target-level dependencies after linearizing static-library cycles.
/// `cmGeneratorTarget::GetLinkInterfaceLibraries(config, target,
/// UseTo::Link)`: each item's string and resolved target. Upstream caches
/// this computation, so its diagnostics have already been issued.
pub(crate) fn interface_link_items<'i>(
    ctx: &GenCtx<'i>,
    target: &Target,
    config: &str,
) -> Vec<(String, Option<&'i Target>)> {
    let reported = ctx.errors.borrow().len();
    let query = Query::new(ctx, config, "");
    let items = interface(&query, target, target)
        .libraries
        .into_iter()
        .map(|item| (item.text.to_string(), item.target))
        .collect();
    ctx.errors.borrow_mut().truncate(reported);
    items
}

/// `cmGlobalGenerator::GetTargetDirectDepends`.
pub fn target_depends(ctx: &GenCtx, target: &Target) -> std::rc::Rc<Vec<TargetDepend>> {
    target_graph::direct_depends(ctx, target)
}

fn visit_target_order(
    ctx: &GenCtx,
    key: &str,
    wanted: &HashSet<String>,
    visiting: &mut HashSet<String>,
    emitted: &mut HashSet<String>,
    ordered: &mut Vec<String>,
) {
    if emitted.contains(key) || !visiting.insert(key.to_owned()) {
        return;
    }
    if let Some(target) = ctx.interp.ext.targets.get(key) {
        for depend in target_depends(ctx, target).iter() {
            visit_target_order(ctx, &depend.key, wanted, visiting, emitted, ordered);
        }
    }
    visiting.remove(key);
    emitted.insert(key.to_owned());
    if wanted.contains(key) {
        ordered.push(key.to_owned());
    }
}

/// `cmGlobalGenerator::GetLocalGeneratorTargetsInOrder`: target creation
/// order, rearranged so direct dependencies are generated first.
pub(super) fn dependency_ordered_keys(ctx: &GenCtx, keys: &[String]) -> Vec<String> {
    let wanted: HashSet<String> = keys.iter().cloned().collect();
    let mut visiting = HashSet::new();
    let mut emitted = HashSet::new();
    let mut ordered = Vec::new();
    for key in keys {
        visit_target_order(ctx, key, &wanted, &mut visiting, &mut emitted, &mut ordered);
    }
    ordered
}

/// `cmGlobalGenerator::CheckTargetLinkLibraries` +
/// `cmGeneratorTarget::CheckLinkLibraries` (cmGeneratorTarget_Link.cxx):
/// verify the link structures memoized during generation.  Targets with
/// LINK_LIBRARIES_ONLY_TARGETS first force `GetLinkInterfaceLibraries(config,
/// this, UseTo::Link)` for every generator configuration; then every
/// memoized UseTo::Link implementation (`LinkImplMap`) and every completed
/// UseTo::Link interface entry (`LinkInterfaceMap`) is verified.  The first
/// failing item ends the target's checks.  Unmemoized evaluations (the
/// `DiscoverSyntheticTargets` top-level implementation) are never verified.
pub(crate) fn check_link_libraries(ctx: &GenCtx<'_>) {
    let keys = ctx.interp.ext.target_order.clone();
    for key in keys {
        let Some(target) = ctx.interp.ext.targets.get(&key) else {
            continue;
        };
        if target.kind == TargetKind::GlobalTarget {
            continue;
        }
        if on(target, "LINK_LIBRARIES_ONLY_TARGETS") {
            // The configurations of the target's own directory.
            let local = ctx.for_directory(target.makefile);
            for config in &local.configs {
                let query = Query::new(&local, config, "");
                interface(&query, target, target);
            }
        }
        let target_key = ctx.target_key_rc(target);
        let (implementations, interfaces) = {
            let caches = ctx.link_caches.borrow();
            let mut implementations: Vec<(String, StoredLinkImplementation)> = caches
                .implementations
                .iter()
                .filter(|((owner, _, compile_usage), _)| owner == &target_key && !compile_usage)
                .filter_map(|((_, config, _), slot)| match slot {
                    LinkCacheSlot::Done(stored) if stored.check_link_libraries => {
                        Some((config.to_string(), stored.clone()))
                    }
                    _ => None,
                })
                .collect();
            implementations.sort_by(|a, b| a.0.cmp(&b.0));
            let mut interfaces: Vec<(String, Vec<StoredLinkInterface>)> = caches
                .interfaces
                .iter()
                .filter(|((owner, _, compile_usage), _)| owner == &target_key && !compile_usage)
                .map(|((_, config, _), heads)| {
                    let entries = heads
                        .values()
                        .filter_map(|slot| match slot {
                            LinkCacheSlot::Done(stored) if stored.check_link_libraries => {
                                Some(stored.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    (config.to_string(), entries)
                })
                .collect();
            interfaces.sort_by(|a, b| a.0.cmp(&b.0));
            (implementations, interfaces)
        };
        let config_of = |upper: &str| {
            ctx.configs
                .iter()
                .find(|config| config.eq_ignore_ascii_case(upper))
                .cloned()
                .unwrap_or_else(|| upper.to_owned())
        };
        let mut ok = true;
        for (config, stored) in &implementations {
            let config = config_of(config);
            let query = Query::new(ctx, &config, "");
            if !validate_items(
                &query,
                target,
                &materialize_items(ctx, &stored.libraries),
                false,
            ) {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        'interfaces: for (config, entries) in &interfaces {
            let config = config_of(config);
            let query = Query::new(ctx, &config, "");
            for stored in entries {
                if !validate_items(
                    &query,
                    target,
                    &materialize_items(ctx, &stored.libraries),
                    true,
                ) {
                    break 'interfaces;
                }
            }
        }
    }
}

/// A `cmLinkItem` for dependency-graph consumers: a target or a string.
pub struct GraphLinkItem<'i> {
    pub name: String,
    pub target: Option<&'i Target>,
}

/// `GetLinkImplementationLibraries(config, UseTo::Link)` and
/// `GetLinkInterfaceLibraries(config, target, UseTo::Compile)` as used by
/// cmLinkItemGraphVisitor; `None` where CMake has no such list.
#[allow(clippy::type_complexity)]
pub fn graph_link_libraries<'i>(
    ctx: &GenCtx<'i>,
    target: &Target,
    config: &str,
) -> (
    Option<Vec<GraphLinkItem<'i>>>,
    Option<Vec<GraphLinkItem<'i>>>,
) {
    let query = Query::new(ctx, config, "");
    let compile_query = Query {
        compile_usage: true,
        ..Query::new(ctx, config, "")
    };
    let convert = |items: Vec<Item<'i>>| -> Vec<GraphLinkItem<'i>> {
        items
            .into_iter()
            .map(|item| GraphLinkItem {
                name: item.text.to_string(),
                target: item.target,
            })
            .collect()
    };
    // cmTarget::CanCompileSources
    let can_compile = !target.imported
        && matches!(
            target.kind,
            TargetKind::Executable
                | TargetKind::StaticLibrary
                | TargetKind::SharedLibrary
                | TargetKind::ModuleLibrary
                | TargetKind::ObjectLibrary
        );
    let implementation = can_compile.then(|| convert(implementation(&query, target)));
    let has_interface =
        target.imported || target.kind != TargetKind::Executable || on(target, "ENABLE_EXPORTS");
    let interface =
        has_interface.then(|| convert(interface(&compile_query, target, target).libraries));
    (implementation, interface)
}

trait GeneratorQueries {
    fn eval(
        &self,
        ctx: &GenCtx,
        text: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        language: Option<&str>,
    ) -> String {
        ctx.genex_with_dag(text, owner, head, property, language)
    }

    /// `eval` with the compiled expression's sensitivity metadata.  Test
    /// generators that override `eval` keep the metadata-free default.
    #[allow(clippy::too_many_arguments)]
    fn eval_outcome(
        &self,
        ctx: &GenCtx,
        text: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        language: Option<&str>,
        compile_usage: bool,
        backtrace: &[crate::messages::Frame],
    ) -> GenexOutcome {
        let _ = compile_usage;
        let _ = backtrace;
        GenexOutcome {
            value: self.eval(ctx, text, owner, head, property, language),
            ..GenexOutcome::default()
        }
    }

    fn artifact(
        &self,
        ctx: &GenCtx,
        target: &Target,
        config: &str,
        artifact: ArtifactType,
        real: bool,
    ) -> String {
        target::full_path(&ctx.for_config(config), target, config, artifact, real)
    }

    fn has_import_library(&self, ctx: &GenCtx, target: &Target, config: &str) -> bool {
        target::has_import_library(ctx, target, config)
    }

    /// `cmGeneratorTarget::GetLinkClosure(config)->Languages`.
    fn closure_languages(&self, ctx: &GenCtx, target: &Target, config: &str) -> Vec<String> {
        target::closure_languages(ctx, target, config)
    }

    /// The files that the targets' rules create, by directory.
    fn directory_contents(&self, query: &Query<'_, '_>) -> Rc<RefCell<DirectoryContents>> {
        query
            .ctx
            .directory_contents
            .borrow_mut()
            .get_or_insert_with(|| Rc::new(RefCell::new(manifest(query.ctx))))
            .clone()
    }

    fn soname(&self, ctx: &GenCtx, target: &Target, config: &str) -> Option<String> {
        Some(target::soname(ctx, target, config, ArtifactType::Runtime))
            .filter(|name| !name.is_empty())
    }

    #[cfg(test)]
    fn sources(&self, ctx: &GenCtx, target: &Target, config: &str) -> Vec<SourceInfo> {
        target::sources(ctx, target, config).as_ref().clone()
    }

    #[cfg(test)]
    fn object_dir(&self, ctx: &GenCtx, target: &Target, config: &str) -> String {
        target::object_directory(ctx, target, config)
    }

    fn language(&self, ctx: &GenCtx, target: &Target, _config: &str) -> String {
        // CollectTargetDepends calls GetLinkImplementation, which evaluates
        // the link libraries with the LinkerLanguage member as it stands.
        target::linker_language_member(ctx, target)
    }
}

struct Generator;
impl GeneratorQueries for Generator {
    fn eval_outcome(
        &self,
        ctx: &GenCtx,
        text: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        language: Option<&str>,
        compile_usage: bool,
        backtrace: &[crate::messages::Frame],
    ) -> GenexOutcome {
        ctx.genex_with_dag_bt_outcome(
            text,
            owner,
            head,
            property,
            property,
            (language, compile_usage),
            backtrace,
        )
    }
}

/// `cmLocalGenerator::ComputeTargetManifest` of every local generator, in
/// `cmGlobalGenerator::Compute` after `TraceDependencies`: each directory's
/// targets in each of that directory's configurations.  Computing the
/// target names computes executables' linker languages.
pub(super) fn compute_manifest(ctx: &GenCtx) {
    let contents = manifest(ctx);
    *ctx.directory_contents.borrow_mut() = Some(Rc::new(RefCell::new(contents)));
}

fn manifest(ctx: &GenCtx) -> DirectoryContents {
    let mut contents = DirectoryContents::default();
    for dir in 0..ctx.interp.makefiles.len() {
        let directory = ctx.for_directory(dir).into_owned();
        for target in ctx.directory_targets(dir).iter() {
            if target.imported
                || !matches!(
                    target.kind,
                    TargetKind::Executable
                        | TargetKind::StaticLibrary
                        | TargetKind::SharedLibrary
                        | TargetKind::ModuleLibrary
                )
            {
                continue;
            }
            for config in &directory.configs {
                let ctx = directory.for_config(config);
                let names = target::names(&ctx, target, config);
                let dir = target::directory(&ctx, target, config, ArtifactType::Runtime);
                for name in [names.output, names.shared_object, names.real, names.pdb] {
                    contents.add(&dir, name);
                }
                let imports = [names.import_output, names.import_library, names.import_real];
                if imports.iter().any(|name| !name.is_empty()) {
                    let dir = target::directory(&ctx, target, config, ArtifactType::Import);
                    for name in imports {
                        contents.add(&dir, name);
                    }
                }
            }
        }
    }
    contents
}

pub(crate) struct Query<'a, 'i> {
    ctx: &'a GenCtx<'i>,
    config: &'a str,
    language: &'a str,
    generator: &'a dyn GeneratorQueries,
    /// Evaluate for `UseTo::Compile` (usage requirements only).
    compile_usage: bool,
    /// The base `cmLinkLineComputer` (of `cmake --find-package`) in place
    /// of the Ninja one: the shell is not Ninja's.
    base_computer: bool,
    /// Makefile-local output conversion base for the base link-line
    /// computer (`cmLocalUnixMakefileGenerator3`'s current binary dir).
    local_binary: Option<usize>,
    /// `cmOutputConverter::LinkScriptShell`: Unix Makefiles link scripts are
    /// shell scripts, so their arguments do not use Makefile `$` escaping.
    link_script_shell: bool,
    /// `cmState::UseWindowsShell` for a line that is not Ninja's: the flags
    /// of `cmOutputConverter::EscapeForShell`.
    windows_shell: Option<u32>,
    /// `cmLinkLineComputer::ForResponse`.
    for_response: bool,
    /// `cmLinkLineComputer::UseWatcomQuote`.
    use_watcom_quote: bool,
    /// Xcode parses quotes and expands its build settings in path arguments.
    xcode_build_settings: bool,
}

impl<'a, 'i> Query<'a, 'i> {
    pub(crate) fn new(ctx: &'a GenCtx<'i>, config: &'a str, language: &'a str) -> Self {
        Self::with_usage(ctx, config, language, false)
    }

    /// `new` for a `UseTo::Compile` or `UseTo::Link` computation.
    pub(crate) fn with_usage(
        ctx: &'a GenCtx<'i>,
        config: &'a str,
        language: &'a str,
        compile_usage: bool,
    ) -> Self {
        Self {
            ctx,
            config,
            language,
            generator: &Generator,
            compile_usage,
            base_computer: false,
            local_binary: None,
            link_script_shell: false,
            windows_shell: None,
            for_response: false,
            use_watcom_quote: false,
            xcode_build_settings: false,
        }
    }

    /// `cmLinkLineComputer::ConvertToLinkReference`.
    fn link_reference(&self, path: &str) -> String {
        if self.base_computer {
            if let Some(dir) = self.local_binary {
                let local = self.ctx.interp.makefiles[dir].binary_dir.clone();
                super::custom::maybe_relative_to(self.ctx, dir, &local, path)
            } else {
                path.to_owned()
            }
        } else {
            self.ninja_path(path)
        }
    }

    /// `cmLinkLineComputer::ConvertToOutputFormat` (SHELL).
    fn shell(&self, value: &str) -> String {
        if self.xcode_build_settings {
            return super::xcode::escape_path(value);
        }
        let converted;
        let value = if self.windows_shell.is_some() && !self.for_response {
            converted = value.replace('/', "\\");
            &converted
        } else {
            value
        };
        let flags = if self.base_computer {
            0
        } else {
            super::flags::unescape_configuration()
        };
        self.escape(value, flags)
    }

    /// `cmLinkLineComputer::ConvertToOutputForExisting` for a directory.
    fn shell_directory(&self, dir: &str) -> String {
        if self.windows_shell.is_some() {
            if dir.contains([' ', '#']) && crate::platform::file_exists(dir) {
                return self.shell(&crate::platform::short_path(dir));
            }
            return self.shell(dir);
        }
        if !cfg!(windows) || self.base_computer || self.xcode_build_settings {
            return self.shell(dir);
        }
        let dir = if self.for_response {
            dir.to_owned()
        } else {
            dir.replace('/', "\\")
        };
        if dir.contains([' ', '#']) && crate::platform::file_exists(&dir) {
            return self.shell(&crate::platform::short_path(&dir));
        }
        self.shell(&dir)
    }

    /// `cmOutputConverter::EscapeForShell(value, true)`.
    fn escape(&self, value: &str, flags: u32) -> String {
        use crate::outconv::{
            FLAG_ALLOW_MAKE_VARIABLES, FLAG_IS_RESPONSE, FLAG_IS_UNIX, FLAG_MAKE, FLAG_NINJA,
            FLAG_WATCOM_QUOTE, NINJA_UNIX,
        };
        let flags = flags
            | if self.for_response {
                FLAG_IS_RESPONSE
            } else {
                0
            }
            | if self.use_watcom_quote {
                FLAG_WATCOM_QUOTE
            } else {
                0
            }
            | if let Some(flags) = self.windows_shell {
                flags
            } else if self.base_computer {
                if self.link_script_shell {
                    FLAG_IS_UNIX
                } else {
                    FLAG_MAKE | FLAG_IS_UNIX
                }
            } else if cfg!(windows) {
                // cmGlobalNinjaGenerator sets UseWindowsShell on Windows, so
                // Shell_GetArgument does not use the Unix quoting rules.
                FLAG_MAKE | FLAG_NINJA
            } else {
                NINJA_UNIX
            };
        crate::outconv::escape_for_shell(value, flags | FLAG_ALLOW_MAKE_VARIABLES)
    }

    fn var(&self, target: &Target, name: &str) -> String {
        self.ctx.var_safe(target.makefile, name)
    }

    fn property(&self, owner: &Target, head: &Target, property: &str) -> String {
        let raw = owner.props.get(property).unwrap_or_default();
        self.eval(raw, owner, head, property)
    }

    fn eval(&self, raw: &str, owner: &Target, head: &Target, property: &str) -> String {
        self.eval_entry(raw, owner, head, property, &[])
    }

    fn eval_entry(
        &self,
        raw: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        backtrace: &[crate::messages::Frame],
    ) -> String {
        self.eval_entry_outcome(raw, owner, head, property, backtrace)
            .value
    }

    /// `eval_entry` with `cmCompiledGeneratorExpression`'s sensitivity flags.
    fn eval_entry_outcome(
        &self,
        raw: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        backtrace: &[crate::messages::Frame],
    ) -> GenexOutcome {
        // ExpandLinkItems evaluates every entry with the interpreter, even a
        // plain item name: DAG-checker construction itself can perform the
        // target's custom-transitive link-closure lookups.
        let language = (!self.language.is_empty()).then_some(self.language);
        self.generator.eval_outcome(
            self.ctx,
            raw,
            owner,
            head,
            property,
            language,
            self.compile_usage,
            backtrace,
        )
    }

    fn resolve(&self, directory: usize, name: &str) -> Option<&'i Target> {
        // Local imported names can have more than one internal storage key.
        let targets = &self.ctx.interp.ext.targets;
        // INTEGRATION: Resolve directory-scoped aliases through the target
        // model's directory-aware target lookup when integrated.
        let mut scope = Some(directory);
        let mut resolved = self.ctx.target(name);
        while let Some(index) = scope {
            if let Some(local) = targets.get(&format!("[{index}]{name}"))
                // Generator-provided duplicates (one per Xcode project) are
                // found only in their own directory
                // (FindLocalNonAliasGeneratorTarget).
                && (!local.generator_provided || index == directory)
            {
                return Some(local);
            }
            if let Some(local) = resolved
                .filter(|target| target.imported && target.makefile == index)
                .or_else(|| {
                    // Directory-scoped imported targets are registered under
                    // scoped keys (indexed by name).
                    self.ctx
                        .interp
                        .ext
                        .scoped_keys_by_name
                        .get(name)?
                        .iter()
                        .filter_map(|key| targets.get(key))
                        .find(|target| {
                            target.imported && !target.imported_global && target.makefile == index
                        })
                })
            {
                return Some(local);
            }
            scope = self
                .ctx
                .interp
                .makefiles
                .get(index)
                .and_then(|mf| mf.parent);
        }
        if let Some(alias) = resolved.and_then(|target| target.alias_of.as_deref()) {
            resolved = self.ctx.target(alias);
        }
        // cmGlobalGenerator::FindGeneratorTarget: the search index keeps the
        // generator target registered last under a name, unless the plain
        // entry is the directory's own.
        if resolved.is_some_and(|target| target.generator_provided && target.makefile != directory)
            && let Some(last) = self
                .ctx
                .interp
                .ext
                .scoped_keys_by_name
                .get(name)
                .and_then(|keys| keys.last())
                .and_then(|key| targets.get(key))
                .filter(|target| target.generator_provided)
        {
            resolved = Some(last);
        }
        resolved.filter(|target| !target.imported || target.imported_global)
    }

    fn error(&self, message: impl Into<String>) {
        self.error_at(Vec::new(), message);
    }

    /// `AUTHOR_WARNING` diagnostic carrying a list-file backtrace
    /// (cmComputeLinkDepends `IssueMessage(AUTHOR_WARNING, ...)` sites).
    fn warn(&self, backtrace: Vec<crate::messages::Frame>, message: impl Into<String>) {
        self.ctx.message(
            crate::messages::MessageType::AuthorWarning,
            backtrace,
            message,
        );
    }

    /// The diagnostic deduplication of `error` with an explicit
    /// `cmListFileBacktrace` (target-creation or property-entry origin).
    /// A fatal error at `backtrace`, once per message, location and
    /// configuration (the C++ computes each target's link information once
    /// per configuration).
    fn error_at(&self, backtrace: Vec<Frame>, message: impl Into<String>) {
        let message = message.into();
        let key = format!("{}\0{message}\0{backtrace:?}", self.config);
        if self.ctx.link_diagnostics.borrow_mut().insert(key) {
            self.ctx.error(backtrace, message);
        }
    }

    /// `cmSystemTools::Error` (once per message and configuration, as the
    /// C++ computes each target's link information once per configuration).
    fn system_error(&self, message: impl Into<String>) {
        let message = message.into();
        let key = format!("{}\0{message}", self.config);
        if self.ctx.link_diagnostics.borrow_mut().insert(key) {
            self.ctx.system_error(message);
        }
    }

    fn policy(&self, target: &Target, id: &str) -> PolicyStatus {
        let Some(index) = index_of(id) else {
            return PolicyStatus::Warn;
        };
        target::target_policy(self.ctx, target, index)
    }

    fn top_binary(&self) -> &str {
        &self.ctx.interp.makefiles[0].binary_dir
    }

    fn ninja_path(&self, path: &str) -> String {
        ninja_path(self.ctx, path)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Item<'a> {
    pub(crate) text: Rc<str>,
    pub(crate) target: Option<&'a Target>,
    pub(crate) feature: Rc<str>,
    /// `cmLinkItem::ObjectSource`: an explicitly linked object file.
    pub(crate) object: bool,
    /// `cmLinkItem::Backtrace` (the LINK_LIBRARIES-style entry's backtrace);
    /// consumed by the file API codemodel.
    pub(crate) backtrace: Rc<[crate::messages::Frame]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Identity {
    Target(usize),
    Text(Rc<str>),
}

impl<'a> Item<'a> {
    fn new(text: impl Into<String>, target: Option<&'a Target>, feature: &str) -> Self {
        let text = target.map_or_else(
            || Rc::from(text.into()),
            |target| Rc::from(target.name.as_str()),
        );
        Self {
            text,
            target,
            feature: Rc::from(feature),
            object: false,
            backtrace: Rc::from(Vec::new()),
        }
    }

    fn identity(&self) -> Identity {
        self.target.map_or_else(
            || Identity::Text(self.text.clone()),
            |target| Identity::Target(std::ptr::from_ref(target) as usize),
        )
    }

    fn group(&self) -> Option<&str> {
        self.text
            .strip_prefix("<LINK_GROUP:")?
            .strip_suffix('>')?
            .split(':')
            .next()
    }
}

#[derive(Default)]
pub(crate) struct Interface<'a> {
    pub(crate) libraries: Vec<Item<'a>>,
    pub(crate) include: Vec<Item<'a>>,
    pub(crate) exclude: Vec<Item<'a>>,
    /// `cmLinkInterface::SharedDeps`: an imported target's
    /// `IMPORTED_LINK_DEPENDENT_LIBRARIES`, resolved with the interface.
    pub(crate) shared_deps: Vec<Item<'a>>,
    /// `cmLinkInterface::Languages`, propagated from a static library's
    /// link implementation.
    pub(crate) languages: Vec<String>,
    /// `cmLinkInterface::Multiplicity` of a static library.
    pub(crate) multiplicity: usize,
    sensitivity: Sensitivity,
}

/// `cmCompiledGeneratorExpression`'s sensitivity flags, accumulated over the
/// entries of one link property computation.
#[derive(Clone, Copy, Default)]
struct Sensitivity {
    head: bool,
    context: bool,
    link_language: bool,
}

impl Sensitivity {
    fn add(&mut self, outcome: &GenexOutcome) {
        self.head |= outcome.head_sensitive;
        self.context |= outcome.context_sensitive;
        self.link_language |= outcome.link_language_sensitive;
    }
}

#[derive(Default)]
struct EvaluatedItems<'a> {
    items: Vec<Item<'a>>,
    sensitivity: Sensitivity,
}

struct ComputedInterface<'a> {
    interface: Interface<'a>,
    sensitivity: Sensitivity,
}

fn plain_items<'i>(query: &Query<'_, 'i>, owner: &Target, value: &str) -> Vec<Item<'i>> {
    let mut directory = owner.makefile;
    plain_items_bt(query, owner, value, &[], &mut directory, None, false)
}

/// `plain_items` tagging each produced item with `backtrace`; `directory`
/// persists across calls so `::@` markers in earlier entries keep applying.
/// `self_check` is `Some(head)` while scanning head's own LINK_LIBRARIES
/// entries, where cmGeneratorTarget::ComputeLinkImplementationLibraries
/// raises the "links to itself" diagnostic.  `skip_self` drops entries
/// naming the owner before they are resolved (`LookupSelf::No`).
fn plain_items_bt<'i>(
    query: &Query<'_, 'i>,
    owner: &Target,
    value: &str,
    backtrace: &[crate::messages::Frame],
    directory: &mut usize,
    self_check: Option<&Target>,
    skip_self: bool,
) -> Vec<Item<'i>> {
    let mut feature = DEFAULT.to_owned();
    let mut items = Vec::new();
    for entry in expand_list(value, false) {
        if entry == "::@" {
            *directory = owner.makefile;
            continue;
        }
        if let Some(id) = entry
            .strip_prefix("::@(0x")
            .and_then(|id| id.strip_suffix(')'))
            && let Ok(index) = usize::from_str_radix(id, 16)
            && query.ctx.interp.makefiles.get(index).is_some()
        {
            *directory = index;
            continue;
        }
        if let Some(name) = entry
            .strip_prefix("<LINK_LIBRARY:")
            .and_then(|tag| tag.strip_suffix('>'))
        {
            feature = name.to_owned();
            continue;
        }
        if entry.starts_with("</LINK_LIBRARY:") && entry.ends_with('>') {
            feature = DEFAULT.to_owned();
            continue;
        }

        let name = entry.trim();
        if name != entry {
            query.error_at(owner.backtrace.clone(), format!("Target \"{}\" links to item \"{}\" which has leading or trailing whitespace.  This is now an error according to policy CMP0004.", owner.name, entry));
        }
        // LookupLinkItem with LookupSelf::No drops the owner's own name.
        let skipped = name.is_empty() || (skip_self && name == owner.name);
        if !skipped {
            let target = query.resolve(*directory, name);
            if let Some(head) = self_check {
                // ComputeLinkImplementationLibraries: under CMP0108 NEW the
                // name is alias-resolved (FindTargetToUse) before comparing
                // to the target's own name. The diagnostic carries the
                // target's backtrace and aborts the computation.
                let self_link = if query.policy(head, "CMP0108") == PolicyStatus::New {
                    target.is_some_and(|target| std::ptr::eq(target, head)) || name == head.name
                } else {
                    name == head.name
                };
                if self_link {
                    query.error_at(
                        head.backtrace.clone(),
                        format!("Target \"{}\" links to itself.", head.name),
                    );
                    return items;
                }
            }
            if let Some(target) = target {
                warn_deprecated(query.ctx, target, backtrace.to_vec());
            }
            let target = target.filter(|target| {
                target.kind != TargetKind::Executable || on(target, "ENABLE_EXPORTS")
            });
            let mut item = Item::new(name, target, &feature);
            item.backtrace = Rc::from(backtrace);
            item.object =
                target.is_none() && target::is_external_object(query.ctx, owner.makefile, name);
            items.push(item);
        }
    }
    items
}

/// `cmGeneratorTarget::ResolveLinkItem`: resolving a name to a target whose
/// `DEPRECATION` is set warns at the item's backtrace, before executables
/// without exports are set aside.
pub(super) fn warn_deprecated(ctx: &GenCtx, target: &Target, backtrace: Vec<Frame>) {
    if let Some(deprecation) = target
        .props
        .get("DEPRECATION")
        .filter(|value| !value.is_empty())
    {
        ctx.message(
            MessageType::AuthorWarning,
            backtrace,
            format!(
                "The library that is being linked to, {}, is marked as being deprecated by the owner.  The message provided by the developer is: \n{deprecation}\n",
                target.name
            ),
        );
    }
}

/// `cmGeneratorTarget::VerifyLinkItemColons` and `VerifyLinkItemIsTarget`
/// over one memoized item list; false once an item fails (upstream's
/// CheckLinkLibraries then stops checking this target).
fn validate_items(
    query: &Query<'_, '_>,
    owner: &Target,
    items: &[Item<'_>],
    interface: bool,
) -> bool {
    const REASONS: &str = "Possible reasons include:\n  * There is a typo in the target name.\n  * A find_package call is missing for an IMPORTED target.\n  * An ALIAS target is missing.\n";
    let only_targets = on(owner, "LINK_LIBRARIES_ONLY_TARGETS");
    for item in items.iter().filter(|item| item.target.is_none()) {
        let name = &item.text;
        if name.starts_with("<LINK_GROUP:") || name.starts_with("</LINK_GROUP:") {
            continue;
        }
        // cmGeneratorTarget::VerifyLinkItem*: the item's own backtrace,
        // falling back to the target's creation backtrace.
        let backtrace = if item.backtrace.is_empty() {
            owner.backtrace.clone()
        } else {
            item.backtrace.to_vec()
        };
        if name.contains("::") {
            let role = if interface {
                format!("The link interface of target \"{}\" contains", owner.name)
            } else {
                format!("Target \"{}\" links to", owner.name)
            };
            query.error_at(
                backtrace,
                format!("{role}:\n  {name}\nbut the target was not found.  {REASONS}"),
            );
            return false;
        }
        if only_targets && !name.starts_with(['-', '$', '`']) && !name.contains(['/', '\\']) {
            let role = if interface {
                "its link interface contains"
            } else {
                "it links to"
            };
            query.error_at(backtrace, format!("Target \"{}\" has LINK_LIBRARIES_ONLY_TARGETS enabled, but {role}:\n  {name}\nwhich is not a target.  {REASONS}", owner.name));
            return false;
        }
    }
    true
}

/// Provenance-tracked link items of `property` on `owner`: one evaluated
/// item list per recorded property entry, each tagged with the entry's
/// backtrace (`EvaluateTargetPropertyEntries` semantics).
fn provenanced_items<'i>(
    query: &Query<'_, 'i>,
    owner: &Target,
    head: &Target,
    property: &str,
) -> EvaluatedItems<'i> {
    let entries: Vec<(String, Vec<crate::messages::Frame>)> = match owner.provenance.get(property) {
        Some(entries) if !entries.is_empty() => entries.clone(),
        _ => match owner.props.get(property) {
            Some(value) => vec![(value.to_owned(), Vec::new())],
            None => Vec::new(),
        },
    };
    let mut result = EvaluatedItems::default();
    let mut directory = owner.makefile;
    let self_check = (property == "LINK_LIBRARIES" && std::ptr::eq(owner, head)).then_some(head);
    for (value, backtrace) in entries {
        let evaluated = query.eval_entry_outcome(&value, owner, head, property, &backtrace);
        result.items.extend(plain_items_bt(
            query,
            owner,
            &evaluated.value,
            &backtrace,
            &mut directory,
            self_check,
            property == "INTERFACE_LINK_LIBRARIES",
        ));
        result.sensitivity.add(&evaluated);
    }
    result
}

fn store_item(ctx: &GenCtx, item: &Item<'_>) -> StoredLinkItem {
    StoredLinkItem {
        text: item.text.clone(),
        target: item.target.map(|target| ctx.target_key(target)),
        feature: item.feature.clone(),
        object: item.object,
        backtrace: item.backtrace.clone(),
    }
}

fn store_items(ctx: &GenCtx, items: &[Item<'_>]) -> Vec<StoredLinkItem> {
    items.iter().map(|item| store_item(ctx, item)).collect()
}

fn materialize_items<'i>(ctx: &GenCtx<'i>, items: &[StoredLinkItem]) -> Vec<Item<'i>> {
    items
        .iter()
        .map(|stored| Item {
            text: stored.text.clone(),
            target: stored
                .target
                .as_deref()
                .and_then(|key| ctx.interp.ext.targets.get(key)),
            feature: stored.feature.clone(),
            object: stored.object,
            backtrace: stored.backtrace.clone(),
        })
        .collect()
}

fn materialize_interface<'i>(ctx: &GenCtx<'i>, stored: &StoredLinkInterface) -> Interface<'i> {
    Interface {
        libraries: materialize_items(ctx, &stored.libraries),
        include: materialize_items(ctx, &stored.include),
        exclude: materialize_items(ctx, &stored.exclude),
        shared_deps: materialize_items(ctx, &stored.shared_deps),
        languages: stored.languages.clone(),
        multiplicity: stored.multiplicity,
        sensitivity: Sensitivity {
            head: stored.had_head_sensitive,
            context: stored.had_context_sensitive,
            link_language: stored.had_link_language_sensitive,
        },
    }
}

/// `cmGeneratorTarget::GetLinkImplementationLibraries(config, usage)`.
/// Upstream memoizes the resolved items per target, upper-cased
/// configuration, and `UseTo`; recursive reads observe the in-progress empty
/// entry because `LibrariesDone` is set before computation.
fn implementation_impl<'i>(
    query: &Query<'_, 'i>,
    head: &Target,
    second_pass: bool,
) -> Vec<Item<'i>> {
    if !target::can_compile_sources(head) {
        return Vec::new();
    }
    let key = (
        query.ctx.target_key_rc(head),
        GenCtx::link_config_key(query.config),
        query.compile_usage,
    );
    if second_pass {
        query
            .ctx
            .link_caches
            .borrow_mut()
            .implementations
            .remove(&key);
    }
    let check = query.ctx.link_caches.borrow().check_suppression == 0;
    if !second_pass {
        let mut caches = query.ctx.link_caches.borrow_mut();
        match caches.implementations.get_mut(&key) {
            Some(LinkCacheSlot::Done(stored)) => {
                stored.check_link_libraries |= check;
                let libraries = stored.libraries.clone();
                drop(caches);
                return materialize_items(query.ctx, &libraries);
            }
            Some(LinkCacheSlot::Computing) => return Vec::new(),
            None => {}
        }
    }
    query
        .ctx
        .link_caches
        .borrow_mut()
        .implementations
        .insert(key.clone(), LinkCacheSlot::Computing);
    let computed = compute_implementation(query, head);
    let stored = StoredLinkImplementation {
        libraries: store_items(query.ctx, &computed.items),
        languages: None,
        had_head_sensitive: computed.sensitivity.head,
        had_context_sensitive: computed.sensitivity.context,
        had_link_language_sensitive: computed.sensitivity.link_language,
        check_link_libraries: check,
    };
    query
        .ctx
        .link_caches
        .borrow_mut()
        .implementations
        .insert(key, LinkCacheSlot::Done(stored));
    computed.items
}

fn stored_implementation_sensitivity(query: &Query<'_, '_>, target: &Target) -> Sensitivity {
    let key = (
        query.ctx.target_key_rc(target),
        GenCtx::link_config_key(query.config),
        query.compile_usage,
    );
    let caches = query.ctx.link_caches.borrow();
    match caches.implementations.get(&key) {
        Some(LinkCacheSlot::Done(stored)) => Sensitivity {
            head: stored.had_head_sensitive,
            context: stored.had_context_sensitive,
            link_language: stored.had_link_language_sensitive,
        },
        _ => Sensitivity::default(),
    }
}

pub(crate) fn implementation<'i>(query: &Query<'_, 'i>, head: &Target) -> Vec<Item<'i>> {
    implementation_impl(query, head, false)
}

/// `cmLinkImplementationLibraries::HadContextSensitiveCondition` of the
/// implementation memoized by [`implementation`] for `query`.
pub(crate) fn implementation_context_sensitive(query: &Query<'_, '_>, head: &Target) -> bool {
    let key = (
        query.ctx.target_key_rc(head),
        GenCtx::link_config_key(query.config),
        query.compile_usage,
    );
    matches!(
        query.ctx.link_caches.borrow().implementations.get(&key),
        Some(LinkCacheSlot::Done(stored)) if stored.had_context_sensitive
    )
}

/// `cmGeneratorTarget::GetLinkImplementation` rather than
/// `GetLinkImplementationLibraries`: after the libraries are available the
/// implementation's language phase computes the target sources.  Source
/// computation itself performs compile- and link-use implementation lookups,
/// so this distinction is observable and part of the cache lifetime.
pub(super) fn implementation_full<'i>(
    query: &Query<'_, 'i>,
    target: &Target,
    second_pass: bool,
) -> (Vec<Item<'i>>, Vec<String>) {
    let items = implementation_impl(query, target, second_pass);
    let key = (
        query.ctx.target_key_rc(target),
        GenCtx::link_config_key(query.config),
        query.compile_usage,
    );
    {
        let mut caches = query.ctx.link_caches.borrow_mut();
        let Some(LinkCacheSlot::Done(stored)) = caches.implementations.get_mut(&key) else {
            return (items, Vec::new());
        };
        if let Some(languages) = &stored.languages {
            return (items, languages.clone());
        }
        // Set LanguagesDone before the source computation can recurse.
        stored.languages = Some(Vec::new());
    }
    let languages = target::link_implementation_languages(query.ctx, target, query.config);
    if let Some(LinkCacheSlot::Done(stored)) = query
        .ctx
        .link_caches
        .borrow_mut()
        .implementations
        .get_mut(&key)
    {
        stored.languages = Some(languages.clone());
    }
    (items, languages)
}

fn implementation_closure_visit<'i>(
    query: &Query<'_, 'i>,
    owner: &'i Target,
    head: &Target,
    seen: &mut HashSet<usize>,
    output: &mut Vec<&'i Target>,
) {
    if !seen.insert(std::ptr::from_ref(owner) as usize) {
        return;
    }
    output.push(owner);
    for item in interface(query, owner, head).libraries {
        if let Some(target) = item.target {
            implementation_closure_visit(query, target, head, seen, output);
        }
    }
}

/// `cmGeneratorTarget::GetLinkImplementationClosure(config, usage)`.  The
/// closure is memoized separately from the implementation items and marks
/// itself done before recursion, like upstream's `LinkImplClosure::Done`.
pub(crate) fn implementation_closure<'i>(
    ctx: &GenCtx<'i>,
    target: &Target,
    config: &str,
    compile_usage: bool,
) -> Vec<&'i Target> {
    if !target::can_compile_sources(target) {
        return Vec::new();
    }
    let key = (ctx.target_key_rc(target), Rc::from(config), compile_usage);
    if let Some(stored) = ctx
        .link_caches
        .borrow()
        .implementation_closures
        .get(&key)
        .cloned()
    {
        return stored
            .iter()
            .filter_map(|key| ctx.interp.ext.targets.get(key))
            .collect();
    }
    ctx.link_caches
        .borrow_mut()
        .implementation_closures
        .insert(key.clone(), Vec::new());
    let query = Query::with_usage(ctx, config, "", compile_usage);
    let mut seen = HashSet::new();
    let mut output = Vec::new();
    for item in implementation(&query, target) {
        if let Some(owner) = item.target {
            implementation_closure_visit(&query, owner, target, &mut seen, &mut output);
        }
    }
    let stored: Vec<String> = output.iter().map(|target| ctx.target_key(target)).collect();
    ctx.link_caches
        .borrow_mut()
        .implementation_closures
        .insert(key, stored);
    output
}

/// `cmGeneratorTarget::GetLinkInterfaceLibraries(config, head, usage)`.
/// Interfaces are memoized per head target; an entry whose expression did
/// not depend on the head is reused for later heads, as upstream does.
fn interface_impl<'i>(
    query: &Query<'_, 'i>,
    owner: &Target,
    head: &Target,
    second_pass: bool,
) -> Interface<'i> {
    let import = target::import_info(owner, query.config);
    if (owner.imported && import.is_none())
        || (owner.kind == TargetKind::Executable && !on(owner, "ENABLE_EXPORTS"))
    {
        // GetImportLinkInterface returns before expanding any link items
        // when GetImportInfo cannot supply this configuration.
        return Interface::default();
    }
    let owner_key = query.ctx.target_key_rc(owner);
    let config_key = GenCtx::link_config_key(query.config);
    let map_key = (owner_key, config_key, query.compile_usage);
    let requested_head_key = query.ctx.target_key_rc(head);
    let effective_head_key = effective_interface_head(query, &map_key, &requested_head_key);
    let check = query.ctx.link_caches.borrow().check_suppression == 0;
    {
        let mut caches = query.ctx.link_caches.borrow_mut();
        if let Some(heads) = caches.interfaces.get_mut(&map_key) {
            if !second_pass {
                match heads.get_mut(&effective_head_key) {
                    Some(LinkCacheSlot::Done(stored)) => {
                        stored.check_link_libraries |= check;
                        let stored = stored.clone();
                        drop(caches);
                        return materialize_interface(query.ctx, &stored);
                    }
                    Some(LinkCacheSlot::Computing) => return Interface::default(),
                    None => {}
                }
            }
        }
    }
    if second_pass {
        query
            .ctx
            .link_caches
            .borrow_mut()
            .interfaces
            .entry(map_key.clone())
            .or_default()
            .remove(&effective_head_key);
    }
    query
        .ctx
        .link_caches
        .borrow_mut()
        .interfaces
        .entry(map_key.clone())
        .or_default()
        .insert(effective_head_key.clone(), LinkCacheSlot::Computing);
    let effective_head = if effective_head_key == requested_head_key {
        head
    } else {
        query
            .ctx
            .interp
            .ext
            .targets
            .get(effective_head_key.as_ref())
            .unwrap_or(head)
    };
    let computed = compute_interface(query, owner, effective_head, import.as_ref());
    let stored = StoredLinkInterface {
        libraries: store_items(query.ctx, &computed.interface.libraries),
        include: store_items(query.ctx, &computed.interface.include),
        exclude: store_items(query.ctx, &computed.interface.exclude),
        shared_deps: store_items(query.ctx, &computed.interface.shared_deps),
        languages: computed.interface.languages.clone(),
        multiplicity: computed.interface.multiplicity,
        had_head_sensitive: computed.sensitivity.head,
        had_context_sensitive: computed.sensitivity.context,
        had_link_language_sensitive: computed.sensitivity.link_language,
        check_link_libraries: check,
        all_done: owner.imported,
    };
    query
        .ctx
        .link_caches
        .borrow_mut()
        .interfaces
        .entry(map_key)
        .or_default()
        .insert(effective_head_key, LinkCacheSlot::Done(stored));
    computed.interface
}

pub(crate) fn interface<'i>(query: &Query<'_, 'i>, owner: &Target, head: &Target) -> Interface<'i> {
    interface_impl(query, owner, head, false)
}

/// The head whose interface entry a lookup for `requested` uses: if the
/// entry computed first does not depend on its head, every head reuses it.
fn effective_interface_head(
    query: &Query<'_, '_>,
    map_key: &super::ctx::LinkCacheKey,
    requested: &Rc<str>,
) -> Rc<str> {
    let caches = query.ctx.link_caches.borrow();
    match caches
        .interfaces
        .get(map_key)
        .and_then(|heads| heads.iter().next())
    {
        Some((first_head, LinkCacheSlot::Done(stored))) if !stored.had_head_sensitive => {
            first_head.clone()
        }
        Some((first_head, LinkCacheSlot::Computing)) => first_head.clone(),
        _ => requested.clone(),
    }
}

/// `ComputeLinkInterface`'s unsigned multiplicity property.
fn parse_multiplicity(value: Option<&str>) -> usize {
    let Some(value) = value else {
        return 0;
    };
    let mut multiplicity: libc::c_uint = 0;
    if let Ok(value) = std::ffi::CString::new(value) {
        // SAFETY: CString is NUL terminated and %u takes a pointer to c_uint.
        unsafe { libc::sscanf(value.as_ptr(), c"%u".as_ptr(), &mut multiplicity) };
    }
    multiplicity as usize
}

/// `cmGeneratorTarget::GetLinkInterface`: complete the interface after
/// its libraries, once per memoized entry.
pub(crate) fn interface_full<'i>(
    query: &Query<'_, 'i>,
    owner: &Target,
    head: &Target,
) -> Interface<'i> {
    full_interface_impl(query, owner, head, false)
}

fn full_interface_impl<'i>(
    query: &Query<'_, 'i>,
    owner: &Target,
    head: &Target,
    second_pass: bool,
) -> Interface<'i> {
    let mut iface = interface_impl(query, owner, head, second_pass);
    if owner.imported
        || !matches!(
            owner.kind,
            TargetKind::StaticLibrary | TargetKind::SharedLibrary
        )
    {
        return iface;
    }
    if let Some((shared_deps, languages, multiplicity)) =
        mark_interface_done(query, owner, head, |query| {
            // ComputeLinkInterface uses the full implementation first for
            // runtime dependencies, then again for a static library's
            // languages. Each lookup applies the second-pass reset.
            let (implementation, _) = implementation_full(query, owner, second_pass);
            let mut emitted: HashSet<_> = iface.libraries.iter().map(Item::identity).collect();
            let shared_deps = implementation
                .into_iter()
                .filter(|item| {
                    emitted.insert(item.identity())
                        && item
                            .target
                            .is_some_and(|dep| dep.kind == TargetKind::SharedLibrary)
                })
                .collect();
            let (languages, multiplicity) = if owner.kind == TargetKind::StaticLibrary {
                let (_, languages) = implementation_full(query, owner, second_pass);
                let multiplicity = owner
                    .props
                    .get(&format!(
                        "LINK_INTERFACE_MULTIPLICITY{}",
                        config_suffix(query.config)
                    ))
                    .or_else(|| owner.props.get("LINK_INTERFACE_MULTIPLICITY"));
                (languages, parse_multiplicity(multiplicity))
            } else {
                (Vec::new(), 0)
            };
            (shared_deps, languages, multiplicity)
        })
    {
        iface.shared_deps = shared_deps;
        iface.languages = languages;
        iface.multiplicity = multiplicity;
    }
    iface
}

fn mark_interface_done<'i>(
    query: &Query<'_, 'i>,
    owner: &Target,
    head: &Target,
    compute: impl FnOnce(&Query<'_, 'i>) -> (Vec<Item<'i>>, Vec<String>, usize),
) -> Option<(Vec<Item<'i>>, Vec<String>, usize)> {
    let map_key = (
        query.ctx.target_key_rc(owner),
        GenCtx::link_config_key(query.config),
        query.compile_usage,
    );
    let head_key = effective_interface_head(query, &map_key, &query.ctx.target_key_rc(head));
    {
        let mut caches = query.ctx.link_caches.borrow_mut();
        match caches
            .interfaces
            .get_mut(&map_key)
            .and_then(|heads| heads.get_mut(&head_key))
        {
            Some(LinkCacheSlot::Done(stored)) if !stored.all_done => stored.all_done = true,
            _ => return None,
        }
    }
    let (shared_deps, languages, multiplicity) = compute(query);
    let stored_items = store_items(query.ctx, &shared_deps);
    if let Some(LinkCacheSlot::Done(stored)) = query
        .ctx
        .link_caches
        .borrow_mut()
        .interfaces
        .get_mut(&map_key)
        .and_then(|heads| heads.get_mut(&head_key))
    {
        stored.shared_deps = stored_items;
        stored.languages = languages.clone();
        stored.multiplicity = multiplicity;
    }
    Some((shared_deps, languages, multiplicity))
}

/// `cmGeneratorTarget::CheckLinkLibrariesSuppressionRAII`: lookups made
/// while one is alive do not enable `CheckLinkLibraries` verification.
pub(crate) struct CheckLinkLibrariesSuppression {
    caches: Rc<std::cell::RefCell<super::ctx::LinkCaches>>,
}

impl CheckLinkLibrariesSuppression {
    pub(crate) fn new(ctx: &GenCtx<'_>) -> Self {
        ctx.link_caches.borrow_mut().check_suppression += 1;
        Self {
            caches: ctx.link_caches.clone(),
        }
    }
}

impl Drop for CheckLinkLibrariesSuppression {
    fn drop(&mut self) {
        self.caches.borrow_mut().check_suppression -= 1;
    }
}

/// `cmGeneratorTarget::GetLinkInterfaceClosure(config, head, usage)`: the
/// targets reached through `processILibs` from `owner`'s link interface
/// libraries, each interface computed (and memoized) for `head`.
pub(crate) fn interface_closure<'i>(
    ctx: &GenCtx<'i>,
    owner: &Target,
    head: &Target,
    config: &str,
    compile_usage: bool,
) -> Vec<&'i Target> {
    fn process<'i>(
        query: &Query<'_, 'i>,
        item: Option<&'i Target>,
        head: &Target,
        emitted: &mut HashSet<usize>,
        output: &mut Vec<&'i Target>,
    ) {
        let Some(target) = item else {
            return;
        };
        if !emitted.insert(target.id) {
            return;
        }
        output.push(target);
        for lib in interface(query, target, head).libraries {
            process(query, lib.target, head, emitted, output);
        }
    }
    let query = Query::with_usage(ctx, config, "", compile_usage);
    let mut emitted = HashSet::new();
    let mut output = Vec::new();
    for lib in interface(&query, owner, head).libraries {
        process(&query, lib.target, head, &mut emitted, &mut output);
    }
    output
}

/// The interface names of `cmGeneratorTarget::GetCustomTransitiveProperties(
/// config, PropertyFor::Interface)`: TRANSITIVE_LINK_PROPERTIES then
/// TRANSITIVE_COMPILE_PROPERTIES named by the target and by its link
/// interface closure (the target as its own head), each entry `P` or
/// `INTERFACE_P` mapped to `INTERFACE_P`; the first entry for a name wins.
pub(crate) fn custom_transitive_interface_names(
    ctx: &GenCtx<'_>,
    target: &Target,
    config: &str,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    let mut add = |value: Option<&str>| {
        for entry in value
            .map(|value| crate::util::expand_list(value, false))
            .unwrap_or_default()
        {
            let (name, interface_name) = match entry.strip_prefix("INTERFACE_") {
                Some(rest) => (rest.to_owned(), entry.clone()),
                None => (entry.clone(), format!("INTERFACE_{entry}")),
            };
            if seen.insert(name) {
                names.push(interface_name);
            }
        }
    };
    for (property, compile_usage) in [
        ("TRANSITIVE_LINK_PROPERTIES", false),
        ("TRANSITIVE_COMPILE_PROPERTIES", true),
    ] {
        add(target.props.get(property));
        for dep in interface_closure(ctx, target, target, config, compile_usage) {
            add(dep.props.get(property));
        }
    }
    names
}

/// One `ComputeLinkClosure` pass. Complete the head implementation, then
/// visit each dependency's full interface in link-item order.
pub(super) fn collect_link_languages(
    ctx: &GenCtx,
    target: &Target,
    config: &str,
    second_pass: bool,
) -> (Vec<String>, Vec<String>, bool) {
    fn visit(
        query: &Query<'_, '_>,
        owner: &Target,
        head: &Target,
        second_pass: bool,
        visited: &mut HashSet<usize>,
        languages: &mut Vec<String>,
    ) -> bool {
        if !visited.insert(owner.id) {
            return false;
        }
        let iface = full_interface_impl(query, owner, head, second_pass);
        languages.extend(iface.languages);
        let mut sensitive = iface.sensitivity.link_language;
        for dep in iface.libraries.iter().filter_map(|item| item.target) {
            sensitive |= visit(query, dep, head, second_pass, visited, languages);
        }
        sensitive
    }

    let query = Query::new(ctx, config, "");
    let (items, own) = implementation_full(&query, target, second_pass);
    let mut languages = own.clone();
    let mut sensitive = stored_implementation_sensitivity(&query, target).link_language;
    let mut visited = HashSet::from([target.id]);
    for dep in items.iter().filter_map(|item| item.target) {
        sensitive |= visit(
            &query,
            dep,
            target,
            second_pass,
            &mut visited,
            &mut languages,
        );
    }
    (own, languages, sensitive)
}

fn compute_interface<'i>(
    query: &Query<'_, 'i>,
    owner: &Target,
    head: &Target,
    import: Option<&target::ImportInfo<'_>>,
) -> ComputedInterface<'i> {
    let mut sensitivity = Sensitivity::default();
    let direct = |sensitivity: &mut Sensitivity, property| {
        let evaluated = provenanced_items(query, owner, head, property);
        sensitivity.head |= evaluated.sensitivity.head;
        sensitivity.context |= evaluated.sensitivity.context;
        sensitivity.link_language |= evaluated.sensitivity.link_language;
        evaluated.items
    };
    // cmGeneratorTarget::GetImportLinkInterface expands the direct entries
    // before the libraries; ComputeLinkInterfaceLibraries after them.
    let mut early_direct = owner.imported.then(|| {
        (
            direct(&mut sensitivity, "INTERFACE_LINK_LIBRARIES_DIRECT"),
            direct(&mut sensitivity, "INTERFACE_LINK_LIBRARIES_DIRECT_EXCLUDE"),
        )
    });
    let libraries = if !owner.props.contains("INTERFACE_LINK_LIBRARIES")
        && let Some(info) = import
        && owner.kind != TargetKind::InterfaceLibrary
    {
        // ComputeImportInfo copies old-style properties into link entries
        // without backtraces, using the mapped property's name for the DAG.
        let property = format!("IMPORTED_LINK_INTERFACE_LIBRARIES{}", info.suffix);
        let legacy = owner
            .props
            .get(&property)
            .map(|value| (property.as_str(), value))
            .or_else(|| {
                owner
                    .props
                    .get("IMPORTED_LINK_INTERFACE_LIBRARIES")
                    .map(|value| ("IMPORTED_LINK_INTERFACE_LIBRARIES", value))
            });
        legacy.map_or_else(Vec::new, |(property, value)| {
            let evaluated = query.eval_entry_outcome(value, owner, head, property, &[]);
            sensitivity.add(&evaluated);
            let mut directory = owner.makefile;
            plain_items_bt(
                query,
                owner,
                &evaluated.value,
                &[],
                &mut directory,
                None,
                true,
            )
        })
    } else {
        direct(&mut sensitivity, "INTERFACE_LINK_LIBRARIES")
    };
    let (include, exclude) = match early_direct.take() {
        Some(direct) => direct,
        None => (
            direct(&mut sensitivity, "INTERFACE_LINK_LIBRARIES_DIRECT"),
            direct(&mut sensitivity, "INTERFACE_LINK_LIBRARIES_DIRECT_EXCLUDE"),
        ),
    };
    // The imported target's SharedDeps, looked up (with an empty backtrace)
    // each time its link interface is computed.
    let shared_deps = import
        .map(|info| info.shared_deps)
        .filter(|value| !value.is_empty())
        .map(|value| {
            let mut directory = owner.makefile;
            plain_items_bt(query, owner, value, &[], &mut directory, None, true)
        })
        .unwrap_or_default();
    ComputedInterface {
        interface: Interface {
            libraries,
            include,
            exclude,
            shared_deps,
            languages: import.map_or_else(Vec::new, |info| expand_list(info.languages, false)),
            multiplicity: import
                .filter(|_| owner.kind == TargetKind::StaticLibrary)
                .map_or(0, |info| {
                    parse_multiplicity(
                        owner
                            .props
                            .get(&format!(
                                "IMPORTED_LINK_INTERFACE_MULTIPLICITY{}",
                                info.suffix
                            ))
                            .or_else(|| owner.props.get("IMPORTED_LINK_INTERFACE_MULTIPLICITY")),
                    )
                }),
            sensitivity,
        },
        sensitivity,
    }
}

fn compute_implementation<'i>(query: &Query<'_, 'i>, head: &Target) -> EvaluatedItems<'i> {
    let original_evaluated = provenanced_items(query, head, head, "LINK_LIBRARIES");
    let original = original_evaluated.items;
    let mut direct = DirectLinks {
        query,
        head,
        emitted: original.iter().map(Item::identity).collect(),
        followed: HashSet::new(),
        excluded: HashSet::new(),
        items: Vec::new(),
        sensitivity: original_evaluated.sensitivity,
    };
    let synthetic = &query.ctx.interp.ext.synthetic_deps;
    let synthetic = if synthetic.is_empty() {
        None
    } else {
        synthetic.get(&(query.ctx.target_key(head), query.config.to_owned()))
    };
    for item in original {
        // cmGeneratorTarget::ComputeLinkImplementationLibraries: each
        // imported target with discovered synthetic C++ module targets
        // contributes them as direct link items (before the item itself).
        if let Some(target) = item.target
            && let Some(deps) =
                synthetic.and_then(|synthetic| synthetic.get(&query.ctx.target_key(target)))
        {
            for dep_key in deps {
                if let Some(dep) = query.ctx.interp.ext.targets.get(dep_key) {
                    let mut synth = Item::new(dep.name.clone(), Some(dep), &item.feature);
                    synth.backtrace = item.backtrace.clone();
                    direct.follow(item.target);
                    direct.items.push(synth);
                }
            }
        }
        direct.follow(item.target);
        direct.items.push(item);
    }
    direct
        .items
        .retain(|item| !direct.excluded.contains(&item.identity()));
    EvaluatedItems {
        items: direct.items,
        sensitivity: direct.sensitivity,
    }
}

struct DirectLinks<'a, 'q, 'i> {
    query: &'a Query<'q, 'i>,
    head: &'a Target,
    emitted: HashSet<Identity>,
    followed: HashSet<usize>,
    excluded: HashSet<Identity>,
    items: Vec<Item<'i>>,
    sensitivity: Sensitivity,
}

impl<'i> DirectLinks<'_, '_, 'i> {
    fn follow(&mut self, owner: Option<&'i Target>) {
        let Some(owner) = owner else { return };
        if !self.followed.insert(std::ptr::from_ref(owner) as usize) {
            return;
        }
        let iface = interface(self.query, owner, self.head);
        for item in iface.include {
            self.follow(item.target);
            if self.emitted.insert(item.identity()) {
                self.items.push(item);
            }
        }
        for item in iface.libraries {
            self.follow(item.target);
        }
        self.excluded
            .extend(iface.exclude.iter().map(Item::identity));
        // TransitiveLinkImpl::Follow propagates context sensitivity (but not
        // head sensitivity) from the dependency interface.
        self.sensitivity.context |= iface.sensitivity.context;
    }
}

#[cfg(test)]
fn imported_suffix(target: &Target, config: &str) -> String {
    let config = config_suffix(config);
    let base = match target.kind {
        TargetKind::InterfaceLibrary => "IMPORTED_LIBNAME",
        TargetKind::ObjectLibrary => "IMPORTED_OBJECTS",
        _ => "IMPORTED_LOCATION",
    };
    let has_location = |suffix: &str| {
        target.props.contains(&format!("{base}{suffix}"))
            || ((target.kind == TargetKind::SharedLibrary || on(target, "ENABLE_EXPORTS"))
                && target.props.contains(&format!("IMPORTED_IMPLIB{suffix}")))
    };
    if let Some(mapping) = target.props.get(&format!("MAP_IMPORTED_CONFIG{config}")) {
        return expand_list(mapping, true)
            .iter()
            .map(|name| {
                if name.is_empty() {
                    String::new()
                } else {
                    config_suffix(name)
                }
            })
            .find(|suffix| has_location(suffix))
            .unwrap_or(config);
    }
    if has_location(&config) {
        return config;
    }
    if has_location("") {
        return String::new();
    }
    expand_list(
        target
            .props
            .get("IMPORTED_CONFIGURATIONS")
            .unwrap_or_default(),
        false,
    )
    .iter()
    .map(|name| config_suffix(name))
    .find(|suffix| has_location(suffix))
    .unwrap_or_default()
}

#[cfg(test)]
fn import_property<'a>(target: &'a Target, config: &str, property: &str) -> Option<&'a str> {
    let suffix = imported_suffix(target, config);
    target
        .props
        .get(&format!("{property}{suffix}"))
        .or_else(|| target.props.get(property))
}

fn config_suffix(config: &str) -> String {
    if config.is_empty() {
        "_NOCONFIG".into()
    } else {
        format!("_{}", config.to_ascii_uppercase())
    }
}

fn on(target: &Target, name: &str) -> bool {
    is_on_opt(target.props.get(name))
}

fn unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter(|value| seen.insert(value.clone()))
        .collect()
}

/// `cmGlobalNinjaGenerator::ConvertToNinjaPath`, which
/// `cmNinjaLinkLineComputer::ConvertToLinkReference` applies.
pub(crate) fn ninja_path(ctx: &GenCtx, path: &str) -> String {
    let top_binary = ctx.interp.makefiles[0].binary_dir.as_str();
    let path = Path::new(path);
    let relative = match path.strip_prefix(top_binary) {
        Ok(relative) if relative.as_os_str().is_empty() => ".".into(),
        Ok(relative) => relative.to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().into_owned(),
    };
    // cmGlobalNinjaGenerator::NinjaOutputPath (via ConvertToNinjaPath).
    let mut prefix = ctx
        .var(0, "CMAKE_NINJA_OUTPUT_PATH_PREFIX")
        .unwrap_or_default();
    if !prefix.is_empty() && !prefix.ends_with('/') {
        prefix.push('/');
    }
    let path = if !prefix.is_empty() && !crate::util::is_full_path(&relative) {
        format!("{prefix}{relative}")
    } else {
        relative
    };
    // cmGlobalNinjaGenerator::ConvertToNinjaPath uses backslashes on Windows.
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path
    }
}
