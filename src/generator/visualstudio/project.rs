//! The parts that all `.vcxproj` files share, and the projects CMake adds
//! itself: ZERO_CHECK, ALL_BUILD and the global targets.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use super::options::{FlagTableEntry, escape_msbuild};
use super::xml::Elem;
use super::{VsGeneratorState, project_guid, windows_slashes, write_if_different};
use crate::cache::convert_to_unix_slashes;
use crate::cmregex::Regex;
use crate::generator::ctx::GenCtx;
use crate::generator::flags;
use crate::state::{SourceGroup, Target, TargetKind};

pub(super) fn escape_comment(comment: &str) -> String {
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
            guid: project_guid(ctx.interp, name),
        }
    }
    /// The project file that `include_external_msproject` named.
    pub fn external(&self) -> Option<&'a str> {
        self.target?.props.get("EXTERNAL_MSPROJECT")
    }

    pub fn project_path(&self) -> String {
        if let Some(path) = self.external() {
            return path.to_owned();
        }
        format!("{}/{}.vcxproj", self.dir.trim_end_matches('/'), self.name)
    }
}

/// A `cmSourceGroup` node used for `.vcxproj.filters` generation.
pub(super) struct FilterGroup {
    name: String,
    pub(super) full_name: String,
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
pub(super) fn filter_groups(ctx: &GenCtx<'_>, dir: usize) -> Vec<FilterGroup> {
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
    // AddFileSetEntries (cmGeneratorTarget_Sources.cxx) put the headers of
    // file sets that no group lists in "Header Files".
    for path in crate::generator::ghs::header_file_set_files(ctx, dir).iter() {
        if groups.iter().all(|group| group.match_files(path).is_none())
            && let Some(headers) = groups.iter_mut().find(|group| group.name == "Header Files")
        {
            headers.files.insert(path.to_string());
        }
    }
    groups
}

/// `cmMakefile::FindSourceGroup`: explicit file claims first, then regexes,
/// both scanning top-level groups in reverse creation order.
pub(super) fn find_filter_group<'g>(groups: &'g [FilterGroup], source: &str) -> &'g FilterGroup {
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

pub(super) fn add_filter_with_parents(filters: &mut BTreeSet<String>, filter: &str) {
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

/// The start of a project file, before the `Project` element.
pub(super) const XML_START: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>";
pub(super) const MSBUILD_NAMESPACE: &str = "http://schemas.microsoft.com/developer/msbuild/2003";

pub struct ProjectWriter<'a> {
    pub ctx: &'a GenCtx<'a>,
    pub state: &'a VsGeneratorState,
    pub configs: &'a [String],
    /// The flag tables read so far, by tool.
    pub flag_tables: RefCell<HashMap<String, Rc<Vec<FlagTableEntry>>>>,
}

impl<'a> ProjectWriter<'a> {
    pub(super) fn condition(&self, config: &str) -> String {
        condition(config, self.state.platform_name())
    }

    /// `WriteStdOutEncodingUtf8`.
    pub(super) fn write_utf8_encoding(&self, element: &mut Elem<'_>) {
        if self.state.utf8_encoding_supported() {
            element.element("UseUtf8Encoding", "Always");
        } else if self.state.stdout_encoding_supported() {
            element.element("StdOutEncoding", "UTF-8");
        }
    }

    /// The attributes of `Project` and everything before `Globals`.
    pub(super) fn write_project_start(&self, e0: &mut Elem<'_>, name: &str) {
        e0.attribute("DefaultTargets", "Build")
            .attribute("ToolsVersion", self.state.ide_version())
            .attribute("xmlns", MSBUILD_NAMESPACE);
        if !self.state.toolset_host_architecture.is_empty() {
            e0.child("PropertyGroup").element(
                "PreferredToolArchitecture",
                &self.state.toolset_host_architecture,
            );
        }
        if matches!(name, "ALL_BUILD" | "PACKAGE" | "ZERO_CHECK") {
            e0.child("PropertyGroup")
                .element("ResolveNugetPackages", "false");
        }
        let platform = self.state.platform_name();
        let mut e1 = e0.child("ItemGroup");
        e1.attribute("Label", "ProjectConfigurations");
        for config in self.configs {
            let mut e2 = e1.child("ProjectConfiguration");
            e2.attribute("Include", format!("{config}|{platform}"));
            e2.element("Configuration", config);
            e2.element("Platform", platform);
        }
    }

