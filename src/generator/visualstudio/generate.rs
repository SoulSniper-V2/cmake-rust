//! Generation entry point for the Visual Studio generator family.

use md5::{Digest, Md5};

use super::project::{ProjectWriter, UtilityRule, VsTarget};
use super::sln::{SlnProject, write_solution};
use super::write_if_different;
use crate::generator::ctx::GenCtx;
use crate::state::TargetKind;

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
    // cmGlobalGenerator copies each enabled global target into every
    // directory.  InstallTargetEnabled is global: any install rule enables
    // INSTALL everywhere, while an empty cmake_install.cmake does not.
    let skip_install = crate::util::is_on(&ctx.var_safe(0, "CMAKE_SKIP_INSTALL_RULES"));
    let install_dirs: Vec<usize> = if skip_install || ctx.interp.ext.install.rules.is_empty() {
        Vec::new()
    } else {
        (0..ctx.interp.makefiles.len()).collect()
    };
    let installs: Vec<VsTarget> = install_dirs
        .iter()
        .map(|dir| {
            VsTarget::new(
                ctx,
                "INSTALL",
                None,
                ctx.interp.makefiles[*dir].binary_dir.clone(),
            )
        })
        .collect();

    let mut projects: Vec<&VsTarget> = Vec::new();
    if let Some(z) = &zero {
        projects.push(z);
    }
    projects.push(&all_build);
    for i in &installs {
        if i.dir == root_bin {
            projects.push(i);
        }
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
        if target.kind == TargetKind::Utility {
            writer.write_user_utility(project, &refs)?;
        } else {
            writer.write_target(project, &refs)?;
        }
        write_labels(
            ctx,
            target,
            &format!("{}/CMakeFiles/{}.dir", project.dir, project.name),
        )?;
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
            .is_some_and(|target| !target_is_excluded(ctx, 0, target))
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
            inputs: directory_list_inputs(ctx, 0),
        },
    )?;

    for install in &installs {
        let force = format!("{}/CMakeFiles/INSTALL_force", install.dir);
        let rule_file = rule_path(&root_bin, &force);
        write_rule_file(&rule_file)?;
        let cmake = super::windows_slashes(&ctx.interp.cmake_command);
        let command = super::project::shell_command_line(&[
            cmake,
            "-DBUILD_TYPE=$(Configuration)".to_owned(),
            "-P".to_owned(),
            "cmake_install.cmake".to_owned(),
        ]);
        let mut refs = Vec::new();
        if let Some(z) = &zero {
            refs.push(z.clone());
        }
        refs.push(all_build.clone());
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
        let mut argv = vec![ctest];
        argv.extend(crate::util::expand_list(
            &ctx.var_safe(0, "CMAKE_CTEST_ARGUMENTS"),
            false,
        ));
        argv.extend(["-C".to_owned(), "$(Configuration)".to_owned()]);
        let command = super::project::shell_command_line(&argv);
        let mut refs = zero.iter().cloned().collect::<Vec<_>>();
        if ctx
            .var(0, "CMAKE_SKIP_TEST_ALL_DEPENDENCY")
            .is_some_and(|value| crate::util::is_off(&value))
        {
            refs.push(all_build.clone());
        }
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
                            .is_some_and(|target| !target_is_excluded(ctx, 0, target))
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
            let mut d = zero
                .as_ref()
                .map(|_| vec!["ZERO_CHECK".to_owned()])
                .unwrap_or_default();
            if ctx
                .var(0, "CMAKE_SKIP_TEST_ALL_DEPENDENCY")
                .is_some_and(|value| crate::util::is_off(&value))
            {
                d.push("ALL_BUILD".to_owned());
            }
            d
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
        let folder = solution_folder(ctx, project);
        sln.push(SlnProject {
            target: project,
            dependencies: deps,
            active_configs: Default::default(),
            folder,
        });
    }
    let depended: std::collections::BTreeSet<String> = sln
        .iter()
        .flat_map(|project| project.dependencies.iter().cloned())
        .collect();
    for project in &mut sln {
        project.active_configs = active_configs(ctx, project.target, &configs, &depended);
    }
    sln.sort_by(|a, b| a.target.name.cmp(&b.target.name));
    write_summary(
        ctx,
        &normal,
        run_tests.is_some(),
        &install_dirs,
        zero.is_some(),
    )?;
    write_solution(ctx, &state, &configs, &sln)
}

