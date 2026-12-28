//! `.vcxproj` and `.vcxproj.filters` generation.

use std::collections::{BTreeSet, HashMap};

use super::options::{Options, Tool, escape_msbuild, load_flag_table};
use super::{VsGeneratorState, project_guid, windows_slashes, write_if_different};
use crate::cache::convert_to_unix_slashes;
use crate::cmregex::Regex;
use crate::generator::ctx::GenCtx;
use crate::generator::custom;
use crate::generator::flags::{
    include_directories, usage_item_fragments, visual_studio_compile_flags,
};
use crate::generator::pch;
use crate::generator::target::{self, ArtifactType};
use crate::state::{SourceGroup, Target, TargetKind};
use crate::util::{collapse_full_path, is_full_path, relative_path};

fn esc(value: &str) -> String {
    super::xml::escape_xml(value)
}

fn attr_esc(value: &str) -> String {
    super::xml::escape_attr(value)
}

fn escape_comment(comment: &str) -> String {
    let mut out = String::new();
    for ch in comment.chars() {
        match ch {
            '\r' => {}
            '\n' => out.push('\t'),
            '"' | '|' | '&' | '<' | '>' | '^' => {
                out.push('^');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn tag(indent: usize, name: &str, value: &str) -> String {
    let pad = " ".repeat(indent);
    format!("{pad}<{name}>{}</{name}>\n", esc(value))
}

fn cond_tag(indent: usize, name: &str, condition: &str, value: &str) -> String {
    let pad = " ".repeat(indent);
    format!(
        "{pad}<{name} Condition=\"{}\">{}</{name}>\n",
        attr_esc(condition),
        esc(value)
    )
}

pub fn condition(config: &str, platform: &str) -> String {
    format!("'$(Configuration)|$(Platform)'=='{config}|{platform}'")
}

#[derive(Clone)]
pub struct VsTarget<'a> {
    pub name: String,
    pub target: Option<&'a Target>,
    pub dir: String,
    pub guid: String,
}

impl<'a> VsTarget<'a> {
    pub fn new(ctx: &GenCtx<'a>, name: &str, target: Option<&'a Target>, dir: String) -> Self {
        Self {
            name: name.to_owned(),
            target,
            dir,
            guid: project_guid(&ctx.interp.home_binary, name),
        }
    }
    pub fn project_path(&self) -> String {
        format!("{}/{}.vcxproj", self.dir.trim_end_matches('/'), self.name)
    }
}

/// A `cmSourceGroup` node used for `.vcxproj.filters` generation.
struct FilterGroup {
    name: String,
    full_name: String,
    regex: Option<String>,
    files: BTreeSet<String>,
    children: Vec<FilterGroup>,
}

impl FilterGroup {
    fn new(name: &str, regex: Option<String>, parent_name: &str) -> Self {
        let full_name = if parent_name.is_empty() {
            name.to_owned()
        } else {
            format!("{parent_name}\\{name}")
        };
        Self {
            name: name.to_owned(),
            full_name,
            regex,
            files: BTreeSet::new(),
            children: Vec::new(),
        }
    }

    fn matches_files(&self, source: &str) -> bool {
        self.files.contains(source)
    }

    fn matches_regex(&self, source: &str) -> bool {
        Regex::new(self.regex.as_deref().unwrap_or("^$"))
            .ok()
            .is_some_and(|regex| regex.find(source).is_some())
    }

    fn match_files<'g>(&'g self, source: &str) -> Option<&'g FilterGroup> {
        if self.matches_files(source) {
            return Some(self);
        }
        self.children
            .iter()
            .find_map(|group| group.match_files(source))
    }

    fn match_regex<'g>(&'g self, source: &str) -> Option<&'g FilterGroup> {
        if let Some(found) = self
            .children
            .iter()
            .find_map(|group| group.match_regex(source))
        {
            return Some(found);
        }
        self.matches_regex(source).then_some(self)
    }

    fn lookup_child(&self, name: &str) -> Option<usize> {
        self.children.iter().position(|group| group.name == name)
    }
}

/// `cmMakefile::AddSourceGroup`: merge one flattened user group into the
/// tree, creating missing intermediate nodes.
fn insert_filter_group(groups: &mut Vec<FilterGroup>, name: &str, sg: &SourceGroup) {
    let parts: Vec<&str> = name.split('\\').filter(|part| !part.is_empty()).collect();
    if parts.is_empty() {
        groups[0].files.extend(sg.files.iter().cloned());
        if sg.regex.is_some() {
            groups[0].regex = sg.regex.clone();
        }
        return;
    }
    let mut index = groups
        .iter()
        .position(|group| group.name == parts[0])
        .unwrap_or_else(|| {
            groups.push(FilterGroup::new(parts[0], None, ""));
            groups.len() - 1
        });
    let mut node = &mut groups[index];
    for part in &parts[1..] {
        index = node.lookup_child(part).unwrap_or_else(|| {
            let full = node.full_name.clone();
            node.children.push(FilterGroup::new(part, None, &full));
            node.children.len() - 1
        });
        node = &mut node.children[index];
    }
    if sg.regex.is_some() {
        node.regex = sg.regex.clone();
    }
    node.files.extend(sg.files.iter().cloned());
}

/// `cmMakefile::GetSourceGroups` for one directory.
fn filter_groups(ctx: &GenCtx<'_>, dir: usize) -> Vec<FilterGroup> {
    const DEFAULTS: &[(&str, &str)] = &[
        ("", "^.*$"),
        (
            "Source Files",
            "\\.(C|F|M|c|c\\+\\+|cc|cpp|mpp|cxx|ixx|cppm|ccm|cxxm|c\\+\\+m|cu|f|f90|for|fpp|ftn|m|mm|rc|def|r|odl|idl|hpj|bat)$",
        ),
        ("Header Files", "\\.(h|hh|h\\+\\+|hm|hpp|hxx|in|txx|inl)$"),
        ("Precompile Header File", "cmake_pch(_[^.]+)?\\.(h|hxx)$"),
        ("CMake Rules", "\\.rule$"),
        (
            "Resources",
            "\\.(pdf|plist|png|jpeg|jpg|storyboard|xcassets)$",
        ),
        ("Object Files", "\\.(lo|o|obj)$"),
        ("Object Libraries", "^MATCH_NO_SOURCES$"),
    ];
    let mut groups: Vec<FilterGroup> = DEFAULTS
        .iter()
        .map(|(name, regex)| FilterGroup::new(name, Some((*regex).to_owned()), ""))
        .collect();
    if let Some(user) = ctx.interp.ext.source_groups.get(&dir) {
        let mut user: Vec<_> = user.iter().collect();
        user.sort_by_key(|(_, group)| group.seq);
        for (name, group) in user {
            insert_filter_group(&mut groups, name, group);
        }
    }
    groups
}

/// `cmMakefile::FindSourceGroup`: explicit file claims first, then regexes,
/// both scanning top-level groups in reverse creation order.
fn find_filter_group<'g>(groups: &'g [FilterGroup], source: &str) -> &'g FilterGroup {
    for group in groups.iter().rev() {
        if let Some(found) = group.match_files(source) {
            return found;
        }
    }
    for group in groups.iter().rev() {
        if let Some(found) = group.match_regex(source) {
            return found;
        }
    }
    &groups[0]
}

fn add_filter_with_parents(filters: &mut BTreeSet<String>, filter: &str) {
    let parts = filter.split('\\');
    let mut current = String::new();
    for part in parts {
        if !current.is_empty() {
            current.push('\\');
        }
        current.push_str(part);
        if !current.is_empty() {
            filters.insert(current.clone());
        }
    }
}

struct AllConfigSource {
    info: target::SourceInfo,
    configs: Vec<String>,
}

pub struct ProjectWriter<'a> {
    pub ctx: &'a GenCtx<'a>,
    pub state: &'a VsGeneratorState,
    pub configs: &'a [String],
}

impl<'a> ProjectWriter<'a> {
    /// `cmVisualStudio10TargetGenerator::WriteStdOutEncodingUtf8`.
    fn write_stdout_encoding(&self, xml: &mut String) {
        if self.state.utf8_encoding_supported() {
            xml.push_str("      <UseUtf8Encoding>Always</UseUtf8Encoding>\n");
        } else if self.state.stdout_encoding_supported() {
            xml.push_str("      <StdOutEncoding>UTF-8</StdOutEncoding>\n");
        }
    }

    pub fn write_target(
        &self,
        project: &VsTarget<'a>,
        references: &[VsTarget<'a>],
    ) -> std::io::Result<()> {
        let target = project.target.expect("normal target");
        let mut xml = String::from("\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        self.write_header(
            &mut xml,
            &project.name,
            &project.guid,
            self.configuration_type(target),
            false,
            Some(target),
        );
        self.write_path_options(&mut xml, target);
        if matches!(target.kind, TargetKind::SharedLibrary) {
            xml.push_str("  <PropertyGroup />\n");
        }
        for config in self.configs {
            let config_ctx = self.ctx.for_config(config);
            if let Some(info) = target::module_definition_info(&config_ctx, target, config)
                && info.def_file_generated
            {
                self.write_symbol_export_objects(target, config, &info)?;
            }
            self.write_item_definition_group(&mut xml, target, config);
        }
        self.write_regeneration_rule(&mut xml, target);
        self.write_sources(&mut xml, target);
        xml.push_str("  <ItemGroup />\n");
        self.write_project_references(&mut xml, project, references);
        xml.push_str("  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.targets\" />\n");
        xml.push_str("  <ImportGroup Label=\"ExtensionTargets\">\n  </ImportGroup>\n");
        xml.push_str("</Project>");
        write_if_different(&project.project_path(), xml.as_bytes())?;
        self.write_filters(project, target)
    }

    pub fn write_utility(
        &self,
        project: &VsTarget<'a>,
        references: &[VsTarget<'a>],
        postbuild: Option<(&str, bool)>,
        rule: UtilityRule<'_>,
    ) -> std::io::Result<()> {
        let mut xml = String::from("\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        self.write_header(
            &mut xml,
            &project.name,
            &project.guid,
            "Utility",
            true,
            None,
        );
        xml.push_str(
            "  <PropertyGroup>\n    <_ProjectFileVersion>10.0.20506.1</_ProjectFileVersion>\n",
        );
        for config in self.configs {
            xml.push_str(&cond_tag(
                4,
                "IntDir",
                &condition(config, self.state.platform_name()),
                "$(Platform)\\$(Configuration)\\$(ProjectName)\\",
            ));
        }
        xml.push_str("  </PropertyGroup>\n");
        for config in self.configs {
            xml.push_str(&format!(
                "  <ItemDefinitionGroup Condition=\"{}\">\n",
                attr_esc(&condition(config, self.state.platform_name()))
            ));
            if let Some((command, utf8)) = postbuild {
                xml.push_str("    <PostBuildEvent>\n");
                if utf8 {
                    self.write_stdout_encoding(&mut xml);
                }
                xml.push_str("      <Message></Message>\n");
                xml.push_str(&format!(
                    "      <Command>{}</Command>\n",
                    esc(&batch_script(config, command))
                ));
                xml.push_str("    </PostBuildEvent>\n");
            } else {
                self.write_empty_midl(&mut xml);
            }
            xml.push_str("  </ItemDefinitionGroup>\n");
        }
        let force_rule = matches!(rule, UtilityRule::Force { .. });
        let mut depfile_import = false;
        match rule.clone() {
            UtilityRule::RegenerateZero { rule_file, inputs } => {
                let stamps: Vec<String> = self
                    .ctx
                    .interp
                    .makefiles
                    .iter()
                    .map(|mf| format!("{}/CMakeFiles/generate.stamp", mf.binary_dir))
                    .collect();
                let command = self.regeneration_command(&[
                    "--check-stamp-list".to_owned(),
                    "CMakeFiles/generate.stamp.list".to_owned(),
                    "--vs-solution-file".to_owned(),
                    format!(
                        "{}/{}.sln",
                        self.ctx.interp.home_binary,
                        crate::generator::ghs::project_name(self.ctx, 0)
                    ),
                ]);
                self.write_custom_build(
                    &mut xml,
                    &rule_file,
                    "Checking Build System",
                    &command,
                    &inputs,
                    &stamps,
                    true,
                    true,
                );
            }
            UtilityRule::RegenerateNormal { dir, inputs } => {
                let list_file = self.list_file(dir);
                let existing =
                    crate::commands::target::find_known_source(self.ctx.interp, dir, &list_file)
                        .and_then(|index| {
                            self.ctx.interp.ext.sources[&dir][index]
                                .custom_command
                                .as_ref()
                                .map(|command| (index, command))
                        });
                if let Some((index, command)) = existing {
                    let generated = self.ctx.interp.ext.sources[&dir][index].generated;
                    depfile_import |=
                        self.write_custom_rule(&mut xml, &list_file, generated, command)?;
                } else {
                    let inputs: Vec<String> = inputs
                        .iter()
                        .filter(|input| **input != list_file)
                        .cloned()
                        .collect();
                    let stamp = format!(
                        "{}/CMakeFiles/generate.stamp",
                        self.ctx.interp.makefiles[dir].binary_dir
                    );
                    let command = self
                        .regeneration_command(&["--check-stamp-file".to_owned(), stamp.clone()]);
                    let message = format!(
                        "Building Custom Rule {}",
                        convert_to_unix_slashes(&list_file)
                    );
                    self.write_custom_build(
                        &mut xml,
                        &list_file,
                        &message,
                        &command,
                        &inputs,
                        &[stamp],
                        false,
                        true,
                    );
                }
            }
            UtilityRule::Force {
                ref rule_file,
                ref force,
            } => {
                self.write_custom_build(
                    &mut xml,
                    rule_file,
                    " ",
                    "cd .",
                    &[],
                    std::slice::from_ref(force),
                    true,
                    false,
                );
            }
            UtilityRule::Phantom(_) => {}
        }
        if force_rule {
            xml.push_str("  <ItemGroup />\n");
        } else {
            xml.push_str("  <ItemGroup>\n  </ItemGroup>\n  <ItemGroup />\n");
        }
        self.write_project_references(&mut xml, project, references);
        xml.push_str("  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.targets\" />\n");
        xml.push_str("  <ImportGroup Label=\"ExtensionTargets\">\n  </ImportGroup>\n");
        if depfile_import {
            self.write_depfile_import(&mut xml);
        }
        xml.push_str("</Project>");
        write_if_different(&project.project_path(), xml.as_bytes())?;
        match &rule {
            UtilityRule::RegenerateNormal { dir, .. } => {
                self.write_utility_filters(project, &self.list_file(*dir), false)
            }
            UtilityRule::RegenerateZero { rule_file, .. }
            | UtilityRule::Force { rule_file, .. } => {
                self.write_utility_filters(project, rule_file, true)
            }
            UtilityRule::Phantom(_) => self.write_empty_filters(project),
        }
    }

    fn list_file(&self, dir: usize) -> String {
        format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[dir].source_dir
        )
    }

    fn configuration_type(&self, target: &Target) -> &'static str {
        match target.kind {
            TargetKind::Executable => "Application",
            TargetKind::StaticLibrary | TargetKind::ObjectLibrary => "StaticLibrary",
            TargetKind::SharedLibrary | TargetKind::ModuleLibrary => "DynamicLibrary",
            _ => "Utility",
        }
    }

