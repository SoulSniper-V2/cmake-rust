//! `GenexHost` implementation over the configured build system
//! (cmGeneratorTarget / cmLocalGenerator queries used by generator
//! expressions).

use std::rc::Rc;

use crate::genex::{
    ArtifactComponent, ArtifactKind, Backtrace, GenexError, GenexHost, LinkDependency,
    PropertyEntry, Usage,
};
use crate::messages::MessageType;
use crate::policy::{self, PolicyStatus};
use crate::state::{Target, TargetKind};

use super::ctx::GenCtx;
use super::target::{self as gt, ArtifactType, BundleLevel, SourceKind};

pub struct CtxHost<'c, 'a> {
    pub ctx: &'c GenCtx<'a>,
    /// Directory whose variables and target visibility apply.
    pub dir: usize,
}

impl<'c, 'a> CtxHost<'c, 'a> {
    pub fn new(ctx: &'c GenCtx<'a>, dir: usize) -> Self {
        CtxHost { ctx, dir }
    }

    fn find(&self, name: &str) -> Option<&'a Target> {
        if let Some(target) = self.ctx.interp.ext.targets.get(name) {
            return Some(target);
        }
        self.ctx.target_at(self.dir, name)
    }

    fn artifact_path(&self, target: &Target, kind: ArtifactKind, config: &str) -> String {
        let ctx = self.ctx;
        let Some(artifact) = self.artifact_type(target, kind, config) else {
            return String::new();
        };
        match kind {
            ArtifactKind::SonameFile | ArtifactKind::SonameImportFile => {
                let dir = gt::directory(ctx, target, config, artifact);
                let soname = gt::soname(ctx, target, config, artifact);
                format!("{dir}/{soname}")
            }
            ArtifactKind::PdbFile => {
                let dir = gt::pdb_directory(ctx, target, config);
                format!("{dir}/{}", gt::names(ctx, target, config).pdb)
            }
            ArtifactKind::BundleDir | ArtifactKind::BundleContentDir => {
                let level = if kind == ArtifactKind::BundleDir {
                    BundleLevel::BundleDir
                } else {
                    BundleLevel::Content
                };
                let dir = gt::directory(ctx, target, config, artifact);
                let bundle = gt::build_bundle_directory(ctx, target, config, level);
                format!("{dir}/{bundle}")
            }
            _ => {
                let real = matches!(kind, ArtifactKind::File | ArtifactKind::ImportFile);
                gt::full_path(ctx, target, config, artifact, real)
            }
        }
    }

    fn object_paths(
        &self,
        name: &str,
        config: &str,
        buildsystem: bool,
    ) -> Result<Vec<String>, String> {
        let target = self
            .find(name)
            .ok_or_else(|| format!("No target \"{name}\""))?;
        let objects: Vec<String> = if target.imported {
            gt::mapped_import_config(target, config)
                .and_then(|info| info.location)
                .map(|list| crate::util::expand_list(list, false))
                .unwrap_or_default()
        } else {
            let dir = if buildsystem {
                gt::object_directory_for_buildsystem(self.ctx, target, config)
            } else {
                gt::object_directory(self.ctx, target, config)
            };
            gt::sources(self.ctx, target, config)
                .iter()
                .filter(|source| source.kind == SourceKind::ObjectSource)
                .map(|source| format!("{dir}{}", source.object_name))
                .chain(
                    super::ispc::target_object_names(self.ctx, target, config)
                        .into_iter()
                        .map(|name| format!("{dir}{name}")),
                )
                .collect()
        };
        // cmMakefile::AddTargetObject in the referencing directory.
        let mut registry = self.ctx.target_objects.borrow_mut();
        for object in &objects {
            let path = crate::util::collapse_full_path(object, "");
            registry.insert((self.dir, path), target.name.clone());
        }
        Ok(objects)
    }

    fn artifact_type(
        &self,
        target: &Target,
        kind: ArtifactKind,
        config: &str,
    ) -> Option<ArtifactType> {
        match kind {
            ArtifactKind::ImportFile
            | ArtifactKind::LinkerImportFile
            | ArtifactKind::SonameImportFile => {
                gt::has_import_library(self.ctx, target, config).then_some(ArtifactType::Import)
            }
            ArtifactKind::LinkerFile if gt::has_import_library(self.ctx, target, config) => {
                Some(ArtifactType::Import)
            }
            ArtifactKind::LinkerLibraryFile
                if target.platform.dll && target.kind != TargetKind::StaticLibrary =>
            {
                None
            }
            _ => Some(ArtifactType::Runtime),
        }
    }
}