    /// The platform settings of `WriteApplicationTypeSettings`.
    pub(super) fn write_platform_settings(&self, e1: &mut Elem<'_>) {
        match self.state.platform_name() {
            "ARM64" => e1.element("WindowsSDKDesktopARM64Support", "true"),
            "ARM" => e1.element("WindowsSDKDesktopARMSupport", "true"),
            _ => {}
        }
        if !self.state.windows_target_platform_version.is_empty() {
            e1.element(
                "WindowsTargetPlatformVersion",
                &self.state.windows_target_platform_version,
            );
        }
    }

    /// The end of the `Globals` group and the default property files.
    pub(super) fn write_globals_end(&self, mut e1: Elem<'_>) {
        // Disable the prompt for projects that use an older toolset.
        e1.element("VCProjectUpgraderObjectName", "NoUpgrade");
        if !self.state.custom_vc_targets_path.is_empty() {
            e1.element("VCTargetsPath", &self.state.custom_vc_targets_path);
        }
    }

    pub(super) fn write_default_props(&self, e0: &mut Elem<'_>) {
        e0.child("Import")
            .attribute("Project", "$(VCTargetsPath)\\Microsoft.Cpp.Default.props");
        if !self.state.toolset_version_props.is_empty() {
            e0.child("Import").attribute(
                "Project",
                windows_slashes(&self.state.toolset_version_props),
            );
        }
    }

    pub(super) fn write_user_props(&self, e0: &mut Elem<'_>, props: &str) {
        let mut e1 = e0.child("ImportGroup");
        e1.attribute("Label", "PropertySheets");
        if !props.is_empty() {
            let props = windows_slashes(props);
            e1.child("Import")
                .attribute("Project", &props)
                .attribute("Condition", format!("exists('{props}')"))
                .attribute("Label", "LocalAppDataPlatform");
        }
        drop(e1);
        e0.child("PropertyGroup").attribute("Label", "UserMacros");
    }

    /// The `IntDir` of a project that compiles nothing.
    pub(super) fn write_utility_directory(&self, e1: &mut Elem<'_>, config: &str) {
        e1.platform_config_tag(
            "IntDir",
            &self.condition(config),
            "$(Platform)\\$(Configuration)\\$(ProjectName)\\",
        );
    }

    pub(super) fn write_midl(&self, e1: &mut Elem<'_>, includes: &[String]) {
        let mut value: String = includes.iter().map(|dir| format!("{dir};")).collect();
        value.push_str("%(AdditionalIncludeDirectories)");
        let mut e2 = e1.child("Midl");
        e2.element("AdditionalIncludeDirectories", value);
        e2.element("OutputDirectory", "$(ProjectDir)/$(IntDir)");
        e2.element("HeaderFileName", "%(Filename).h");
        e2.element("TypeLibraryName", "%(Filename).tlb");
        e2.element("InterfaceIdentifierFileName", "%(Filename)_i.c");
        e2.element("ProxyFileName", "%(Filename)_p.c");
    }