    fn write_header(
        &self,
        xml: &mut String,
        name: &str,
        guid: &str,
        config_type: &str,
        utility: bool,
        target: Option<&Target>,
    ) {
        xml.push_str(&format!("<Project DefaultTargets=\"Build\" ToolsVersion=\"{}\" xmlns=\"http://schemas.microsoft.com/developer/msbuild/2003\">\n", self.state.ide_version()));
        if !self.state.toolset_host_architecture.is_empty() {
            xml.push_str("  <PropertyGroup>\n");
            xml.push_str(&tag(
                4,
                "PreferredToolArchitecture",
                &self.state.toolset_host_architecture,
            ));
            xml.push_str("  </PropertyGroup>\n");
        }
        if matches!(name, "ALL_BUILD" | "PACKAGE" | "ZERO_CHECK") {
            xml.push_str("  <PropertyGroup>\n    <ResolveNugetPackages>false</ResolveNugetPackages>\n  </PropertyGroup>\n");
        }
        xml.push_str("  <ItemGroup Label=\"ProjectConfigurations\">\n");
        for config in self.configs {
            xml.push_str(&format!(
                "    <ProjectConfiguration Include=\"{}|{}\">\n",
                config,
                self.state.platform_name()
            ));
            xml.push_str(&tag(6, "Configuration", config));
            xml.push_str(&tag(6, "Platform", self.state.platform_name()));
            xml.push_str("    </ProjectConfiguration>\n");
        }
        xml.push_str("  </ItemGroup>\n");
        xml.push_str("  <PropertyGroup Label=\"Globals\">\n");
        xml.push_str(&tag(4, "ProjectGuid", &format!("{{{guid}}}")));
        if let Some(value) = target.and_then(|target| target.props.get("VS_GLOBAL_PROJECT_TYPES")) {
            xml.push_str(&tag(4, "ProjectTypes", value));
        }
        let keyword = target
            .and_then(|target| target.props.get("VS_GLOBAL_KEYWORD"))
            .unwrap_or("Win32Proj");
        xml.push_str(&tag(4, "Keyword", keyword));
        if let Some(value) = target.and_then(|target| target.props.get("VS_GLOBAL_ROOTNAMESPACE")) {
            xml.push_str(&tag(4, "RootNamespace", value));
        }
        if let Some(target) = target {
            for (key, value) in target.props.iter() {
                let Some(global_key) = key.strip_prefix("VS_GLOBAL_") else {
                    continue;
                };
                if global_key.is_empty()
                    || matches!(global_key, "PROJECT_TYPES" | "ROOTNAMESPACE" | "KEYWORD")
                {
                    continue;
                }
                xml.push_str(&tag(4, global_key, value));
            }
        }
        if self.state.platform_name() == "ARM64" {
            xml.push_str(&tag(4, "WindowsSDKDesktopARM64Support", "true"));
        } else if self.state.platform_name() == "ARM" {
            xml.push_str(&tag(4, "WindowsSDKDesktopARMSupport", "true"));
        }
        if !self.state.windows_target_platform_version.is_empty() {
            xml.push_str(&tag(
                4,
                "WindowsTargetPlatformVersion",
                &self.state.windows_target_platform_version,
            ));
        }
        if let Some(value) =
            target.and_then(|target| target.props.get("VS_WINDOWS_TARGET_PLATFORM_MIN_VERSION"))
        {
            xml.push_str(&tag(4, "WindowsTargetPlatformMinVersion", value));
        }
        if let Some(target) = target
            && let (Some(project_name), Some(local_path), Some(provider)) = (
                target.props.get("VS_SCC_PROJECTNAME"),
                target.props.get("VS_SCC_LOCALPATH"),
                target.props.get("VS_SCC_PROVIDER"),
            )
        {
            xml.push_str(&tag(4, "SccProjectName", project_name));
            xml.push_str(&tag(4, "SccLocalPath", local_path));
            xml.push_str(&tag(4, "SccProvider", provider));
            if let Some(aux_path) = target.props.get("VS_SCC_AUXPATH") {
                xml.push_str(&tag(4, "SccAuxPath", aux_path));
            }
        }
        if target
            .is_some_and(|target| crate::util::is_on_opt(target.props.get("VS_WINRT_COMPONENT")))
        {
            xml.push_str(&tag(4, "WinMDAssembly", "true"));
        }
        xml.push_str(&tag(4, "Platform", self.state.platform_name()));
        let project_name = target
            .and_then(|target| target.props.get("PROJECT_LABEL"))
            .unwrap_or(name);
        xml.push_str(&tag(4, "ProjectName", project_name));
        xml.push_str(&tag(4, "VCProjectUpgraderObjectName", "NoUpgrade"));
        xml.push_str("  </PropertyGroup>\n");
        xml.push_str("  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.Default.props\" />\n");
        // cmVisualStudio10TargetGenerator imports resolved side-by-side toolset
        // version props immediately after Microsoft.Cpp.Default.props.
        if !self.state.toolset_version_props.is_empty() {
            xml.push_str(&format!(
                "  <Import Project=\"{}\" />\n",
                attr_esc(&windows_slashes(&self.state.toolset_version_props))
            ));
        }
        for config in self.configs {
            xml.push_str(&format!(
                "  <PropertyGroup Condition=\"{}\" Label=\"Configuration\">\n",
                attr_esc(&condition(config, self.state.platform_name()))
            ));
            xml.push_str(&tag(4, "ConfigurationType", config_type));
            xml.push_str(&tag(4, "CharacterSet", "MultiByte"));
            let toolset = target
                .and_then(|target| target.props.get("VS_PLATFORM_TOOLSET"))
                .unwrap_or_else(|| self.state.platform_toolset());
            xml.push_str(&tag(4, "PlatformToolset", toolset));
            // cmVisualStudio10TargetGenerator::WriteMSToolConfigurationValuesCommon.
            // CMP0162 NEW supplies UseDebugLibraries unless VS_USE_DEBUG_LIBRARIES
            // explicitly controls or suppresses it.
            let dir = target.map_or(0, |target| target.makefile);
            let mut use_debug = None;
            if let Some(target) = target
                && let Some(value) = target.props.get("VS_USE_DEBUG_LIBRARIES")
            {
                let evaluated = self.ctx.for_config(config).genex_full(
                    value,
                    target.makefile,
                    None,
                    None,
                    true,
                    &[],
                );
                if !evaluated.is_empty() {
                    use_debug = Some(crate::util::is_on(&evaluated));
                }
            } else if self.ctx.interp.policy_status_at(dir, "CMP0162")
                == crate::policy::PolicyStatus::New
            {
                if target.is_some_and(|target| {
                    matches!(
                        target.kind,
                        TargetKind::Executable
                            | TargetKind::StaticLibrary
                            | TargetKind::SharedLibrary
                            | TargetKind::ModuleLibrary
                            | TargetKind::ObjectLibrary
                    )
                }) {
                    let options = self.cl_options(target.expect("checked"), config);
                    use_debug = options
                        .flags
                        .get("RuntimeLibrary")
                        .map(|value| value.joined().contains("Debug"));
                }
                if use_debug.is_none() {
                    use_debug = Some(config.eq_ignore_ascii_case("Debug"));
                }
            }
            if let Some(value) = use_debug {
                xml.push_str(&tag(
                    4,
                    "UseDebugLibraries",
                    if value { "true" } else { "false" },
                ));
            }
            xml.push_str("  </PropertyGroup>\n");
        }
        xml.push_str("  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.props\" />\n");
        xml.push_str("  <ImportGroup Label=\"ExtensionSettings\">\n  </ImportGroup>\n");
        let mut user_props = "$(UserRootDir)\\Microsoft.Cpp.$(Platform).user.props".to_owned();
        if let Some(value) = target.and_then(|target| target.props.get("VS_USER_PROPS")) {
            user_props = value.to_owned();
        }
        user_props = windows_slashes(&user_props);
        xml.push_str(&format!(
            "  <ImportGroup Label=\"PropertySheets\">\n    <Import Project=\"{}\" Condition=\"exists('{}')\" Label=\"LocalAppDataPlatform\" />\n  </ImportGroup>\n",
            attr_esc(&user_props),
            attr_esc(&user_props)
        ));
        xml.push_str("  <PropertyGroup Label=\"UserMacros\" />\n");
        let _ = utility;
    }

