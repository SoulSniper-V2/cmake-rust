//! Build-system generation (port of cmGlobalGenerator::Generate and the
//! cmGeneratorTarget / cmLocalGenerator / Ninja generator layer).
//!
//! Structure mirrors the C++ sources so work can proceed in parallel:
//! - `ctx.rs`      GenCtx: read-only access to the configured state + caches
//!   (cmGlobalGenerator/cmLocalGenerator queries, genex hook).
//! - `target.rs`   cmGeneratorTarget core: names, directories, artifacts,
//!   sources, linker language.            (lead)
//! - `options.rs`  compile definitions/options/includes/features/link
//!   options/directories with usage requirements (uses genex).
//! - `flags.rs`    cmLocalGenerator flag assembly: AddLanguageFlags,
//!   standards, PIC, visibility, include/define formatting,
//!   cmRulePlaceholderExpander.
//! - `link.rs`     cmComputeLinkDepends + cmComputeLinkInformation (link
//!   line items, search paths, rpaths).
//! - `custom.rs`   cmCustomCommandGenerator.
//! - `ninja/`      cmGlobalNinjaGenerator, cmLocalNinjaGenerator,
//!   cmNinjaTargetGenerator + Normal/Utility.  (lead)
//! - `install.rs`  cmInstallGenerator family -> cmake_install.cmake.
//! - `tests.rs`    cmTestGenerator -> CTestTestfile.cmake.
//! - `export.rs`   export()/install(EXPORT) files.

mod autogen;
pub mod automatic;
mod compatible;
mod cpack_properties;
pub mod ctx;
pub mod custom;
pub mod evaluation_files;
mod explain;
pub mod export;
pub mod extra;
pub mod flags;
pub mod genex_host;
pub mod ghs;
pub mod graphviz;
pub mod install;
mod install_name;
pub(crate) mod ispc;
pub mod link;
pub mod make_flavor;
pub mod makefile;
mod module_support;
pub mod ninja;
pub mod osx_bundle;
pub mod package_info;
pub mod pch;
pub mod source_groups;
pub mod target;
pub mod tests;
pub mod trace;
mod verify_header_sets;
pub mod visualstudio;
pub(crate) mod xcode;

#[cfg(test)]
mod oracle_tests;

use std::collections::BTreeSet;

use crate::configure::ConfigureOptions;
use crate::interp::Interp;

