//! `cmExtraSublimeTextGenerator`: `<project>.sublime-project` files.

use super::{GeneratorTarget, Shared, write_file};
use crate::generator::ctx::GenCtx;
use crate::generator::ninja::GlobalTarget;
use crate::state::{Target, TargetKind};
use crate::util;

/// `cmExtraSublimeTextGenerator::BuildMakeCommand`.
fn build_make_command(s: &Shared, make: &str, makefile: &str, target: &str) -> String {
    let mut command = format!("\"{make}\"");
    let generator = s.var_safe(0, "CMAKE_GENERATOR");
    if generator == "Ninja" {
        let makefile_name = crate::commands::sysinfo::convert_to_unix_output_path(makefile);
        command += ", \"-f\", \"";
        command += &makefile_name;
        command += "\"";
        command += &format!(", \"{target}\"");
    } else {
        let makefile_name = crate::commands::sysinfo::convert_to_unix_output_path(makefile);
        command += &format!(", \"-f\", \"{makefile_name}\", \"{target}\"");
    }
    command
}

/// `cmExtraSublimeTextGenerator::AppendTarget`. The source-file flag map
/// it computes is never written, but computing it reports diagnostics.
fn append_target(
    s: &Shared,
    out: &mut String,
    target_name: &str,
    dir: usize,
    target: Option<&Target>,
    make: &str,
    first_target: bool,
) {
    if let Some(target) = target {
        let config = s.var_safe(dir, "CMAKE_BUILD_TYPE");
        for source in s.target_sources(target, &config).iter() {
            let properties = crate::commands::target::find_known_source(
                s.ctx.interp,
                target.makefile,
                &source.path,
            )
            .map(|index| {
                s.ctx.interp.ext.sources[&target.makefile][index]
                    .props
                    .clone()
            })
            .unwrap_or_default();
            crate::generator::flags::evaluate_extra_object_flags(
                s.ctx,
                target,
                &config,
                source,
                &properties,
            );
        }
    }
    let makefile_name = if s.var_safe(0, "CMAKE_GENERATOR") == "Ninja" {
        "build.ninja"
    } else {
        "Makefile"
    };
    if !first_target {
        out.push_str(",\n\t");
    }
    out.push_str("\t{\n\t\t\t\"name\": \"");
    out.push_str(&s.project_name(dir));
    out.push_str(" - ");
    out.push_str(target_name);
    out.push_str("\",\n");
    out.push_str("\t\t\t\"cmd\": [");
    out.push_str(&build_make_command(s, make, makefile_name, target_name));
    out.push_str("],\n");
    out.push_str("\t\t\t\"working_dir\": \"${project_path}\",\n");
    out.push_str(
        "\t\t\t\"file_regex\": \"^(..[^:]*)(?::|\\\\()([0-9]+)(?::|\\\\))(?:([0-9]+):)?\\\\s*(.*)\"\n",
    );
    out.push_str("\t\t}");
}

/// `cmExtraSublimeTextGenerator::AppendAllTargets`.
fn append_all_targets(s: &Shared, out: &mut String, lgs: &[usize], make: &str) {
    if !lgs.is_empty() {
        append_target(s, out, "all", lgs[0], None, make, true);
        append_target(s, out, "clean", lgs[0], None, make, false);
    }
    for &dir in lgs {
        for entry in s.generator_targets(dir) {
            let target = match entry {
                GeneratorTarget::Target(target) => target,
                // Only the top-level directory's global targets.
                GeneratorTarget::Global(name) => {
                    if s.binary_dir(dir) == s.home_binary() {
                        append_target(s, out, name, dir, None, make, false);
                    }
                    continue;
                }
            };
            match target.kind {
                // Only the global targets from the top-level directory
                // (lg->GetCurrentBinaryDirectory() is the home output
                // directory).
                TargetKind::GlobalTarget if s.binary_dir(dir) == s.home_binary() => {
                    append_target(s, out, &target.name, dir, None, make, false);
                }
                TargetKind::GlobalTarget => {}
                TargetKind::Utility => {
                    let name = &target.name;
                    if (name.starts_with("Nightly") && name != "Nightly")
                        || (name.starts_with("Continuous") && name != "Continuous")
                        || (name.starts_with("Experimental") && name != "Experimental")
                    {
                        continue;
                    }
                    append_target(s, out, name, dir, None, make, false);
                }
                TargetKind::Executable
                | TargetKind::StaticLibrary
                | TargetKind::SharedLibrary
                | TargetKind::ModuleLibrary
                | TargetKind::ObjectLibrary => {
                    append_target(s, out, &target.name, dir, Some(target), make, false);
                    let fast = format!("{}/fast", target.name);
                    append_target(s, out, &fast, dir, Some(target), make, false);
                }
                _ => {}
            }
        }
    }
}

