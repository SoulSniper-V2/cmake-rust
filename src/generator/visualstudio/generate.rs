//! Generation entry point for the Visual Studio generator family.

use std::collections::BTreeMap;

use md5::{Digest, Md5};

use super::project::{ProjectWriter, UtilityRule, VsTarget};
use super::sln::{SlnProject, write_solution};
use super::{VsGeneratorState, write_if_different};
use crate::generator::ctx::GenCtx;
use crate::state::{Target, TargetKind};

pub fn generate(ctx: &GenCtx) -> std::io::Result<()> {
    let Some(state) = ctx.interp.ext.visual_studio.clone() else {
        return Ok(());
    };
    let configs = if ctx.configs.is_empty() {
        vec!["Debug".to_owned()]
    } else {
        ctx.configs.clone()
    };
    write_stamps(ctx)?;
    let writer = ProjectWriter {
        ctx,
        state: &state,
        configs: &configs,
    };
    let root_bin = ctx.interp.home_binary.clone();

    let mut normal = Vec::new();
    for target in ctx.targets_in_order() {
        if target.imported || target.alias_of.is_some() || target.synthetic {
            continue;
        }
        if !matches!(
            target.kind,
            TargetKind::Executable
                | TargetKind::StaticLibrary
                | TargetKind::SharedLibrary
                | TargetKind::ModuleLibrary
                | TargetKind::ObjectLibrary
                | TargetKind::Utility
        ) {
            continue;
        }
        let dir = ctx.interp.makefiles[target.makefile].binary_dir.clone();
        normal.push(VsTarget::new(ctx, &target.name, Some(target), dir));
    }

    let zero = (!ctx.is_per_config_false("CMAKE_SUPPRESS_REGENERATION"))
        .then(|| VsTarget::new(ctx, "ZERO_CHECK", None, root_bin.clone()));
    let all_build = VsTarget::new(ctx, "ALL_BUILD", None, root_bin.clone());
    let testing = ctx.var_safe(0, "CMAKE_TESTING_ENABLED") == "1"
        || ctx.interp.ext.tests.iter().any(|t| !t.name.is_empty());
    let run_tests = testing.then(|| VsTarget::new(ctx, "RUN_TESTS", None, root_bin.clone()));
    let install = (!ctx.var_safe(0, "CMAKE_SKIP_INSTALL_RULES").eq("1")
        && ctx.interp.makefiles.iter().any(|mf| {
            std::path::Path::new(&format!("{}/cmake_install.cmake", mf.binary_dir)).exists()
        }))
    .then(|| VsTarget::new(ctx, "INSTALL", None, root_bin.clone()));

    let mut projects: Vec<&VsTarget> = Vec::new();
    if let Some(z) = &zero {
        projects.push(z);
    }
    projects.push(&all_build);
    if let Some(i) = &install {
        projects.push(i);
    }
    if let Some(r) = &run_tests {
        projects.push(r);
    }
    for target in &normal {
        projects.push(target);
    }

    // Write normal targets.  Their references are ordered by name, with
    // ZERO_CHECK first because uppercase letters precede lowercase target
    // names in upstream's OrderedTargetDependSet.
    for project in &normal {
        let target = project.target.expect("normal");
        let mut refs = Vec::new();
        if let Some(z) = &zero {
            refs.push(z.clone());
        }
        for dep in crate::generator::link::target_graph::direct_depends(ctx, target).iter() {
            if let Some(candidate) = normal.iter().find(|candidate| {
                candidate
                    .target
                    .is_some_and(|t| ctx.target_key(t) == dep.key || t.name == dep.key)
            }) && candidate.name != project.name
                && !refs.iter().any(|r: &VsTarget| r.name == candidate.name)
            {
                refs.push(candidate.clone());
            }
        }
        refs.sort_by(|a, b| a.name.cmp(&b.name));
        refs.dedup_by(|a, b| a.name == b.name);
        writer.write_target(project, &refs)?;
    }

    let inputs = list_inputs(ctx);
    if let Some(z) = &zero {
        let stamp = format!("{}/CMakeFiles/generate.stamp", root_bin);
        let rule_file = rule_path(&root_bin, &stamp);
        write_rule_file(&rule_file)?;
        writer.write_utility(
            z,
            &[],
            None,
            UtilityRule::RegenerateZero {
                rule_file,
                inputs: inputs.clone(),
            },
        )?;
    }
    let mut all_refs = Vec::new();
    if let Some(z) = &zero {
        all_refs.push(z.clone());
    }
    for target in &normal {
        if target
            .target
            .is_some_and(|t| !matches!(t.kind, TargetKind::Utility))
        {
            all_refs.push(target.clone());
        }
    }
    all_refs.sort_by(|a, b| a.name.cmp(&b.name));
    let list_file = format!("{}/CMakeLists.txt", ctx.interp.home_source);
    writer.write_utility(
        &all_build,
        &all_refs,
        None,
        UtilityRule::RegenerateNormal {
            list_file,
            inputs: inputs.clone(),
        },
    )?;

    if let Some(install) = &install {
        let force = format!("{}/CMakeFiles/INSTALL_force", root_bin);
        let rule_file = rule_path(&root_bin, &force);
        write_rule_file(&rule_file)?;
        let cmake = super::windows_slashes(&ctx.interp.cmake_command);
        let command = format!("{cmake} -DBUILD_TYPE=$(Configuration) -P cmake_install.cmake");
        let mut refs = Vec::new();
        if let Some(z) = &zero {
            refs.push(z.clone());
        }
        refs.push(all_build.clone());
        refs.sort_by(|a, b| a.name.cmp(&b.name));
        writer.write_utility(
            install,
            &refs,
            Some((&command, true)),
            UtilityRule::Force { rule_file, force },
        )?;
    }
    if let Some(run_tests) = &run_tests {
        let force = format!("{}/CMakeFiles/RUN_TESTS_force", root_bin);
        let rule_file = rule_path(&root_bin, &force);
        write_rule_file(&rule_file)?;
        let ctest = super::windows_slashes(&format!(
            "{}/ctest.exe",
            crate::util::filename_path(&ctx.interp.cmake_command)
        ));
        let command = format!("{ctest} -C $(Configuration)");
        let refs = zero.iter().cloned().collect::<Vec<_>>();
        writer.write_utility(
            run_tests,
            &refs,
            Some((&command, false)),
            UtilityRule::Force { rule_file, force },
        )?;
    }

    // Solution projects are ordered lexicographically, with ALL_BUILD first.
    let mut sln = Vec::new();
    for project in projects {
        let deps = if project.name == "ALL_BUILD" {
            let mut d = Vec::new();
            if zero.is_some() {
                d.push("ZERO_CHECK".to_owned());
            }
            d.extend(
                normal
                    .iter()
                    .filter(|t| {
                        t.target
                            .is_some_and(|x| !matches!(x.kind, TargetKind::Utility))
                    })
                    .map(|t| t.name.clone()),
            );
            d
        } else if project.name == "INSTALL" {
            let mut d = vec!["ALL_BUILD".to_owned()];
            if zero.is_some() {
                d.push("ZERO_CHECK".to_owned());
            }
            d
        } else if project.name == "RUN_TESTS" {
            zero.as_ref()
                .map(|_| vec!["ZERO_CHECK".to_owned()])
                .unwrap_or_default()
        } else if project.name == "ZERO_CHECK" {
            Vec::new()
        } else if let Some(target) = project.target {
            let mut d = Vec::new();
            if zero.is_some() {
                d.push("ZERO_CHECK".to_owned());
            }
            for dep in crate::generator::link::target_graph::direct_depends(ctx, target).iter() {
                if let Some(candidate) = normal.iter().find(|candidate| {
                    candidate
                        .target
                        .is_some_and(|t| ctx.target_key(t) == dep.key || t.name == dep.key)
                }) {
                    d.push(candidate.name.clone());
                }
            }
            d
        } else {
            Vec::new()
        };
        let build = match project.name.as_str() {
            "INSTALL" | "RUN_TESTS" => false,
            _ => true,
        };
        sln.push(SlnProject {
            target: project,
            dependencies: deps,
            build,
        });
    }
    sln.sort_by(|a, b| a.target.name.cmp(&b.target.name));
    write_solution(ctx, &state, &configs, &sln)
}