/// `cmake::Generate`: compute and write the build system. Returns 0 on
/// success.
pub fn generate(interp: &mut Interp, options: &ConfigureOptions) -> i32 {
    let generator_name = interp.get_def("CMAKE_GENERATOR").unwrap_or("");
    let generator_is_ghs = ghs::is_ghs_multi(generator_name);
    let ninja_multi = generator_name == "Ninja Multi-Config";
    let xcode = generator_name == "Xcode";
    let visual_studio = visualstudio::is_visual_studio(generator_name);
    let multi_config = ninja_multi || visual_studio;
    ninja::MULTI_CONFIG.set(ninja_multi);
    // cmGlobalGenerator::Compute: UnsupportedVariableIsDefined for the
    // variables only Ninja Multi-Config supports.
    if !ninja_multi {
        let generator = interp.get_safe("CMAKE_GENERATOR");
        for name in [
            "CMAKE_DEFAULT_BUILD_TYPE",
            "CMAKE_CROSS_CONFIGS",
            "CMAKE_DEFAULT_CONFIGS",
        ] {
            if interp.get_def(name).is_some() {
                interp.issue_at(
                    crate::messages::MessageType::FatalError,
                    &format!(
                        "Generator\n  {generator}\ndoes not support variable\n  {name}\nbut it has been specified."
                    ),
                    &[],
                );
                return -1;
            }
        }
    }
    if visual_studio {
        let mut config_list: Vec<String> = interp
            .get_def("CMAKE_CONFIGURATION_TYPES")
            .map(|value| crate::util::expand_list(value, true))
            .unwrap_or_default();
        if config_list.is_empty() {
            config_list.push(String::new());
        }
        interp.ext.multi_config = true;
        interp.ext.gen_configs = config_list.clone();
        interp.ext.gen_default_file_config = config_list.first().cloned().unwrap_or_default();
        interp.ext.gen_cross_configs = BTreeSet::new();
        interp.ext.gen_default_configs = BTreeSet::new();
    } else if multi_config {
        // cmGlobalNinjaMultiGenerator::InspectConfigTypeVariables.
        let mut config_list: Vec<String> = interp
            .get_def("CMAKE_CONFIGURATION_TYPES")
            .map(|value| crate::util::expand_list(value, true))
            .unwrap_or_default();
        // cmMakefile::GetGeneratorConfigs(IncludeEmptyConfig).
        if config_list.is_empty() {
            config_list.push(String::new());
        }
        let configs: BTreeSet<String> = config_list.iter().cloned().collect();
        let fatal = |interp: &mut Interp, message: String| {
            interp.issue_at(crate::messages::MessageType::FatalError, &message, &[]);
        };
        // cmGlobalNinjaGenerator::ListSubsetWithAll.
        fn subset_with_all(
            all: &BTreeSet<String>,
            defaults: &BTreeSet<String>,
            items: &[String],
        ) -> Option<BTreeSet<String>> {
            let mut result = BTreeSet::new();
            for item in items {
                if item == "all" {
                    if items.len() == 1 {
                        result = defaults.clone();
                    } else {
                        return None;
                    }
                } else if all.contains(item) {
                    result.insert(item.clone());
                } else {
                    return None;
                }
            }
            Some(result)
        }
        let mut default_file_config = interp
            .get_def("CMAKE_DEFAULT_BUILD_TYPE")
            .unwrap_or_default()
            .to_owned();
        if default_file_config.is_empty() {
            default_file_config = config_list[0].clone();
        }
        if !configs.contains(&default_file_config) {
            fatal(
                interp,
                format!(
                    "The configuration specified by CMAKE_DEFAULT_BUILD_TYPE ({default_file_config}) is not present in CMAKE_CONFIGURATION_TYPES"
                ),
            );
            return -1;
        }
        let cross_list: Vec<String> = interp
            .get_def("CMAKE_CROSS_CONFIGS")
            .map(|value| crate::util::expand_list(value, true))
            .unwrap_or_default();
        let Some(cross_configs) = subset_with_all(&configs, &configs, &cross_list) else {
            fatal(
                interp,
                "CMAKE_CROSS_CONFIGS is not a subset of CMAKE_CONFIGURATION_TYPES".to_owned(),
            );
            return -1;
        };
        let mut default_configs_string = interp
            .get_def("CMAKE_DEFAULT_CONFIGS")
            .unwrap_or_default()
            .to_owned();
        if default_configs_string.is_empty() {
            default_configs_string = default_file_config.clone();
        }
        if !default_configs_string.is_empty()
            && default_configs_string != default_file_config
            && (default_file_config.is_empty() || cross_configs.is_empty())
        {
            fatal(
                interp,
                "CMAKE_DEFAULT_CONFIGS cannot be used without CMAKE_DEFAULT_BUILD_TYPE or CMAKE_CROSS_CONFIGS"
                    .to_owned(),
            );
            return -1;
        }
        let mut default_configs = BTreeSet::new();
        if !default_file_config.is_empty() {
            let mut superset = cross_configs.clone();
            superset.insert(default_file_config.clone());
            let items = crate::util::expand_list(&default_configs_string, true);
            let Some(subset) = subset_with_all(&superset, &cross_configs, &items) else {
                fatal(
                    interp,
                    "CMAKE_DEFAULT_CONFIGS is not a subset of CMAKE_CROSS_CONFIGS".to_owned(),
                );
                return -1;
            };
            default_configs = subset;
        }
        interp.ext.multi_config = true;
        interp.ext.gen_configs = config_list;
        interp.ext.gen_default_file_config = default_file_config;
        interp.ext.gen_cross_configs = cross_configs;
        interp.ext.gen_default_configs = default_configs;
    } else if xcode {
        // GetGeneratorConfigs(IncludeEmptyConfig): an empty
        // CMAKE_CONFIGURATION_TYPES leaves the empty configuration.
        let mut config_list =
            crate::util::expand_list(&interp.get_safe("CMAKE_CONFIGURATION_TYPES"), false);
        if config_list.is_empty() {
            config_list.push(String::new());
        }
        interp.ext.gen_default_file_config = config_list[0].clone();
        interp.ext.gen_configs = config_list;
    }
    let start = std::time::Instant::now();
    finalize_target_configuration(interp);
    // Generator-added targets (build-database merge targets, header-set
    // verification targets, autogen) emit after each directory's global
    // targets; this boundary is the end of configure-time target creation.
    interp.ext.generated_targets_start = Some(interp.ext.target_order.len());
    if !check_build_database_targets(interp) {
        return -1;
    }
    // cmGlobalGenerator::CreateFileGenerateOutputs: file(GENERATE) outputs
    // become generated sources before any target computation sees them.
    evaluation_files::create_outputs(interp);
    // cmGlobalGenerator::Compute -> cmMakefile::Generate: deferred custom
    // command actions attach to sources/targets before anything is computed.
    crate::commands::custom_actions::run_generator_actions(interp, &mut expand_output_genex);
    drop_transient_list_files(interp);
    // cmGlobalGenerator::CreateFileGenerateOutputs: file(GENERATE) outputs
    // become generated sources before target source resolution runs.
    evaluation_files::create_outputs(interp);
    if !verify_header_sets::add_targets(interp) {
        return -1;
    }
    // Upstream's cmGeneratorTarget objects retain their computation caches
    // across the mutating pre-generation phases.  Rust hands the same cache
    // owner from phase to phase because those phases need `&mut Interp`.
    let mut generation_caches = ctx::Caches::default();
    // cmQtAutoGenGlobalInitializer::InitializeCustomTargets.
    let Some((autogen, autogen_probe_diagnosed)) =
        autogen::initialize(interp, &mut generation_caches)
    else {
        return -1;
    };
    // cmGlobalGenerator::Compute: ComputeTargetCompileFeatures is an
    // up-front computation for every target and configuration.  Its usage
    // requirement evaluation populates the compile-use link implementation
    // cache before automatic-source mutations invalidate that epoch.
    let (compile_features_computed, compile_feature_diagnostics) =
        ctx::with_shared_caches(interp, &mut generation_caches, |shared| {
            let computed = flags::validate_compile_features(shared);
            (computed, shared.errors.take())
        });
    let mut module_diagnostics = compile_feature_diagnostics;
    if !compile_features_computed {
        issue_diagnostics(interp, module_diagnostics);
        return -1;
    }
    // ApplyCXXStdTargets and DiscoverSyntheticTargets follow
    // ComputeTargetCompileFeatures.
    let (module_target_diagnostics, module_targets_changed) =
        ninja::modules::finalize_cxx_module_targets(interp, &mut generation_caches);
    module_diagnostics.extend(module_target_diagnostics);
    // Compile-feature and synthetic-target diagnostics are issued as they
    // happen upstream: before automatic sources, TraceDependencies and
    // generation report theirs.
    let epoch_diagnosed = autogen_probe_diagnosed || !module_diagnostics.is_empty();
    issue_diagnostics(interp, module_diagnostics);
    // cmGlobalGenerator::AddAutomaticSources: unity builds and PCH.  It
    // ends with ClearSourcesCache and ClearLinkInterfaceCache on every
    // target, so generation evaluates (and diagnoses) sources and link
    // interfaces afresh.  The epoch is kept only when recomputation could
    // not differ: no step mutated a target and no cached computation of the
    // epoch issued a diagnostic (see docs/performance.md).
    let automatic_sources_changed =
        automatic::add_automatic_sources(interp, &mut generation_caches);
    if automatic_sources_changed || module_targets_changed || epoch_diagnosed {
        interp.ext.computed_sources.borrow_mut().clear();
        // Every local generator's GeneratorTargets: imported targets keep
        // their link interface caches.
        let target_keys: Vec<String> = interp
            .ext
            .targets
            .iter()
            .filter(|(_, target)| !target.imported)
            .map(|(key, _)| key.clone())
            .collect();
        generation_caches.clear_target_caches(interp, &target_keys);
    }
    // cmGlobalGenerator::AddExtraIDETargets.  The Green Hills generator
    // materializes ALL_BUILD and RERUN_CMAKE before dependency tracing.
    if generator_is_ghs {
        ghs::add_extra_ide_targets(interp);
    }
    if xcode {
        xcode::add_extra_targets(interp);
    }
    if interp.ext.visual_studio.is_some()
        && let Err(error) = visualstudio::generate::write_stamp_list(interp)
    {
        crate::configure::system_error(
            Some(interp),
            &format!("Unable to write generate.stamp.list: {error}"),
        );
        return -1;
    }
    // cmMakefile::GenerateAfterGeneratorTargets: the build-database merge
    // commands attach once every generator target has registered its
    // database path, and before TraceDependencies resolves their produced
    // `.rule` sources into the merge utility targets.
    run_build_database_actions(interp, &mut expand_output_genex);
    // cmLocalGenerator::TraceDependencies for every directory.
    generation_caches = trace::trace_dependencies(interp, generation_caches);
    if xcode && let Err(error) = xcode::prepare_guids(interp) {
        crate::configure::system_error(
            Some(interp),
            &format!("Unable to create Xcode object IDs: {error}"),
        );
        return -1;
    }
    let (computed, mut diagnostics, cmake_depend_files, explanation) = {
        let ctx = ctx::GenCtx::with_caches(interp, generation_caches);
        let (computed, generated) = ctx.check_and_generate(&autogen);
        let depend_files = ctx.cmake_depend_files.borrow().clone();
        let explanation = options
            .explain
            .as_ref()
            .filter(|_| computed && !options.in_try_compile)
            .map(|(target, flag)| explain::explain(&ctx, target, flag));
        let caches = ctx.into_final_caches();
        interp.ext.generation_caches.borrow_mut().0 = Some(caches);
        (computed, generated, depend_files, explanation)
    };
    // Generation-time ConfigureFile/file(GENERATE) input reads are
    // cmMakefile::AddCMakeDependFile entries once generation finishes (the
    // file API observes the makefiles after generation).  During generation
    // the generators already consumed ctx.cmake_depend_files for their
    // re-run rules.
    for (dir, file) in cmake_depend_files {
        interp.makefiles[dir].list_files.push(file);
    }
    issue_diagnostics(interp, std::mem::take(&mut diagnostics));
    if !computed {
        return -1;
    }
    interp.ext.explanation = explanation;
    if interp.debug.output && !options.in_try_compile {
        // cmGlobalGenerator::Generate reports progress after each local
        // generator, with that directory as the current makefile, whose
        // call stack is its own list file. (Printed once generation has
        // finished, so error output is not interleaved the same way.)
        let dirs: Vec<(String, String)> = interp
            .makefiles
            .iter()
            .map(|mf| {
                (
                    mf.binary_dir.clone(),
                    interp.project_list_file(&mf.source_dir),
                )
            })
            .collect();
        for (binary, list) in dirs {
            interp.stdout_line(&format!(
                "-- Generating {binary}\n   Called from: [1]\t{list}"
            ));
        }
    }
    if !options.in_try_compile {
        let elapsed = start.elapsed().as_secs_f64();
        crate::commands::core::status_line(interp, &format!("Generating done ({elapsed:.1}s)"));
    }
    if let Some(file) = &options.graphviz {
        println!("Generate graphviz: {file}");
        let ctx = ctx::GenCtx::new(interp);
        graphviz::generate_graphviz(&ctx, file);
    }
    if !options.in_try_compile {
        crate::configure::check_for_unused_variables(interp);
    }
    // cmake::Generate: "Generating done" precedes the error-flag check.
    if interp.error {
        return -1;
    }
    if xcode
        && let Err(error) = interp.cache.save(
            std::path::Path::new(&interp.home_binary),
            &interp.cmake_command,
            crate::interp::VERSION,
        )
    {
        crate::configure::system_error(
            Some(interp),
            &format!("Unable to save Xcode object IDs: {error}"),
        );
        return -1;
    }
    if let Err(error) = install::write_install_index(&ctx::GenCtx::new(interp)) {
        crate::configure::system_error(
            Some(interp),
            &format!("Unable to write InstallScripts.json: {error}"),
        );
        return -1;
    }
    0
}

