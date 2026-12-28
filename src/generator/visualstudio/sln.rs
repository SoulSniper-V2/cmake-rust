//! `.sln` generation (cmGlobalVisualStudio7/8/71Generator).

use super::project::VsTarget;
use super::{VsGeneratorState, project_guid, windows_slashes, write_if_different};
use crate::generator::ctx::GenCtx;
use crate::state::{Target, TargetKind};

const CXX_PROJECT_TYPE: &str = "8BC9CEB8-8B4A-11D0-8D11-00A0C91BC942";
const SOLUTION_FOLDER_TYPE: &str = "2150E333-8FDC-42A3-9474-1A3956D46DE8";
const FOLDER_GUID_PREFIX: &str = "CMAKE_FOLDER_GUID_";

/// `cmGlobalVisualStudio8Generator::NeedsDeploy`.
fn needs_deploy(ctx: &GenCtx, target: &Target, config: &str) -> bool {
    if !matches!(
        target.kind,
        TargetKind::Executable | TargetKind::SharedLibrary
    ) {
        return false;
    }
    let enabled = |value: &str| {
        let ctx = ctx.for_config(config);
        crate::util::is_on(&ctx.genex_full(value, target.makefile, None, None, true, &[]))
    };
    if let Some(value) = target.props.get("VS_SOLUTION_DEPLOY") {
        return enabled(value);
    }
    if target
        .props
        .get("VS_NO_SOLUTION_DEPLOY")
        .is_some_and(enabled)
    {
        return false;
    }
    matches!(
        &*ctx.var_safe(0, "CMAKE_SYSTEM_NAME"),
        "WindowsCE" | "WindowsPhone" | "WindowsStore"
    )
}

