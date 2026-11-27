//! Shell build phases for Xcode's modern build system.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io;

use super::super::{ctx::GenCtx, custom, flags, target as gt};
use super::pbx::{Graph, Index};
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
                path.replace(' ', "\\ ")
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
    mut collect: impl FnMut(custom::EvaluatedCommand),
) -> String {
    let mut script = String::from("set -e\n");
    for config in &ctx.configs {
        writeln!(script, "if test \"$CONFIGURATION\" = \"{config}\"; then :").unwrap();
        for command in commands {
            let spec = custom::spec_from_command(ctx, command);
            let evaluated = custom::evaluate_spec_cfg(ctx, &spec, config, config);
            append_script(&mut script, ctx, &evaluated, command.makefile);
            collect(evaluated);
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
    let cwd = flags::shell(&ctx.interp.home_binary);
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
    let commands: Vec<_> = target
        .custom_commands
        .iter()
        .filter(|command| command.kind == stage)
        .chain(symlinks.as_ref())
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
    let script = render_script(ctx, &commands, |evaluated| {
        outputs.extend(evaluated.byproducts);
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

pub(super) fn source_phases(
    graph: &mut Graph,
    ctx: &GenCtx,
    target: &Target,
) -> io::Result<Vec<Index>> {
    let directory = &ctx.interp.makefiles[target.makefile].binary_dir;
    let mut phases = Vec::new();
    let mut seen = BTreeSet::new();
    for source in gt::sources(ctx, target, &ctx.config).iter() {
        let Some(command) = attached_command(ctx, target.makefile, &source.path) else {
            continue;
        };
        if !seen.insert(&source.path) {
            continue;
        }
        if !command.depfile.is_empty() {
            ctx.error(
                command.backtrace.clone(),
                "cmake-rust Xcode generator does not support custom command DEPFILE.".to_owned(),
            );
            continue;
        }
        let mut inputs = BTreeSet::new();
        let mut outputs = BTreeSet::new();
        let script = render_script(ctx, &[command], |evaluated| {
            inputs.extend(evaluated.depends);
            outputs.extend(evaluated.outputs);
            outputs.extend(evaluated.byproducts);
        });
        let title = outputs.first().map_or_else(
            || filename_name(&source.path),
            |path| format!("Generate {}", relative_if_under(directory, path)),
        );
        let symbolic = inputs.iter().chain(&outputs).any(|path| {
            is_on_opt(gt::source_prop(ctx, target.makefile, path, "SYMBOLIC").as_deref())
        });
        phases.push(shell_phase(
            graph,
            &format!("{}:{}", target.name, source.path),
            Some(&title),
            script,
            inputs.into_iter().collect(),
            outputs.into_iter().collect(),
            symbolic,
        )?);
    }
    Ok(phases)
}