/// `cmGlobalGenerator::CheckTargetProperties`: report variables used in
/// link libraries or include directories that resolve to `<var>-NOTFOUND`.
pub(crate) fn check_target_properties(ctx: &ctx::GenCtx<'_>) {
    use crate::state::TargetKind;

    let interp = ctx.interp;
    let mut not_found: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for target in ctx.targets_in_order() {
        if target.kind == TargetKind::InterfaceLibrary {
            continue;
        }
        let dir = &interp.makefiles[target.makefile].source_dir;
        let mark = |uses: &mut Vec<(String, String)>, item: &str, usage: &str| {
            if item.len() > 9 && item.ends_with("-NOTFOUND") {
                let mut var = item[..item.len() - 9].to_owned();
                if interp
                    .cache
                    .entries
                    .get(&var)
                    .and_then(|entry| entry.properties.get("ADVANCED"))
                    .is_some_and(|value| crate::util::is_on(value))
                {
                    var.push_str(" (ADVANCED)");
                }
                uses.push((var, usage.to_owned()));
            }
        };
        let mut uses: Vec<(String, String)> = Vec::new();
        if let Some(libs) = target.props.get("LINK_LIBRARIES") {
            for lib in crate::util::expand_list(libs, false) {
                let name = target.name.clone();
                mark(
                    &mut uses,
                    &lib,
                    &format!("    linked by target \"{name}\" in directory {dir}"),
                );
            }
        }
        if let Some(directories) = target.props.get("INCLUDE_DIRECTORIES") {
            let stripped =
                crate::genex::preprocess(directories, crate::genex::PreprocessContext::Strip, "");
            for dir_item in crate::util::expand_list(&stripped, false) {
                mark(
                    &mut uses,
                    &dir_item,
                    &format!("   used as include directory in directory {dir}"),
                );
            }
        }
        for (var, usage) in uses {
            not_found.entry(var).or_default().push_str(&format!(
                "
{usage}"
            ));
        }
    }
    if !not_found.is_empty() {
        let mut body = String::new();
        for (var, uses) in &not_found {
            body.push_str(var);
            body.push_str(uses);
            body.push('\n');
        }
        ctx.system_error(format!(
            "The following variables are used in this project, but they are set to NOTFOUND.
Please set them or make sure they are set and tested correctly in the CMake files:
{body}"
        ));
    }
}