    fn write_path_options(&self, xml: &mut String, target: &Target) {
        xml.push_str(
            "  <PropertyGroup>\n    <_ProjectFileVersion>10.0.20506.1</_ProjectFileVersion>\n",
        );
        for config in self.configs {
            let ctx = self.ctx.for_config(config);
            let intdir = format!(
                "{}\\{}",
                windows_slashes(&crate::util::relative_path(
                    &self.ctx.interp.makefiles[target.makefile].binary_dir,
                    &target::support_directory(&ctx, target)
                )),
                config
            );
            // cmVisualStudio10TargetGenerator::WritePathAndIncrementalLinkOptions:
            // OBJECT libraries use their intermediate directory as OutDir.
            let outdir = if target.kind == TargetKind::ObjectLibrary {
                format!("{intdir}\\")
            } else {
                windows_slashes(&format!(
                    "{}/",
                    target::directory(&ctx, target, config, ArtifactType::Runtime)
                ))
            };
            let cond = condition(config, self.state.platform_name());
            xml.push_str(&cond_tag(4, "OutDir", &cond, &outdir));
            xml.push_str(&cond_tag(4, "IntDir", &cond, &format!("{intdir}\\")));
            xml.push_str(&cond_tag(
                4,
                "TargetName",
                &cond,
                &target::output_name(&ctx, target, config, ArtifactType::Runtime),
            ));
            let ext = match target.kind {
                TargetKind::Executable => ".exe",
                TargetKind::StaticLibrary | TargetKind::ObjectLibrary => ".lib",
                TargetKind::SharedLibrary | TargetKind::ModuleLibrary => ".dll",
                _ => "",
            };
            xml.push_str(&cond_tag(4, "TargetExt", &cond, ext));
            if matches!(
                target.kind,
                TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary
            ) {
                let link = self.link_options(target, config);
                xml.push_str(&cond_tag(
                    4,
                    "LinkIncremental",
                    &cond,
                    link.get_flag("LinkIncremental").unwrap_or("true"),
                ));
                xml.push_str(&cond_tag(
                    4,
                    "GenerateManifest",
                    &cond,
                    link.get_flag("GenerateManifest").unwrap_or("true"),
                ));
            }
            for (property, element) in [
                (
                    "VS_DEBUGGER_WORKING_DIRECTORY",
                    "LocalDebuggerWorkingDirectory",
                ),
                ("VS_DEBUGGER_ENVIRONMENT", "LocalDebuggerEnvironment"),
                ("VS_DEBUGGER_COMMAND", "LocalDebuggerCommand"),
                (
                    "VS_DEBUGGER_COMMAND_ARGUMENTS",
                    "LocalDebuggerCommandArguments",
                ),
            ] {
                if let Some(value) = target.props.get(property) {
                    let evaluated = ctx.genex_full(value, target.makefile, None, None, true, &[]);
                    xml.push_str(&cond_tag(4, element, &cond, &evaluated));
                }
            }
        }
        xml.push_str("  </PropertyGroup>\n");
    }

