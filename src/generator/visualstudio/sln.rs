//! `.sln` generation (cmGlobalVisualStudio7/8/71Generator).

use super::project::VsTarget;
use super::{VsGeneratorState, project_guid, windows_slashes, write_if_different};
use crate::generator::ctx::GenCtx;

const CXX_PROJECT_TYPE: &str = "8BC9CEB8-8B4A-11D0-8D11-00A0C91BC942";
const SOLUTION_FOLDER_TYPE: &str = "2150E333-8FDC-42A3-9474-1A3956D46DE8";
const FOLDER_GUID_PREFIX: &str = "CMAKE_FOLDER_GUID_";

pub struct SlnProject<'a> {
    pub target: &'a VsTarget<'a>,
    pub dependencies: Vec<String>,
    pub active_configs: std::collections::BTreeSet<String>,
    pub folder: String,
}

fn solution_folders(
    projects: &[SlnProject],
) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
    let mut folders: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for project in projects {
        if let Some(terminal) = create_solution_folder(&mut folders, &project.folder) {
            folders
                .entry(terminal)
                .or_default()
                .insert(project.target.name.clone());
        }
    }
    folders
}

fn create_solution_folder(
    folders: &mut std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    path: &str,
) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let mut cumulative = String::new();
    for token in path.split('/').filter(|token| !token.is_empty()) {
        if cumulative.is_empty() {
            cumulative = format!("{FOLDER_GUID_PREFIX}{token}");
        } else {
            folders
                .entry(cumulative.clone())
                .or_default()
                .insert(format!("{cumulative}/{token}"));
            cumulative = format!("{cumulative}/{token}");
        }
    }
    if cumulative.is_empty() {
        None
    } else {
        folders.entry(cumulative.clone()).or_default();
        Some(cumulative)
    }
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
    let folders = solution_folders(projects);
    for key in folders.keys() {
        let guid = project_guid(&ctx.interp.home_binary, key);
        let full_name = key.replace('/', "\\");
        let display = full_name
            .strip_prefix(FOLDER_GUID_PREFIX)
            .unwrap_or(&full_name);
        let name_only = display.rsplit('\\').next().unwrap_or(display);
        out.push_str(&format!(
            "Project(\"{{{SOLUTION_FOLDER_TYPE}}}\") = \"{name_only}\", \"{display}\", \"{{{guid}}}\"\r\nEndProject\r\n"
        ));
    }
    for project in projects {
        let target = project.target;
        let relative = crate::util::relative_path(&ctx.interp.home_binary, &target.dir);
        let relative = if relative.is_empty() || relative == "." {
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
            if project.active_configs.contains(config) {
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
    if !folders.is_empty() {
        out.push_str("\tGlobalSection(NestedProjects) = preSolution\r\n");
        for (parent, children) in &folders {
            let parent_guid = project_guid(&ctx.interp.home_binary, parent);
            for child in children {
                let child_guid = project_guid(&ctx.interp.home_binary, child);
                out.push_str(&format!("\t\t{{{child_guid}}} = {{{parent_guid}}}\r\n"));
            }
        }
        out.push_str("\tEndGlobalSection\r\n");
    }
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