/// The end of `cmMakefile::DoGenerate`: list files that no longer exist
/// (or live under CMakeTmp) are transient and cannot trigger a re-run.
fn drop_transient_list_files(interp: &mut Interp) {
    let not_persistent =
        |path: &str| path.contains("CMakeTmp") || !std::path::Path::new(path).exists();
    for makefile in &mut interp.makefiles {
        makefile.output_files.retain(|path| !not_persistent(path));
        makefile.list_files.retain(|path| !not_persistent(path));
    }
    if let Some(deps) = interp.ext.misc.get("cmake-depend-files") {
        let kept: Vec<String> = crate::util::expand_list(deps, false)
            .into_iter()
            .filter(|path| !not_persistent(path))
            .collect();
        interp
            .ext
            .misc
            .insert("cmake-depend-files".to_owned(), kept.join(";"));
    }
}

/// `cmGlobalGenerator::FinalizeTargetConfiguration` +
/// `cmTarget::FinalizeTargetConfiguration`: append each directory's
/// COMPILE_DEFINITIONS to its targets and the current-dir interface
/// includes when CMAKE_INCLUDE_CURRENT_DIR_IN_INTERFACE is on.
fn finalize_target_configuration(interp: &mut Interp) {
    use crate::state::TargetKind;
    let keys: Vec<String> = interp.ext.target_order.clone();
    for key in keys {
        let Some(target) = interp.ext.targets.get(&key) else {
            continue;
        };
        if target.kind == TargetKind::GlobalTarget {
            continue;
        }
        // cmTarget::FinalizeTargetConfiguration: CheckLinkLibraryPattern —
        // a raw internal tag (<LINK_LIBRARY:...>, </LINK_LIBRARY:...>,
        // <LINK_GROUP:...>, </LINK_GROUP:...>) appearing as a whole item in
        // LINK_LIBRARIES, INTERFACE_LINK_LIBRARIES or
        // INTERFACE_LINK_LIBRARIES_DIRECT is a FATAL_ERROR at the entry's
        // backtrace, and the target's remaining finalize work is skipped.
        let mut issues = Vec::new();
        for property in [
            "LINK_LIBRARIES",
            "INTERFACE_LINK_LIBRARIES",
            "INTERFACE_LINK_LIBRARIES_DIRECT",
        ] {
            let Some(entries) = target.provenance.get(property) else {
                continue;
            };
            for (value, backtrace) in entries {
                for item in crate::util::expand_list(value, false) {
                    let Some(kind) = link_tag(&item) else {
                        continue;
                    };
                    issues.push((
                        format!("Property {property} contains the invalid item \"{item}\". The {property} property may contain the generator-expression \"$<LINK_{kind}:...>\" which may be used to specify how the libraries are linked."),
                        backtrace.clone(),
                    ));
                }
            }
        }
        let invalid = !issues.is_empty();
        let imported = target.imported;
        let dir = target.makefile;
        let kind = target.kind;
        let exports = target
            .props
            .get("ENABLE_EXPORTS")
            .is_some_and(crate::util::is_on);
        for (message, backtrace) in issues {
            interp.issue_at(
                crate::messages::MessageType::FatalError,
                &message,
                &backtrace,
            );
        }
        if invalid || imported {
            continue;
        }
        // AppendBuildInterfaceIncludes
        let interface_includes = matches!(
            kind,
            TargetKind::SharedLibrary
                | TargetKind::StaticLibrary
                | TargetKind::ModuleLibrary
                | TargetKind::InterfaceLibrary
        ) || (kind == TargetKind::Executable && exports);
        let include_current = interp
            .dir_final_vars
            .get(dir)
            .and_then(|vars| vars.get("CMAKE_INCLUDE_CURRENT_DIR_IN_INTERFACE").flatten())
            .is_some_and(crate::util::is_on);
        let definitions =
            crate::commands::target::directory_entries(interp, dir, "COMPILE_DEFINITIONS");
        let binary = interp.makefiles[dir].binary_dir.clone();
        let source = interp.makefiles[dir].source_dir.clone();
        let Some(target) = interp.ext.targets.get_mut(&key) else {
            continue;
        };
        if interface_includes && include_current {
            let value = format!("$<BUILD_INTERFACE:{binary};{source}>");
            target
                .props
                .append("INTERFACE_INCLUDE_DIRECTORIES", &value, false);
            target
                .provenance
                .entry("INTERFACE_INCLUDE_DIRECTORIES".into())
                .or_default()
                .push((value, Vec::new()));
        }
        if kind == TargetKind::InterfaceLibrary {
            continue;
        }
        for (value, backtrace) in definitions {
            if value.is_empty() {
                continue;
            }
            target.props.append("COMPILE_DEFINITIONS", &value, false);
            target
                .provenance
                .entry("COMPILE_DEFINITIONS".into())
                .or_default()
                .push((value, backtrace));
        }
    }
}

