//! Generation entry point for the Visual Studio generator family.

use std::collections::{BTreeMap, BTreeSet};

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
    // cmGlobalVisualStudioGenerator::AddExtraIDETargets gives the first
    // directory of every project an ALL_BUILD.
    let projects = crate::generator::ghs::project_map(ctx);
    let mut all_builds: BTreeMap<usize, VsTarget> = BTreeMap::new();
    let mut last_all_build = 0;
    for dirs in projects.values() {
        let dir = ctx.interp.makefiles[dirs[0]].binary_dir.clone();
        all_builds.insert(dirs[0], VsTarget::new(ctx, "ALL_BUILD", None, dir));
        last_all_build = dirs[0];
    }
    // A directory without its own ALL_BUILD finds the last one by name.
    let all_build_of = |dir: usize| {
        all_builds
            .get(&dir)
            .unwrap_or_else(|| &all_builds[&last_all_build])
            .clone()
    };
    let globals = global_targets(ctx);

    for project in &normal {
        let target = project.target.expect("normal");
        let mut refs = Vec::new();
        if let Some(z) = &zero {
            refs.push(z.clone());
        }
        for candidate in direct_depends(ctx, &normal, target) {
            if candidate.name != project.name
                && !refs.iter().any(|r: &VsTarget| r.name == candidate.name)
            {
                refs.push(candidate.clone());
            }
        }
        sort_references(&mut refs);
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
                inputs: list_inputs(ctx),
            },
        )?;
    }
    // The targets each ALL_BUILD builds.
    let mut built: BTreeMap<usize, Vec<&VsTarget>> = BTreeMap::new();
    for dirs in projects.values() {
        let root = dirs[0];
        let targets: Vec<&VsTarget> = normal
            .iter()
            .filter(|project| {
                project.target.is_some_and(|target| {
                    dirs.contains(&target.makefile) && !target_is_excluded(ctx, root, target)
                })
            })
            .collect();
        let mut refs: Vec<VsTarget> = zero
            .iter()
            .chain(targets.iter().copied())
            .cloned()
            .collect();
        sort_references(&mut refs);
        writer.write_utility(
            &all_builds[&root],
            &refs,
            None,
            UtilityRule::RegenerateNormal {
                dir: root,
                inputs: directory_list_inputs(ctx, root),
            },
        )?;
        built.insert(root, targets);
    }

    for (dir, makefile) in ctx.interp.makefiles.iter().enumerate() {
        for global in &globals {
            let project = VsTarget::new(ctx, global.name, None, makefile.binary_dir.clone());
            let force = format!("{}/CMakeFiles/{}_force", makefile.binary_dir, global.name);
            let rule_file = rule_path(&root_bin, &force);
            write_rule_file(&rule_file)?;
            let mut refs: Vec<VsTarget> = zero.iter().cloned().collect();
            if global.after_all {
                refs.push(all_build_of(dir));
            }
            sort_references(&mut refs);
            writer.write_utility(
                &project,
                &refs,
                Some((&global.command, global.name == "INSTALL")),
                UtilityRule::Force { rule_file, force },
            )?;
        }
    }
    write_summary(ctx, &normal, &globals, &all_builds, zero.is_some())?;

    for (name, dirs) in &projects {
        let root = dirs[0];
        let root_dir = &ctx.interp.makefiles[root].binary_dir;
        let global_projects: Vec<VsTarget> = globals
            .iter()
            .map(|global| VsTarget::new(ctx, global.name, None, root_dir.clone()))
            .collect();
        // cmGlobalGenerator::GetTargetSets: the targets of the directories
        // that belong to this project, and everything they depend on.
        let mut members: BTreeMap<&str, &VsTarget> = BTreeMap::new();
        let mut pending: Vec<&VsTarget> = normal
            .iter()
            .filter(|project| {
                project.target.is_some_and(|target| {
                    dirs.contains(&target.makefile)
                        && !directory_is_excluded(ctx, root, target.makefile)
                })
            })
            .collect();
        while let Some(project) = pending.pop() {
            if members.insert(&project.name, project).is_none()
                && let Some(target) = project.target
            {
                pending.extend(direct_depends(ctx, &normal, target));
            }
        }
        let with_zero = |mut dependencies: Vec<String>| {
            dependencies.extend(zero.iter().map(|zero| zero.name.clone()));
            dependencies
        };
        let mut sln = Vec::new();
        let mut add = |project, dependencies| {
            sln.push(SlnProject {
                target: project,
                dependencies,
                active_configs: Default::default(),
                folder: solution_folder(ctx, project),
            });
        };
        add(
            &all_builds[&root],
            with_zero(built[&root].iter().map(|t| t.name.clone()).collect()),
        );
        for (global, project) in globals.iter().zip(&global_projects) {
            let all = global.after_all.then(|| "ALL_BUILD".to_owned());
            add(project, with_zero(all.into_iter().collect()));
        }
        if let Some(zero) = &zero {
            add(zero, Vec::new());
        }
        for project in members.into_values() {
            let depends = direct_depends(ctx, &normal, project.target.expect("normal"));
            add(
                project,
                with_zero(depends.iter().map(|t| t.name.clone()).collect()),
            );
        }
        let depended: BTreeSet<String> = sln
            .iter()
            .flat_map(|project| project.dependencies.iter().cloned())
            .collect();
        for project in &mut sln {
            project.active_configs = active_configs(ctx, project.target, root, &configs, &depended);
        }
        // Projects are ordered by name, with ALL_BUILD first.
        sln[1..].sort_by(|a, b| a.target.name.cmp(&b.target.name));
        write_solution(ctx, &state, &configs, name, root_dir, &sln)?;
    }
    Ok(())
}

