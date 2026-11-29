//! `.sln` generation (cmGlobalVisualStudio7/8/71Generator).

use super::project::VsTarget;
use super::{VsGeneratorState, project_guid, windows_slashes, write_if_different};
use crate::generator::ctx::GenCtx;
use crate::state::TargetKind;

const CXX_PROJECT_TYPE: &str = "8BC9CEB8-8B4A-11D0-8D11-00A0C91BC942";

pub struct SlnProject<'a> {
    pub target: &'a VsTarget<'a>,
    pub dependencies: Vec<String>,
    pub build: bool,
}

pub fn write_solution(
    ctx: &GenCtx,
    state: &VsGeneratorState,
    configs: &[String],
    projects: &[SlnProject],
) -> std::io::Result<()> {
    let name = ctx.var_safe(0, "CMAKE_PROJECT_NAME");
    let mut out =
        String::from("\u{feff}\r\nMicrosoft Visual Studio Solution File, Format Version 12.00\r\n");
    out.push_str(&format!("# Visual Studio Version {}\r\n", state.version));
    for project in projects {
        let target = project.target;
        let relative = crate::util::relative_path(&ctx.interp.home_binary, &target.dir);
        let relative = if relative == "." {
            String::new()
        } else {
            format!("{}\\", windows_slashes(&relative))
        };
        out.push_str(&format!(
            "Project(\"{{{CXX_PROJECT_TYPE}}}\") = \"{}\", \"{}{}.vcxproj\", \"{{{}}}\"\r\n",
            target.name, relative, target.name, target.guid
        ));
        out.push_str("\tProjectSection(ProjectDependencies) = postProject\r\n");
        let mut deps = project.dependencies.clone();
        deps.sort();
        deps.dedup();
        for dep in deps {
            let guid = project_guid(&ctx.interp.home_binary, &dep);
            out.push_str(&format!("\t\t{{{guid}}} = {{{guid}}}\r\n"));
        }
        out.push_str("\tEndProjectSection\r\nEndProject\r\n");
    }
    out.push_str("Global\r\n");
    out.push_str("\tGlobalSection(SolutionConfigurationPlatforms) = preSolution\r\n");
    for config in configs {
        out.push_str(&format!(
            "\t\t{0}|{1} = {0}|{1}\r\n",
            config,
            state.platform_name()
        ));
    }
    out.push_str("\tEndGlobalSection\r\n");
    out.push_str("\tGlobalSection(ProjectConfigurationPlatforms) = postSolution\r\n");
    for project in projects {
        for config in configs {
            out.push_str(&format!(
                "\t\t{{{}}}.{}|{}.ActiveCfg = {}|{}\r\n",
                project.target.guid,
                config,
                state.platform_name(),
                config,
                state.platform_name()
            ));
            if project.build {
                out.push_str(&format!(
                    "\t\t{{{}}}.{}|{}.Build.0 = {}|{}\r\n",
                    project.target.guid,
                    config,
                    state.platform_name(),
                    config,
                    state.platform_name()
                ));
            }
        }
    }
    out.push_str("\tEndGlobalSection\r\n");
    let solution_guid = project_guid(&ctx.interp.home_binary, &format!("{name}.sln"));
    out.push_str("\tGlobalSection(ExtensibilityGlobals) = postSolution\r\n");
    out.push_str(&format!("\t\tSolutionGuid = {{{solution_guid}}}\r\n"));
    out.push_str("\tEndGlobalSection\r\n");
    out.push_str("\tGlobalSection(ExtensibilityAddIns) = postSolution\r\n");
    out.push_str("\tEndGlobalSection\r\nEndGlobal\r\n");
    write_if_different(
        &format!("{}/{name}.sln", ctx.interp.home_binary),
        out.as_bytes(),
    )
}

pub fn is_build_target(kind: TargetKind) -> bool {
    !matches!(
        kind,
        TargetKind::InterfaceLibrary | TargetKind::GlobalTarget
    )
}