fn target_is_excluded(ctx: &GenCtx, root: usize, target: &crate::state::Target) -> bool {
    if let Some(value) = target.props.get("EXCLUDE_FROM_ALL") {
        let mut true_count = 0;
        let mut false_count = 0;
        for config in &ctx.configs {
            let evaluated = ctx.for_config(config).genex(value, Some(target), None);
            if crate::util::is_on(&evaluated) {
                true_count += 1;
            } else {
                false_count += 1;
            }
        }
        if true_count > 0 && false_count == 0 {
            return true;
        }
    }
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

fn use_folder_property(ctx: &GenCtx) -> bool {
    if let Some(value) = ctx.interp.global_props.get("USE_FOLDERS") {
        return crate::util::is_on(value);
    }
    ctx.interp.policy_status_at(0, "CMP0143") == crate::policy::PolicyStatus::New
}

fn predefined_targets_folder(ctx: &GenCtx) -> String {
    ctx.interp
        .global_props
        .get("PREDEFINED_TARGETS_FOLDER")
        .unwrap_or("CMakePredefinedTargets")
        .to_owned()
}

fn solution_folder(ctx: &GenCtx, project: &VsTarget) -> String {
    if !use_folder_property(ctx) {
        return String::new();
    }
    if let Some(target) = project.target {
        return target.props.get("FOLDER").unwrap_or_default().to_owned();
    }
    if matches!(
        project.name.as_str(),
        "ALL_BUILD" | "ZERO_CHECK" | "INSTALL" | "RUN_TESTS" | "PACKAGE"
    ) {
        predefined_targets_folder(ctx)
    } else {
        String::new()
    }
}

fn active_configs(
    ctx: &GenCtx,
    project: &VsTarget,
    configs: &[String],
    depended: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeSet<String> {
    let mut active = std::collections::BTreeSet::new();
    if let Some(target) = project.target {
        if target.kind == TargetKind::GlobalTarget {
            if target.name == "INSTALL" {
                let value =
                    ctx.var_safe(target.makefile, "CMAKE_VS_INCLUDE_INSTALL_TO_DEFAULT_BUILD");
                if crate::util::is_on(&value) {
                    active.extend(configs.iter().cloned());
                }
            } else if target.name == "PACKAGE" {
                let value =
                    ctx.var_safe(target.makefile, "CMAKE_VS_INCLUDE_PACKAGE_TO_DEFAULT_BUILD");
                if crate::util::is_on(&value) {
                    active.extend(configs.iter().cloned());
                }
            }
            return active;
        }
        if target.kind == TargetKind::Utility && !depended.contains(&target.name) {
            return active;
        }
        for config in configs {
            let upper = config.to_ascii_uppercase();
            let per_config = target
                .props
                .get(&format!("EXCLUDE_FROM_DEFAULT_BUILD_{upper}"));
            let exclude = per_config
                .or_else(|| target.props.get("EXCLUDE_FROM_DEFAULT_BUILD"))
                .is_some_and(crate::util::is_on);
            if !exclude {
                active.insert(config.clone());
            }
        }
        return active;
    }
    match project.name.as_str() {
        "ALL_BUILD" | "ZERO_CHECK" if depended.contains(&project.name) => {
            active.extend(configs.iter().cloned());
        }
        "INSTALL" => {
            let value = ctx.var_safe(0, "CMAKE_VS_INCLUDE_INSTALL_TO_DEFAULT_BUILD");
            if crate::util::is_on(&value) {
                active.extend(configs.iter().cloned());
            }
        }
        "PACKAGE" => {
            let value = ctx.var_safe(0, "CMAKE_VS_INCLUDE_PACKAGE_TO_DEFAULT_BUILD");
            if crate::util::is_on(&value) {
                active.extend(configs.iter().cloned());
            }
        }
        _ => {}
    }
    active
}

fn directory_list_inputs(ctx: &GenCtx, dir: usize) -> Vec<String> {
    let mut files: std::collections::BTreeSet<String> = ctx.interp.makefiles[dir]
        .list_files
        .iter()
        .cloned()
        .collect();
    files.remove(&format!(
        "{}/CMakeLists.txt",
        ctx.interp.makefiles[dir].source_dir
    ));
    files.into_iter().collect()
}

fn list_inputs(ctx: &GenCtx) -> Vec<String> {
    let mut files = std::collections::BTreeSet::new();
    for mf in &ctx.interp.makefiles {
        for file in &mf.list_files {
            files.insert(file.clone());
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
    // cmLocalVisualStudio7Generator::WriteStampFiles: one stamp and one
    // dependency list per directory.  The root stamp list then names every
    // directory stamp for ZERO_CHECK's --check-stamp-list invocation.
    let mut stamp_list = String::new();
    for mf in &ctx.interp.makefiles {
        let root = format!("{}/CMakeFiles", mf.binary_dir);
        write_if_different(
            &format!("{root}/generate.stamp"),
            b"# CMake generation timestamp file for this directory.\n",
        )?;
        let mut inputs: Vec<String> = mf.list_files.clone();
        inputs.sort();
        inputs.dedup();
        let mut depend = String::from("# CMake generation dependency list for this directory.\n");
        for file in inputs {
            depend.push_str(&file);
            depend.push('\n');
        }
        write_if_different(&format!("{root}/generate.stamp.depend"), depend.as_bytes())?;
        stamp_list.push_str(&format!("{root}/generate.stamp\n"));
    }
    write_if_different(
        &format!("{}/CMakeFiles/generate.stamp.list", ctx.interp.home_binary),
        stamp_list.as_bytes(),
    )
}

/// `cmGlobalGenerator::WriteSummary(target)`: per-target Labels.txt and
/// Labels.json when target or directory labels apply.
pub(crate) fn write_labels(
    ctx: &GenCtx,
    target: &crate::state::Target,
    directory: &str,
) -> std::io::Result<()> {
    use crate::commands::string::json::{Json, write_json_ostream};

    let interp = ctx.interp;
    let file = format!("{directory}/Labels.txt");
    let json_file = format!("{directory}/Labels.json");
    let target_labels = target.props.get("LABELS");
    let directory_labels = interp.makefiles[target.makefile].props.get("LABELS");
    let cmake_directory_labels = ctx.var(target.makefile, "CMAKE_DIRECTORY_LABELS");
    if target_labels.is_none() && directory_labels.is_none() && cmake_directory_labels.is_none() {
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(&json_file);
        return Ok(());
    }

    let mut seen = std::collections::HashSet::new();
    let sources: Vec<(String, Option<String>)> = ctx
        .configs
        .iter()
        .flat_map(|config| {
            crate::generator::target::sources(ctx, target, config)
                .iter()
                .cloned()
                .collect::<Vec<_>>()
        })
        .filter(|source| seen.insert(source.path.clone()))
        .map(|source| {
            let labels =
                crate::commands::target::find_known_source(interp, target.makefile, &source.path)
                    .and_then(|index| {
                        interp.ext.sources[&target.makefile][index]
                            .props
                            .get("LABELS")
                            .map(str::to_owned)
                    });
            (source.path.clone(), labels)
        })
        .collect();

    let text = |value: &str| Json::Str(crate::bytes::encode(value).into_owned());
    let mut out = String::new();
    let mut all_labels = Vec::new();
    let labels = crate::util::expand_list(target_labels.unwrap_or_default(), false);
    if !labels.is_empty() {
        out.push_str("# Target labels\n");
        for label in labels {
            out.push_str(&format!(" {label}\n"));
            all_labels.push(text(&label));
        }
    }
    let directory_list = crate::util::expand_list(directory_labels.unwrap_or_default(), false);
    let cmake_list =
        crate::util::expand_list(cmake_directory_labels.as_deref().unwrap_or_default(), false);
    if !directory_list.is_empty() || !cmake_list.is_empty() {
        out.push_str("# Directory labels\n");
    }
    for label in directory_list.iter().chain(&cmake_list) {
        out.push_str(&format!(" {label}\n"));
        all_labels.push(text(label));
    }
    out.push_str("# Source files and their labels\n");
    let mut source_json = Vec::new();
    for (path, labels) in sources {
        out.push_str(&path);
        out.push('\n');
        let mut entry = std::collections::BTreeMap::new();
        entry.insert(b"file".to_vec(), text(&path));
        if let Some(labels) = labels {
            let mut list = Vec::new();
            for label in crate::util::expand_list(&labels, false) {
                out.push_str(&format!(" {label}\n"));
                list.push(text(&label));
            }
            entry.insert(b"labels".to_vec(), Json::Array(list));
        }
        source_json.push(Json::Object(entry));
    }
    let mut target_json = std::collections::BTreeMap::new();
    target_json.insert(b"labels".to_vec(), Json::Array(all_labels));
    target_json.insert(b"name".to_vec(), text(&target.name));
    let mut root = std::collections::BTreeMap::new();
    root.insert(b"sources".to_vec(), Json::Array(source_json));
    root.insert(b"target".to_vec(), Json::Object(target_json));
    let _ = std::fs::create_dir_all(directory);
    crate::fsutil::write_generated(std::path::Path::new(&file), &out)?;
    crate::fsutil::write_generated(
        std::path::Path::new(&json_file),
        &write_json_ostream(&Json::Object(root)),
    )
}

fn write_summary(
    ctx: &GenCtx,
    normal: &[VsTarget],
    run_tests: bool,
    install_dirs: &[usize],
    zero: bool,
) -> std::io::Result<()> {
    // cmGlobalGenerator::WriteSummary iterates local generators in directory
    // order.  Within the root, Visual Studio's global utility projects follow
    // user targets in RUN_TESTS, INSTALL, ALL_BUILD, ZERO_CHECK order.
    let mut out = String::new();
    for (dir, mf) in ctx.interp.makefiles.iter().enumerate() {
        for project in normal {
            if project.dir == mf.binary_dir {
                out.push_str(&format!(
                    "{}/CMakeFiles/{}.dir\n",
                    project.dir, project.name
                ));
            }
        }
        if dir == 0 {
            if run_tests {
                out.push_str(&format!("{}/CMakeFiles/RUN_TESTS.dir\n", mf.binary_dir));
            }
            if install_dirs.contains(&dir) {
                out.push_str(&format!("{}/CMakeFiles/INSTALL.dir\n", mf.binary_dir));
            }
            out.push_str(&format!("{}/CMakeFiles/ALL_BUILD.dir\n", mf.binary_dir));
            if zero {
                out.push_str(&format!("{}/CMakeFiles/ZERO_CHECK.dir\n", mf.binary_dir));
            }
        } else if install_dirs.contains(&dir) {
            out.push_str(&format!("{}/CMakeFiles/INSTALL.dir\n", mf.binary_dir));
        }
    }
    write_if_different(
        &format!(
            "{}/CMakeFiles/TargetDirectories.txt",
            ctx.interp.home_binary
        ),
        out.as_bytes(),
    )
}

trait IsPerConfigFalse {
    fn is_per_config_false(&self, name: &str) -> bool;
}
impl IsPerConfigFalse for GenCtx<'_> {
    fn is_per_config_false(&self, name: &str) -> bool {
        crate::util::is_on(&self.var_safe(0, name))
    }
}
