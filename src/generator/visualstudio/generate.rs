//! Generation entry point for the Visual Studio generator family.

use std::collections::{BTreeMap, BTreeSet};

use md5::{Digest, Md5};

use super::project::{ProjectWriter, UtilityRule, VsTarget};
use super::sln::{SlnProject, write_solution};
use super::vcxproj::{SourcesVisited, TargetGenerator};
use super::write_if_different;
use crate::generator::ctx::GenCtx;
use crate::generator::link::target_graph::chain_ends;
use crate::generator::target;
use crate::state::TargetKind;

/// Writes every project and solution.  `after_directory` runs after the
/// targets of a directory, and `after_directories` after those of the last.
pub fn generate(
    ctx: &GenCtx,
    after_directory: &mut dyn FnMut(usize),
    after_directories: &mut dyn FnMut(),
) -> std::io::Result<()> {
    let Some(state) = ctx.interp.ext.visual_studio.clone() else {
        return Ok(());
    };
    let configs = if ctx.configs.is_empty() {
        vec!["Debug".to_owned()]
    } else {
        ctx.configs.clone()
    };
    crate::generator::flags::set_rule_shell_flags(crate::outconv::FLAG_VSIDE, true, false);
    let writer = ProjectWriter {
        ctx,
        state: &state,
        configs: &configs,
        flag_tables: Default::default(),
    };
    let visited = SourcesVisited::default();
    let root_bin = ctx.interp.home_binary.clone();

    let mut normal = Vec::new();
    for target in ctx.targets_in_order() {
        if target.kind == TargetKind::GlobalTarget
            || !crate::generator::ninja::is_in_build_system(target)
        {
            continue;
        }
        let dir = ctx.interp.makefiles[target.makefile].binary_dir.clone();
        normal.push(VsTarget::new(ctx, &target.name, Some(target), dir));
    }

    let zero =
        has_check_target(ctx).then(|| VsTarget::new(ctx, "ZERO_CHECK", None, root_bin.clone()));
    // cmGlobalVisualStudioGenerator::AddExtraIDETargets gives the first
    // directory of every project an ALL_BUILD.
    let projects = crate::generator::ghs::project_map(ctx.interp);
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

    // Each directory writes its targets in dependency order.
    let order = crate::generator::target_order_index(ctx);
    let mut ordered: Vec<&VsTarget> = normal.iter().collect();
    ordered.sort_by_cached_key(|project| {
        let target = project.target.expect("normal");
        let index = order.get(&ctx.target_key(target)).copied();
        (target.makefile, index.unwrap_or(usize::MAX))
    });
    let write_target = |project: &VsTarget| -> std::io::Result<()> {
        if project.external().is_some() {
            return Ok(());
        }
        let target = project.target.expect("normal");
        if !matches!(
            target.kind,
            TargetKind::Utility | TargetKind::InterfaceLibrary
        ) {
            ctx.for_directory(target.makefile)
                .report_unknown_linker_language(target);
        }
        let mut refs = Vec::new();
        if let Some(z) = zero.as_ref().filter(|_| chain_ends(ctx, target).1) {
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
        let depends: Vec<String> = refs
            .iter()
            .filter_map(|reference| reference.target)
            .filter(|dependency| dependency.makefile == target.makefile)
            .map(|dependency| ctx.target_key(dependency))
            .collect();
        inherit_visited(&visited, &ctx.target_key(target), &depends);
        TargetGenerator::new(&writer, project).generate(&refs, &visited)?;
        write_labels(
            ctx,
            target,
            &format!("{}/CMakeFiles/{}.dir", project.dir, project.name),
        )
    };
    // cmGlobalGenerator::Generate: the targets, install rules and tests of
    // each directory, then the build export sets.
    for dir in 0..ctx.interp.makefiles.len() {
        for project in &ordered {
            if project.target.is_some_and(|target| target.makefile == dir) {
                write_target(project)?;
            }
        }
        after_directory(dir);
    }
    write_stamps(ctx)?;
    after_directories();

    if let Some(z) = &zero {
        let stamp = format!("{}/CMakeFiles/generate.stamp", root_bin);
        let rule_file = rule_path(&root_bin, &stamp);
        write_rule_file(&rule_file)?;
        writer.write_utility(
            z,
            0,
            &[],
            None,
            &UtilityRule::RegenerateZero {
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
                    dirs.contains(&target.makefile)
                        && !target::is_excluded(ctx, root, target)
                        && chain_ends(ctx, target).0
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
            root,
            &refs,
            None,
            &UtilityRule::RegenerateNormal,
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
                dir,
                &refs,
                Some((&global.command, global.name == "INSTALL")),
                &UtilityRule::Force { rule_file, force },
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
                        && !target::directory_is_excluded(ctx, root, target.makefile)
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
            let target = project.target.expect("normal");
            // An external project names its dependencies, not all of which
            // are targets.
            let depends = if project.external().is_some() {
                let utilities = target.dependencies.keys();
                with_zero(utilities.map(|name| name.to_string()).collect())
            } else {
                let depends = direct_depends(ctx, &normal, target);
                let names = depends.iter().map(|t| t.name.clone()).collect();
                if chain_ends(ctx, target).1 {
                    with_zero(names)
                } else {
                    names
                }
            };
            add(project, depends);
        }
        let depended: BTreeSet<String> = sln
            .iter()
            .flat_map(|project| project.dependencies.iter().cloned())
            .collect();
        for project in &mut sln {
            project.active_configs = if project.target.external().is_some() {
                configs.iter().cloned().collect()
            } else {
                active_configs(ctx, project.target, root, &configs, &depended)
            };
        }
        // Projects are ordered by name after the startup project.
        let first = startup_project(ctx, root, &sln);
        sln.sort_by_key(|project| (project.target.name != first, project.target.name.clone()));
        write_solution(ctx, &state, &configs, name, root_dir, &sln)?;
    }
    Ok(())
}

/// A target that the generator adds, as the File API describes it.
pub(crate) struct ProvidedTarget<'a> {
    pub name: &'static str,
    /// The directory it is in.
    pub makefile: usize,
    /// The project's targets it depends on, besides `ZERO_CHECK`.
    pub depends: Vec<&'a crate::state::Target>,
    /// The file that stands for its custom command.
    pub rule_file: Option<String>,
    pub folder: Option<String>,
}

/// `ZERO_CHECK`, if CMake reruns on its own, and an `ALL_BUILD` for every
/// project, in the order of their directories.
pub(crate) fn provided_targets<'a>(ctx: &GenCtx<'a>) -> Vec<ProvidedTarget<'a>> {
    if ctx.interp.ext.visual_studio.is_none() {
        return Vec::new();
    }
    let folder = use_folder_property(ctx).then(|| predefined_targets_folder(ctx));
    let mut provided: Vec<ProvidedTarget> = crate::generator::ghs::project_map(ctx.interp)
        .values()
        .map(|dirs| ProvidedTarget {
            name: "ALL_BUILD",
            makefile: dirs[0],
            depends: ctx
                .targets_in_order()
                .into_iter()
                .filter(|target| {
                    target.kind != TargetKind::GlobalTarget
                        && crate::generator::ninja::is_in_build_system(target)
                        && dirs.contains(&target.makefile)
                        && !target::is_excluded(ctx, dirs[0], target)
                        && chain_ends(ctx, target).0
                })
                .collect(),
            rule_file: None,
            folder: folder.clone(),
        })
        .collect();
    if has_check_target(ctx) {
        let root = &ctx.interp.home_binary;
        provided.push(ProvidedTarget {
            name: "ZERO_CHECK",
            makefile: 0,
            depends: Vec::new(),
            rule_file: Some(rule_path(
                root,
                &format!("{root}/CMakeFiles/generate.stamp"),
            )),
            folder,
        });
    }
    provided.sort_by_key(|target| target.makefile);
    provided
}