    /// `WriteProjectReferences`.
    pub(super) fn write_references(&self, e0: &mut Elem<'_>, references: &[VsTarget<'_>]) {
        let mut e1 = e0.child("ItemGroup");
        e1.set_has_elements();
        for reference in references {
            let mut e2 = e1.child("ProjectReference");
            e2.attribute("Include", windows_slashes(&reference.project_path()));
            e2.element("Project", format!("{{{}}}", reference.guid));
            e2.element("Name", &reference.name);
            if reference
                .external()
                .is_some_and(|path| path.ends_with("csproj"))
            {
                e2.element("SkipGetTargetFrameworkProperties", "true");
                continue;
            }
            // Do not reference targets that do not produce any output.
            if reference.target.is_none_or(|target| {
                !matches!(
                    target.kind,
                    TargetKind::Executable | TargetKind::StaticLibrary | TargetKind::SharedLibrary
                )
            }) {
                e2.element("ReferenceOutputAssembly", "false");
                e2.element("CopyToOutputDirectory", "Never");
            }
        }
    }

    /// The includes of a target for one language (`GetIncludes`).
    pub(super) fn includes(&self, target: &Target, config: &str, lang: &str) -> Vec<String> {
        let ctx = self.ctx.for_config(config);
        flags::compile_include_items(&ctx, target, config, lang)
            .into_iter()
            .map(|(dir, _, _)| windows_slashes(&dir))
            .collect()
    }

    /// The filters a `.vcxproj.filters` file declares.
    pub(super) fn write_filter_group(&self, e0: &mut Elem<'_>, filters: &BTreeSet<String>) {
        let mut e1 = e0.child("ItemGroup");
        e1.set_has_elements();
        for filter in filters {
            let mut e2 = e1.child("Filter");
            e2.attribute("Include", filter);
            e2.element("UniqueIdentifier", self.filter_guid(filter));
        }
    }

    pub(super) fn filter_guid(&self, filter: &str) -> String {
        let name = format!("SG_Filter_{filter}");
        format!("{{{}}}", project_guid(self.ctx.interp, &name))
    }

    /// Write a project that CMake adds: a rule, and a command to run after
    /// it.
    pub fn write_utility(
        &self,
        project: &VsTarget<'a>,
        dir: usize,
        references: &[VsTarget<'a>],
        postbuild: Option<(&str, bool)>,
        rule: &UtilityRule,
    ) -> std::io::Result<()> {
        let mut have_depfile = false;
        let path = match rule {
            UtilityRule::RegenerateNormal => self.list_file(dir),
            UtilityRule::RegenerateZero { rule_file, .. }
            | UtilityRule::Force { rule_file, .. } => rule_file.clone(),
        };
        let has_rule = !matches!(rule, UtilityRule::RegenerateNormal) || self.regenerates(dir);
        let target = crate::generator::target::global_target(self.ctx.interp, dir, &project.name);
        // ZERO_CHECK first runs the script that repeats the project's
        // file(GLOB) calls.
        let verify_globs = match rule {
            UtilityRule::RegenerateZero { .. } => self.ctx.interp.ext.glob_verify.as_ref(),
            _ => None,
        };
        let mut xml = String::from(XML_START);
        {
            let mut e0 = Elem::new(&mut xml, "Project");
            self.write_project_start(&mut e0, &project.name);
            {
                let mut e1 = e0.child("PropertyGroup");
                e1.attribute("Label", "Globals");
                e1.element("ProjectGuid", format!("{{{}}}", project.guid));
                e1.element("Keyword", "Win32Proj");
                if verify_globs.is_some() {
                    // MSBuild would skip the script in an up-to-date project.
                    e1.element("DisableFastUpToDateCheck", "true");
                }
                self.write_platform_settings(&mut e1);
                e1.element("Platform", self.state.platform_name());
                e1.element("ProjectName", &project.name);
                self.write_globals_end(e1);
            }
            self.write_default_props(&mut e0);
            for config in self.configs {
                let mut e1 = e0.child("PropertyGroup");
                e1.attribute("Condition", self.condition(config));
                e1.attribute("Label", "Configuration");
                e1.element("ConfigurationType", "Utility");
                if self.ctx.var(0, "CMAKE_MFC_FLAG").is_some() {
                    e1.element("UseOfMfc", "false");
                }
                e1.element("CharacterSet", "MultiByte");
                e1.element("PlatformToolset", self.state.platform_toolset());
                if self.ctx.interp.policy_status_at(0, "CMP0162")
                    == crate::policy::PolicyStatus::New
                {
                    let debug = config.eq_ignore_ascii_case("Debug");
                    e1.element("UseDebugLibraries", if debug { "true" } else { "false" });
                }
            }
            e0.child("Import")
                .attribute("Project", "$(VCTargetsPath)\\Microsoft.Cpp.props");
            {
                let mut e1 = e0.child("ImportGroup");
                e1.attribute("Label", "ExtensionSettings");
                e1.set_has_elements();
            }
            self.write_user_props(&mut e0, CXX_USER_PROPS);
            {
                let mut e1 = e0.child("PropertyGroup");
                e1.element("_ProjectFileVersion", "10.0.20506.1");
                for config in self.configs {
                    self.write_utility_directory(&mut e1, config);
                }
            }
            for config in self.configs {
                let mut e1 = e0.child("ItemDefinitionGroup");
                e1.attribute("Condition", self.condition(config));
                if let Some((command, utf8)) = postbuild {
                    let mut e2 = e1.child("PostBuildEvent");
                    if utf8 {
                        self.write_utf8_encoding(&mut e2);
                    }
                    e2.element("Message", "");
                    e2.element("Command", batch_script(command));
                } else {
                    self.write_midl(&mut e1, &self.includes(&target, config, "MIDL"));
                }
                if let Some((script, _)) = verify_globs {
                    let command = shell_command_line(&[
                        windows_slashes(&self.ctx.interp.cmake_command),
                        "-P".to_owned(),
                        script.clone(),
                    ]);
                    let mut e2 = e1.child("PreBuildEvent");
                    self.write_utf8_encoding(&mut e2);
                    e2.element("Message", "Checking File Globs");
                    e2.element("Command", batch_script(&command));
                }
            }
            match rule {
                UtilityRule::RegenerateZero { rule_file, inputs } => {
                    self.write_zero_rule(&mut e0, rule_file, inputs);
                }
                UtilityRule::RegenerateNormal => {
                    have_depfile = self.write_build_rule(&mut e0, dir)?;
                }
                UtilityRule::Force { rule_file, force } => self.write_custom_build(
                    &mut e0,
                    &CustomBuild {
                        include: rule_file,
                        message: " ",
                        command: "cd .",
                        inputs: &[],
                        outputs: std::slice::from_ref(force),
                        parallel: true,
                        utf8: false,
                        symbolic: true,
                    },
                ),
            }
            if !matches!(rule, UtilityRule::Force { .. }) {
                e0.child("ItemGroup").set_has_elements();
            }
            e0.child("ItemGroup");
            self.write_references(&mut e0, references);
            e0.child("Import")
                .attribute("Project", "$(VCTargetsPath)\\Microsoft.Cpp.targets");
            {
                let mut e1 = e0.child("ImportGroup");
                e1.attribute("Label", "ExtensionTargets");
                e1.set_has_elements();
            }
            if have_depfile {
                self.write_depfile_import(&mut e0);
            }
        }
        write_if_different(&project.project_path(), xml.as_bytes())?;

        let mut xml = String::from(XML_START);
        {
            let mut e0 = Elem::new(&mut xml, "Project");
            e0.attribute("ToolsVersion", self.state.ide_version())
                .attribute("xmlns", MSBUILD_NAMESPACE);
            let groups = filter_groups(self.ctx, dir);
            let filter = &find_filter_group(&groups, &path).full_name;
            let mut filters = BTreeSet::new();
            if self.regenerates(dir) {
                let list_filter = find_filter_group(&groups, &self.list_file(dir));
                add_filter_with_parents(&mut filters, &list_filter.full_name);
            }
            if has_rule {
                add_filter_with_parents(&mut filters, filter);
                let mut e1 = e0.child("ItemGroup");
                let mut e2 = e1.child("CustomBuild");
                e2.attribute("Include", windows_slashes(&path));
                if !filter.is_empty() {
                    e2.element("Filter", filter);
                }
            }
            self.write_filter_group(&mut e0, &filters);
        }
        xml.push('\n');
        write_if_different(
            &format!("{}.filters", project.project_path()),
            xml.as_bytes(),
        )
    }

    pub(super) fn write_depfile_import(&self, e0: &mut Elem<'_>) {
        e0.child("Import").attribute(
            "Project",
            self.cmake_file_path("Templates/MSBuild/CustomBuildDepFile.targets"),
        );
    }

    /// `GetCMakeFilePath`.
    pub(super) fn cmake_file_path(&self, relative: &str) -> String {
        windows_slashes(&format!(
            "{}/{relative}",
            self.ctx.var_safe(0, "CMAKE_ROOT")
        ))
    }

    pub(super) fn list_file(&self, dir: usize) -> String {
        format!(
            "{}/CMakeLists.txt",
            self.ctx.interp.makefiles[dir].source_dir
        )
    }

    /// Whether the projects of `dir` check if CMake must run again.
    pub(super) fn regenerates(&self, dir: usize) -> bool {
        !crate::util::is_on(&self.ctx.var_safe(dir, "CMAKE_SUPPRESS_REGENERATION"))
            && crate::platform::file_exists(&self.list_file(dir))
    }

    /// The command that checks whether CMake must run again.
    fn regeneration_command(&self, arguments: &[String]) -> String {
        let interp = self.ctx.interp;
        let flags = crate::outconv::FLAG_VSIDE;
        let mut line = crate::outconv::escape_for_shell(
            &windows_slashes(&interp.cmake_command),
            flags | crate::outconv::FLAG_ALLOW_MAKE_VARIABLES,
        );
        let mut argv = vec![
            format!("-S{}", interp.home_source),
            format!("-B{}", interp.home_binary),
        ];
        argv.extend_from_slice(arguments);
        if interp.ignore_compile_warning_as_error {
            argv.push("--compile-no-warning-as-error".to_owned());
        }
        if interp.ignore_link_warning_as_error {
            argv.push("--link-no-warning-as-error".to_owned());
        }
        for argument in &argv {
            line.push(' ');
            line.push_str(&crate::outconv::escape_for_shell(argument, flags));
        }
        line
    }

    fn write_zero_rule(&self, e0: &mut Elem<'_>, rule_file: &str, inputs: &[String]) {
        let interp = self.ctx.interp;
        let stamps: Vec<String> = interp
            .makefiles
            .iter()
            .map(|makefile| format!("{}/CMakeFiles/generate.stamp", makefile.binary_dir))
            .collect();
        let command = self.regeneration_command(&[
            "--check-stamp-list".to_owned(),
            "CMakeFiles/generate.stamp.list".to_owned(),
            "--vs-solution-file".to_owned(),
            format!(
                "{}/{}.sln",
                interp.home_binary,
                crate::generator::ghs::project_name(self.ctx, 0)
            ),
        ]);
        self.write_custom_build(
            e0,
            &CustomBuild {
                include: rule_file,
                message: "Checking Build System",
                command: &command,
                inputs,
                outputs: &stamps,
                parallel: true,
                utf8: true,
                symbolic: false,
            },
        );
    }

    /// The rule on `CMakeLists.txt` that runs CMake again
    /// (`cmLocalVisualStudio7Generator::CreateVCProjBuildRule`), unless the
    /// project attached its own command to that file.  Returns whether the
    /// rule has a dependency file.
    pub(super) fn write_build_rule(&self, e0: &mut Elem<'_>, dir: usize) -> std::io::Result<bool> {
        if !self.regenerates(dir) {
            return Ok(false);
        }
        let list_file = self.list_file(dir);
        if let Some(source) = self.known_source(dir, &list_file)
            && let Some(command) = &source.custom_command
        {
            return self.write_custom_rule(e0, source, command);
        }
        let makefile = &self.ctx.interp.makefiles[dir];
        let stamp = format!("{}/CMakeFiles/generate.stamp", makefile.binary_dir);
        let command = self.regeneration_command(&["--check-stamp-file".to_owned(), stamp.clone()]);
        let mut inputs: BTreeSet<String> = self.ctx.list_files(dir).into_iter().collect();
        inputs.remove(&list_file);
        if let Some((_, stamp)) = &self.ctx.interp.ext.glob_verify {
            inputs.insert(stamp.clone());
        }
        self.write_custom_build(
            e0,
            &CustomBuild {
                include: &list_file,
                message: &format!(
                    "Building Custom Rule {}",
                    convert_to_unix_slashes(&list_file)
                ),
                command: &command,
                inputs: &inputs.into_iter().collect::<Vec<_>>(),
                outputs: &[stamp],
                parallel: false,
                utf8: true,
                symbolic: false,
            },
        );
        Ok(false)
    }

    fn write_custom_build(&self, e0: &mut Elem<'_>, rule: &CustomBuild<'_>) {
        let mut e1 = e0.child("ItemGroup");
        let mut e2 = e1.child("CustomBuild");
        e2.attribute("Include", windows_slashes(rule.include));
        if rule.utf8 {
            self.write_utf8_encoding(&mut e2);
        }
        let mut inputs: String = rule
            .inputs
            .iter()
            .map(|input| windows_slashes(&escape_msbuild(input)) + ";")
            .collect();
        inputs.push_str("%(AdditionalInputs)");
        let outputs: Vec<String> = rule
            .outputs
            .iter()
            .map(|output| windows_slashes(output))
            .collect();
        for config in self.configs {
            let condition = self.condition(config);
            let mut tag = |name, value: &str| e2.platform_config_tag(name, &condition, value);
            if rule.parallel && self.state.build_in_parallel_supported() {
                tag("BuildInParallel", "true");
            }
            tag("Message", rule.message);
            tag("Command", &batch_script(rule.command));
            tag("AdditionalInputs", &inputs);
            tag("Outputs", &outputs.join(";"));
            tag("LinkObjects", "false");
            if rule.symbolic && self.state.version >= 16 {
                tag("VerifyInputsAndOutputsExist", "false");
            }
        }
    }
}

pub(super) const CXX_USER_PROPS: &str = "$(UserRootDir)\\Microsoft.Cpp.$(Platform).user.props";

/// A `CustomBuild` item with the same values in every configuration.
struct CustomBuild<'a> {
    include: &'a str,
    message: &'a str,
    command: &'a str,
    inputs: &'a [String],
    outputs: &'a [String],
    parallel: bool,
    utf8: bool,
    /// Whether the outputs are never created.
    symbolic: bool,
}

pub enum UtilityRule {
    RegenerateZero {
        rule_file: String,
        inputs: Vec<String>,
    },
    RegenerateNormal,
    Force {
        rule_file: String,
        force: String,
    },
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

pub(super) fn batch_script(command: &str) -> String {
    let body = if command.is_empty() {
        String::new()
    } else {
        format!("{command}\nif %errorlevel% neq 0 goto :cmEnd\n")
    };
    format!(
        "setlocal\n{body}:cmEnd\nendlocal & call :cmErrorLevel %errorlevel% & goto :cmDone\n:cmErrorLevel\nexit /b %1\n:cmDone\nif %errorlevel% neq 0 goto :VCEnd"
    )
}