/// `cmExtraSublimeTextGenerator::Generate` + `CreateNewProjectFile`.
pub fn generate(ctx: &GenCtx, globals: &[GlobalTarget]) {
    let s = Shared::new(ctx, globals);
    let exclude_build_folder = s
        .var(0, "CMAKE_SUBLIME_TEXT_2_EXCLUDE_BUILD_TREE")
        .is_some_and(|v| util::is_on(&v));
    let env_settings = s.var_safe(0, "CMAKE_SUBLIME_TEXT_2_ENV_SETTINGS");

    for (_, lgs) in s.project_map() {
        let dir = lgs[0];
        let output_dir = s.binary_dir(dir);
        let project_name = s.project_name(dir);
        let filename = format!("{output_dir}/{project_name}.sublime-project");

        let mut out = String::new();
        out.push_str("{\n\t\"folders\":\n\t[\n\t");
        // `lgs[0]->GetBinaryDirectory()` / `GetSourceDirectory()` are the
        // top-level directories, also for a sub-project's file.
        let source_root_relative = s.system_relative_path(s.home_binary(), s.home_source());
        if !source_root_relative.is_empty() {
            out.push_str("\t{\n\t\t\t\"path\": \"");
            out.push_str(&source_root_relative);
            out.push('"');
            let output_relative = s.system_relative_path(s.home_source(), s.home_binary());
            if !output_relative.is_empty()
                && (output_relative.len() < 3 || !output_relative.starts_with("../"))
                && exclude_build_folder
            {
                out.push_str(",\n\t\t\t\"folder_exclude_patterns\": [\"");
                out.push_str(&output_relative);
                out.push_str("\"]");
            }
        } else {
            out.push_str("\t{\n\t\t\t\"path\": \"./\"");
        }
        out.push_str("\n\t\t}");
        out.push_str("\n\t]");
        out.push_str(",\n\t\"build_systems\":\n\t[\n\t");

        let make = s.var_safe(dir, "CMAKE_MAKE_PROGRAM");
        append_all_targets(&s, &mut out, &lgs, &make);
        out.push_str("\n\t]");

        let system_name = s.var_safe(dir, "CMAKE_SYSTEM_NAME");
        if !env_settings.is_empty() {
            out.push(',');
            out.push_str("\n\t\"env\":\n\t{\n\t\t");
            out.push_str(&system_name);
            out.push_str(":\n\t\t{");
            for token in util::expand_list(&env_settings, false) {
                if let Some((var_name, var_value)) = token.split_once('=') {
                    out.push_str("\n\t\t\t\"");
                    out.push_str(var_name);
                    out.push_str("\":\"");
                    out.push_str(var_value);
                    out.push('"');
                } else {
                    s.ctx.error(
                        s.ctx.dir_backtrace(dir),
                        format!(
                            "Could not parse Env Vars specified in \"CMAKE_SUBLIME_TEXT_2_ENV_SETTINGS\", corrupted string {token}"
                        ),
                    );
                }
            }
            out.push_str("\n\t\t}\n\t}");
        }
        out.push_str("\n}");
        write_file(&filename, &out);
    }
}