fn has_check_target(ctx: &GenCtx) -> bool {
    !ctx.is_per_config_false("CMAKE_SUPPRESS_REGENERATION")
}

/// Whether the target depends on `ZERO_CHECK`.
pub(crate) fn depends_on_check(ctx: &GenCtx, target: &crate::state::Target) -> bool {
    ctx.interp.ext.visual_studio.is_some() && has_check_target(ctx) && chain_ends(ctx, target).1
}

/// `cmGlobalVisualStudioGenerator::GetStartupProjectName`.
fn startup_project(ctx: &GenCtx, root: usize, projects: &[SlnProject]) -> String {
    let directory = &ctx.interp.makefiles[root];
    if let Some(startup) = directory
        .props
        .get("VS_STARTUP_PROJECT")
        .filter(|name| !name.is_empty())
    {
        if ctx.target(startup).is_some() || projects.iter().any(|p| p.target.name == startup) {
            return startup.to_owned();
        }
        ctx.warning(
            directory.backtrace.clone(),
            format!(
                "Directory property VS_STARTUP_PROJECT specifies target '{startup}' that does not exist.  Ignoring."
            ),
        );
    }
    "ALL_BUILD".to_owned()
}

/// A target does not repeat the custom commands of the targets it depends on
/// in the same directory.
fn inherit_visited(visited: &SourcesVisited, key: &str, depends: &[String]) {
    let mut visited = visited.borrow_mut();
    let mut mine = std::collections::HashSet::new();
    for depend in depends {
        mine.extend(visited.get(depend).into_iter().flatten().cloned());
    }
    visited.insert(key.to_owned(), mine);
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

/// The inputs of ZERO_CHECK, which is created before generation adds more.
fn list_inputs(ctx: &GenCtx) -> Vec<String> {
    let files: BTreeSet<String> = ctx
        .interp
        .makefiles
        .iter()
        .flat_map(|makefile| makefile.list_files.iter().cloned())
        .collect();
    let stamp = ctx.interp.ext.glob_verify.as_ref().map(|(_, stamp)| stamp);
    files.into_iter().chain(stamp.cloned()).collect()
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
    // dependency list per directory.  Both are always rewritten: a file they
    // list that is newer than them makes the next build run CMake again.
    for (dir, mf) in ctx.interp.makefiles.iter().enumerate() {
        let root = format!("{}/CMakeFiles", mf.binary_dir);
        let write = |name: &str, content: &[u8]| {
            crate::fsutil::write_generated_bytes(&std::path::Path::new(&root).join(name), content)
        };
        write(
            "generate.stamp",
            b"# CMake generation timestamp file for this directory.\n",
        )?;
        let mut inputs = ctx.list_files(dir);
        if let Some((_, stamp)) = &ctx.interp.ext.glob_verify {
            inputs.push(stamp.clone());
        }
        inputs.sort();
        inputs.dedup();
        let mut depend = String::from("# CMake generation dependency list for this directory.\n");
        for file in inputs {
            depend.push_str(&file);
            depend.push('\n');
        }
        write("generate.stamp.depend", depend.as_bytes())?;
    }
    Ok(())
}

/// `cmGlobalVisualStudio8Generator::AddCheckTarget`: the stamp files of all
/// directories, for ZERO_CHECK's `--check-stamp-list`.
pub(crate) fn write_stamp_list(interp: &crate::interp::Interp) -> std::io::Result<()> {
    if crate::util::is_on(
        interp
            .get_def("CMAKE_SUPPRESS_REGENERATION")
            .unwrap_or_default(),
    ) {
        return Ok(());
    }
    let stamps: String = interp
        .makefiles
        .iter()
        .map(|makefile| format!("{}/CMakeFiles/generate.stamp\n", makefile.binary_dir))
        .collect();
    write_if_different(
        &format!("{}/CMakeFiles/generate.stamp.list", interp.home_binary),
        stamps.as_bytes(),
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
        let targets = ctx.directory_targets(dir);
        let written = |target: &&&crate::state::Target| {
            normal.iter().any(|project| {
                project
                    .target
                    .is_some_and(|own| std::ptr::eq(own, **target))
            })
        };
        let mut names: Vec<&str> = Vec::new();
        names.extend(
            targets
                .configured
                .iter()
                .filter(written)
                .map(|t| t.name.as_str()),
        );
        names.extend(globals.iter().map(|global| global.name));
        names.extend(
            targets
                .generated
                .iter()
                .filter(written)
                .map(|t| t.name.as_str()),
        );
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