    fn cl_options(&self, target: &Target, config: &str) -> Options {
        let ctx = self.ctx.for_config(config);
        let linker_lang = target::linker_language(&ctx, target, config);
        let lang = if linker_lang == "CXX" || linker_lang == "C" {
            linker_lang.as_str()
        } else {
            "C"
        };
        let root = self.ctx.var_safe(0, "CMAKE_ROOT");
        let table = load_flag_table(&root, self.state.platform_toolset(), "CL");
        let mut options = Options::new(Tool::Compiler, table);
        let pch_header = pch::pch_header(&ctx, target, config, &linker_lang, "");
        if pch_header.is_empty() {
            options.add_flag("PrecompiledHeader", "NotUsing");
        } else {
            options.add_flag("PrecompiledHeader", "Use");
            options.add_flag("PrecompiledHeaderFile", &pch_header);
            let pch_file = pch::pch_file(&ctx, target, config, &linker_lang, "");
            options.add_flag("PrecompiledHeaderOutputFile", &pch_file);
        }
        options.fix_exception_handling_default();
        // cmVisualStudio10TargetGenerator::WriteClOptions adds the explicit
        // negative UseFullPaths setting only for VS 2017 and newer.
        if self.state.version >= 15 {
            options.add_flag("UseFullPaths", "false");
        }
        options.add_flag("AssemblerListingLocation", "$(IntDir)");

        let compile = visual_studio_compile_flags(&ctx, target, config, lang);
        let mut flags = compile.flags;
        let sys_include_flag = ctx.var_safe(
            target.makefile,
            &format!("CMAKE_INCLUDE_SYSTEM_FLAG_{lang}"),
        );
        let include_list = include_directories(&ctx, target, config, lang, false);
        if !sys_include_flag.is_empty() {
            let mut got_system = false;
            for (dir, system, _) in include_list {
                let dir = convert_to_unix_slashes(&dir);
                if system {
                    let flag = sys_include_flag
                        .trim()
                        .replace("-external:I", "/external:I");
                    options.append_flag_string("AdditionalOptions", &format!("{flag} \"{dir}\""));
                    got_system = true;
                } else {
                    options.add_includes([dir]);
                }
            }
            if got_system {
                let warning = ctx.var_safe(
                    target.makefile,
                    &format!("CMAKE_INCLUDE_SYSTEM_FLAG_{lang}_WARNING"),
                );
                if !warning.is_empty() {
                    flags.push(' ');
                    flags.push_str(&warning);
                }
            }
        } else {
            options.add_includes(
                include_list
                    .into_iter()
                    .map(|(dir, _, _)| convert_to_unix_slashes(&dir)),
            );
        }

        options.parse(&flags);
        options.parse(&compile.define_flags);
        let mut defines: Vec<String> =
            usage_item_fragments(&ctx, target, config, lang, "COMPILE_DEFINITIONS")
                .into_iter()
                .map(|(define, _)| define.strip_prefix("-D").unwrap_or(&define).to_owned())
                .collect();
        defines.push(format!("CMAKE_INTDIR=\"{config}\""));
        if matches!(
            target.kind,
            TargetKind::SharedLibrary | TargetKind::ModuleLibrary
        ) || (target.kind == TargetKind::Executable
            && crate::util::is_on_opt(target.props.get("ENABLE_EXPORTS")))
        {
            let export = target
                .props
                .get("DEFINE_SYMBOL")
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    crate::util::make_c_identifier(&format!("{}_EXPORTS", target.name))
                });
            defines.extend(crate::util::expand_list(&export, false));
        }
        options.add_defines(defines);
        for required in [
            "BasicRuntimeChecks",
            "ForceConformanceInForLoopScope",
            "MinimalRebuild",
            "Optimization",
            "RemoveUnreferencedCodeData",
            "RuntimeLibrary",
            "SupportJustMyCode",
            "TreatWChar_tAsBuiltInType",
        ] {
            if !options.has_flag(required) {
                let value = if required == "BasicRuntimeChecks" {
                    "Default"
                } else {
                    ""
                };
                options.add_flag(required, value);
            }
        }
        options.remove_flag("CompileAs");
        options.prepend_inherited_string("AdditionalOptions");
        options
    }

    fn link_options(&self, target: &Target, config: &str) -> Options {
        let root = self.ctx.var_safe(0, "CMAKE_ROOT");
        let mut options = Options::new(
            Tool::Linker,
            load_flag_table(&root, self.state.platform_toolset(), "Link"),
        );
        let link_type = match target.kind {
            TargetKind::Executable => "EXE",
            TargetKind::SharedLibrary => "SHARED",
            TargetKind::ModuleLibrary => "MODULE",
            _ => "EXE",
        };
        let upper = config.to_ascii_uppercase();
        let mut flags = format!(
            "{} {}",
            self.ctx
                .var_safe(target.makefile, &format!("CMAKE_{link_type}_LINKER_FLAGS")),
            self.ctx.var_safe(
                target.makefile,
                &format!("CMAKE_{link_type}_LINKER_FLAGS_{upper}")
            )
        );
        if let Some(value) = target.props.get("LINK_FLAGS") {
            flags.push(' ');
            flags.push_str(value);
        }
        if let Some(value) = target.props.get(&format!("LINK_FLAGS_{upper}")) {
            flags.push(' ');
            flags.push_str(value);
        }
        // LINK_OPTIONS are escaped as shell fragments in upstream.  The flag
        // parser only needs their switch spelling here.
        for value in target
            .props
            .get("LINK_OPTIONS")
            .map(|v| crate::util::expand_list(v, false))
            .unwrap_or_default()
        {
            flags.push(' ');
            flags.push_str(&value);
        }
        options.parse(&flags);
        options
    }

    fn write_item_definition_group(&self, xml: &mut String, target: &Target, config: &str) {
        xml.push_str(&format!(
            "  <ItemDefinitionGroup Condition=\"{}\">\n",
            attr_esc(&condition(config, self.state.platform_name()))
        ));
        let options = self.cl_options(target, config);
        xml.push_str("    <ClCompile>\n");
        write_options_xml(xml, &options, "C");
        let missing_debug_info = !options.using_debug_info();
        // cmVisualStudio10TargetGenerator::WriteClOptions: batching is
        // disabled either explicitly or by the clang-cl toolset layout.
        let clang_toolset = Regex::new("v[0-9]+_clang_.*")
            .expect("valid regex")
            .find(self.state.platform_toolset())
            .is_some();
        let no_batching = target
            .props
            .get("VS_NO_COMPILE_BATCHING")
            .is_some_and(crate::util::is_on)
            || clang_toolset;
        let object_file_name = if no_batching {
            "$(IntDir)%(filename).obj"
        } else {
            "$(IntDir)"
        };
        xml.push_str(&format!(
            "      <ObjectFileName>{object_file_name}</ObjectFileName>\n"
        ));
        if missing_debug_info {
            xml.push_str("      <DebugInformationFormat>\n      </DebugInformationFormat>\n");
        }
        let config_ctx = self.ctx.for_config(config);
        let pdb = target::compile_pdb_path(&config_ctx, target, config);
        if !pdb.is_empty() {
            xml.push_str(&tag(6, "ProgramDataBaseFileName", &windows_slashes(&pdb)));
        }
        xml.push_str(
            "      <ScanSourceForModuleDependencies>false</ScanSourceForModuleDependencies>\n",
        );
        xml.push_str("    </ClCompile>\n");
        self.write_rc(xml, target, config, &options);
        self.write_midl(xml, target, config);
        self.write_events(xml, target, config);
        self.write_symbol_export_event(xml, target, config);
        match target.kind {
            TargetKind::StaticLibrary | TargetKind::ObjectLibrary => {
                self.write_lib(xml, target, config);
            }
            TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary => {
                self.write_link(xml, target, config);
            }
            _ => {}
        }
        self.write_manifest_options(xml, target, config);
        xml.push_str("  </ItemDefinitionGroup>\n");
    }

    fn write_rc(&self, xml: &mut String, target: &Target, config: &str, cl: &Options) {
        let root = self.ctx.var_safe(0, "CMAKE_ROOT");
        let mut rc = Options::new(
            Tool::ResourceCompiler,
            load_flag_table(&root, self.state.platform_toolset(), "RC"),
        );
        let upper = config.to_ascii_uppercase();
        let flags = format!(
            "{} {}",
            self.ctx.var_safe(target.makefile, "CMAKE_RC_FLAGS"),
            self.ctx
                .var_safe(target.makefile, &format!("CMAKE_RC_FLAGS_{upper}"))
        );
        rc.parse(&flags);
        rc.defines.extend(cl.defines.iter().cloned());
        let ctx = self.ctx.for_config(config);
        rc.includes.extend(
            include_directories(&ctx, target, config, "RC", false)
                .into_iter()
                .map(|(dir, _, _)| convert_to_unix_slashes(&dir)),
        );
        rc.prepend_inherited_string("AdditionalOptions");
        xml.push_str("    <ResourceCompile>\n");
        write_defines(xml, &rc, "RC");
        write_includes(xml, &rc);
        write_flag_map(xml, &rc);
        xml.push_str("    </ResourceCompile>\n");
    }

    fn write_midl(&self, xml: &mut String, target: &Target, config: &str) {
        xml.push_str("    <Midl>\n");
        let ctx = self.ctx.for_config(config);
        let values = include_directories(&ctx, target, config, "MIDL", false)
            .into_iter()
            .map(|(dir, _, _)| windows_slashes(&dir))
            .collect::<Vec<_>>();
        write_midl_include_values(xml, &values);
    }

    fn write_empty_midl(&self, xml: &mut String) {
        xml.push_str("    <Midl>\n");
        write_midl_include_values(xml, &[]);
    }

    fn write_symbol_export_objects(
        &self,
        target: &Target,
        config: &str,
        info: &target::ModuleDefinitionInfo,
    ) -> std::io::Result<()> {
        let ctx = self.ctx.for_config(config);
        let object_dir = target::object_directory(&ctx, target, config);
        let objects_file = format!("{object_dir}/objects.txt");
        let mut list = String::new();
        if info.windows_export_all_symbols {
            let sources = target::sources(&ctx, target, config);
            let mut counts = std::collections::HashMap::new();
            for source in sources
                .iter()
                .filter(|source| source.kind == target::SourceKind::ObjectSource)
            {
                let name = visual_studio_object_name(&ctx, source);
                *counts.entry(name.to_ascii_lowercase()).or_insert(0usize) += 1;
            }
            for source in sources.iter() {
                let object = match source.kind {
                    target::SourceKind::ObjectSource => {
                        let mut name = visual_studio_object_name(&ctx, source);
                        if counts
                            .get(&name.to_ascii_lowercase())
                            .is_some_and(|count| *count > 1)
                        {
                            name = source.object_name.clone();
                        }
                        format!("{object_dir}{name}")
                    }
                    target::SourceKind::ExternalObject => source.path.clone(),
                    _ => continue,
                };
                if object.ends_with(".obj") {
                    list.push_str(&object);
                    list.push('\n');
                }
            }
        }
        for source in &info.sources {
            list.push_str(source);
            list.push('\n');
        }
        write_if_different(&objects_file, list.as_bytes())
    }

    fn write_symbol_export_event(&self, xml: &mut String, target: &Target, config: &str) {
        let ctx = self.ctx.for_config(config);
        let Some(info) = target::module_definition_info(&ctx, target, config) else {
            return;
        };
        if !info.def_file_generated {
            return;
        }
        let object_dir = target::object_directory(&ctx, target, config);
        let objects_file = format!("{object_dir}/objects.txt");
        let cmake = windows_slashes(&self.ctx.interp.cmake_command);
        let commands = in_directory(
            &self.ctx.interp.makefiles[target.makefile].binary_dir,
            &shell_command_line(&[
                cmake,
                "-E".to_owned(),
                "__create_def".to_owned(),
                info.def_file.clone(),
                objects_file,
            ]),
        );
        xml.push_str("    <PreLinkEvent>\n");
        self.write_stdout_encoding(xml);
        xml.push_str("      <Message>Auto build dll exports</Message>\n");
        xml.push_str(&format!(
            "      <Command>{}</Command>\n",
            esc(&batch_script(config, &commands))
        ));
        xml.push_str("    </PreLinkEvent>\n");
    }

    /// The command that checks whether CMake must run again.  Installations
    /// and build trees are often below directories with spaces, such as
    /// `C:\Program Files`.
    fn regeneration_command(&self, arguments: &[String]) -> String {
        let mut argv = vec![
            windows_slashes(&self.ctx.interp.cmake_command),
            format!("-S{}", self.ctx.interp.home_source),
            format!("-B{}", self.ctx.interp.home_binary),
        ];
        argv.extend_from_slice(arguments);
        shell_command_line(&argv)
    }

    fn write_manifest_options(&self, xml: &mut String, target: &Target, config: &str) {
        if !matches!(
            target.kind,
            TargetKind::Executable | TargetKind::SharedLibrary | TargetKind::ModuleLibrary
        ) {
            return;
        }
        let ctx = self.ctx.for_config(config);
        let manifests: Vec<String> = target::sources(&ctx, target, config)
            .iter()
            .filter(|source| source.kind == target::SourceKind::Manifest)
            .map(|source| format!("{};", windows_slashes(&source.path)))
            .collect();
        let dpi_aware = target.props.get("VS_DPI_AWARE");
        if manifests.is_empty() && dpi_aware.is_none() {
            return;
        }
        xml.push_str("    <Manifest>\n");
        if !manifests.is_empty() {
            xml.push_str(&tag(6, "AdditionalManifestFiles", &manifests.concat()));
        }
        if let Some(value) = dpi_aware {
            if value == "PerMonitor" {
                xml.push_str(&tag(6, "EnableDpiAwareness", "PerMonitorHighDPIAware"));
            } else if crate::util::is_on(value) {
                xml.push_str(&tag(6, "EnableDpiAwareness", "true"));
            } else if crate::util::is_off(value) {
                xml.push_str(&tag(6, "EnableDpiAwareness", "false"));
            } else {
                ctx.error(
                    target.backtrace.clone(),
                    format!("Bad parameter for VS_DPI_AWARE: {value}"),
                );
            }
        }
        xml.push_str("    </Manifest>\n");
    }

    fn write_lib(&self, xml: &mut String, target: &Target, config: &str) {
        let upper = config.to_ascii_uppercase();
        let mut flags = format!(
            "{} {}",
            self.ctx
                .var_safe(target.makefile, "CMAKE_STATIC_LINKER_FLAGS"),
            self.ctx.var_safe(
                target.makefile,
                &format!("CMAKE_STATIC_LINKER_FLAGS_{upper}")
            )
        );
        if let Some(value) = target.props.get("STATIC_LIBRARY_FLAGS") {
            flags.push(' ');
            flags.push_str(value);
        }
        if let Some(value) = target.props.get(&format!("STATIC_LIBRARY_FLAGS_{upper}")) {
            flags.push(' ');
            flags.push_str(value);
        }
        for value in target
            .props
            .get("STATIC_LIBRARY_OPTIONS")
            .map(|v| crate::util::expand_list(v, false))
            .unwrap_or_default()
        {
            flags.push(' ');
            flags.push_str(&value);
        }
        if flags.trim().is_empty() {
            return;
        }
        let root = self.ctx.var_safe(0, "CMAKE_ROOT");
        let mut options = Options::new(
            Tool::Linker,
            load_flag_table(&root, self.state.platform_toolset(), "LIB"),
        );
        options.parse(&flags);
        options.prepend_inherited_string("AdditionalOptions");
        xml.push_str("    <Lib>\n");
        write_flag_map(xml, &options);
        xml.push_str("    </Lib>\n");
    }

    fn write_link(&self, xml: &mut String, target: &Target, config: &str) {
        let ctx = self.ctx.for_config(config);
        xml.push_str("    <Link>\n");
        let mut deps = Vec::new();
        let language = target::linker_language(&ctx, target, config);
        if let Some(info) =
            crate::generator::link::link_information(&ctx, target, config, &language)
        {
            for item in info.items.iter() {
                if item.is_path {
                    let object_path = self.object_library_path(target, config, &item.value);
                    let relative = relative_path(
                        &self.ctx.interp.makefiles[target.makefile].binary_dir,
                        &object_path,
                    );
                    let path = windows_slashes(&relative);
                    deps.push(item.formatted(&path));
                } else {
                    let skip = item.target.as_ref().is_some_and(|key| {
                        self.ctx.interp.ext.targets.get(key).is_some_and(|linked| {
                            matches!(
                                linked.kind,
                                TargetKind::InterfaceLibrary | TargetKind::ObjectLibrary
                            )
                        })
                    });
                    if !skip {
                        deps.push(item.value.clone());
                    }
                }
            }
        }
        for lib in [
            "kernel32.lib",
            "user32.lib",
            "gdi32.lib",
            "winspool.lib",
            "shell32.lib",
            "ole32.lib",
            "oleaut32.lib",
            "uuid.lib",
            "comdlg32.lib",
            "advapi32.lib",
        ] {
            deps.push(lib.to_owned());
        }
        xml.push_str(&tag(6, "AdditionalDependencies", &deps.join(";")));
        xml.push_str("      <AdditionalLibraryDirectories>%(AdditionalLibraryDirectories)</AdditionalLibraryDirectories>\n");
        let mut link_options = self.link_options(target, config);
        link_options.prepend_inherited_string("AdditionalOptions");
        if let Some(value) = link_options.flags.get("AdditionalOptions") {
            let value = value
                .values()
                .iter()
                .map(|item| escape_msbuild(item))
                .collect::<Vec<_>>()
                .join(";");
            xml.push_str(&tag(6, "AdditionalOptions", &value));
        }
        xml.push_str("      <DataExecutionPrevention></DataExecutionPrevention>\n");
        let debug = matches!(config, "Debug" | "RelWithDebInfo");
        // v140-era link.xml may declare DEBUG as a Debug/No enum rather
        // than a boolean (cmVisualStudio10TargetGenerator::WriteLinkOptions).
        let debug_value = if self.state.platform_toolset_needs_debug_enum {
            if debug { "Debug" } else { "No" }
        } else if debug {
            "true"
        } else {
            "false"
        };
        xml.push_str(&tag(6, "GenerateDebugInformation", debug_value));
        xml.push_str("      <IgnoreSpecificDefaultLibraries>%(IgnoreSpecificDefaultLibraries)</IgnoreSpecificDefaultLibraries>\n      <ImageHasSafeExceptionHandlers></ImageHasSafeExceptionHandlers>\n");
        let import = target::full_path(&ctx, target, config, ArtifactType::Import, false);
        xml.push_str(&tag(6, "ImportLibrary", &convert_to_unix_slashes(&import)));
        xml.push_str("      <LinkErrorReporting></LinkErrorReporting>\n");
        if let Some(info) = target::module_definition_info(&ctx, target, config)
            && !info.def_file.is_empty()
        {
            xml.push_str(&tag(
                6,
                "ModuleDefinitionFile",
                &convert_to_unix_slashes(&info.def_file),
            ));
        }
        let pdb = format!(
            "{}/{}.pdb",
            target::directory(&ctx, target, config, ArtifactType::Runtime),
            target::output_name(&ctx, target, config, ArtifactType::Runtime)
        );
        xml.push_str(&tag(
            6,
            "ProgramDataBaseFile",
            &convert_to_unix_slashes(&pdb),
        ));
        xml.push_str("      <RandomizedBaseAddress></RandomizedBaseAddress>\n");
        let subsystem = if target.kind == TargetKind::Executable
            && !crate::util::is_on_opt(target.props.get("WIN32_EXECUTABLE"))
        {
            "Console"
        } else {
            ""
        };
        xml.push_str(&tag(6, "SubSystem", subsystem));
        if let Some(version) = target.props.get("VERSION") {
            let mut parts = version.split('.');
            if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
                xml.push_str(&tag(6, "Version", &format!("{a}.{b}")));
            }
        }
        xml.push_str("    </Link>\n");
        xml.push_str("    <ProjectReference>\n      <LinkLibraryDependencies>false</LinkLibraryDependencies>\n    </ProjectReference>\n");
    }

    /// Write a user add_custom_target project.  Unlike compiled targets it
    /// has no output artifact or compile/link item definitions; its utility
    /// command is represented by the generated `.rule` source's CustomBuild.
    pub fn write_user_utility(
        &self,
        project: &VsTarget<'a>,
        references: &[VsTarget<'a>],
    ) -> std::io::Result<()> {
        let target = project.target.expect("utility target");
        let mut xml = String::from("\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        self.write_header(
            &mut xml,
            &project.name,
            &project.guid,
            "Utility",
            true,
            Some(target),
        );
        xml.push_str(
            "  <PropertyGroup>\n    <_ProjectFileVersion>10.0.20506.1</_ProjectFileVersion>\n",
        );
        for config in self.configs {
            xml.push_str(&cond_tag(
                4,
                "IntDir",
                &condition(config, self.state.platform_name()),
                "$(Platform)\\$(Configuration)\\$(ProjectName)\\",
            ));
        }
        xml.push_str("  </PropertyGroup>\n");
        for config in self.configs {
            xml.push_str(&format!(
                "  <ItemDefinitionGroup Condition=\"{}\">\n",
                attr_esc(&condition(config, self.state.platform_name()))
            ));
            self.write_midl(&mut xml, target, config);
            self.write_events(&mut xml, target, config);
            xml.push_str("  </ItemDefinitionGroup>\n");
        }
        let (rules, depfile_import) = self.write_custom_commands(&mut xml, target)?;
        self.write_utility_sources(&mut xml, target);
        xml.push_str("  <ItemGroup />\n");
        self.write_project_references(&mut xml, project, references);
        xml.push_str("  <Import Project=\"$(VCTargetsPath)\\Microsoft.Cpp.targets\" />\n");
        xml.push_str("  <ImportGroup Label=\"ExtensionTargets\">\n  </ImportGroup>\n");
        if depfile_import {
            self.write_depfile_import(&mut xml);
        }
        xml.push_str("</Project>");
        write_if_different(&project.project_path(), xml.as_bytes())?;
        self.write_user_utility_filters(project, target, &rules)
    }

    fn write_events(&self, xml: &mut String, target: &Target, config: &str) {
        for (name, kind) in [
            ("PreLinkEvent", crate::state::CustomCommandKind::PreLink),
            ("PreBuildEvent", crate::state::CustomCommandKind::PreBuild),
            ("PostBuildEvent", crate::state::CustomCommandKind::PostBuild),
        ] {
            if !target
                .custom_commands
                .iter()
                .any(|command| command.kind == kind)
            {
                continue;
            }
            let mut comments = Vec::new();
            let mut scripts = Vec::new();
            let mut utf8 = false;
            for command in target
                .custom_commands
                .iter()
                .filter(|command| command.kind == kind)
            {
                let config_ctx = self.ctx.for_config(config);
                let spec = custom::spec_from_command(&config_ctx, command);
                let evaluated = custom::evaluate_spec_cfg(&config_ctx, &spec, config, config);
                if evaluated
                    .command_lines
                    .iter()
                    .all(|line| line.first().is_none_or(|argv0| argv0.is_empty()))
                {
                    continue;
                }
                comments.push(evaluated.comment.clone().unwrap_or_default());
                scripts.push(batch_script(
                    config,
                    &self.custom_command_text(&evaluated, command.makefile),
                ));
                utf8 |= command.std_pipes_utf8;
            }
            let script = scripts.join("\n");
            xml.push_str(&format!("    <{name}>\n"));
            if utf8 {
                self.write_stdout_encoding(xml);
            }
            xml.push_str(&tag(6, "Message", &escape_comment(&comments.join("\n"))));
            xml.push_str(&format!("      <Command>{}</Command>\n", esc(&script)));
            xml.push_str(&format!("    </{name}>\n"));
        }
    }

    /// `cmLocalVisualStudioGenerator::ConstructScript`, without the local
    /// context and final error check that [`batch_script`] appends.
    fn custom_command_text(&self, evaluated: &custom::EvaluatedCommand, makefile: usize) -> String {
        let binary_dir = self.ctx.interp.makefiles[makefile].binary_dir.clone();
        let mut lines = Vec::new();
        if !evaluated.working_directory.is_empty() {
            let working = windows_slashes(&evaluated.working_directory);
            lines.push(format!(
                "cd {}",
                crate::outconv::escape_for_shell(
                    &working,
                    crate::outconv::FLAG_VSIDE | crate::outconv::FLAG_ALLOW_MAKE_VARIABLES,
                )
            ));
            if working.len() > 1 && working.as_bytes()[1] == b':' {
                lines.push(format!("{}:", &working[..1]));
            }
        }
        for (index, argv) in evaluated.command_lines.iter().enumerate() {
            if argv.first().is_none_or(|argv0| argv0.is_empty()) {
                continue;
            }
            let mut program = argv[0].clone();
            let mut call = "";
            if program.len() > 4 {
                let suffix = program[program.len() - 4..].to_ascii_lowercase();
                if suffix == ".bat" || suffix == ".cmd" {
                    call = "call ";
                }
            }
            if evaluated.working_directory.is_empty() {
                program = custom::maybe_relative_to(self.ctx, makefile, &binary_dir, &program);
            }
            program = windows_slashes(&program);
            let mut line = format!(
                "{}{}",
                call,
                crate::outconv::escape_for_shell(
                    &program,
                    crate::outconv::FLAG_VSIDE | crate::outconv::FLAG_ALLOW_MAKE_VARIABLES,
                )
            );
            evaluated.append_arguments(self.ctx, index, crate::outconv::FLAG_VSIDE, &mut line);
            lines.push(line);
        }
        lines.join("\nif %errorlevel% neq 0 goto :cmEnd\n")
    }

    fn write_custom_commands(
        &self,
        xml: &mut String,
        target: &Target,
    ) -> std::io::Result<(Vec<String>, bool)> {
        let ctx = self.ctx.for_config(&self.configs[0]);
        let sources = target::sources(&ctx, target, &self.configs[0]);
        let list_file = format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[target.makefile].source_dir
        );
        let mut visited = BTreeSet::new();
        let mut rules = Vec::new();
        let mut depfile_import = false;
        for source in sources.iter() {
            if source.path == list_file {
                continue;
            }
            self.write_custom_command_source(
                xml,
                target.makefile,
                &source.path,
                &mut visited,
                &mut rules,
                &mut depfile_import,
            )?;
        }
        self.write_vcproj_build_rule(xml, target, &list_file, &mut rules, &mut depfile_import)?;
        Ok((rules, depfile_import))
    }

    fn write_custom_command_source(
        &self,
        xml: &mut String,
        makefile: usize,
        path: &str,
        visited: &mut BTreeSet<String>,
        rules: &mut Vec<String>,
        depfile_import: &mut bool,
    ) -> std::io::Result<()> {
        if !visited.insert(path.to_owned()) {
            return Ok(());
        }
        let Some(index) =
            crate::commands::target::find_known_source(self.ctx.interp, makefile, path)
        else {
            return Ok(());
        };
        let source = &self.ctx.interp.ext.sources[&makefile][index];
        let Some(command) = source.custom_command.as_ref() else {
            // cmTargetTraceDependencies::Trace follows each target source's
            // own name through the output-to-source map.  This is what reaches
            // the rule source producing a utility target's symbolic output.
            if let Some(entry) = crate::commands::custom_actions::source_with_output(
                self.ctx.interp,
                makefile,
                path,
                false,
            ) && let Some(producer_index) = entry.source
                && producer_index != index
            {
                let producer = &self.ctx.interp.ext.sources[&makefile][producer_index];
                let producer_path = producer.location.path();
                return self.write_custom_command_source(
                    xml,
                    makefile,
                    &producer_path,
                    visited,
                    rules,
                    depfile_import,
                );
            }
            return Ok(());
        };
        let mut depends = BTreeSet::new();
        for config in self.configs {
            let config_ctx = self.ctx.for_config(config);
            let spec = custom::spec_from_command(&config_ctx, command);
            let evaluated = custom::evaluate_spec_cfg(&config_ctx, &spec, config, config);
            depends.extend(evaluated.raw_depends);
        }
        for dependency in depends {
            let lookup = if is_full_path(&dependency) {
                dependency.clone()
            } else {
                let binary = &self.ctx.interp.makefiles[makefile].binary_dir;
                collapse_full_path(
                    &format!("{binary}/{dependency}"),
                    &self.ctx.interp.home_binary,
                )
            };
            if let Some(entry) = crate::commands::custom_actions::source_with_output(
                self.ctx.interp,
                makefile,
                &lookup,
                false,
            ) && let Some(dep_index) = entry.source
            {
                let dep_source = &self.ctx.interp.ext.sources[&makefile][dep_index];
                let dep_path = dep_source.location.path();
                self.write_custom_command_source(
                    xml,
                    makefile,
                    &dep_path,
                    visited,
                    rules,
                    depfile_import,
                )?;
            }
        }
        *depfile_import |=
            self.write_custom_rule(xml, &source.location.path(), source.generated, command)?;
        rules.push(source.location.path());
        Ok(())
    }

    fn write_vcproj_build_rule(
        &self,
        xml: &mut String,
        target: &Target,
        list_file: &str,
        rules: &mut Vec<String>,
        depfile_import: &mut bool,
    ) -> std::io::Result<()> {
        if let Some(index) =
            crate::commands::target::find_known_source(self.ctx.interp, target.makefile, list_file)
            && let Some(command) = self.ctx.interp.ext.sources[&target.makefile][index]
                .custom_command
                .as_ref()
        {
            let source = &self.ctx.interp.ext.sources[&target.makefile][index];
            *depfile_import |= self.write_custom_rule(xml, list_file, source.generated, command)?;
            rules.push(list_file.to_owned());
            return Ok(());
        }
        self.write_regeneration_rule(xml, target);
        Ok(())
    }

    fn write_custom_rule(
        &self,
        xml: &mut String,
        include: &str,
        source_generated: bool,
        command: &crate::state::CustomCommand,
    ) -> std::io::Result<bool> {
        if include.ends_with(".rule") && !std::path::Path::new(include).exists() {
            write_if_different(include, b"# generated from CMake\n")?;
        }
        xml.push_str("  <ItemGroup>\n");
        xml.push_str(&format!(
            "    <CustomBuild Include=\"{}\">\n",
            attr_esc(&windows_slashes(include))
        ));
        let cmp0147 = crate::policy::index_of("CMP0147")
            .and_then(|index| command.policies.get(index))
            == Some(crate::policy::PolicyStatus::New);
        let disable_parallel = target::source_prop(
            self.ctx,
            command.makefile,
            include,
            "VS_CUSTOM_COMMAND_DISABLE_PARALLEL_BUILD",
        )
        .is_some_and(|value| crate::util::is_on(&value));
        let parallel = cmp0147
            && !command.uses_terminal
            && (command.main_dependency.is_empty() || !source_generated)
            && !disable_parallel;
        let mut have_depfile = false;
        for config in self.configs {
            let config_ctx = self.ctx.for_config(config);
            let spec = custom::spec_from_command(&config_ctx, command);
            let evaluated = custom::evaluate_spec_cfg(&config_ctx, &spec, config, config);
            let cond = condition(config, self.state.platform_name());
            if parallel && self.state.build_in_parallel_supported() {
                xml.push_str(&cond_tag(6, "BuildInParallel", &cond, "true"));
            }
            let message = evaluated.comment.clone().unwrap_or_else(|| {
                if evaluated.outputs.is_empty() {
                    String::new()
                } else {
                    let dir = self.ctx.interp.makefiles[command.makefile]
                        .binary_dir
                        .clone();
                    let paths = evaluated
                        .outputs
                        .iter()
                        .map(|output| {
                            custom::maybe_relative_to(self.ctx, command.makefile, &dir, output)
                        })
                        .collect::<Vec<_>>();
                    format!("Generating {}", paths.join(", "))
                }
            });
            xml.push_str(&cond_tag(6, "Message", &cond, &escape_comment(&message)));
            let script = self.custom_command_text(&evaluated, command.makefile);
            xml.push_str(&format!(
                "      <Command Condition=\"{}\">{}</Command>\n",
                attr_esc(&cond),
                esc(&batch_script(config, &script))
            ));
            let mut unique = BTreeSet::from([include.to_owned()]);
            let inputs = evaluated
                .depends
                .iter()
                .filter(|input| unique.insert((*input).clone()))
                .map(|v| windows_slashes(&escape_msbuild(v)))
                .collect::<Vec<_>>();
            let mut input_text = inputs.join(";");
            if !input_text.is_empty() {
                input_text.push(';');
            }
            input_text.push_str("%(AdditionalInputs)");
            xml.push_str(&cond_tag(6, "AdditionalInputs", &cond, &input_text));
            xml.push_str(&cond_tag(
                6,
                "Outputs",
                &cond,
                &evaluated
                    .outputs
                    .iter()
                    .map(|v| windows_slashes(v))
                    .collect::<Vec<_>>()
                    .join(";"),
            ));
            xml.push_str(&cond_tag(6, "LinkObjects", &cond, "false"));
            let symbolic = evaluated
                .outputs
                .iter()
                .chain(evaluated.depends.iter())
                .any(|path| {
                    crate::commands::target::find_known_source(
                        self.ctx.interp,
                        command.makefile,
                        path,
                    )
                    .is_some_and(|index| {
                        crate::util::is_on_opt(
                            self.ctx.interp.ext.sources[&command.makefile][index]
                                .props
                                .get("SYMBOLIC"),
                        )
                    })
                });
            if symbolic && self.state.version >= 16 {
                xml.push_str(&cond_tag(6, "VerifyInputsAndOutputsExist", &cond, "false"));
            }
            if !evaluated.full_depfile.is_empty() {
                have_depfile = true;
                let internal = custom::internal_depfile_name(&config_ctx, &evaluated.full_depfile);
                xml.push_str(&cond_tag(
                    6,
                    "DepFileAdditionalInputsFile",
                    &cond,
                    &windows_slashes(&internal),
                ));
            }
        }
        xml.push_str("    </CustomBuild>\n  </ItemGroup>\n");
        Ok(have_depfile)
    }

    fn write_depfile_import(&self, xml: &mut String) {
        let root = self.ctx.var_safe(0, "CMAKE_ROOT");
        let path = format!("{root}/Templates/MSBuild/CustomBuildDepFile.targets");
        xml.push_str(&format!(
            "  <Import Project=\"{}\" />\n",
            attr_esc(&windows_slashes(&path))
        ));
    }

    fn write_utility_sources(&self, xml: &mut String, target: &Target) {
        let ctx = self.ctx.for_config(&self.configs[0]);
        let sources = target::sources(&ctx, target, &self.configs[0]);
        let list_file = format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[target.makefile].source_dir
        );
        xml.push_str("  <ItemGroup>\n");
        for source in sources.iter() {
            if source.path == list_file || source.kind == target::SourceKind::CustomCommandOutput {
                continue;
            }
            xml.push_str(&format!(
                "    <None Include=\"{}\">\n    </None>\n",
                attr_esc(&windows_slashes(&source.path))
            ));
        }
        xml.push_str("  </ItemGroup>\n");
    }

    fn write_user_utility_filters(
        &self,
        project: &VsTarget<'a>,
        target: &Target,
        rules: &[String],
    ) -> std::io::Result<()> {
        let mut xml = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Project ToolsVersion=\"{}\" xmlns=\"http://schemas.microsoft.com/developer/msbuild/2003\">\n",
            self.state.ide_version()
        );
        let list_file = format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[target.makefile].source_dir
        );
        xml.push_str("  <ItemGroup>\n");
        let mut cmake_rules = false;
        for rule in rules {
            if rule.ends_with(".rule") {
                cmake_rules = true;
                xml.push_str(&format!(
                    "    <CustomBuild Include=\"{}\">\n      <Filter>CMake Rules</Filter>\n    </CustomBuild>\n",
                    attr_esc(&windows_slashes(rule))
                ));
            } else {
                xml.push_str(&format!(
                    "    <CustomBuild Include=\"{}\" />\n",
                    attr_esc(&windows_slashes(rule))
                ));
            }
        }
        if !rules.iter().any(|rule| rule == &list_file) {
            xml.push_str(&format!(
                "    <CustomBuild Include=\"{}\" />\n",
                attr_esc(&windows_slashes(&list_file))
            ));
        }
        xml.push_str("  </ItemGroup>\n");
        let ctx = self.ctx.for_config(&self.configs[0]);
        let sources = target::sources(&ctx, target, &self.configs[0]);
        xml.push_str("  <ItemGroup>\n");
        for source in sources.iter() {
            if source.path == list_file || source.kind == target::SourceKind::CustomCommandOutput {
                continue;
            }
            xml.push_str(&format!(
                "    <None Include=\"{}\" />\n",
                attr_esc(&windows_slashes(&source.path))
            ));
        }
        xml.push_str("  </ItemGroup>\n");
        if cmake_rules {
            let guid = project_guid(&self.ctx.interp.home_binary, "SG_Filter_CMake Rules");
            xml.push_str(&format!(
                "  <ItemGroup>\n    <Filter Include=\"CMake Rules\">\n      <UniqueIdentifier>{{{guid}}}</UniqueIdentifier>\n    </Filter>\n  </ItemGroup>\n"
            ));
        }
        xml.push_str("</Project>\n");
        write_if_different(
            &format!("{}.filters", project.project_path()),
            xml.as_bytes(),
        )
    }

    fn list_inputs(&self, target_dir: usize) -> Vec<String> {
        let mut files: BTreeSet<String> = self.ctx.interp.makefiles[target_dir]
            .list_files
            .iter()
            .cloned()
            .collect();
        files.remove(&format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[target_dir].source_dir
        ));
        files.into_iter().collect()
    }

    fn write_regeneration_rule(&self, xml: &mut String, target: &Target) {
        // cmLocalVisualStudio7Generator::CreateVCProjBuildRule.
        if crate::util::is_on(&self.ctx.var_safe(0, "CMAKE_SUPPRESS_REGENERATION")) {
            return;
        }
        let list_file = format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[target.makefile].source_dir
        );
        let stamp = format!(
            "{}/CMakeFiles/generate.stamp",
            self.ctx.interp.makefiles[target.makefile].binary_dir
        );
        let command = self.regeneration_command(&["--check-stamp-file".to_owned(), stamp.clone()]);
        let inputs = self.list_inputs(target.makefile);
        let message = format!(
            "Building Custom Rule {}",
            convert_to_unix_slashes(&list_file)
        );
        self.write_custom_build(
            xml,
            &list_file,
            &message,
            &command,
            &inputs,
            &[stamp],
            false,
            true,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn write_custom_build(
        &self,
        xml: &mut String,
        include: &str,
        message: &str,
        command: &str,
        inputs: &[String],
        outputs: &[String],
        parallel: bool,
        utf8: bool,
    ) {
        xml.push_str("  <ItemGroup>\n");
        xml.push_str(&format!(
            "    <CustomBuild Include=\"{}\">\n",
            attr_esc(&windows_slashes(include))
        ));
        if utf8 {
            self.write_stdout_encoding(xml);
        }
        for config in self.configs {
            let cond = condition(config, self.state.platform_name());
            if parallel && self.state.build_in_parallel_supported() {
                xml.push_str(&cond_tag(6, "BuildInParallel", &cond, "true"));
            }
            xml.push_str(&cond_tag(6, "Message", &cond, message));
            xml.push_str(&format!(
                "      <Command Condition=\"{}\">{}</Command>\n",
                attr_esc(&cond),
                esc(&batch_script(config, command))
            ));
            let mut input_text = inputs
                .iter()
                .map(|v| windows_slashes(&escape_msbuild(v)))
                .collect::<Vec<_>>()
                .join(";");
            if !input_text.is_empty() {
                input_text.push(';');
            }
            input_text.push_str("%(AdditionalInputs)");
            xml.push_str(&cond_tag(6, "AdditionalInputs", &cond, &input_text));
            xml.push_str(&cond_tag(
                6,
                "Outputs",
                &cond,
                &outputs
                    .iter()
                    .map(|v| windows_slashes(v))
                    .collect::<Vec<_>>()
                    .join(";"),
            ));
            xml.push_str(&cond_tag(6, "LinkObjects", &cond, "false"));
            if outputs.iter().any(|o| o.ends_with("_force")) && self.state.version >= 16 {
                xml.push_str(&cond_tag(6, "VerifyInputsAndOutputsExist", &cond, "false"));
            }
        }
        xml.push_str("    </CustomBuild>\n  </ItemGroup>\n");
    }

    fn all_config_sources(&self, target: &Target) -> Vec<AllConfigSource> {
        let mut result: Vec<AllConfigSource> = Vec::new();
        let mut indices: HashMap<String, usize> = HashMap::new();
        for config in self.configs {
            let ctx = self.ctx.for_config(config);
            for source in target::sources(&ctx, target, config).iter() {
                if let Some(index) = indices.get(&source.path).copied() {
                    result[index].configs.push(config.clone());
                } else {
                    indices.insert(source.path.clone(), result.len());
                    result.push(AllConfigSource {
                        info: source.clone(),
                        configs: vec![config.clone()],
                    });
                }
            }
        }
        result
    }

    fn source_property(&self, target: &Target, path: &str, name: &str) -> Option<String> {
        crate::commands::target::find_source(self.ctx.interp, target.makefile, path)
            .and_then(|source| source.props.get(name).map(str::to_owned))
    }

    fn native_unity_supported(&self) -> bool {
        if !self.state.supports_unity_builds {
            return false;
        }
        let toolset = self.state.platform_toolset();
        let version = toolset.trim_start_matches(['v', 'V']);
        if version.is_empty() {
            return true;
        }
        // cmVisualStudio10TargetGenerator uses a version comparison with the
        // VS 2017 15.8 toolset value "141".
        crate::util::version_compare(crate::util::CompareOp::GreaterEqual, version, "141")
    }

    /// The precompiled-header part of `OutputSourceSpecificFlags` for one
    /// build configuration.
    fn write_pch_source_options(
        &self,
        xml: &mut String,
        target: &Target,
        source: &target::SourceInfo,
        config: &str,
    ) {
        let lang = source.language.as_str();
        if !matches!(lang, "C" | "CXX" | "OBJC" | "OBJCXX") {
            return;
        }
        let skip_property = self
            .source_property(target, &source.path, "SKIP_PRECOMPILE_HEADERS")
            .is_some_and(|value| crate::util::is_on(&value));
        let ctx = self.ctx.for_config(config);
        let link_language = target::linker_language(&ctx, target, config);
        let pch_source = pch::pch_source(&ctx, target, config, lang, "");
        let skip_pch = pch_source.is_empty() || skip_property;
        let make_pch = !pch_source.is_empty() && source.path == pch_source;
        let use_shared_pch = !skip_pch && lang == link_language;
        let use_different_lang_pch = !skip_pch && lang != link_language;
        let use_no_pch = skip_pch
            && lang != link_language
            && !pch::pch_header(&ctx, target, config, &link_language, "").is_empty();
        if !(make_pch || use_shared_pch || use_different_lang_pch || use_no_pch) {
            return;
        }
        let cond = condition(config, self.state.platform_name());
        let pch_header = pch::pch_header(&ctx, target, config, lang, "");
        let pch_file = pch::pch_file(&ctx, target, config, lang, "");
        if make_pch || use_different_lang_pch || use_shared_pch {
            xml.push_str(&cond_tag(
                6,
                "ForcedIncludeFiles",
                &cond,
                &format!("{pch_header};%(ForcedIncludeFiles)"),
            ));
        }
        if make_pch {
            xml.push_str(&cond_tag(6, "PrecompiledHeader", &cond, "Create"));
            xml.push_str(&cond_tag(6, "PrecompiledHeaderFile", &cond, &pch_header));
            xml.push_str(&cond_tag(
                6,
                "PrecompiledHeaderOutputFile",
                &cond,
                &pch_file,
            ));
        } else if use_no_pch {
            xml.push_str(&cond_tag(6, "PrecompiledHeader", &cond, "NotUsing"));
        } else if use_different_lang_pch {
            xml.push_str(&cond_tag(6, "PrecompiledHeader", &cond, "Use"));
            xml.push_str(&cond_tag(6, "PrecompiledHeaderFile", &cond, &pch_header));
            xml.push_str(&cond_tag(
                6,
                "PrecompiledHeaderOutputFile",
                &cond,
                &pch_file,
            ));
        }
    }

    /// Resource-compiler source-specific compile flags and options.  This is
    /// the RC part of upstream `OutputSourceSpecificFlags`: flags are parsed
    /// through the MSBuild RC flag table so known options become their XML
    /// elements instead of opaque additional options.
    fn write_rc_source_options(
        &self,
        xml: &mut String,
        target: &Target,
        source: &target::SourceInfo,
        config: &str,
    ) {
        let root = self.ctx.var_safe(0, "CMAKE_ROOT");
        let mut rc = Options::new(
            Tool::ResourceCompiler,
            load_flag_table(&root, self.state.platform_toolset(), "RC"),
        );
        let ctx = self.ctx.for_config(config);
        if let Some(flags) = self.source_property(target, &source.path, "COMPILE_FLAGS") {
            let evaluated = ctx.genex(&flags, Some(target), Some(&source.language));
            rc.parse(&evaluated);
        }
        if let Some(options) = self.source_property(target, &source.path, "COMPILE_OPTIONS") {
            let evaluated = ctx.genex(&options, Some(target), Some(&source.language));
            let command = crate::util::expand_list(&evaluated, false)
                .into_iter()
                .filter(|option| !option.is_empty())
                .map(|option| crate::outconv::escape_for_shell(&option, crate::outconv::FLAG_VSIDE))
                .collect::<Vec<_>>()
                .join(" ");
            rc.parse(&command);
        }
        if rc.flags.is_empty() {
            return;
        }
        rc.prepend_inherited_string("AdditionalOptions");
        let cond = condition(config, self.state.platform_name());
        for (key, value) in &rc.flags {
            let joined = value
                .values()
                .iter()
                .map(|item| escape_msbuild(item))
                .collect::<Vec<_>>()
                .join(";");
            xml.push_str(&cond_tag(6, key, &cond, &joined));
        }
    }

    fn write_sources(&self, xml: &mut String, target: &Target) {
        let sources = self.all_config_sources(target);
        let have_unity = crate::util::is_on_opt(target.props.get("UNITY_BUILD"));
        let native_unity = have_unity && self.native_unity_supported();
        if native_unity {
            xml.push_str(
                "  <PropertyGroup>\n    <EnableUnitySupport>true</EnableUnitySupport>\n  </PropertyGroup>\n",
            );
        }

        let mut object_counts = HashMap::new();
        for source in sources
            .iter()
            .filter(|source| source.info.kind == target::SourceKind::ObjectSource)
        {
            let name = visual_studio_object_name(self.ctx, &source.info).to_ascii_lowercase();
            *object_counts.entry(name).or_insert(0usize) += 1;
        }

        xml.push_str("  <ItemGroup>\n");
        for source in &sources {
            let info = &source.info;
            let tool = match info.kind {
                target::SourceKind::ObjectSource | target::SourceKind::UnityBatched => {
                    match info.language.as_str() {
                        "C" | "CXX" => "ClCompile",
                        "RC" => "ResourceCompile",
                        _ => "None",
                    }
                }
                target::SourceKind::Header => "ClInclude",
                target::SourceKind::ExternalObject => "Object",
                target::SourceKind::ModuleDefinition => "None",
                _ => continue,
            };
            let path = if info.kind == target::SourceKind::ExternalObject {
                windows_slashes(&self.external_object_path(info, &self.configs[0]))
            } else {
                windows_slashes(&info.path)
            };
            let mut attributes = format!(" Include=\"{}\"", attr_esc(&path));
            if native_unity
                && tool == "ClCompile"
                && let Some(unity_source) =
                    self.source_property(target, &info.path, "UNITY_SOURCE_FILE")
            {
                let skip = self
                    .source_property(target, &info.path, "SKIP_UNITY_BUILD_INCLUSION")
                    .is_some_and(|value| crate::util::is_on(&value));
                attributes.push_str(&format!(
                    " IncludeInUnityFile=\"{}\" CustomUnityFile=\"true\"",
                    if skip { "false" } else { "true" }
                ));
                let unity_dir = unity_source
                    .rsplit_once('/')
                    .map_or("", |(directory, _)| directory);
                attributes.push_str(&format!(" UnityFilesDirectory=\"{}\"", attr_esc(unity_dir)));
            }

            let mut inner = String::new();
            if info.kind == target::SourceKind::ObjectSource {
                let natural = visual_studio_object_name(self.ctx, info).to_ascii_lowercase();
                if object_counts.get(&natural).is_some_and(|count| *count > 1)
                    && !info.object_name.is_empty()
                {
                    inner.push_str(&tag(
                        6,
                        "ObjectFileName",
                        &format!("$(IntDir)/{}", convert_to_unix_slashes(&info.object_name)),
                    ));
                }
            }
            if matches!(tool, "ClCompile" | "ResourceCompile") {
                for config in self.configs {
                    let ctx = self.ctx.for_config(config);
                    let cond = condition(config, self.state.platform_name());
                    if let Some(includes) =
                        self.source_property(target, &info.path, "INCLUDE_DIRECTORIES")
                    {
                        let evaluated = ctx.genex(&includes, Some(target), Some(&info.language));
                        let values = crate::util::expand_list(&evaluated, false)
                            .into_iter()
                            .filter(|value| !value.is_empty())
                            .map(|value| escape_msbuild(&windows_slashes(&value)))
                            .collect::<Vec<_>>();
                        if !values.is_empty() {
                            let mut text = values.join(";");
                            text.push_str(";%(AdditionalIncludeDirectories)");
                            inner.push_str(&cond_tag(
                                6,
                                "AdditionalIncludeDirectories",
                                &cond,
                                &text,
                            ));
                        }
                    }
                    self.write_pch_source_options(&mut inner, target, info, config);
                    if info.language == "RC" {
                        self.write_rc_source_options(&mut inner, target, info, config);
                    }
                    let mut definitions = Vec::new();
                    let upper = config.to_ascii_uppercase();
                    let config_property = format!("COMPILE_DEFINITIONS_{upper}");
                    for property in ["COMPILE_DEFINITIONS", config_property.as_str()] {
                        if let Some(value) = self.source_property(target, &info.path, property) {
                            definitions.extend(
                                crate::util::expand_list(
                                    &ctx.genex(&value, Some(target), Some(&info.language)),
                                    false,
                                )
                                .into_iter()
                                .filter(|define| !define.is_empty()),
                            );
                        }
                    }
                    let mut seen = BTreeSet::new();
                    definitions.retain(|define| seen.insert(define.clone()));
                    if !definitions.is_empty() {
                        let mut text = String::from("%(PreprocessorDefinitions)");
                        for define in &definitions {
                            text.push(';');
                            text.push_str(&escape_msbuild(define));
                        }
                        inner.push_str(&cond_tag(6, "PreprocessorDefinitions", &cond, &text));
                    }
                }
                if self
                    .source_property(target, &info.path, "SKIP_PRECOMPILE_HEADERS")
                    .is_some_and(|value| crate::util::is_on(&value))
                {
                    inner.push_str(&tag(6, "PrecompiledHeader", "NotUsing"));
                }
            }
            let unity_source = self.source_property(target, &info.path, "UNITY_SOURCE_FILE");
            let unity_skip = self
                .source_property(target, &info.path, "SKIP_UNITY_BUILD_INCLUSION")
                .is_some_and(|value| crate::util::is_on(&value));
            let exclude_for_nonnative_unity = have_unity
                && !native_unity
                && tool == "ClCompile"
                && unity_source.is_some()
                && !unity_skip;
            for config in self.configs {
                if exclude_for_nonnative_unity
                    || !source.configs.iter().any(|included| included == config)
                {
                    inner.push_str(&cond_tag(
                        6,
                        "ExcludedFromBuild",
                        &condition(config, self.state.platform_name()),
                        "true",
                    ));
                }
            }

            if inner.is_empty() {
                xml.push_str(&format!("    <{tool}{attributes} />\n"));
            } else {
                xml.push_str(&format!("    <{tool}{attributes}>\n"));
                xml.push_str(&inner);
                xml.push_str(&format!("    </{tool}>\n"));
            }
        }
        xml.push_str("  </ItemGroup>\n");
    }

    /// Visual Studio's object-library object path for a generic expanded
    /// `$<TARGET_OBJECTS>` path.  MSBuild names objects from the source
    /// basename unless a basename collision requires the unique name, and the
    /// configuration component remains the literal `$(Configuration)` in
    /// project files.
    fn object_library_path(&self, target: &Target, config: &str, path: &str) -> String {
        let Some(library_name) = target::target_object_library(self.ctx, target.makefile, path)
        else {
            return path.to_owned();
        };
        let Some(library) = self
            .ctx
            .targets_in_order()
            .into_iter()
            .find(|candidate| candidate.name == library_name)
        else {
            return path.to_owned();
        };
        visual_studio_object_path(self.ctx, library, config, path)
            .unwrap_or_else(|| path.to_owned())
    }

    fn external_object_path(&self, source: &target::SourceInfo, config: &str) -> String {
        let Some(library_name) = source.object_library.as_deref() else {
            return source.path.clone();
        };
        let Some(library) = self
            .ctx
            .targets_in_order()
            .into_iter()
            .find(|candidate| candidate.name == library_name)
        else {
            return source.path.clone();
        };
        visual_studio_object_path(self.ctx, library, config, &source.path)
            .unwrap_or_else(|| source.path.clone())
    }

    fn write_project_references(
        &self,
        xml: &mut String,
        _project: &VsTarget<'a>,
        references: &[VsTarget<'a>],
    ) {
        xml.push_str("  <ItemGroup>\n");
        for reference in references {
            xml.push_str(&format!(
                "    <ProjectReference Include=\"{}\">\n",
                attr_esc(&windows_slashes(&reference.project_path()))
            ));
            xml.push_str(&tag(6, "Project", &format!("{{{}}}", reference.guid)));
            xml.push_str(&tag(6, "Name", &reference.name));
            let undefined_managed_output = reference.target.is_none_or(|target| {
                !matches!(
                    target.kind,
                    TargetKind::Executable | TargetKind::StaticLibrary | TargetKind::SharedLibrary
                )
            });
            if undefined_managed_output {
                xml.push_str(
                    "      <ReferenceOutputAssembly>false</ReferenceOutputAssembly>
      <CopyToOutputDirectory>Never</CopyToOutputDirectory>
",
                );
            }
            xml.push_str("    </ProjectReference>\n");
        }
        xml.push_str("  </ItemGroup>\n");
    }

    fn write_filters(&self, project: &VsTarget<'a>, target: &Target) -> std::io::Result<()> {
        let mut xml = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Project ToolsVersion=\"{}\" xmlns=\"http://schemas.microsoft.com/developer/msbuild/2003\">\n",
            self.state.ide_version()
        );
        let sources = self.all_config_sources(target);
        let groups = filter_groups(self.ctx, target.makefile);
        let filter_of = |source: &target::SourceInfo| {
            if source.object_library.is_some() {
                "Object Libraries".to_owned()
            } else {
                find_filter_group(&groups, &source.path).full_name.clone()
            }
        };
        let item_filter = |filter: &str| {
            if filter.is_empty() {
                String::new()
            } else {
                format!("      <Filter>{filter}</Filter>\n")
            }
        };

        xml.push_str("  <ItemGroup>\n");
        let mut filters = BTreeSet::new();
        let mut module_definitions = Vec::new();
        let mut objects = Vec::new();
        let mut resources = Vec::new();
        let mut headers = Vec::new();
        for source in sources.iter().map(|source| &source.info) {
            let filter = filter_of(source);
            if matches!(
                source.kind,
                target::SourceKind::ObjectSource | target::SourceKind::UnityBatched
            ) {
                match source.language.as_str() {
                    "C" | "CXX" => {
                        xml.push_str(&format!(
                            "    <ClCompile Include=\"{}\">\n{}    </ClCompile>\n",
                            attr_esc(&windows_slashes(&source.path)),
                            item_filter(&filter)
                        ));
                        add_filter_with_parents(&mut filters, &filter);
                    }
                    "RC" => resources.push((source, filter)),
                    _ => {}
                }
            } else if source.kind == target::SourceKind::ModuleDefinition {
                module_definitions.push((source, filter));
            } else if source.kind == target::SourceKind::ExternalObject {
                objects.push((source, filter));
            } else if source.kind == target::SourceKind::Header {
                headers.push((source, filter));
            }
        }
        xml.push_str("  </ItemGroup>\n");
        if !headers.is_empty() {
            xml.push_str("  <ItemGroup>\n");
            for (source, filter) in &headers {
                xml.push_str(&format!(
                    "    <ClInclude Include=\"{}\">\n{}    </ClInclude>\n",
                    attr_esc(&windows_slashes(&source.path)),
                    item_filter(filter)
                ));
                add_filter_with_parents(&mut filters, filter);
            }
            xml.push_str("  </ItemGroup>\n");
        }
        let list_file = format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[target.makefile].source_dir
        );
        let list_filter = find_filter_group(&groups, &list_file).full_name.clone();
        if list_filter.is_empty() {
            xml.push_str(&format!(
                "  <ItemGroup>\n    <CustomBuild Include=\"{}\" />\n  </ItemGroup>\n",
                attr_esc(&windows_slashes(&list_file))
            ));
        } else {
            xml.push_str(&format!(
                "  <ItemGroup>\n    <CustomBuild Include=\"{}\">\n{}    </CustomBuild>\n  </ItemGroup>\n",
                attr_esc(&windows_slashes(&list_file)),
                item_filter(&list_filter)
            ));
            add_filter_with_parents(&mut filters, &list_filter);
        }
        if !module_definitions.is_empty() {
            xml.push_str("  <ItemGroup>\n");
            for (source, filter) in &module_definitions {
                xml.push_str(&format!(
                    "    <None Include=\"{}\">\n{}    </None>\n",
                    attr_esc(&windows_slashes(&source.path)),
                    item_filter(filter)
                ));
                add_filter_with_parents(&mut filters, filter);
            }
            xml.push_str("  </ItemGroup>\n");
        }
        if !objects.is_empty() {
            xml.push_str("  <ItemGroup>\n");
            for (source, filter) in &objects {
                xml.push_str(&format!(
                    "    <Object Include=\"{}\">\n{}    </Object>\n",
                    attr_esc(&windows_slashes(
                        &self.external_object_path(source, &self.configs[0])
                    )),
                    item_filter(filter)
                ));
                add_filter_with_parents(&mut filters, filter);
            }
            xml.push_str("  </ItemGroup>\n");
        }
        if !resources.is_empty() {
            xml.push_str("  <ItemGroup>\n");
            for (source, filter) in &resources {
                xml.push_str(&format!(
                    "    <ResourceCompile Include=\"{}\">\n{}    </ResourceCompile>\n",
                    attr_esc(&windows_slashes(&source.path)),
                    item_filter(filter)
                ));
                add_filter_with_parents(&mut filters, filter);
            }
            xml.push_str("  </ItemGroup>\n");
        }
        xml.push_str("  <ItemGroup>\n");
        for filter in filters {
            let guid = project_guid(&self.ctx.interp.home_binary, &format!("SG_Filter_{filter}"));
            xml.push_str(&format!(
                "    <Filter Include=\"{filter}\">\n      <UniqueIdentifier>{{{guid}}}</UniqueIdentifier>\n    </Filter>\n"
            ));
        }
        xml.push_str("  </ItemGroup>\n</Project>\n");
        write_if_different(
            &format!("{}.filters", project.project_path()),
            xml.as_bytes(),
        )
    }

    fn write_empty_filters(&self, project: &VsTarget<'a>) -> std::io::Result<()> {
        // Reconstructed by write_utility_filters immediately after this
        // placeholder is written.
        let xml = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Project ToolsVersion=\"{}\" xmlns=\"http://schemas.microsoft.com/developer/msbuild/2003\">\n  <ItemGroup>\n  </ItemGroup>\n</Project>\n",
            self.state.ide_version()
        );
        write_if_different(
            &format!("{}.filters", project.project_path()),
            xml.as_bytes(),
        )
    }

    pub fn write_utility_filters(
        &self,
        project: &VsTarget<'a>,
        include: &str,
        cmake_rule: bool,
    ) -> std::io::Result<()> {
        let mut xml = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Project ToolsVersion=\"{}\" xmlns=\"http://schemas.microsoft.com/developer/msbuild/2003\">\n",
            self.state.ide_version()
        );
        xml.push_str("  <ItemGroup>\n");
        if cmake_rule {
            xml.push_str(&format!(
                "    <CustomBuild Include=\"{}\">\n      <Filter>CMake Rules</Filter>\n    </CustomBuild>\n",
                attr_esc(&windows_slashes(include))
            ));
        } else {
            xml.push_str(&format!(
                "    <CustomBuild Include=\"{}\" />\n",
                attr_esc(&windows_slashes(include))
            ));
        }
        xml.push_str("  </ItemGroup>\n  <ItemGroup>\n");
        if cmake_rule {
            let guid = project_guid(&self.ctx.interp.home_binary, "SG_Filter_CMake Rules");
            xml.push_str(&format!(
                "    <Filter Include=\"CMake Rules\">\n      <UniqueIdentifier>{{{guid}}}</UniqueIdentifier>\n    </Filter>\n"
            ));
        }
        xml.push_str("  </ItemGroup>\n</Project>\n");
        write_if_different(
            &format!("{}.filters", project.project_path()),
            xml.as_bytes(),
        )
    }
}

