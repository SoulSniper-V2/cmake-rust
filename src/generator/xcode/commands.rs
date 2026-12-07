//! Shell build phases for Xcode's modern build system.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io;
use std::path::Path;

use super::super::{ctx::GenCtx, custom, flags, link, target as gt};
use super::pbx::{Graph, Index, Kind};
use super::project::shell_phase;
use super::use_effective_platform_name;
use crate::outconv::{FLAG_ALLOW_MAKE_VARIABLES, FLAG_IS_UNIX, escape_for_shell};
use crate::state::{CustomCommand, CustomCommandKind, Target, TargetKind};
use crate::util::{filename_name, is_on_opt, relative_if_under};

fn script_variables(value: &str) -> String {
    value
        .replace("$(CONFIGURATION)", "$CONFIGURATION")
        .replace("$(EFFECTIVE_PLATFORM_NAME)", "$EFFECTIVE_PLATFORM_NAME")
}

/// cmGlobalXCodeGenerator::ConstructScript.
fn append_script(
    script: &mut String,
    ctx: &GenCtx,
    command: &custom::EvaluatedCommand,
    directory: usize,
) {
    let cwd = if command.working_directory.is_empty() {
        &ctx.interp.makefiles[directory].binary_dir
    } else {
        &command.working_directory
    };
    let flags = FLAG_IS_UNIX | FLAG_ALLOW_MAKE_VARIABLES;
    writeln!(
        script,
        "  cd {}",
        script_variables(&escape_for_shell(cwd, flags))
    )
    .unwrap();
    for argv in &command.command_lines {
        let Some(executable) = argv.first().filter(|value| !value.is_empty()) else {
            continue;
        };
        let mut line = escape_for_shell(&executable.replace("/./", "/"), flags);
        for argument in &argv[1..] {
            line.push(' ');
            let path = argument.replace("${EFFECTIVE_PLATFORM_NAME}", "$(EFFECTIVE_PLATFORM_NAME)");
            let argument = if command.escape_old_style {
                crate::outconv::escape_for_shell_old_style(&path)
            } else {
                let flags = FLAG_IS_UNIX
                    | if command.escape_allow_make_vars || path != *argument {
                        FLAG_ALLOW_MAKE_VARIABLES
                    } else {
                        0
                    };
                escape_for_shell(&path, flags)
            };
            line.push_str(&argument);
        }
        writeln!(script, "  {}", script_variables(&line)).unwrap();
    }
}

fn render_script(
    ctx: &GenCtx,
    commands: &[&CustomCommand],
    mut collect: impl FnMut(&str, &mut custom::EvaluatedCommand),
) -> String {
    let mut script = String::from("set -e\n");
    for config in &ctx.configs {
        writeln!(script, "if test \"$CONFIGURATION\" = \"{config}\"; then :").unwrap();
        for command in commands {
            let spec = custom::spec_from_command(ctx, command);
            let mut evaluated = custom::evaluate_spec_cfg(ctx, &spec, config, config);
            collect(config, &mut evaluated);
            append_script(&mut script, ctx, &evaluated, command.makefile);
        }
        script.push_str("fi\n");
    }
    script
}

/// cmGlobalGenerator::AddGlobalTarget_Install.
pub(super) fn install_phase(graph: &mut Graph, ctx: &GenCtx) -> io::Result<Index> {
    let exe = ctx.var_safe(0, "CMAKE_COMMAND");
    let cmake = ctx.target("cmake").filter(|_| {
        ctx.var(0, "CMake_BINARY_DIR").is_some()
            && !is_on_opt(ctx.var(0, "CMAKE_CROSSCOMPILING").as_deref())
    });
    let config = if use_effective_platform_name(ctx, 0) {
        "-DBUILD_TYPE=$CONFIGURATION -DEFFECTIVE_PLATFORM_NAME=$EFFECTIVE_PLATFORM_NAME"
    } else {
        "-DBUILD_TYPE=$CONFIGURATION$EFFECTIVE_PLATFORM_NAME"
    };
    let cwd = flags::shell(&ctx.interp.makefiles[super::project_root()].binary_dir);
    let mut script = String::from("set -e\n");
    for cfg in &ctx.configs {
        let command = cmake.map_or_else(
            || exe.clone(),
            |target| {
                gt::full_path(
                    &ctx.for_config(cfg),
                    target,
                    cfg,
                    gt::ArtifactType::Runtime,
                    false,
                )
            },
        );
        writeln!(
            script,
            "if test \"$CONFIGURATION\" = \"{cfg}\"; then :\n  cd {cwd}\n  {} {config} -P cmake_install.cmake\nfi",
            flags::shell(&command)
        )
        .unwrap();
    }
    shell_phase(
        graph,
        "",
        Some("CMake PostBuild Rules"),
        script,
        Vec::new(),
        Vec::new(),
        true,
    )
}

