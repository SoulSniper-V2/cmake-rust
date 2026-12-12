//! Generate translation units for public and interface header sets.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::ctx::{Diagnostic, GenCtx};
use super::target::{
    directory_backtrace, evaluate_file_set, source_language, source_prop, sources,
};
use crate::commands::target::{create_target, directory_entries, get_or_create_source};
use crate::commands::targets::add_global_link_information;
use crate::interp::Interp;
use crate::policy::{PolicyStatus, index_of};
use crate::state::{Target, TargetKind};
use crate::util::{expand_list, is_on_opt};

const AGGREGATE: &str = "all_verify_interface_header_sets";

/// `cmGlobalGenerator::AddHeaderSetVerification`.
pub(super) fn add_targets(interp: &mut Interp) -> bool {
    let (plans, diagnostics, failed) = {
        let ctx = GenCtx::new(interp);
        let mut plans = Vec::new();
        for key in interp.makefiles.iter().flat_map(|mf| &mf.targets) {
            let target = &interp.ext.targets[key];
            if !is_on_opt(target.props.get("VERIFY_INTERFACE_HEADER_SETS"))
                || !(matches!(
                    target.kind,
                    TargetKind::StaticLibrary
                        | TargetKind::SharedLibrary
                        | TargetKind::UnknownLibrary
                        | TargetKind::ObjectLibrary
                        | TargetKind::InterfaceLibrary
                ) || target.kind == TargetKind::Executable
                    && is_on_opt(target.props.get("ENABLE_EXPORTS")))
            {
                continue;
            }
            // The file sets are evaluated in the configurations of the
            // target's own directory.
            if let Some(headers) = verification_sources(&ctx.for_directory(target.makefile), target)
            {
                if !headers.is_empty() {
                    plans.push((key.clone(), headers));
                }
            } else {
                break;
            }
        }
        let failed = ctx.has_error();
        (plans, ctx.errors.take(), failed)
    };
    for diagnostic in diagnostics {
        match diagnostic {
            Diagnostic::Message(kind, backtrace, text) => interp.issue_at(kind, &text, &backtrace),
            Diagnostic::Bare(text) => crate::configure::system_error(Some(interp), &text),
            Diagnostic::Plain(text) => interp.stderr_line(&text),
        }
    }
    if failed {
        return false;
    }
    for (key, headers) in plans {
        let original = &interp.ext.targets[&key];
        let dir = original.makefile;
        let original_name = original.name.clone();
        let mut policies = original.policies.clone();
        policies.set(index_of("CMP0119").unwrap(), PolicyStatus::New);
        let name = format!("{original_name}_verify_interface_header_sets");
        // cmMakefile::AddLibrary(..., excludeFromAll = true) in the target's
        // directory, at generate time: the target's constructor initializes
        // its properties from the directory's final variables.
        let verify_key = interp.with_final_directory(dir, |interp| {
            let key = create_target(interp, &name, TargetKind::ObjectLibrary, false, false);
            let verify = interp.ext.targets.get_mut(&key).expect("verify target");
            verify.props.set("EXCLUDE_FROM_ALL", "TRUE".to_owned());
            verify.policies = policies;
            add_global_link_information(interp, &key);
            let verify = interp.ext.targets.get_mut(&key).expect("verify target");
            let backtrace = verify.backtrace.clone();
            verify.insert_entry("LINK_LIBRARIES", &original_name, &backtrace, false);
            for prop in [
                "AUTOMOC",
                "AUTORCC",
                "AUTOUIC",
                "UNITY_BUILD",
                "CXX_SCAN_FOR_MODULES",
            ] {
                verify.props.set(prop, "OFF".to_owned());
            }
            verify
                .props
                .set("DISABLE_PRECOMPILE_HEADERS", "ON".to_owned());
            key
        });
        // FinalizeTargetConfiguration: the directory's compile definitions.
        for (value, trace) in directory_entries(interp, dir, "COMPILE_DEFINITIONS") {
            interp
                .ext
                .targets
                .get_mut(&verify_key)
                .expect("verify target")
                .insert_entry("COMPILE_DEFINITIONS", &value, &trace, false);
        }
        let backtrace = interp.ext.targets[&verify_key].backtrace.clone();
        for ((header, language), configs) in headers {
            let extension = if language == "C" { "c" } else { "cxx" };
            let file = format!(
                "{}/{name}/{header}.{extension}",
                interp.makefiles[dir].binary_dir
            );
            let content = format!(
                "/* NOLINTNEXTLINE(misc-header-include-cycle,misc-include-cleaner) */\n#include <{header}> /* IWYU pragma: associated */\n"
            );
            if let Err(error) = crate::fsutil::write_if_different(Path::new(&file), &content) {
                interp.issue_at(
                    crate::messages::MessageType::FatalError,
                    &format!("Cannot write header verification source \"{file}\": {error}"),
                    &backtrace,
                );
                return false;
            }
            get_or_create_source(interp, dir, &file)
                .props
                .set("LANGUAGE", language);
            let source =
                if configs.len() == interp.ext.gen_configs.len() || !interp.ext.multi_config {
                    file
                } else {
                    format!("$<$<CONFIG:{}>:{}>", configs.join(","), file)
                };
            interp
                .ext
                .targets
                .get_mut(&verify_key)
                .expect("verify target")
                .insert_entry("SOURCES", &source, &backtrace, false);
        }
        if !interp.ext.targets.contains_key(AGGREGATE) {
            // cmMakefile::AddNewUtilityTarget on the top directory.
            interp.with_final_directory(0, |interp| {
                let key = create_target(interp, AGGREGATE, TargetKind::Utility, false, false);
                interp
                    .ext
                    .targets
                    .get_mut(&key)
                    .expect("aggregate target")
                    .props
                    .set("EXCLUDE_FROM_ALL", "TRUE".to_owned());
            });
        }
        interp
            .ext
            .targets
            .get_mut(AGGREGATE)
            .unwrap()
            // cmTarget::AddUtility: not a codegen dependency.
            .add_utility_dependency(&name, &[]);
    }
    true
}