impl GenexHost for CtxHost<'_, '_> {
    fn target_exists(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    fn target_type(&self, name: &str) -> Option<&str> {
        self.find(name).map(|target| target.kind.type_name())
    }

    fn target_property_raw(&self, name: &str, prop: &str) -> Option<String> {
        let target = self.find(name)?;
        let interp = self.ctx.interp;
        let boolean = |value: bool| if value { "TRUE" } else { "FALSE" }.to_owned();
        match prop {
            "TYPE" => Some(target.kind.type_name().to_owned()),
            "NAME" => Some(target.name.clone()),
            "IMPORTED" => Some(boolean(target.imported)),
            "IMPORTED_GLOBAL" => Some(boolean(target.imported_global)),
            "BINARY_DIR" => Some(interp.makefiles[target.makefile].binary_dir.clone()),
            "SOURCE_DIR" => Some(interp.makefiles[target.makefile].source_dir.clone()),
            _ => target.props.get(prop).map(str::to_owned),
        }
    }

    fn property_entries(&self, name: &str, prop: &str) -> Vec<PropertyEntry> {
        let Some(target) = self.find(name) else {
            return Vec::new();
        };
        if let Some(entries) = target.provenance.get(prop) {
            return entries
                .iter()
                .map(|(value, backtrace)| PropertyEntry {
                    value: value.clone(),
                    backtrace: Some(self.ctx.intern_backtrace(backtrace.clone())),
                })
                .collect();
        }
        self.target_property_raw(name, prop)
            .into_iter()
            .map(|value| PropertyEntry {
                value,
                backtrace: None,
            })
            .collect()
    }

    /// `cmGeneratorTarget::GetBacktrace`.
    fn target_backtrace(&self, name: &str) -> Option<Backtrace> {
        self.find(name)
            .map(|target| self.ctx.intern_backtrace(target.backtrace.clone()))
    }

    /// `cmTarget::GetSystemIncludeDirectories`.
    fn system_include_directories(&self, name: &str) -> Vec<String> {
        self.find(name)
            .map(|target| target.system_include_directories.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn is_imported(&self, name: &str) -> bool {
        self.find(name).is_some_and(|target| target.imported)
    }

    fn generator_name(&self) -> &str {
        if self.ctx.multi_config {
            "Ninja Multi-Config"
        } else {
            "Ninja"
        }
    }
    fn supports_cross_configs(&self) -> bool {
        self.ctx
            .interp
            .get_def("CMAKE_GENERATOR")
            .is_some_and(|generator| generator == "Ninja Multi-Config")
    }
    fn target_sources_context_dependent(&self, target: &str) -> bool {
        self.find(target).is_some_and(|target| {
            self.ctx
                .source_contexts
                .borrow()
                .get(&self.ctx.target_key(target))
                .and_then(|state| state.context_dependent)
                == Some(true)
        })
    }
    fn mapped_imported_config(&self, name: &str, config: &str) -> Option<String> {
        self.find(name)
            .and_then(|target| gt::mapped_import_config(target, config))
            .map(|mapped| mapped.suffix)
    }

    fn resolve_alias(&self, name: &str) -> Option<String> {
        let interp = self.ctx.interp;
        let mut dir = Some(self.dir);
        while let Some(index) = dir {
            if let Some(key) = interp.ext.scoped_aliases.get(&(index, name.to_owned())) {
                return Some(key.clone());
            }
            dir = interp.makefiles.get(index).and_then(|mf| mf.parent);
        }
        interp.ext.aliases.get(name).cloned()
    }

    fn alias_global(&self, name: &str) -> bool {
        self.ctx.interp.ext.aliases.contains_key(name)
    }

    fn display_name(&self, target: &str) -> String {
        self.find(target)
            .map(|target| target.name.clone())
            .unwrap_or_else(|| target.to_owned())
    }

    fn resolve_target(&self, name: &str, current: Option<&str>) -> Option<String> {
        if self.ctx.interp.ext.targets.contains_key(name) {
            return Some(name.to_owned());
        }
        let dir = current
            .and_then(|name| self.find(name))
            .map_or(self.dir, |target| target.makefile);
        self.ctx
            .target_at(dir, name)
            .map(|target| self.ctx.target_key(target))
    }

    /// `cmGeneratorTarget::GetLinkImplementationLibraries` /
    /// `GetLinkInterfaceLibraries` for the usage-requirement evaluator.
    /// The generator never re-derives these lists from raw properties: they
    /// are the same memoized computations used by dependency analysis and
    /// link-line generation, keyed by upstream's configuration and usage.
    fn link_dependencies(
        &self,
        target: &str,
        head: &str,
        config: &str,
        language: Option<&str>,
        usage: Usage,
        interface: bool,
    ) -> Result<Option<Rc<Vec<LinkDependency>>>, GenexError> {
        let key = format!(
            "{}\0{}\0{}\0{}\0{}",
            target,
            head,
            config,
            language.unwrap_or_default(),
            (usage == Usage::Compile) as u8 + ((interface as u8) << 1),
        );
        if let Some(cached) = self.ctx.link_dependencies.borrow().get(&key) {
            return Ok(Some(cached.clone()));
        }
        let empty = || Rc::new(Vec::new());
        let Some(owner) = self.find(target) else {
            let empty = empty();
            self.ctx
                .link_dependencies
                .borrow_mut()
                .insert(key, empty.clone());
            return Ok(Some(empty));
        };
        let Some(head_target) = self.find(head) else {
            let empty = empty();
            self.ctx
                .link_dependencies
                .borrow_mut()
                .insert(key, empty.clone());
            return Ok(Some(empty));
        };
        let query = super::link::Query::with_usage(
            self.ctx,
            config,
            language.unwrap_or_default(),
            usage == Usage::Compile,
        );
        let items = if interface {
            super::link::interface(&query, owner, head_target).libraries
        } else {
            super::link::implementation_full(&query, owner, false).0
        };
        let result: Rc<Vec<LinkDependency>> = Rc::new(
            items
                .into_iter()
                .filter_map(|item| {
                    item.target.map(|target| LinkDependency {
                        target: self.ctx.target_key(target),
                        backtrace: (!item.backtrace.is_empty())
                            .then(|| self.ctx.intern_backtrace(item.backtrace.to_vec())),
                    })
                })
                .collect(),
        );
        self.ctx
            .link_dependencies
            .borrow_mut()
            .insert(key, result.clone());
        Ok(Some(result))
    }

    fn transitive_closures(
        &self,
        target: &str,
        config: &str,
        interface: bool,
    ) -> Option<Rc<crate::genex::TransitiveClosures>> {
        self.ctx
            .transitive_closures
            .borrow()
            .get(&format!("{target}\0{config}\0{}", interface as u8))
            .cloned()
    }

    fn store_transitive_closures(
        &self,
        target: &str,
        config: &str,
        interface: bool,
        closures: Rc<crate::genex::TransitiveClosures>,
    ) {
        self.ctx
            .transitive_closures
            .borrow_mut()
            .insert(format!("{target}\0{config}\0{}", interface as u8), closures);
    }

    fn compatible_interface_property(
        &self,
        name: &str,
        prop: &str,
        config: &str,
        _raw: Option<&str>,
        evaluating_links: bool,
    ) -> Result<Option<String>, String> {
        Ok(self.find(name).and_then(|target| {
            super::compatible::property(self.ctx, target, config, prop, evaluating_links)
        }))
    }

    fn target_artifact(
        &self,
        name: &str,
        kind: ArtifactKind,
        config: &str,
    ) -> Result<String, String> {
        let target = self
            .find(name)
            .ok_or_else(|| format!("No target \"{name}\""))?;
        Ok(self.artifact_path(target, kind, config))
    }

    fn target_artifact_component(
        &self,
        name: &str,
        kind: ArtifactKind,
        component: ArtifactComponent,
        config: &str,
    ) -> Result<String, String> {
        let target = self
            .find(name)
            .ok_or_else(|| format!("No target \"{name}\""))?;
        let Some(artifact) = self.artifact_type(target, kind, config) else {
            return Ok(String::new());
        };
        Ok(match component {
            ArtifactComponent::Path => self.artifact_path(target, kind, config),
            ArtifactComponent::Name if kind == ArtifactKind::BundleDir => {
                gt::build_bundle_directory(self.ctx, target, config, BundleLevel::BundleDir)
            }
            ArtifactComponent::Name => {
                crate::util::filename_name(&self.artifact_path(target, kind, config))
            }
            ArtifactComponent::Directory => {
                crate::util::filename_path(&self.artifact_path(target, kind, config))
            }
            ArtifactComponent::BaseName if kind == ArtifactKind::PdbFile => {
                gt::pdb_base_name(self.ctx, target, config)
            }
            ArtifactComponent::BaseName => format!(
                "{}{}",
                gt::output_name(self.ctx, target, config, artifact),
                gt::postfix(self.ctx, target, config),
            ),
            ArtifactComponent::Prefix => gt::file_affixes(self.ctx, target, config, artifact).0,
            ArtifactComponent::Suffix => gt::file_affixes(self.ctx, target, config, artifact).1,
        })
    }

    fn dll_platform(&self, name: &str) -> bool {
        self.find(name).is_some_and(|target| target.platform.dll)
    }

    fn archived_aix_shared_library(&self, name: &str) -> bool {
        self.find(name)
            .is_some_and(Target::is_archived_aix_shared_library)
    }

    fn apple_bundle(&self, name: &str) -> bool {
        self.find(name).is_some_and(Target::is_bundle_on_apple)
    }

    /// `TargetRuntimeDllsBaseNode::CollectDlls`: the target's
    /// cmComputeLinkInformation (`GetLinkInformation`) and its RuntimeDLLs.
    /// Computing the link information evaluates the target's linker
    /// language and link libraries, which is where a target whose SOURCES
    /// depend on its own runtime DLLs is diagnosed.
    fn runtime_dlls(&self, name: &str, config: &str) -> Result<Vec<String>, String> {
        let Some(target) = self.find(name) else {
            return Ok(Vec::new());
        };
        let language = gt::linker_language(self.ctx, target, config);
        let Some(info) = super::link::link_information(self.ctx, target, config, &language) else {
            return Ok(Vec::new());
        };
        Ok(info
            .runtime_dlls
            .iter()
            .filter_map(|key| self.ctx.interp.ext.targets.get(key))
            .filter_map(|dll| match gt::import_info(dll, config) {
                // cmGeneratorTarget::MaybeGetLocation.
                Some(import) => (!import.location.is_empty()).then(|| import.location.to_owned()),
                None => Some(gt::full_path(
                    self.ctx,
                    dll,
                    config,
                    ArtifactType::Runtime,
                    false,
                )),
            })
            .collect())
    }

    fn target_objects(&self, name: &str, config: &str) -> Result<Vec<String>, String> {
        self.object_paths(name, config, false)
    }

    fn target_objects_for_buildsystem(
        &self,
        target: &str,
        config: &str,
    ) -> Result<Vec<String>, String> {
        self.object_paths(target, config, true)
    }

    /// `cmStandardLevelResolver::HaveStandardAvailable`: whether the
    /// target's current standard (or the compiler default) is at least the
    /// level that provides `feature`.  `Err` carries that current standard.
    fn standard_for_feature(
        &self,
        name: &str,
        config: &str,
        language: &str,
        feature: &str,
    ) -> Result<(), String> {
        let Some(target) = self.find(name) else {
            return Ok(());
        };
        let standards = super::flags::levels(language);
        let backtrace = || gt::directory_backtrace(self.ctx, self.dir);
        let Some(default) = self.variable(&format!("CMAKE_{language}_STANDARD_DEFAULT")) else {
            self.ctx.message(
                MessageType::InternalError,
                backtrace(),
                format!(
                    "CMAKE_{language}_STANDARD_DEFAULT is not set.  COMPILE_FEATURES support not fully configured for this compiler."
                ),
            );
            return Ok(());
        };
        if super::flags::level(standards, &default).is_none() {
            self.ctx.message(
                MessageType::InternalError,
                backtrace(),
                format!(
                    "The CMAKE_{language}_STANDARD_DEFAULT variable contains an invalid value: \"{default}\"."
                ),
            );
            return Err(default);
        }
        let existing =
            super::flags::standard::language_standard(self.ctx, target, config, language)
                .unwrap_or(default);
        let Some(existing_level) = super::flags::level(standards, &existing) else {
            self.ctx.message(
                MessageType::FatalError,
                backtrace(),
                format!(
                    "The {language}_STANDARD property on target \"{name}\" contained an invalid value: \"{existing}\"."
                ),
            );
            return Err(existing);
        };
        let needed = standards.iter().rposition(|standard| {
            self.variable(&format!("CMAKE_{language}{standard}_COMPILE_FEATURES"))
                .is_some_and(|items| {
                    crate::util::expand_list(&items, false)
                        .iter()
                        .any(|item| item == feature)
                })
        });
        if needed.is_none_or(|needed| needed <= existing_level) {
            Ok(())
        } else {
            Err(existing)
        }
    }

    fn known_object_location(&self, name: &str) -> Result<(), String> {
        if self.ctx.interp.get_def("CMAKE_GENERATOR") == Some("Xcode")
            && let Some(target) = self.find(name)
            && super::xcode::object_arch(self.ctx, target).contains('$')
        {
            return Err(" under Xcode with multiple architectures".to_owned());
        }
        Ok(())
    }

    fn variable(&self, name: &str) -> Option<String> {
        self.ctx.var(self.dir, name)
    }

    fn policy_optional_warning(&self, var: &str) -> bool {
        self.ctx
            .interp
            .policy_optional_warning(self.ctx.var(self.dir, var).as_deref())
    }

    fn policy_status(&self, name: &str, id: &str) -> PolicyStatus {
        let Some(index) = policy::index_of(id) else {
            return PolicyStatus::Warn;
        };
        if crate::policy_table::POLICIES[index].removed {
            return PolicyStatus::New;
        }
        match self.find(name) {
            Some(target) => target.policies.get(index).unwrap_or(PolicyStatus::Warn),
            None => self.local_policy_status(id),
        }
    }

    fn local_policy_status(&self, id: &str) -> PolicyStatus {
        let Some(index) = policy::index_of(id) else {
            return PolicyStatus::Warn;
        };
        if crate::policy_table::POLICIES[index].removed {
            return PolicyStatus::New;
        }
        let frames = &self.ctx.interp.makefiles[self.dir].policies;
        for frame in frames.iter().rev() {
            if let Some(status) = frame.map.get(index) {
                return status;
            }
        }
        PolicyStatus::Warn
    }

    fn linker_language(&self, name: &str, config: &str) -> String {
        match self.find(name) {
            Some(target) => gt::linker_language(self.ctx, target, config),
            None => String::new(),
        }
    }

    fn object_directory(&self, name: &str, config: &str) -> String {
        self.find(name)
            .map(|target| gt::object_directory(self.ctx, target, config))
            .unwrap_or_default()
    }
}