#[derive(Clone)]
pub enum UtilityRule<'a> {
    RegenerateZero {
        rule_file: String,
        inputs: Vec<String>,
    },
    RegenerateNormal {
        dir: usize,
        inputs: Vec<String>,
    },
    Force {
        rule_file: String,
        force: String,
    },
    #[allow(dead_code)]
    Phantom(std::marker::PhantomData<&'a ()>),
}

fn visual_studio_object_path(
    ctx: &GenCtx,
    library: &Target,
    config: &str,
    path: &str,
) -> Option<String> {
    if library.imported {
        return None;
    }
    let object_dir = target::object_directory(ctx, library, config);
    let config_suffix = format!("{config}/");
    let prefix = object_dir.strip_suffix(&config_suffix)?;
    let wanted = collapse_full_path(&path.replace("$(Configuration)", config), "");
    let sources = target::sources(ctx, library, config);
    let mut counts = std::collections::HashMap::new();
    for source in sources
        .iter()
        .filter(|source| source.kind == target::SourceKind::ObjectSource)
    {
        let name = visual_studio_object_name(ctx, source);
        *counts.entry(name.to_ascii_lowercase()).or_insert(0usize) += 1;
    }
    for source in sources
        .iter()
        .filter(|source| source.kind == target::SourceKind::ObjectSource)
    {
        let generic = collapse_full_path(&format!("{object_dir}{}", source.object_name), "");
        if generic != wanted {
            continue;
        }
        let mut name = visual_studio_object_name(ctx, source);
        if counts
            .get(&name.to_ascii_lowercase())
            .is_some_and(|count| *count > 1)
        {
            name = source.object_name.clone();
        }
        return Some(format!("{prefix}$(Configuration)/{name}"));
    }
    None
}