/// A target that cmGlobalGenerator adds to every directory.
struct GlobalTarget {
    name: &'static str,
    command: String,
    /// Whether it builds ALL_BUILD first.
    after_all: bool,
}

/// `cmGlobalGenerator::CreateDefaultGlobalTargets`, in upstream's order.
fn global_targets(ctx: &GenCtx) -> Vec<GlobalTarget> {
    let tool = |name: &str| {
        super::windows_slashes(&format!(
            "{}/{name}.exe",
            crate::util::filename_path(&ctx.interp.cmake_command)
        ))
    };
    let shell = super::project::shell_command_line;
    let configuration = ["-C".to_owned(), "$(Configuration)".to_owned()];
    let mut out = Vec::new();
    let root = &ctx.interp.home_binary;
    if std::path::Path::new(&format!("{root}/CPackConfig.cmake")).exists() {
        let mut argv = vec![tool("cpack")];
        argv.extend(configuration.clone());
        argv.extend(["--config".to_owned(), "./CPackConfig.cmake".to_owned()]);
        out.push(GlobalTarget {
            name: "PACKAGE",
            command: super::project::in_directory(root, &shell(&argv)),
            after_all: crate::util::is_off(&ctx.var_safe(0, "CMAKE_SKIP_PACKAGE_ALL_DEPENDENCY")),
        });
    }
    if crate::util::is_on(&ctx.var_safe(0, "CMAKE_TESTING_ENABLED")) {
        let mut argv = vec![tool("ctest")];
        argv.extend(crate::util::expand_list(
            &ctx.var_safe(0, "CMAKE_CTEST_ARGUMENTS"),
            false,
        ));
        argv.extend(configuration);
        out.push(GlobalTarget {
            name: "RUN_TESTS",
            command: shell(&argv),
            after_all: ctx
                .var(0, "CMAKE_SKIP_TEST_ALL_DEPENDENCY")
                .is_some_and(|value| crate::util::is_off(&value)),
        });
    }
    // InstallTargetEnabled is global: any install rule enables INSTALL in
    // every directory, while an empty cmake_install.cmake does not.
    if !crate::util::is_on(&ctx.var_safe(0, "CMAKE_SKIP_INSTALL_RULES"))
        && !ctx.interp.ext.install.rules.is_empty()
    {
        out.push(GlobalTarget {
            name: "INSTALL",
            command: shell(&[
                super::windows_slashes(&ctx.interp.cmake_command),
                "-DBUILD_TYPE=$(Configuration)".to_owned(),
                "-P".to_owned(),
                "cmake_install.cmake".to_owned(),
            ]),
            after_all: true,
        });
    }
    out
}

/// `cmVisualStudio10TargetGenerator::WriteProjectReferences` orders projects
/// by name, after ZERO_CHECK.
fn sort_references(references: &mut [VsTarget]) {
    references.sort_by(|a, b| {
        let key = |project: &VsTarget| (project.name != "ZERO_CHECK", project.name.clone());
        key(a).cmp(&key(b))
    });
}

/// The Visual Studio projects a target directly depends on.
fn direct_depends<'p, 'a>(
    ctx: &GenCtx,
    normal: &'p [VsTarget<'a>],
    target: &crate::state::Target,
) -> Vec<&'p VsTarget<'a>> {
    crate::generator::link::target_graph::direct_depends(ctx, target)
        .iter()
        .filter_map(|dep| {
            normal.iter().find(|candidate| {
                candidate
                    .target
                    .is_some_and(|t| ctx.target_key(t) == dep.key || t.name == dep.key)
            })
        })
        .collect()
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
    directory_is_excluded(ctx, root, target.makefile)
}

/// `cmGlobalGenerator::IsExcluded` for a directory below a project's root.
fn directory_is_excluded(ctx: &GenCtx, root: usize, dir: usize) -> bool {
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
    root: usize,
    configs: &[String],
    depended: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut active = BTreeSet::new();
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
            let value = ctx.var_safe(root, "CMAKE_VS_INCLUDE_INSTALL_TO_DEFAULT_BUILD");
            if crate::util::is_on(&value) {
                active.extend(configs.iter().cloned());
            }
        }
        "PACKAGE" => {
            let value = ctx.var_safe(root, "CMAKE_VS_INCLUDE_PACKAGE_TO_DEFAULT_BUILD");
            if crate::util::is_on(&value) {
                active.extend(configs.iter().cloned());
            }
        }
        _ => {}
    }
    active
}

fn directory_list_inputs(ctx: &GenCtx, dir: usize) -> Vec<String> {
    let mut files: BTreeSet<String> = ctx.interp.makefiles[dir]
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
    let mut files = BTreeSet::new();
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
    globals: &[GlobalTarget],
    all_builds: &BTreeMap<usize, VsTarget>,
    zero: bool,
) -> std::io::Result<()> {
    // cmGlobalGenerator::WriteSummary iterates local generators in directory
    // order.  Visual Studio's global projects follow the user's targets.
    let mut out = String::new();
    for (dir, mf) in ctx.interp.makefiles.iter().enumerate() {
        let mut names: Vec<&str> = normal
            .iter()
            .filter(|project| project.dir == mf.binary_dir)
            .map(|project| project.name.as_str())
            .collect();
        names.extend(globals.iter().map(|global| global.name));
        if all_builds.contains_key(&dir) {
            names.push("ALL_BUILD");
        }
        if dir == 0 && zero {
            names.push("ZERO_CHECK");
        }
        for name in names {
            out.push_str(&format!("{}/CMakeFiles/{name}.dir\n", mf.binary_dir));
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