/// The post-build command of the PACKAGE (`cpack`) or RUN_TESTS (`ctest`)
/// global target (cmGlobalGenerator::AddGlobalTarget_Package/_Test with the
/// Xcode GetCMakeCFGIntDir).
pub(super) fn global_target_phase(
    graph: &mut Graph,
    ctx: &GenCtx,
    package: bool,
) -> io::Result<Index> {
    let bin = crate::util::filename_path(&ctx.var_safe(0, "CMAKE_COMMAND")).to_owned();
    let mut line = if package {
        format!(
            "{} -C $CONFIGURATION$EFFECTIVE_PLATFORM_NAME --config ./CPackConfig.cmake",
            flags::shell(&format!("{bin}/cpack"))
        )
    } else {
        let mut line = flags::shell(&format!("{bin}/ctest"));
        for arg in crate::util::expand_list(&ctx.var_safe(0, "CMAKE_CTEST_ARGUMENTS"), false) {
            line.push(' ');
            line.push_str(&flags::shell(&arg));
        }
        line
    };
    if !package {
        line.push_str(" -C $CONFIGURATION$EFFECTIVE_PLATFORM_NAME");
    }
    let cwd = flags::shell(&ctx.interp.makefiles[0].binary_dir);
    let mut script = String::from("set -e\n");
    for cfg in &ctx.configs {
        writeln!(
            script,
            "if test \"$CONFIGURATION\" = \"{cfg}\"; then :\n  cd {cwd}\n  {line}\nfi"
        )
        .unwrap();
    }
    shell_phase(
        graph,
        "",
        Some("CMake PostBuild Rules"),
        script,
        Vec::new(),
        Vec::new(),
        true,
    )
}

pub(super) fn target_phase(
    graph: &mut Graph,
    ctx: &GenCtx,
    target: &Target,
    stage: CustomCommandKind,
) -> io::Result<Option<Index>> {
    let symlinks = (stage == CustomCommandKind::PostBuild
        && target.kind == TargetKind::SharedLibrary
        && !target.is_framework_on_apple())
    .then(|| CustomCommand {
        kind: stage,
        makefile: target.makefile,
        command_lines: vec![vec![
            ctx.var_safe(target.makefile, "CMAKE_COMMAND"),
            "-E".to_owned(),
            "cmake_symlink_library".to_owned(),
            format!("$<TARGET_FILE:{}>", target.name),
            format!("$<TARGET_SONAME_FILE:{}>", target.name),
            format!("$<TARGET_LINKER_LIBRARY_FILE:{}>", target.name),
        ]],
        ..CustomCommand::default()
    });
    // CreateBuildPhases: the import library (.tbd) symlinks of a
    // non-framework target with an import library.
    let import_symlinks = (stage == CustomCommandKind::PostBuild
        && !target.is_framework_on_apple()
        && gt::has_import_library(ctx, target, ""))
    .then(|| CustomCommand {
        kind: stage,
        makefile: target.makefile,
        command_lines: vec![vec![
            ctx.var_safe(target.makefile, "CMAKE_COMMAND"),
            "-E".to_owned(),
            "cmake_symlink_library".to_owned(),
            format!("$<TARGET_IMPORT_FILE:{}>", target.name),
            format!("$<TARGET_SONAME_IMPORT_FILE:{}>", target.name),
            format!("$<TARGET_LINKER_IMPORT_FILE:{}>", target.name),
        ]],
        ..CustomCommand::default()
    });
    let commands: Vec<_> = target
        .custom_commands
        .iter()
        .filter(|command| command.kind == stage)
        .chain(symlinks.as_ref())
        .chain(import_symlinks.as_ref())
        .collect();
    if commands.is_empty() {
        return Ok(None);
    }
    let (title, mut inputs) = match stage {
        CustomCommandKind::PreBuild => ("CMake PreBuild Rules", Vec::new()),
        CustomCommandKind::PreLink => ("CMake PreLink Rules", Vec::new()),
        CustomCommandKind::PostBuild => ("CMake PostBuild Rules", bundle_inputs(ctx, target)),
        _ => unreachable!("target build command stage"),
    };
    inputs.dedup();
    let mut outputs = BTreeSet::new();
    let script = render_script(ctx, &commands, |_, evaluated| {
        outputs.extend(evaluated.byproducts.iter().cloned());
    });
    shell_phase(
        graph,
        &format!("{}:{title}", target.name),
        Some(title),
        script,
        inputs,
        outputs.into_iter().collect(),
        true,
    )
    .map(Some)
}