/// `cmGlobalVisualStudio7Generator::ExternalProjectType`.
fn external_project_type(path: &str) -> &'static str {
    match crate::util::filename_last_extension(path).as_str() {
        ".vbproj" => "F184B08F-C81C-45F6-A57F-5ABD9991F28F",
        ".csproj" => "FAE04EC0-301F-11D3-BF4B-00C04F79EFBC",
        ".fsproj" => "F2A71F9B-5D33-465A-A702-920D77279786",
        ".vdproj" => "54435603-DBB4-11D2-8724-00A0C9A8B90C",
        ".dbproj" => "C8D11400-126E-41CD-887F-60BD40844F9E",
        ".wixproj" => "930C7802-8A8C-48F9-8165-68863BCCD9DD",
        ".pyproj" => "888888A0-9F3D-457C-B088-3A5042F75D52",
        _ => CXX_PROJECT_TYPE,
    }
}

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
    name: &str,
    root_binary: &str,
    projects: &[SlnProject],
) -> std::io::Result<()> {
    let mut out =
        String::from("\u{feff}\nMicrosoft Visual Studio Solution File, Format Version 12.00\n");
    // cmGlobalVisualStudioGenerator::WriteSLNHeader: VS 2015/2017 use
    // their unversioned historical banner, while VS 2019+ write "Version".
    match state.version {
        14 if state.express_edition => {
            out.push_str("# Visual Studio Express 14 for Windows Desktop\n")
        }
        14 => out.push_str("# Visual Studio 14\n"),
        15 => out.push_str("# Visual Studio 15\n"),
        16 if state.express_edition => {
            out.push_str("# Visual Studio Express 16 for Windows Desktop\n")
        }
        17 if state.express_edition => {
            out.push_str("# Visual Studio Express 17 for Windows Desktop\n")
        }
        _ => out.push_str(&format!("# Visual Studio Version {}\n", state.version)),
    }
    let folders = solution_folders(projects);
    for key in folders.keys() {
        let guid = project_guid(ctx.interp, key);
        let full_name = key.replace('/', "\\");
        let display = full_name
            .strip_prefix(FOLDER_GUID_PREFIX)
            .unwrap_or(&full_name);
        let name_only = display.rsplit('\\').next().unwrap_or(display);
        out.push_str(&format!(
            "Project(\"{{{SOLUTION_FOLDER_TYPE}}}\") = \"{name_only}\", \"{display}\", \"{{{guid}}}\"\nEndProject\n"
        ));
    }
    for project in projects {
        let target = project.target;
        let relative = crate::util::relative_path(root_binary, &target.dir);
        let relative = if relative.is_empty() || relative == "." {
            String::new()
        } else {
            format!("{}\\", windows_slashes(&relative))
        };
        let (kind, path) = match target.external() {
            Some(path) => (
                target
                    .target
                    .and_then(|target| target.props.get("VS_PROJECT_TYPE"))
                    .unwrap_or_else(|| external_project_type(path)),
                windows_slashes(path),
            ),
            None => (
                CXX_PROJECT_TYPE,
                format!("{relative}{}.vcxproj", target.name),
            ),
        };
        out.push_str(&format!(
            "Project(\"{{{kind}}}\") = \"{}\", \"{path}\", \"{{{}}}\"\n",
            target.name, target.guid
        ));
        if target.external().is_some() && project.dependencies.is_empty() {
            out.push_str("EndProject\n");
            continue;
        }
        out.push_str("\tProjectSection(ProjectDependencies) = postProject\n");
        let mut deps = project.dependencies.clone();
        deps.sort();
        deps.dedup();
        for dep in deps {
            let guid = project_guid(ctx.interp, &dep);
            out.push_str(&format!("\t\t{{{guid}}} = {{{guid}}}\n"));
        }
        out.push_str("\tEndProjectSection\nEndProject\n");
    }
    out.push_str("Global\n");
    out.push_str("\tGlobalSection(SolutionConfigurationPlatforms) = preSolution\n");
    for config in configs {
        out.push_str(&format!(
            "\t\t{0}|{1} = {0}|{1}\n",
            config,
            state.platform_name()
        ));
    }
    out.push_str("\tEndGlobalSection\n");
    out.push_str("\tGlobalSection(ProjectConfigurationPlatforms) = postSolution\n");
    for project in projects {
        let external = project
            .target
            .target
            .filter(|_| project.target.external().is_some());
        let property = |name: &str| external.and_then(|target| target.props.get(name));
        let platform = state.platform_name();
        let own_platform = property("VS_PLATFORM_MAPPING")
            .filter(|mapping| !mapping.is_empty())
            .unwrap_or(platform);
        for config in configs {
            let mapped = property(&format!(
                "MAP_IMPORTED_CONFIG_{}",
                config.to_ascii_uppercase()
            ));
            let own_config = crate::util::expand_list(mapped.unwrap_or_default(), false)
                .into_iter()
                .next()
                .unwrap_or_else(|| config.clone());
            let guid = &project.target.guid;
            let mut line = |kind: &str| {
                out.push_str(&format!(
                    "\t\t{{{guid}}}.{config}|{platform}.{kind} = {own_config}|{own_platform}\n"
                ));
            };
            line("ActiveCfg");
            if project.active_configs.contains(config) {
                line("Build.0");
            }
            if project
                .target
                .target
                .is_some_and(|target| needs_deploy(ctx, target, &own_config))
            {
                line("Deploy.0");
            }
        }
    }
    out.push_str("\tEndGlobalSection\n");
    if !folders.is_empty() {
        out.push_str("\tGlobalSection(NestedProjects) = preSolution\n");
        for (parent, children) in &folders {
            let parent_guid = project_guid(ctx.interp, parent);
            for child in children {
                let child_guid = project_guid(ctx.interp, child);
                out.push_str(&format!("\t\t{{{child_guid}}} = {{{parent_guid}}}\n"));
            }
        }
        out.push_str("\tEndGlobalSection\n");
    }
    let solution_guid = project_guid(ctx.interp, &format!("{name}.sln"));
    out.push_str("\tGlobalSection(ExtensibilityGlobals) = postSolution\n");
    out.push_str(&format!("\t\tSolutionGuid = {{{solution_guid}}}\n"));
    out.push_str("\tEndGlobalSection\n");
    out.push_str("\tGlobalSection(ExtensibilityAddIns) = postSolution\n");
    out.push_str("\tEndGlobalSection\nEndGlobal\n");
    write_if_different(&format!("{root_binary}/{name}.sln"), out.as_bytes())
}