fn visual_studio_object_name(ctx: &GenCtx, source: &target::SourceInfo) -> String {
    let mut name = crate::util::filename_without_last_extension(&source.path);
    if let Some(extension) = ctx.interp.langs.output_extension.get(&source.language) {
        name.push_str(extension);
    } else {
        name.push_str(".obj");
    }
    name
}

/// `cmLocalVisualStudioGenerator::ConstructScript` rendering for one
/// argument vector, including Visual Studio make-variable-aware quoting.
pub(super) fn shell_command_line(argv: &[String]) -> String {
    let flags = crate::outconv::FLAG_VSIDE | crate::outconv::FLAG_ALLOW_MAKE_VARIABLES;
    let mut line = crate::outconv::escape_for_shell(&argv[0], flags);
    // Global utility targets use cmCustomCommand's default old-style
    // argument escaping: quote arguments containing spaces unless they
    // already contain a quote, and otherwise leave them unchanged.
    for argument in &argv[1..] {
        line.push(' ');
        if argument.contains(' ') && !argument.contains('"') {
            line.push('"');
            line.push_str(argument);
            line.push('"');
        } else {
            line.push_str(argument);
        }
    }
    line
}

/// Lines that enter a directory and its drive before a command
/// (`cmLocalVisualStudioGenerator::ConstructScript`).
pub(super) fn in_directory(directory: &str, command: &str) -> String {
    let directory = windows_slashes(directory);
    let mut lines = format!(
        "cd {}\nif %errorlevel% neq 0 goto :cmEnd\n",
        shell_command_line(std::slice::from_ref(&directory))
    );
    if directory.as_bytes().get(1) == Some(&b':') {
        lines.push_str(&format!(
            "{}:\nif %errorlevel% neq 0 goto :cmEnd\n",
            &directory[..1]
        ));
    }
    lines + command
}