fn list_inputs(ctx: &GenCtx) -> Vec<String> {
    let mut files = std::collections::BTreeSet::new();
    for mf in &ctx.interp.makefiles {
        for file in &mf.list_files {
            if !file.ends_with("CMakeLists.txt") {
                files.insert(file.clone());
            }
        }
    }
    files.into_iter().collect()
}

fn rule_path(root_bin: &str, output: &str) -> String {
    let dir = crate::util::filename_path(output);
    let hash = format!("{:x}", Md5::digest(dir.as_bytes()));
    format!(
        "{root_bin}/CMakeFiles/{hash}/{}.rule",
        crate::util::filename_name(output)
    )
}

fn write_rule_file(path: &str) -> std::io::Result<()> {
    write_if_different(path, b"# generated from CMake\n")
}

fn write_stamps(ctx: &GenCtx) -> std::io::Result<()> {
    let root = format!("{}/CMakeFiles", ctx.interp.home_binary);
    write_if_different(&format!("{root}/generate.stamp",), b"# generated\n")?;
    let mut list = String::new();
    for file in list_inputs(ctx) {
        list.push_str(&file);
        list.push('\n');
    }
    write_if_different(&format!("{root}/generate.stamp.list"), list.as_bytes())
}

trait IsPerConfigFalse {
    fn is_per_config_false(&self, name: &str) -> bool;
}
impl IsPerConfigFalse for GenCtx<'_> {
    fn is_per_config_false(&self, name: &str) -> bool {
        crate::util::is_on(&self.var_safe(0, name))
    }
}