fn bundle_inputs(ctx: &GenCtx, target: &Target) -> Vec<String> {
    if !target.is_bundle_on_apple() {
        return Vec::new();
    }
    let mut inputs = [
        "${DWARF_DSYM_FOLDER_PATH}/${DWARF_DSYM_FILE_NAME}/Contents/Resources/DWARF/${PRODUCT_NAME}",
        "${DWARF_DSYM_FOLDER_PATH}/${DWARF_DSYM_FILE_NAME}/Contents/Info.plist",
        "$(TARGET_BUILD_DIR)/$(EXECUTABLE_PATH)",
        "$(TARGET_BUILD_DIR)/$(INFOPLIST_PATH)",
    ].map(str::to_owned).to_vec();
    for source in gt::sources(ctx, target, &ctx.config)
        .iter()
        .filter(|source| source.kind == gt::SourceKind::Resource && source.path.ends_with(".plist"))
    {
        inputs.push(format!(
            "$(TARGET_BUILD_DIR)/$(UNLOCALIZED_RESOURCES_FOLDER_PATH)/{}",
            filename_name(&source.path),
        ));
    }
    inputs
}

fn attached_command<'a>(ctx: &GenCtx<'a>, dir: usize, path: &str) -> Option<&'a CustomCommand> {
    let index = crate::commands::target::find_known_source(ctx.interp, dir, path)?;
    ctx.interp.ext.sources[&dir][index].custom_command.as_ref()
}

type SourceIdentity = (usize, String);
pub(super) type SourceCommand<'a> = (String, &'a CustomCommand);

/// cmGlobalXCodeGenerator::CreateRunScriptBuildPhases visits the producing
/// commands of each source dependency before emitting the source's phase.
fn visit_source<'a>(
    ctx: &GenCtx<'a>,
    dir: usize,
    path: &str,
    dependencies: Option<&BTreeMap<String, Vec<String>>>,
    seen: &mut BTreeSet<SourceIdentity>,
    commands: &mut Vec<SourceCommand<'a>>,
) {
    let Some(command) = attached_command(ctx, dir, path) else {
        return;
    };
    if !seen.insert((dir, path.to_owned())) {
        return;
    }
    if let Some(inputs) = dependencies.and_then(|edges| edges.get(path)) {
        for input in inputs {
            visit_source(ctx, dir, input, dependencies, seen, commands);
        }
    }
    commands.push((path.to_owned(), command));
}