fn batch_script(_config: &str, command: &str) -> String {
    let body = if command.is_empty() {
        String::new()
    } else {
        format!("{command}\nif %errorlevel% neq 0 goto :cmEnd\n")
    };
    format!(
        "setlocal\n{body}:cmEnd\nendlocal & call :cmErrorLevel %errorlevel% & goto :cmDone\n:cmErrorLevel\nexit /b %1\n:cmDone\nif %errorlevel% neq 0 goto :VCEnd"
    )
}

fn write_midl_include_values(xml: &mut String, values: &[String]) {
    let mut text = values.join(";");
    if !text.is_empty() {
        text.push(';');
    }
    text.push_str("%(AdditionalIncludeDirectories)");
    xml.push_str(&tag(6, "AdditionalIncludeDirectories", &text));
    xml.push_str("      <OutputDirectory>$(ProjectDir)/$(IntDir)</OutputDirectory>\n      <HeaderFileName>%(Filename).h</HeaderFileName>\n      <TypeLibraryName>%(Filename).tlb</TypeLibraryName>\n      <InterfaceIdentifierFileName>%(Filename)_i.c</InterfaceIdentifierFileName>\n      <ProxyFileName>%(Filename)_p.c</ProxyFileName>\n");
    xml.push_str("    </Midl>\n");
}