/// `CheckLinkLibraryPattern`'s tag shape: `</?LINK_(LIBRARY|GROUP):[^;>]*>`
/// as a whole list item (entries are expanded first, so `;` cannot occur).
/// Returns the `LIBRARY`/`GROUP` kind used by the diagnostic.
fn link_tag(item: &str) -> Option<&'static str> {
    let body = item.strip_prefix('<')?.strip_suffix('>')?;
    let body = body.strip_prefix('/').unwrap_or(body);
    let (kind, rest) = body.strip_prefix("LINK_")?.split_once(':')?;
    if rest.contains('>') {
        return None;
    }
    match kind {
        "LIBRARY" => Some("LIBRARY"),
        "GROUP" => Some("GROUP"),
        _ => None,
    }
}

/// `cmLocalGenerator::ExpandCustomCommandOutputGenex` (single config): the
/// unique full paths of a genex custom command output.
fn expand_output_genex(
    interp: &Interp,
    dir: usize,
    output: &str,
    backtrace: &[crate::messages::Frame],
) -> Result<Vec<String>, String> {
    let ctx = ctx::GenCtx::new(interp);
    let binary = &interp.makefiles[dir].binary_dir;
    let mut paths: Vec<String> = Vec::new();
    // GetGeneratorConfigs(IncludeEmptyConfig) of the command's directory:
    // every configuration's paths, deduplicated in first-seen order.
    for config in &ctx.for_directory(dir).configs {
        let view = ctx.for_config(config);
        // cmLocalGenerator::ExpandCustomCommandOutputPaths evaluates the
        // whole output as one generator expression (no OUTPUT_CONFIG
        // stripping).
        let value = view.genex_output(output, dir, backtrace);
        if let Some(message) = view.errors.borrow().first().map(|d| d.text().to_owned()) {
            return Err(message);
        }
        for path in crate::util::expand_list(&value, false) {
            let path = crate::util::collapse_full_path(&path, binary);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    Ok(paths)
}

/// `cmGlobalGenerator::AddBuildDatabaseTargets` +
/// `cmGlobalGenerator::AddMergeTarget`: the reserved-name checks, utility
/// targets, and merge commands for `CMAKE_EXPORT_BUILD_DATABASE`. The merge
/// commands are `GeneratorActionWhen::AfterGeneratorTargets` actions —
/// recorded in `ext.build_database_merges` and resolved by
/// [`run_build_database_actions`] once every generator target (including
/// synthetic C++ module targets) has registered its database path.
/// Without the experimental gate upstream fails generation silently
/// (`return {};`), which is mirrored.
/// Reports diagnostics a generation context collected.
pub(crate) fn issue_diagnostics(interp: &mut Interp, diagnostics: Vec<ctx::Diagnostic>) {
    for diagnostic in diagnostics {
        match diagnostic {
            ctx::Diagnostic::Message(kind, backtrace, message) => {
                interp.issue_at(kind, &message, &backtrace);
            }
            // `cmSystemTools::Error`: printed without any location or
            // reflow, and marks the generation failed.
            ctx::Diagnostic::Bare(message) => {
                interp.error = true;
                interp.stderr_line(&format!("CMake Error: {message}"));
            }
            ctx::Diagnostic::Plain(message) => interp.stderr_line(&message),
        }
    }
}

fn check_build_database_targets(interp: &mut Interp) -> bool {
    enum Gate {
        Skip,
        Fail,
        Run,
    }
    let (gate, configs, diagnostics) = {
        let ctx = ctx::GenCtx::new(interp);
        let requested = ctx
            .var(0, "CMAKE_EXPORT_BUILD_DATABASE")
            .is_some_and(|value| crate::util::is_on(&value));
        let gate = if !requested {
            Gate::Skip
        } else if !ctx.experimental_enabled(0, "ExportBuildDatabase") {
            Gate::Fail
        } else {
            Gate::Run
        };
        // cmMakefile::GetGeneratorConfigs(ExcludeEmptyConfig).
        let configs = ctx
            .configs
            .iter()
            .filter(|config| !config.is_empty())
            .cloned()
            .collect::<Vec<_>>();
        // The experimental feature's author warning.
        let diagnostics = std::mem::take(&mut *ctx.errors.borrow_mut());
        (gate, configs, diagnostics)
    };
    issue_diagnostics(interp, diagnostics);
    match gate {
        Gate::Skip => return true,
        Gate::Fail => return false,
        Gate::Run => {}
    }

    // cmGlobalGenerator::CheckReservedTargetName{,Prefix} over the target
    // search index: the targets that are not imported or are imported
    // globally (cmGlobalGenerator::IndexTarget).
    const REASON: &str = "when exporting build databases are enabled";
    let mut ok = true;
    let mut reserved: Vec<(String, Vec<crate::messages::Frame>)> = Vec::new();
    for target in interp.ext.targets.values() {
        if (!target.imported || target.imported_global)
            && target.name.starts_with("cmake_build_database-")
        {
            reserved.push((target.name.clone(), target.backtrace.clone()));
        }
    }
    // The reserved names are checked first, and stop before the prefixes.
    if let Some((_, target)) = crate::state::find_target_entry(interp, "cmake_build_database") {
        let backtrace = target.backtrace.clone();
        interp.issue_at(
            crate::messages::MessageType::FatalError,
            &format!("The target name \"cmake_build_database\" is reserved {REASON}."),
            &backtrace,
        );
        return false;
    }
    // The prefix check walks the name-sorted target search index.
    reserved.sort_by(|(a, _), (b, _)| a.cmp(b));
    for (name, backtrace) in reserved {
        interp.issue_at(
            crate::messages::MessageType::FatalError,
            &format!("The target name \"{name}\" is reserved {REASON}."),
            &backtrace,
        );
        ok = false;
    }
    if !ok {
        return false;
    }

    // cmGlobalGenerator::SupportsBuildDatabase: only the Ninja generators
    // implement build-database merging.  Other generators still validate
    // reserved names but do not create the merge utility targets.
    if !matches!(
        interp.get_def("CMAKE_GENERATOR"),
        Some("Ninja" | "Ninja Multi-Config")
    ) {
        return true;
    }

    let home_binary = interp.home_binary.clone();

    // cmGlobalGenerator::AddMergeTarget.
    let add_merge_target = |interp: &mut Interp,
                            name: &str,
                            comment: String,
                            output: String,
                            inputs: crate::state::BuildDatabaseInputs| {
        // ModuleCompilationDatabaseCommandAction: the merge runs after
        // generator targets so its input list sees every registered path.
        crate::commands::target::mark_generated(interp, 0, &output);
        interp
            .ext
            .build_database_merges
            .push(crate::state::BuildDatabaseMerge {
                comment,
                output: output.clone(),
                inputs,
            });

        // ModuleCompilationDatabaseTargetAction: a utility target whose
        // custom command only depends on the merge output.
        // cmMakefile::AddNewUtilityTarget(name, true) on the top directory
        // at generate time: its final variables initialize the properties.
        let key = interp.with_final_directory(0, |interp| {
            let key = crate::commands::target::create_target(
                interp,
                name,
                crate::state::TargetKind::Utility,
                false,
                false,
            );
            interp
                .ext
                .targets
                .get_mut(&key)
                .expect("build database target")
                .props
                .set("EXCLUDE_FROM_ALL", "TRUE".to_owned());
            key
        });
        let backtrace = target::directory_backtrace(&ctx::GenCtx::new(interp), 0);
        let command = crate::state::CustomCommand {
            makefile: 0,
            depends: vec![output],
            working_directory: home_binary.clone(),
            backtrace,
            ..Default::default()
        };
        interp
            .ext
            .generator_actions
            .push(crate::state::GeneratorAction::Utility {
                target: key,
                command,
            });
    };

    // Per-configuration targets, per language.
    for config in &configs {
        let mut all_config_paths = Vec::new();
        for &lang in MODULE_DATABASE_LANGUAGES {
            let comment = format!("Combining module command databases for {lang} and {config}");
            let output = format!("{home_binary}/build_database_{lang}_{config}.json");
            add_merge_target(
                interp,
                &format!("cmake_build_database-{lang}-{config}"),
                comment,
                output.clone(),
                crate::state::BuildDatabaseInputs::PerConfig {
                    config: config.clone(),
                    lang: (*lang).to_owned(),
                },
            );
            all_config_paths.push(output);
        }
        let comment = format!("Combining module command databases for {config}");
        let output = format!("{home_binary}/build_database_{config}.json");
        add_merge_target(
            interp,
            &format!("cmake_build_database-{config}"),
            comment,
            output,
            crate::state::BuildDatabaseInputs::List(all_config_paths),
        );
    }

    // Per-language targets across all configurations.
    let mut all_config_paths = Vec::new();
    for &lang in MODULE_DATABASE_LANGUAGES {
        let comment = format!("Combining module command databases for {lang}");
        let output = format!("{home_binary}/build_database_{lang}.json");
        add_merge_target(
            interp,
            &format!("cmake_build_database-{lang}"),
            comment,
            output.clone(),
            crate::state::BuildDatabaseInputs::PerLanguage {
                lang: (*lang).to_owned(),
            },
        );
        all_config_paths.push(output);
    }

    // The overall target.
    add_merge_target(
        interp,
        "cmake_build_database",
        "Combining all module command databases".to_owned(),
        format!("{home_binary}/build_database.json"),
        crate::state::BuildDatabaseInputs::List(all_config_paths),
    );

    true
}

/// The `GeneratorActionWhen::AfterGeneratorTargets` pass: each generator
/// target's constructor registers its build-database path
/// (`cmGeneratorTarget::BuildDatabasePath` +
/// `cmGlobalGenerator::AddBuildDatabaseFile`), then the merge command
/// actions attach their custom commands.
fn run_build_database_actions(
    interp: &mut Interp,
    expand: &mut crate::commands::custom_actions::ExpandOutputGenex,
) {
    let mut registrations: Vec<(usize, String, String)> = Vec::new();
    let diagnostics = {
        let ctx = ctx::GenCtx::new(interp);
        let configs: Vec<&String> = ctx
            .configs
            .iter()
            .filter(|config| !config.is_empty())
            .collect();
        for key in &interp.ext.target_order {
            let Some(target) = interp.ext.targets.get(key) else {
                continue;
            };
            // cmGeneratorTarget::BuildDatabasePath for the CXX language.
            if !target
                .props
                .get("EXPORT_BUILD_DATABASE")
                .is_some_and(crate::util::is_on)
                || !ctx.experimental_enabled(target.makefile, "ExportBuildDatabase")
            {
                continue;
            }
            let support = target::support_directory(&ctx, target);
            for config in &configs {
                // `GetSupportDirectory()` plus the configuration only for
                // multi-config generators.
                let path = if ctx.multi_config && !config.is_empty() {
                    format!("{support}/{config}/CXX_build_database.json")
                } else {
                    format!("{support}/CXX_build_database.json")
                };
                registrations.push((target.makefile, (*config).clone(), path));
            }
        }
        // The experimental feature's author warning.
        std::mem::take(&mut *ctx.errors.borrow_mut())
    };
    issue_diagnostics(interp, diagnostics);
    for (dir, config, path) in registrations {
        crate::commands::target::mark_generated(interp, dir, &path);
        interp
            .ext
            .per_config_module_dbs
            .entry(config)
            .or_default()
            .entry("CXX".to_owned())
            .or_default()
            .push(path.clone());
        interp
            .ext
            .per_language_module_dbs
            .entry("CXX".to_owned())
            .or_default()
            .push(path);
    }

    // ModuleCompilationDatabaseCommandAction for each merge target.
    let merges = std::mem::take(&mut interp.ext.build_database_merges);
    let cmake = interp.cmake_command.clone();
    let home_binary = interp.home_binary.clone();
    for merge in merges {
        let inputs = match merge.inputs {
            crate::state::BuildDatabaseInputs::PerConfig { config, lang } => interp
                .ext
                .per_config_module_dbs
                .get(&config)
                .and_then(|langs| langs.get(&lang))
                .cloned()
                .unwrap_or_default(),
            crate::state::BuildDatabaseInputs::PerLanguage { lang } => interp
                .ext
                .per_language_module_dbs
                .get(&lang)
                .cloned()
                .unwrap_or_default(),
            crate::state::BuildDatabaseInputs::List(list) => list,
        };
        let mut command = crate::state::CustomCommand {
            makefile: 0,
            ..Default::default()
        };
        command.command_lines = vec![
            [
                cmake.clone(),
                "-E".to_owned(),
                "cmake_module_compile_db".to_owned(),
                "merge".to_owned(),
                "-o".to_owned(),
                merge.output.clone(),
            ]
            .into_iter()
            .chain(inputs.iter().cloned())
            .collect(),
        ];
        command.outputs = vec![merge.output];
        if !inputs.is_empty() {
            command.main_dependency = inputs[0].clone();
        }
        // cmCustomCommand::SetDepends re-inserts the existing main
        // dependency at the head of the list, so `inputs[0]` is duplicated.
        command.depends = inputs
            .iter()
            .take(1)
            .cloned()
            .chain(inputs.iter().cloned())
            .collect();
        command.working_directory = home_binary.clone();
        command.comment = Some(merge.comment);
        command.depends_explicit_only = true;
        crate::commands::custom_actions::run_action(
            interp,
            expand,
            crate::state::GeneratorAction::Output {
                command,
                replace: false,
            },
        );
    }
}

/// The languages `cmGlobalGenerator::AddBuildDatabaseTargets` merges
/// module compilation databases for.
const MODULE_DATABASE_LANGUAGES: &[&str] = &["CXX"];

/// `cmGlobalGenerator::ComputeTargetOrder`: the global `TargetOrderIndex`,
/// assigned walking every local generator's targets in order, dependencies
/// first (a post-order index reserved before the dependencies are visited).
pub(crate) fn target_order_index(ctx: &ctx::GenCtx) -> std::collections::HashMap<String, usize> {
    fn visit(
        ctx: &ctx::GenCtx,
        key: &str,
        order: &mut std::collections::HashMap<String, Option<usize>>,
        index: &mut usize,
    ) {
        if order.contains_key(key) {
            return;
        }
        order.insert(key.to_owned(), None);
        if let Some(target) = ctx.interp.ext.targets.get(key) {
            for depend in link::target_depends(ctx, target).iter() {
                visit(ctx, &depend.key, order, index);
            }
        }
        order.insert(key.to_owned(), Some(*index));
        *index += 1;
    }
    let mut order = std::collections::HashMap::new();
    let mut index = 0;
    for makefile in &ctx.interp.makefiles {
        for key in &makefile.targets {
            visit(ctx, key, &mut order, &mut index);
        }
    }
    order
        .into_iter()
        .filter_map(|(key, index)| Some((key, index?)))
        .collect()
}