/// Commands already assigned to a dependency do not need another shell phase.
/// Independent owners of one command are rejected by the modern build system.
pub(super) fn plan_sources<'a>(
    ctx: &GenCtx<'a>,
    targets: &[&Target],
) -> Option<BTreeMap<String, Vec<SourceCommand<'a>>>> {
    let mut keys: Vec<_> = targets
        .iter()
        .map(|target| ctx.target_key(target))
        .collect();
    keys.sort_by_key(|key| ctx.interp.ext.targets[key].makefile);
    let mut order = link::dependency_ordered_keys(ctx, &keys);
    order.sort_by_key(|key| ctx.interp.ext.targets[key].makefile);
    let mut visited = BTreeMap::<String, BTreeSet<SourceIdentity>>::new();
    let mut owners = BTreeMap::<SourceIdentity, Vec<String>>::new();
    let mut plan = BTreeMap::new();
    for key in order {
        let target = &ctx.interp.ext.targets[&key];
        let mut seen = BTreeSet::new();
        for dependency in link::target_depends(ctx, target).iter() {
            if let Some(paths) = visited.get(&dependency.key) {
                seen.extend(paths.iter().cloned());
            }
        }
        let mut commands = Vec::new();
        let dependencies = ctx.interp.ext.source_dependencies.get(&key);
        for source in gt::sources(ctx, target, &ctx.config).iter() {
            visit_source(
                ctx,
                target.makefile,
                &source.path,
                dependencies,
                &mut seen,
                &mut commands,
            );
        }
        for (path, _) in &commands {
            owners
                .entry((target.makefile, path.clone()))
                .or_default()
                .push(target.name.clone());
        }
        visited.insert(key.clone(), seen);
        plan.insert(key, commands);
    }
    for ((directory, path), targets) in owners {
        if targets.len() > 1 {
            let description = attached_command(ctx, directory, &path)
                .and_then(|command| command.outputs.first())
                .map_or_else(
                    || format!("driven by\n  {path}"),
                    |output| format!("generating\n  {output}"),
                );
            ctx.error(
                ctx.dir_backtrace(directory),
                format!(
                    "The custom command {description}\nis attached to multiple targets:\n  {}\nbut none of these is a common dependency of the other(s).  This is not allowed by the Xcode \"new build system\".",
                    targets.join("\n  "),
                ),
            );
            return None;
        }
    }
    Some(plan)
}

pub(super) fn source_phases(
    graph: &mut Graph,
    ctx: &GenCtx,
    target: &Target,
    commands: &[SourceCommand<'_>],
) -> io::Result<Vec<Index>> {
    let directory = &ctx.interp.makefiles[target.makefile].binary_dir;
    let mut phases = Vec::new();
    for (path, command) in commands {
        let key = format!("{}:{path}", target.name);
        let depfile = if command.depfile.is_empty() {
            None
        } else {
            Some(create_depfiles(ctx, directory, &key)?)
        };
        let mut inputs = BTreeSet::new();
        let mut outputs = BTreeSet::new();
        let script = render_script(ctx, std::slice::from_ref(command), |config, evaluated| {
            if let Some(prefix) = &depfile
                && !evaluated.command_lines.is_empty()
            {
                let makefile = &ctx.interp.makefiles[command.makefile];
                evaluated.command_lines.push(vec![
                    ctx.interp.cmake_command.clone(),
                    "-E".to_owned(),
                    "cmake_transform_depfile".to_owned(),
                    "Xcode".to_owned(),
                    "gccdepfile".to_owned(),
                    ctx.interp.home_source.clone(),
                    makefile.source_dir.clone(),
                    ctx.interp.home_binary.clone(),
                    makefile.binary_dir.clone(),
                    evaluated.full_depfile.clone(),
                    format!("{prefix}.{config}.d"),
                ]);
            }
            inputs.extend(evaluated.depends.iter().cloned());
            outputs.extend(evaluated.outputs.iter().cloned());
            outputs.extend(evaluated.byproducts.iter().cloned());
        });
        let title = outputs.first().map_or_else(
            || filename_name(path),
            |path| format!("Generate {}", relative_if_under(directory, path)),
        );
        let symbolic = inputs.iter().chain(&outputs).any(|path| {
            is_on_opt(gt::source_prop(ctx, target.makefile, path, "SYMBOLIC").as_deref())
        });
        let phase = shell_phase(
            graph,
            &key,
            Some(&title),
            script,
            inputs.into_iter().collect(),
            outputs.into_iter().collect(),
            symbolic,
        )?;
        if let Some(prefix) = depfile {
            graph.set(
                phase,
                "dependencyFile",
                format!("{prefix}.$(CONFIGURATION).d").into(),
            );
        }
        phases.push(phase);
    }
    Ok(phases)
}

/// Xcode expects to find a dependency file even on the first build.
fn create_depfiles(ctx: &GenCtx, directory: &str, key: &str) -> io::Result<String> {
    let directory = Path::new(directory).join("CMakeFiles/d");
    std::fs::create_dir_all(&directory)?;
    let prefix = directory.join(Kind::ShellScript.id(key)?);
    let prefix = prefix.to_string_lossy();
    for config in &ctx.configs {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(format!("{prefix}.{config}.d"))
        {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(prefix.into_owned())
}