fn write_includes(xml: &mut String, options: &Options) {
    if options.includes.is_empty() {
        return;
    }
    let mut text = options
        .includes
        .iter()
        .map(|v| escape_msbuild(&windows_slashes(v)))
        .collect::<Vec<_>>()
        .join(";");
    text.push_str(";%(AdditionalIncludeDirectories)");
    xml.push_str(&tag(6, "AdditionalIncludeDirectories", &text));
}

fn write_defines(xml: &mut String, options: &Options, lang: &str) {
    if options.defines.is_empty() {
        return;
    }
    let mut seen = BTreeSet::new();
    let mut text = String::from("%(PreprocessorDefinitions)");
    for define in &options.defines {
        if !seen.insert(define.clone()) {
            continue;
        }
        let mut define = escape_msbuild(define);
        if lang == "RC" {
            define = define.replace('"', "\\\"");
        }
        text.push(';');
        text.push_str(&define);
    }
    xml.push_str(&tag(6, "PreprocessorDefinitions", &text));
}

fn write_flag_map(xml: &mut String, options: &Options) {
    for (key, value) in &options.flags {
        let joined = value.joined();
        if joined.contains('\n') {
            xml.push_str(&format!("      <{key}>{joined}</{key}>\n"));
        } else {
            let joined = value
                .values()
                .iter()
                .map(|item| escape_msbuild(item))
                .collect::<Vec<_>>()
                .join(";");
            xml.push_str(&tag(6, key, &joined));
        }
    }
}

fn write_options_xml(xml: &mut String, options: &Options, lang: &str) {
    let mut cloned_includes = options.includes.clone();
    if !cloned_includes.is_empty() {
        let mut text = cloned_includes
            .iter()
            .map(|v| escape_msbuild(&windows_slashes(v)))
            .collect::<Vec<_>>()
            .join(";");
        text.push_str(";%(AdditionalIncludeDirectories)");
        xml.push_str(&tag(6, "AdditionalIncludeDirectories", &text));
    }
    write_flag_map(xml, options);
    write_defines(xml, options, lang);
    cloned_includes.clear();
}