// A translation unit shared by multiple configurations is written once.
type VerificationSources = BTreeMap<(String, String), Vec<String>>;

/// `cmGeneratorTarget::GenerateHeaderSetVerificationFile`: explicit header
/// LANGUAGE wins; otherwise use C++ over C, first from the target's sources
/// and then from the languages enabled in the project.
fn verification_sources(ctx: &GenCtx, target: &Target) -> Option<VerificationSources> {
    let available = expand_list(
        target
            .props
            .get("INTERFACE_HEADER_SETS")
            .unwrap_or_default(),
        false,
    );
    let mut requested: BTreeSet<_> = expand_list(
        target
            .props
            .get("INTERFACE_HEADER_SETS_TO_VERIFY")
            .unwrap_or_default(),
        false,
    )
    .into_iter()
    .collect();
    let verify_all = requested.is_empty();
    let sets: Vec<_> = available
        .iter()
        .filter(|name| verify_all || requested.remove(*name))
        .collect();
    if !requested.is_empty() {
        ctx.error(
            directory_backtrace(ctx, target.makefile),
            format!(
                "Property INTERFACE_HEADER_SETS_TO_VERIFY of target \"{}\" contained the following header sets that are nonexistent or not INTERFACE:\n  {}",
                target.name,
                requested.into_iter().collect::<Vec<_>>().join("\n  ")
            ),
        );
        return None;
    }
    let dir = target.makefile;
    let property = |path: &str, prop: &str| source_prop(ctx, dir, path, prop);
    let mut fallback = None;
    let mut result = VerificationSources::new();
    for config in &ctx.configs {
        let view = ctx.for_config(config);
        for &name in &sets {
            let Some(set) = target.file_sets.get(name) else {
                continue;
            };
            for (path, relative, _) in evaluate_file_set(&view, target, set) {
                if is_on_opt(property(&path, "SKIP_LINTING").as_deref()) {
                    continue;
                }
                let mut language = source_language(ctx, &path, &property);
                if language.is_empty() {
                    language = fallback
                        .get_or_insert_with(|| {
                            let mut languages = BTreeSet::new();
                            for config in &ctx.configs {
                                for item in sources(ctx, target, config).iter() {
                                    let lang = source_language(ctx, &item.path, &property);
                                    if matches!(lang.as_str(), "C" | "CXX") {
                                        languages.insert(lang);
                                    }
                                }
                            }
                            if languages.is_empty() {
                                languages.extend(ctx.interp.langs.enabled.iter().cloned());
                            }
                            ["CXX", "C"]
                                .into_iter()
                                .find(|lang| languages.contains(*lang))
                                .unwrap_or_default()
                                .to_owned()
                        })
                        .clone();
                }
                if matches!(language.as_str(), "C" | "CXX") {
                    let active = result.entry((relative, language)).or_default();
                    if active.last() != Some(config) {
                        active.push(config.clone());
                    }
                }
            }
        }
    }
    Some(result)
}
