//! Generation context: read-only view of the configured interpreter state
//! plus memoization, standing in for cmGlobalGenerator/cmLocalGenerator
//! queries. Diagnostics are collected and reported by `gen::generate`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use crate::fasthash::FastHashMap as HashMap;
use std::rc::Rc;

use crate::interp::Interp;
use crate::messages::{Frame, MessageType};
use crate::state::{BacktracedUtility, Target, TargetKind};

/// One diagnostic produced during generation, in the order it was raised.
#[derive(Clone, Debug)]
pub enum Diagnostic {
    /// `cmake::IssueMessage`: rendered with location and call stack.
    Message(MessageType, Vec<Frame>, String),
    /// `cmSystemTools::Error`: a bare `CMake Error: <text>` line.
    Bare(String),
    /// `cmSystemTools::Message`: the text alone on stderr, not an error.
    Plain(String),
}

/// What an expression evaluation collected besides its value.
#[derive(Default)]
pub struct GenexOutcome {
    pub value: String,
    /// `cmGeneratorExpression::GetSourceSensitiveTargets` of the evaluated
    /// expression (target names as `ext.targets` keys).
    pub source_sensitive_targets: BTreeSet<String>,
    /// `cmCompiledGeneratorExpression::GetHadHeadSensitiveCondition`.
    pub head_sensitive: bool,
    /// `cmCompiledGeneratorExpression::GetHadContextSensitiveCondition`.
    pub context_sensitive: bool,
    /// `cmCompiledGeneratorExpression::GetHadLinkLanguageSensitiveCondition`.
    pub link_language_sensitive: bool,
}

/// A lifetime-independent copy of a `cmLinkItem`, stored in the generation
/// caches.  Target references are re-resolved against the current target
/// table whenever a cached computation is read.
#[derive(Clone, Debug)]
pub(super) struct StoredLinkItem {
    pub text: Rc<str>,
    pub target: Option<String>,
    pub feature: Rc<str>,
    pub object: bool,
    pub backtrace: Rc<[Frame]>,
}

/// The memoized result of `ComputeLinkImplementationLibraries`.
#[derive(Clone, Debug, Default)]
pub(super) struct StoredLinkImplementation {
    pub libraries: Vec<StoredLinkItem>,
    /// `LanguagesDone` and `Languages` from the full implementation lookup.
    pub languages: Option<Vec<String>>,
    pub had_head_sensitive: bool,
    pub had_context_sensitive: bool,
    pub had_link_language_sensitive: bool,
    /// `cmOptionalLinkImplementation::CheckLinkLibraries`: set by any lookup
    /// made outside a `CheckLinkLibrariesSuppressionRAII` scope.
    pub check_link_libraries: bool,
}

/// The memoized result of `ComputeLinkInterfaceLibraries`.
#[derive(Clone, Debug, Default)]
pub(super) struct StoredLinkInterface {
    pub libraries: Vec<StoredLinkItem>,
    pub include: Vec<StoredLinkItem>,
    pub exclude: Vec<StoredLinkItem>,
    /// `cmLinkInterface::SharedDeps` of an imported target.
    pub shared_deps: Vec<StoredLinkItem>,
    /// `cmLinkInterface::Languages` and `Multiplicity` completed by
    /// `ComputeLinkInterface`.
    pub languages: Vec<String>,
    pub multiplicity: usize,
    pub had_head_sensitive: bool,
    pub had_context_sensitive: bool,
    pub had_link_language_sensitive: bool,
    /// `cmOptionalLinkInterface::CheckLinkLibraries`.
    pub check_link_libraries: bool,
    /// `cmOptionalLinkInterface::AllDone`: `ComputeLinkInterface` (the
    /// runtime SharedDeps and propagated languages, read from the link
    /// implementation) has run for this entry.
    pub all_done: bool,
}

/// A cache entry whose computation has started.  Like upstream's
/// `LibrariesDone = true` assignment before the computation, recursive
/// reads observe the still-empty entry instead of recomputing it forever.
#[derive(Clone, Debug)]
pub(super) enum LinkCacheSlot<T> {
    Computing,
    Done(T),
}

pub(super) type LinkCacheKey = (Rc<str>, Rc<str>, bool);
type InterfaceHeads = BTreeMap<Rc<str>, LinkCacheSlot<StoredLinkInterface>>;

/// `cmGeneratorTarget`'s link implementation/interface memoization, stored
/// at generation-context level because Rust target objects are not stable
/// owner objects across the mutating pre-generation phases.  Implementation
/// keys are `(target, upper-case config, compile usage)`; interface maps are
/// `(owner, upper-case config, compile usage) -> head -> entry`.
#[derive(Default)]
pub(super) struct LinkCaches {
    pub implementations: HashMap<(Rc<str>, Rc<str>, bool), LinkCacheSlot<StoredLinkImplementation>>,
    pub interfaces: HashMap<LinkCacheKey, InterfaceHeads>,
    /// `LinkImplClosureForLinkMap` and `LinkImplClosureForUsageMap`, keyed
    /// `(target, upper-case config)`.
    pub implementation_closures: HashMap<LinkCacheKey, Vec<String>>,
    /// `LinkClosureMap` survives both source and link interface cache clears.
    pub link_closures: HashMap<(Rc<str>, Rc<str>), Rc<super::target::LinkClosure>>,
    /// `CheckLinkLibrariesSuppressionRAIICount`: while nonzero, lookups do
    /// not enable `CheckLinkLibraries` verification of their entries.
    pub check_suppression: u32,
}

impl LinkCaches {
    /// The link-implementation portion of `cmGeneratorTarget::ClearSourcesCache`.
    pub(super) fn clear_sources(&mut self, target: &str) {
        self.implementations
            .retain(|(owner, _, _), _| owner.as_ref() != target);
        self.implementation_closures
            .retain(|(owner, _, _), _| owner.as_ref() != target);
    }
}

impl Diagnostic {
    pub fn text(&self) -> &str {
        match self {
            Diagnostic::Message(_, _, text) | Diagnostic::Bare(text) | Diagnostic::Plain(text) => {
                text
            }
        }
    }

    /// Whether the diagnostic sets the error flag at this generation run
    /// (dev warnings become errors under --Werror=dev).
    pub fn is_error(&self, dev_warnings_as_errors: bool) -> bool {
        match self {
            Diagnostic::Bare(_) => true,
            Diagnostic::Plain(_) => false,
            Diagnostic::Message(kind, _, _) => {
                crate::messages::is_error(*kind)
                    || (dev_warnings_as_errors
                        && matches!(*kind, MessageType::AuthorWarning | MessageType::AuthorError))
            }
        }
    }
}

/// `cmGeneratorTarget::SourcesAreContextDependent` plus the uppercase-config
/// map whose first entry is reused once sources are found not to depend on
/// the configuration.
#[derive(Clone, Default)]
pub struct SourceContextCache {
    /// None is upstream's Tribool::Indeterminate.
    pub context_dependent: Option<bool>,
    pub configs: BTreeMap<String, Rc<Vec<super::target::SourceInfo>>>,
}

type CompileVarsCache =
    Rc<RefCell<HashMap<(usize, String, String), Rc<super::flags::CompileVars>>>>;

#[derive(Clone)]
pub struct GenCtx<'a> {
    pub interp: &'a Interp,
    /// The build configuration being evaluated (CMAKE_BUILD_TYPE for
    /// single-config Ninja; the iterated configuration for multi-config).
    pub config: String,
    /// `cmGlobalGenerator::IsMultiConfig` (Ninja Multi-Config).
    pub multi_config: bool,
    /// `CMAKE_CONFIGURATION_TYPES` (all generator configurations).
    pub configs: Vec<String>,
    /// `cmGlobalNinjaMultiGenerator::DefaultFileConfig`: the configuration
    /// of the impl file included by `build.ninja`.
    pub default_file_config: String,
    /// `CMAKE_CROSS_CONFIGS`.
    pub cross_configs: BTreeSet<String>,
    /// `CMAKE_DEFAULT_CONFIGS`.
    pub default_configs: BTreeSet<String>,
    pub errors: Rc<RefCell<Vec<Diagnostic>>>,
    /// Link-information diagnostics already issued, per configuration:
    /// cmComputeLinkInformation runs once per target and configuration.
    pub link_diagnostics: Rc<RefCell<std::collections::HashSet<String>>>,
    /// Free-form memo for expensive per-target computations.
    pub memo: Rc<RefCell<HashMap<String, String>>>,
    /// Backtrace table referenced by generator-expression provenance ids.
    pub backtraces: Rc<RefCell<BacktraceTable>>,
    /// `cmMakefile::AddTargetObject`: object files named by
    /// `$<TARGET_OBJECTS:...>`, as (referencing directory, path) -> library.
    pub target_objects: Rc<RefCell<HashMap<(usize, String), String>>>,
    /// `cmGeneratorTarget::KindedSourcesMap`: computed sources per target
    /// and configuration.
    pub sources: Rc<RefCell<HashMap<String, Rc<Vec<super::target::SourceInfo>>>>>,
    /// `cmGeneratorTarget::SourcesAreContextDependent` and the config map
    /// used when that flag is false.
    pub source_contexts: Rc<RefCell<HashMap<String, SourceContextCache>>>,
    /// Sources created by generator target evaluation, as observed by
    /// `cmMakefile::GetSourceFiles`. They survive source cache clears.
    pub(super) makefile_sources: MakefileSources,
    /// Usage requirements per (target, property, config, language), as
    /// cmGeneratorTarget caches its evaluated property entries.
    pub usage: Rc<RefCell<HashMap<String, Rc<Vec<crate::genex::UsageItem>>>>>,
    /// Fully source-invariant compile variables. This cache is deliberately
    /// not exported through [`Caches`]: unlike the usage-entry cache it is a
    /// rendered-product cache and must not survive interpreter mutation.
    pub compile_vars: CompileVarsCache,
    /// Resolved generator-expression link dependency lists. Like
    /// `compile_vars`, this is a rendered-product cache local to one
    /// generation epoch and is not exported through [`Caches`].
    pub link_dependencies: Rc<RefCell<HashMap<String, Rc<Vec<crate::genex::LinkDependency>>>>>,
    /// `CustomTransitiveBuildPropertiesMap` / `CustomTransitiveInterfacePropertiesMap`
    /// closures keyed `target\0config\0interface`, with the same epoch as
    /// `link_dependencies`; `ClearSourcesCache` drops a target's entries.
    pub transitive_closures: Rc<RefCell<HashMap<String, Rc<crate::genex::TransitiveClosures>>>>,
    /// Directory-qualified target keys by process-unique target id. Target
    /// objects are immutable for the duration of generation; like
    /// `compile_vars`, this rendered-product cache is not exported through
    /// [`Caches`].
    target_keys: Rc<RefCell<HashMap<usize, Rc<str>>>>,
    /// `cmGeneratorTarget::{LinkImplMap,LinkImplUsageRequirementsOnlyMap,
    /// LinkInterfaceMap,LinkInterfaceUsageRequirementsOnlyMap}`.
    pub(super) link_caches: Rc<RefCell<LinkCaches>>,
    /// `cmGlobalGenerator::TargetDependencies`, computed on first use.
    /// Keyed by depender target pointer; dependees are stored by key.
    /// Pointer-free so `GenCtx` stays covariant over `'a`.
    pub dep_graph: Rc<RefCell<Option<Rc<DepGraph>>>>,
    /// `cmGeneratorTarget::GetLinkInformation` by target key and
    /// configuration.
    pub(super) link_information: Rc<RefCell<LinkInformationCache>>,
    /// `cmGlobalGenerator::DirectoryContentMap`, once computed.
    pub(super) directory_contents: Rc<RefCell<Option<Rc<RefCell<super::link::DirectoryContents>>>>>,
    /// [`GenCtx::directory_targets`] for every directory.
    directory_targets: Rc<std::cell::OnceCell<Vec<[Vec<usize>; 2]>>>,
    /// `cmOutputConverter` relative-path tops per directory.
    pub(super) relative_tops: Rc<RefCell<HashMap<usize, Rc<super::custom::RelativeTops>>>>,
    /// `cmGlobalGenerator::CMP0068WarnTargets`: targets that tripped the
    /// OLD-behavior CMP0068 checks during generation.
    pub cmp0068_warn_targets: Rc<RefCell<BTreeSet<String>>>,
    /// `(directory, file)` for `cmMakefile::ListFiles` entries appended at
    /// generation time (`AddCMakeDependFile` from generated configuration).
    pub cmake_depend_files: Rc<RefCell<Vec<(usize, String)>>>,
    /// `cmMakefile::OutputFiles` appended at generation time
    /// (`AddCMakeOutputFile`); recorded for parity though only the Makefile
    /// generators consult them.
    pub cmake_output_files: Rc<RefCell<Vec<(usize, String)>>>,
}

/// Backtraces referenced by id from generation-time items.  Equal stacks
/// (including each frame's `cmListFileBacktrace` identity, see
/// [`Frame`]) share one entry, as copies of one upstream backtrace share
/// their stack nodes.
#[derive(Default)]
pub struct BacktraceTable {
    list: Vec<BacktraceKey>,
    index: HashMap<BacktraceKey, usize>,
}

impl BacktraceTable {
    fn intern(&mut self, backtrace: Vec<Frame>) -> usize {
        let key = BacktraceKey(Rc::new(backtrace));
        if let Some(&id) = self.index.get(&key) {
            return id;
        }
        let id = self.list.len();
        self.list.push(key.clone());
        self.index.insert(key, id);
        id
    }

    fn get(&self, id: usize) -> Option<Vec<Frame>> {
        self.list.get(id).map(|key| key.0.as_ref().clone())
    }
}

/// A backtrace compared by frame identity as well as lexical content.
#[derive(Clone)]
struct BacktraceKey(Rc<Vec<Frame>>);

impl PartialEq for BacktraceKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self
                .0
                .iter()
                .zip(other.0.iter())
                .all(|(a, b)| a.id == b.id && a == b)
    }
}

impl Eq for BacktraceKey {}

impl std::hash::Hash for BacktraceKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // Equal keys have equal frame identities and lines; the file and
        // command names are compared by `eq` only.
        self.0.len().hash(state);
        for frame in self.0.iter() {
            frame.id.hash(state);
            frame.line.hash(state);
        }
    }
}

/// One directory's targets in creation order (see
/// [`GenCtx::directory_targets`]).
#[derive(Default)]
pub struct DirectoryTargets<'a> {
    pub configured: Vec<&'a Target>,
    pub generated: Vec<&'a Target>,
}

impl<'a> DirectoryTargets<'a> {
    /// All of the directory's targets, configured ones first.
    pub fn iter(&self) -> impl Iterator<Item = &'a Target> + '_ {
        self.configured.iter().chain(&self.generated).copied()
    }
}

/// The memoized computations of a [`GenCtx`].
#[derive(Default)]
pub struct Caches {
    memo: Rc<RefCell<HashMap<String, String>>>,
    backtraces: Rc<RefCell<BacktraceTable>>,
    target_objects: Rc<RefCell<HashMap<(usize, String), String>>>,
    sources: Rc<RefCell<HashMap<String, Rc<Vec<super::target::SourceInfo>>>>>,
    source_contexts: Rc<RefCell<HashMap<String, SourceContextCache>>>,
    makefile_sources: MakefileSources,
    usage: Rc<RefCell<HashMap<String, Rc<Vec<crate::genex::UsageItem>>>>>,
    link_caches: Rc<RefCell<LinkCaches>>,
    /// The state only complete once generation finished; see
    /// [`GenCtx::into_final_caches`].
    finished: Option<FinishedGeneration>,
}

type MakefileSources = Rc<RefCell<HashMap<usize, HashMap<String, bool>>>>;

/// Memoized state that upstream keeps on the generator targets and the
/// global generator after `Generate` (target dependencies, per-config link
/// information, custom transitive closures), which later readers such as
/// the File API reuse instead of recomputing.
struct FinishedGeneration {
    link_diagnostics: Rc<RefCell<std::collections::HashSet<String>>>,
    link_dependencies: Rc<RefCell<HashMap<String, Rc<Vec<crate::genex::LinkDependency>>>>>,
    transitive_closures: Rc<RefCell<HashMap<String, Rc<crate::genex::TransitiveClosures>>>>,
    dep_graph: Rc<RefCell<Option<Rc<DepGraph>>>>,
    link_information: Rc<RefCell<LinkInformationCache>>,
}

impl Caches {
    /// The shared memoized maps, without the finished-generation state.
    fn clone_shared(&self) -> Caches {
        Caches {
            memo: self.memo.clone(),
            backtraces: self.backtraces.clone(),
            target_objects: self.target_objects.clone(),
            sources: self.sources.clone(),
            source_contexts: self.source_contexts.clone(),
            makefile_sources: self.makefile_sources.clone(),
            usage: self.usage.clone(),
            link_caches: self.link_caches.clone(),
            finished: None,
        }
    }

    /// Clear the source-derived and link-interface cache epochs for every
    /// target in `targets`.  This is the batch form of calling
    /// [`Caches::clear_sources_cache`] and
    /// [`Caches::clear_link_interface_cache`] for each target: the resulting
    /// cache contents are identical, but every map is scanned once rather
    /// than once per target.
    pub fn clear_target_caches(&mut self, interp: &crate::interp::Interp, targets: &[String]) {
        let target_set: std::collections::HashSet<&str> =
            targets.iter().map(String::as_str).collect();
        let mut source_prefixes = Vec::with_capacity(targets.len());
        for target in targets {
            if let Some(object) = interp.ext.targets.get(target) {
                let prefix = format!("target:{{}}:{}:{}:", object.makefile, object.name);
                source_prefixes.push(prefix.replace("{}", "sources"));
            }
        }
        self.sources
            .borrow_mut()
            .retain(|key, _| !source_prefixes.iter().any(|prefix| key.starts_with(prefix)));
        self.usage.borrow_mut().retain(|key, _| {
            key.split_once('\0')
                .is_none_or(|(target, _)| !target_set.contains(target))
        });
        self.source_contexts
            .borrow_mut()
            .retain(|target, _| !target_set.contains(target.as_str()));
        let mut link_caches = self.link_caches.borrow_mut();
        link_caches
            .implementations
            .retain(|(owner, _, _), _| !target_set.contains(owner.as_ref()));
        link_caches
            .implementation_closures
            .retain(|(owner, _, _), _| !target_set.contains(owner.as_ref()));
        link_caches
            .interfaces
            .retain(|(owner, _, _), _| !target_set.contains(owner.as_ref()));
    }
}

pub(super) type LinkInformationCache =
    HashMap<(String, String), Option<Rc<super::link::LinkInformation>>>;

/// Depender target pointer -> its direct dependees.
pub type DepGraph = HashMap<usize, Rc<Vec<super::link::TargetDepend>>>;

/// Run a computation with the persistent generation caches, then return the
/// caches to the caller so a later mutating pre-generation phase can resume
/// them.  This models the cache lifetime of upstream's persistent
/// `cmGeneratorTarget` objects while respecting Rust's mutable aliasing rules.
pub fn with_shared_caches<'i, R>(
    interp: &'i Interp,
    caches: &mut Caches,
    f: impl FnOnce(&GenCtx<'i>) -> R,
) -> R {
    let ctx = GenCtx::with_caches(interp, std::mem::take(caches));
    let result = f(&ctx);
    *caches = ctx.into_caches();
    result
}

impl<'a> GenCtx<'a> {
    pub fn new(interp: &'a Interp) -> GenCtx<'a> {
        let multi_config = interp.ext.multi_config;
        let config = if multi_config {
            interp.ext.gen_default_file_config.clone()
        } else {
            interp
                .get_def("CMAKE_BUILD_TYPE")
                .unwrap_or_default()
                .to_owned()
        };
        let configs = if multi_config {
            interp.ext.gen_configs.clone()
        } else {
            vec![config.clone()]
        };
        GenCtx {
            interp,
            config,
            multi_config,
            configs,
            default_file_config: interp.ext.gen_default_file_config.clone(),
            cross_configs: interp.ext.gen_cross_configs.clone(),
            default_configs: interp.ext.gen_default_configs.clone(),
            errors: Rc::new(RefCell::new(Vec::new())),
            link_diagnostics: Rc::new(RefCell::new(std::collections::HashSet::default())),
            memo: Rc::new(RefCell::new(HashMap::default())),
            backtraces: Rc::new(RefCell::new(BacktraceTable::default())),
            target_objects: Rc::new(RefCell::new(HashMap::default())),
            sources: Rc::new(RefCell::new(HashMap::default())),
            source_contexts: Rc::new(RefCell::new(HashMap::default())),
            makefile_sources: Rc::default(),
            usage: Rc::new(RefCell::new(HashMap::default())),
            compile_vars: Rc::new(RefCell::new(HashMap::default())),
            link_dependencies: Rc::new(RefCell::new(HashMap::default())),
            transitive_closures: Rc::default(),
            target_keys: Rc::new(RefCell::new(HashMap::default())),
            link_caches: Rc::default(),
            dep_graph: Rc::default(),
            link_information: Rc::default(),
            directory_contents: Rc::default(),
            directory_targets: Rc::default(),
            relative_tops: Rc::default(),
            cmp0068_warn_targets: Rc::new(RefCell::new(BTreeSet::new())),
            cmake_depend_files: Rc::new(RefCell::new(Vec::new())),
            cmake_output_files: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// The memoized computations, to continue with after the interpreter
    /// state changed.
    pub fn into_caches(self) -> Caches {
        Caches {
            memo: self.memo,
            backtraces: self.backtraces,
            target_objects: self.target_objects,
            sources: self.sources,
            source_contexts: self.source_contexts,
            makefile_sources: self.makefile_sources,
            usage: self.usage,
            link_caches: self.link_caches,
            finished: None,
        }
    }

    /// [`GenCtx::into_caches`] once generation finished: also the target
    /// dependencies, link information and transitive closures, which no
    /// longer change.
    pub fn into_final_caches(self) -> Caches {
        let finished = FinishedGeneration {
            link_diagnostics: self.link_diagnostics.clone(),
            link_dependencies: self.link_dependencies.clone(),
            transitive_closures: self.transitive_closures.clone(),
            dep_graph: self.dep_graph.clone(),
            link_information: self.link_information.clone(),
        };
        Caches {
            finished: Some(finished),
            ..self.into_caches()
        }
    }

    pub fn with_caches(interp: &'a Interp, caches: Caches) -> GenCtx<'a> {
        let mut ctx = Self::with_shared(interp, caches.clone_shared());
        if let Some(finished) = caches.finished {
            ctx.link_diagnostics = finished.link_diagnostics;
            ctx.link_dependencies = finished.link_dependencies;
            ctx.transitive_closures = finished.transitive_closures;
            ctx.dep_graph = finished.dep_graph;
            ctx.link_information = finished.link_information;
        }
        ctx
    }

    fn with_shared(interp: &'a Interp, caches: Caches) -> GenCtx<'a> {
        GenCtx {
            memo: caches.memo,
            backtraces: caches.backtraces,
            target_objects: caches.target_objects,
            sources: caches.sources,
            source_contexts: caches.source_contexts,
            makefile_sources: caches.makefile_sources,
            usage: caches.usage,
            link_caches: caches.link_caches,
            ..GenCtx::new(interp)
        }
    }

    /// A view of this context that evaluates generator expressions for
    /// `config` (the multi-config generator's per-configuration passes).
    /// All shared state stays shared.
    pub fn for_config(&self, config: &str) -> GenCtx<'a> {
        let mut ctx = self.clone();
        ctx.config = config.to_owned();
        ctx
    }

    /// `cmLocalCommonGenerator::ConfigNames`: multi-config generators use
    /// the top directory's configurations, single-config generators read
    /// each directory's own `CMAKE_BUILD_TYPE` (`GetDefaultConfiguration`).
    pub fn directory_config(&self, makefile: usize) -> String {
        if self.multi_config {
            return self.config.clone();
        }
        self.var(makefile, "CMAKE_BUILD_TYPE").unwrap_or_default()
    }

    /// [`GenCtx::for_directory`] views of the directories whose build
    /// configuration differs from the top directory's.
    pub fn directory_views(&self) -> Vec<(usize, GenCtx<'a>)> {
        (0..self.interp.makefiles.len())
            .filter_map(|dir| match self.for_directory(dir) {
                std::borrow::Cow::Owned(view) => Some((dir, view)),
                std::borrow::Cow::Borrowed(_) => None,
            })
            .collect()
    }

    /// The context a directory's local generator works in: this one,
    /// unless a single-config directory's `CMAKE_BUILD_TYPE` differs from
    /// the top directory's.  The view shares every cache.
    pub fn for_directory(&self, makefile: usize) -> std::borrow::Cow<'_, GenCtx<'a>> {
        let config = self.directory_config(makefile);
        if config == self.config {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut ctx = self.clone();
        ctx.configs = vec![config.clone()];
        ctx.config = config;
        std::borrow::Cow::Owned(ctx)
    }

    /// `cmGlobalNinjaGenerator::BuildAlias`: `name:config` for a nonempty
    /// config, otherwise `name`.
    pub fn build_alias(&self, alias: &str, config: &str) -> String {
        if !self.multi_config || config.is_empty() {
            alias.to_owned()
        } else {
            format!("{alias}:{config}")
        }
    }

    /// `cmGlobalNinjaGenerator::ConfigDirectory`: `/<config>` for a
    /// nonempty config, otherwise empty.
    pub fn config_directory(&self, config: &str) -> String {
        if !self.multi_config || config.is_empty() {
            String::new()
        } else {
            format!("/{config}")
        }
    }

    /// `cmGlobalNinjaGenerator::OrderDependsTargetForTarget`: the
    /// config-suffixed order-only phony name under Ninja Multi-Config.
    pub fn order_depends_name(&self, name: &str, config: &str) -> String {
        if self.multi_config && !config.is_empty() {
            format!(
                "cmake_object_order_depends_target_{name}_{}",
                config.to_ascii_uppercase()
            )
        } else {
            format!("cmake_object_order_depends_target_{name}")
        }
    }

    /// `cmTarget::IsPerConfig`: every target created by the project is
    /// per-config (`cmMakefile::AddNewTarget` passes `PerConfig::Yes`);
    /// only the generator's own global targets may not be, and those are
    /// modelled by `ninja::GlobalTarget::per_config`.
    pub fn is_per_config(&self, target: &Target) -> bool {
        target.kind != TargetKind::GlobalTarget
    }

    /// An AUTHOR_WARNING issued during generation (cmake::IssueMessage).
    pub fn warning(&self, backtrace: Vec<Frame>, message: impl Into<String>) {
        let message = message.into();
        if self.interp.dev_warnings_as_errors {
            self.error(backtrace, message);
            return;
        }
        if self.interp.suppress_dev_warnings {
            return;
        }
        let rendered = crate::messages::render(
            crate::messages::MessageType::AuthorWarning,
            &message,
            &backtrace,
            Some(&self.interp.home_source),
        );
        crate::messages::print_diagnostic(crate::messages::MessageType::AuthorWarning, &rendered);
    }

    /// Reports a generator-expression error at `backtrace`, followed by
    /// the "Loop step N" messages of a dependency loop
    /// (cmGeneratorExpressionDAGChecker::ReportError), each at its
    /// checker's backtrace.
    pub fn genex_error(&self, backtrace: Vec<Frame>, error: &crate::genex::GenexError) {
        self.error(backtrace, error.to_string());
        for (text, step_backtrace) in &error.loop_steps {
            self.error(self.backtrace(*step_backtrace), text.clone());
        }
    }

    pub fn error(&self, backtrace: Vec<Frame>, message: impl Into<String>) {
        self.errors.borrow_mut().push(Diagnostic::Message(
            MessageType::FatalError,
            backtrace,
            message.into(),
        ));
    }

    /// A WARNING or AUTHOR_WARNING issued during generation
    /// (`cmake::IssueMessage`), e.g. a generator-expression eval warning.
    pub fn message(&self, kind: MessageType, backtrace: Vec<Frame>, message: impl Into<String>) {
        self.errors
            .borrow_mut()
            .push(Diagnostic::Message(kind, backtrace, message.into()));
    }

    /// `cmSystemTools::Message` during generation, kept in order with the
    /// other diagnostics.
    pub fn system_message(&self, message: impl Into<String>) {
        self.errors
            .borrow_mut()
            .push(Diagnostic::Plain(message.into()));
    }

    /// `cmSystemTools::Error`: a bare `CMake Error:` diagnostic.
    pub fn system_error(&self, message: impl Into<String>) {
        self.errors
            .borrow_mut()
            .push(Diagnostic::Bare(message.into()));
    }

    /// The cmNinjaNormalTargetGenerator::Generate linker-language check,
    /// which reports once per target (it is also made ahead of the build
    /// export files, which cmGlobalGenerator::Generate writes after every
    /// local generator ran).
    pub fn report_unknown_linker_language(&self, target: &Target) -> bool {
        if super::target::linker_language(self, target, &self.config).is_empty() {
            let message = format!(
                "CMake can not determine linker language for target: {}",
                target.name
            );
            let known = self
                .errors
                .borrow()
                .iter()
                .any(|existing| matches!(existing, Diagnostic::Bare(text) if *text == message));
            if !known {
                self.system_error(message);
            }
            return true;
        }
        false
    }

    /// `cmLocalGenerator::IssueMessage`'s backtrace: the directory scope of
    /// `dir`'s list file, rendered as `in <dir>/CMakeLists.txt`.
    pub fn dir_backtrace(&self, dir: usize) -> Vec<Frame> {
        super::target::directory_backtrace(self, dir)
    }

    /// `cmExperimental::HasSupportEnabled(*mf, feature)` during generation,
    /// issuing the once-per-value author warning in directory `makefile`.
    pub fn experimental_enabled(&self, makefile: usize, feature: &str) -> bool {
        let Some(option) = crate::commands::language::experimental_variable(feature) else {
            return false;
        };
        let value = self.var(makefile, option);
        let Some((enabled, warning)) =
            crate::commands::language::experimental_check(&self.interp.ext, feature, value)
        else {
            return false;
        };
        if let Some(warning) = warning {
            self.message(
                MessageType::AuthorWarning,
                self.dir_backtrace(makefile),
                warning,
            );
        }
        enabled
    }

    /// True when any collected diagnostic sets the error flag.
    pub fn has_error(&self) -> bool {
        let dev = self.interp.dev_warnings_as_errors;
        self.errors.borrow().iter().any(|d| d.is_error(dev))
    }

    /// Variable lookup in the context of directory `makefile`'s final
    /// state. NOTE: variables are currently global to the interpreter's
    /// root scope after configure; per-directory final scopes are recorded
    /// by the configure step in `dir_vars` when available.
    pub fn var(&self, makefile: usize, name: &str) -> Option<String> {
        self.interp.mark_cli_used(name);
        if let Some(vars) = self.interp.dir_final_vars.get(makefile)
            && let Some(Some(value)) = vars.get(name)
        {
            return Some(value.to_owned());
        }
        self.interp.cache.value(name).map(str::to_owned)
    }

    pub fn var_safe(&self, makefile: usize, name: &str) -> String {
        self.var(makefile, name).unwrap_or_default()
    }

    pub fn targets_in_order(&self) -> Vec<&'a Target> {
        self.interp
            .ext
            .target_order
            .iter()
            .filter_map(|name| self.interp.ext.targets.get(name))
            .collect()
    }

    /// Directory `dir`'s targets of `targets_in_order`, split where the
    /// directory's global targets belong (`cmLocalGenerator`'s
    /// `GeneratorTargets`): those created during configure, then those the
    /// generator added.
    pub fn directory_targets(&self, dir: usize) -> DirectoryTargets<'a> {
        let ext = &self.interp.ext;
        let order = &ext.target_order;
        // Positions in `target_order`, grouped by directory once per context.
        let all = self.directory_targets.get_or_init(|| {
            let split = ext
                .generated_targets_start
                .unwrap_or(order.len())
                .min(order.len());
            let mut all = vec![[Vec::new(), Vec::new()]; self.interp.makefiles.len()];
            for (index, name) in order.iter().enumerate() {
                if let Some(entry) = ext
                    .targets
                    .get(name)
                    .and_then(|target| all.get_mut(target.makefile))
                {
                    entry[usize::from(index >= split)].push(index);
                }
            }
            all
        });
        let resolve = |positions: &[usize]| -> Vec<&'a Target> {
            positions
                .iter()
                .filter_map(|&index| ext.targets.get(&order[index]))
                .collect()
        };
        match all.get(dir) {
            Some([configured, generated]) => DirectoryTargets {
                configured: resolve(configured),
                generated: resolve(generated),
            },
            None => DirectoryTargets::default(),
        }
    }

    pub fn target(&self, name: &str) -> Option<&'a Target> {
        let real = self
            .interp
            .ext
            .aliases
            .get(name)
            .map(String::as_str)
            .unwrap_or(name);
        self.interp
            .ext
            .targets
            .get(real)
            .or_else(|| self.target_at(0, name))
    }

    /// Target lookup as seen from directory `dir` (imported targets are
    /// directory-scoped; `cmLocalGenerator::FindGeneratorTargetToUse`).
    pub fn target_at(&self, dir: usize, name: &str) -> Option<&'a Target> {
        let mut current = Some(dir);
        while let Some(index) = current {
            if let Some(key) = crate::state::find_target_key_at(self.interp, index, name) {
                return self.interp.ext.targets.get(&key);
            }
            current = self.interp.makefiles.get(index).and_then(|mf| mf.parent);
        }
        None
    }

    pub fn intern_backtrace(&self, backtrace: Vec<Frame>) -> usize {
        self.backtraces.borrow_mut().intern(backtrace)
    }

    pub fn backtrace(&self, id: Option<usize>) -> Vec<Frame> {
        id.and_then(|id| self.backtraces.borrow().get(id))
            .unwrap_or_default()
    }

    /// Evaluates generator expressions in `text` for `target` (head and
    /// current), the build configuration and `language`
    /// (`cmGeneratorExpressionInterpreter`). Diagnostics are recorded.
    pub fn genex(&self, text: &str, target: Option<&Target>, language: Option<&str>) -> String {
        let dir = target.map_or(0, |target| target.makefile);
        let key = target.map(|target| self.target_key(target));
        self.genex_full(text, dir, key.as_deref(), language, true, &[])
    }

    /// The `ext.targets` key of `target` as a shared immutable key.
    pub fn target_key_rc(&self, target: &Target) -> Rc<str> {
        if let Some(key) = self.target_keys.borrow().get(&target.id) {
            return key.clone();
        }
        let key = if self
            .interp
            .ext
            .targets
            .get(&target.name)
            .is_some_and(|found| std::ptr::eq(found, target))
        {
            crate::util::intern_string(&target.name)
        } else {
            self.interp
                .ext
                .targets
                .iter()
                .find(|(_, found)| std::ptr::eq(*found, target))
                .map(|(key, _)| crate::util::intern_string(key))
                .unwrap_or_else(|| crate::util::intern_string(&target.name))
        };
        self.target_keys.borrow_mut().insert(target.id, key.clone());
        key
    }

    /// The `ext.targets` key of `target`.
    pub fn target_key(&self, target: &Target) -> String {
        self.target_key_rc(target).to_string()
    }

    /// Canonical upper-case configuration key used by high-frequency link caches.
    pub(super) fn link_config_key(config: &str) -> Rc<str> {
        crate::util::intern_upper_ascii(config)
    }

    /// `cmCompiledGeneratorExpression::Evaluate`: evaluates `text` in `dir`
    /// for `target`, `config` and `language`. `backtrace` is the list-file
    /// backtrace of the command the expression came from — the equivalent
    /// of the backtrace a compiled generator expression carries — and is
    /// used by `context->Backtrace` for every diagnostic it raises.
    pub fn genex_eval(
        &self,
        text: &str,
        dir: usize,
        target: Option<&str>,
        language: Option<&str>,
        for_buildsystem: bool,
        backtrace: &[Frame],
    ) -> GenexOutcome {
        if !text.contains("$<") {
            return GenexOutcome {
                value: text.to_owned(),
                ..GenexOutcome::default()
            };
        }
        let compiled = crate::genex::parse(text);
        let mut ectx = crate::genex::EvalContext {
            config: &self.config,
            head_target: target,
            current_target: target,
            language,
            evaluate_for_buildsystem: for_buildsystem,
            backtrace: (!backtrace.is_empty()).then(|| self.intern_backtrace(backtrace.to_vec())),
            ..crate::genex::EvalContext::default()
        };
        let mut host = super::genex_host::CtxHost::new(self, dir);
        let result = crate::genex::evaluate(&compiled, &mut ectx, &mut host);
        let outcome = GenexOutcome {
            value: match result {
                Ok(value) => value,
                Err(error) => {
                    if !error.quiet {
                        let frames = self.backtrace(error.backtrace);
                        self.genex_error(
                            if error.backtrace.is_none() {
                                backtrace.to_vec()
                            } else {
                                frames
                            },
                            &error,
                        );
                    }
                    String::new()
                }
            },
            source_sensitive_targets: ectx.source_sensitive_targets.clone(),
            head_sensitive: ectx.head_sensitive,
            context_sensitive: ectx.context_sensitive,
            link_language_sensitive: ectx.link_language_sensitive,
        };
        self.report_warnings(&ectx);
        outcome
    }

    /// `IssueMessage` for diagnostics raised during an evaluation — like
    /// `cmGeneratorExpressionContext`'s WARNING/AUTHOR_WARNING paths — with
    /// `context->Backtrace` as captured when each was raised.
    fn report_warnings(&self, ectx: &crate::genex::EvalContext) {
        for warning in &ectx.warnings {
            let kind = if warning.dev {
                MessageType::AuthorWarning
            } else {
                MessageType::Warning
            };
            self.message(
                kind,
                self.backtrace(warning.backtrace),
                warning.text.clone(),
            );
        }
    }

    pub fn genex_full(
        &self,
        text: &str,
        dir: usize,
        target: Option<&str>,
        language: Option<&str>,
        for_buildsystem: bool,
        backtrace: &[Frame],
    ) -> String {
        self.genex_eval(text, dir, target, language, for_buildsystem, backtrace)
            .value
    }

    /// Evaluates `text` from `owner`'s `property` for consumer `head` under
    /// a cmGeneratorExpressionDAGChecker rooted at (owner, property), as
    /// cmGeneratorTarget does for link implementation/interface items and
    /// other per-target properties.
    pub fn genex_with_dag(
        &self,
        text: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        language: Option<&str>,
    ) -> String {
        self.genex_with_dag_usage((text, &[]), owner, head, property, language, false)
    }

    /// `genex_with_dag` for `UseTo::Compile` link evaluation: the DAG
    /// checker evaluates transitive properties only, so `$<LINK_ONLY:...>`
    /// is dropped from link interfaces (cmGeneratorTarget::ExpandLinkItems).
    pub fn genex_with_dag_usage(
        &self,
        (text, backtrace): (&str, &[Frame]),
        owner: &Target,
        head: &Target,
        property: &str,
        language: Option<&str>,
        compile_usage: bool,
    ) -> String {
        self.genex_with_dag_at(
            text,
            owner,
            head,
            property,
            (language, compile_usage),
            backtrace,
        )
    }

    pub fn genex_with_dag_at(
        &self,
        text: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        (language, compile_usage): (Option<&str>, bool),
        backtrace: &[Frame],
    ) -> String {
        self.genex_with_dag_bt(
            text,
            owner,
            head,
            property,
            property,
            (language, compile_usage),
            backtrace,
        )
    }

    /// `genex_with_dag_at` with an explicit DAG `root_property` on `head`:
    /// `EvaluateInterfaceProperty`/`AddInterfaceEntries` parent the owner's
    /// property checker under the consuming property's checker, so the DAG
    /// Top stays `(head, consuming_property)` and checks like
    /// `EvaluatingLinkExpression`/`EvaluatingLinkLibraries` see it.
    #[allow(clippy::too_many_arguments)] // mirrors the upstream signature
    pub fn genex_with_dag_bt(
        &self,
        text: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        root_property: &str,
        (language, compile_usage): (Option<&str>, bool),
        backtrace: &[Frame],
    ) -> String {
        self.genex_with_dag_bt_outcome(
            text,
            owner,
            head,
            property,
            root_property,
            (language, compile_usage),
            backtrace,
        )
        .value
    }

    /// `genex_with_dag_bt`, also reporting the compiled expression's
    /// sensitivity flags (`cmCompiledGeneratorExpression::Evaluate`).
    #[allow(clippy::too_many_arguments)] // mirrors the upstream signature
    pub fn genex_with_dag_bt_outcome(
        &self,
        text: &str,
        owner: &Target,
        head: &Target,
        property: &str,
        root_property: &str,
        (language, compile_usage): (Option<&str>, bool),
        backtrace: &[Frame],
    ) -> GenexOutcome {
        // Even a plain or empty string is evaluated by upstream's
        // interpreter, whose DAG-checker constructor can perform transitive
        // link-closure lookups.  Do not short-circuit before that point.
        let owner_key = self.target_key(owner);
        let head_key = self.target_key(head);
        let link = matches!(
            root_property,
            "LINK_LIBRARIES"
                | "INTERFACE_LINK_LIBRARIES"
                | "INTERFACE_LINK_LIBRARIES_DIRECT"
                | "INTERFACE_LINK_LIBRARIES_DIRECT_EXCLUDE"
        ) || root_property.starts_with("IMPORTED_LINK_INTERFACE_LIBRARIES");
        // Link-library expressions are evaluated with the head's
        // cmGeneratorTarget::LinkerLanguage member: the hard-coded language
        // from the constructor (HAS_CXX or LINKER_LANGUAGE), then the last
        // first-pass language selected by ComputeLinkClosure.
        let linker_language = link.then(|| super::target::linker_language_member(self, head));
        let language = linker_language.as_deref().or(language);
        let host_policy = super::genex_host::CtxHost::new(self, owner.makefile);
        let transitive = link
            && !root_property.starts_with("INTERFACE_LINK_LIBRARIES_DIRECT")
            && crate::genex::GenexHost::local_policy_status(&host_policy, "CMP0189")
                == crate::policy::PolicyStatus::New;
        let interface = root_property != "LINK_LIBRARIES";
        let root = crate::genex::DagChecker {
            computing_link_libraries: link,
            transitive,
            transitive_properties_only: compile_usage,
            transitive_properties_only_cmp0131: compile_usage
                && (interface
                    || crate::generator::target::target_policy(
                        self,
                        owner,
                        crate::policy::index_of("CMP0131").unwrap_or_default(),
                    ) == crate::policy::PolicyStatus::New),
            // Upstream's root cmGeneratorExpressionDAGChecker owns a real,
            // usually empty cmListFileBacktrace.  DAG self-reference errors
            // are anchored to that object rather than falling back to the
            // compiled expression's backtrace, so preserve the empty object
            // distinctly from "no checker backtrace".
            backtrace: Some(self.intern_backtrace(Vec::new())),
            ..crate::genex::DagChecker::new(&head_key, root_property)
        };
        // EvaluateInterfaceProperty: the evaluated entry's checker sits under
        // the consuming checker, so DAG-Top checks see `root_property` on
        // `head`. When owner and property coincide with the root a single
        // checker suffices.
        let frame = crate::genex::DagChecker {
            parent: Some(&root),
            ..crate::genex::DagChecker::new(&owner_key, property)
        };
        let dag = if owner_key == head_key && property == root_property {
            &root
        } else {
            &frame
        };
        let compiled = crate::genex::parse(text);
        let mut ectx = crate::genex::EvalContext {
            config: &self.config,
            head_target: Some(&head_key),
            current_target: Some(&owner_key),
            language,
            evaluate_for_buildsystem: true,
            dag: Some(dag),
            backtrace: (!backtrace.is_empty()).then(|| self.intern_backtrace(backtrace.to_vec())),
            ..crate::genex::EvalContext::default()
        };
        let mut host = super::genex_host::CtxHost::new(self, owner.makefile);
        let result = crate::genex::evaluate(&compiled, &mut ectx, &mut host);
        if property == "LINK_LIBRARIES" && std::ptr::eq(owner, head) {
            // cmGeneratorTarget::ComputeLinkImplementationLibraries records
            // the standards `$<COMPILE_FEATURES>` saw for the head target.
            self.memo.borrow_mut().extend(
                ectx.max_language_standard
                    .iter()
                    .filter(|((target, _), _)| *target == *head_key)
                    .map(|((_, lang), standard)| {
                        (max_language_standard_key(&head_key, lang), standard.clone())
                    }),
            );
            self.memo.borrow_mut().extend(
                ectx.seen_target_properties
                    .iter()
                    .filter(|prop| !head.props.contains(prop))
                    .map(|prop| {
                        (
                            super::compatible::implied_key(self, head, prop),
                            String::new(),
                        )
                    }),
            );
        }
        self.report_warnings(&ectx);
        let value = match result {
            Ok(value) => value,
            Err(error) => {
                if !error.quiet {
                    let frames = self.backtrace(error.backtrace);
                    let frames = if error.backtrace.is_none() {
                        backtrace.to_vec()
                    } else {
                        frames
                    };
                    self.genex_error(frames, &error);
                }
                String::new()
            }
        };
        GenexOutcome {
            value,
            source_sensitive_targets: ectx.source_sensitive_targets.clone(),
            head_sensitive: ectx.head_sensitive,
            context_sensitive: ectx.context_sensitive,
            link_language_sensitive: ectx.link_language_sensitive,
        }
    }

    /// `cmCompiledGeneratorExpression::Evaluate` as used by
    /// `cmLocalGenerator::ExpandCustomCommandOutputPaths`: a plain
    /// evaluation (OUTPUT_CONFIG/COMMAND_CONFIG have no special meaning
    /// here) whose diagnostics fall back to the command's `backtrace`.
    pub fn genex_output(&self, text: &str, dir: usize, backtrace: &[Frame]) -> String {
        if !text.contains("$<") {
            return text.to_owned();
        }
        let compiled = crate::genex::parse(text);
        let mut ectx = crate::genex::EvalContext {
            config: &self.config,
            ..crate::genex::EvalContext::default()
        };
        let mut host = super::genex_host::CtxHost::new(self, dir);
        match crate::genex::evaluate(&compiled, &mut ectx, &mut host) {
            Ok(value) => value,
            Err(error) => {
                if !error.quiet {
                    let frames = error
                        .backtrace
                        .map(|id| self.backtrace(Some(id)))
                        .filter(|frames| !frames.is_empty())
                        .unwrap_or_else(|| backtrace.to_vec());
                    self.genex_error(frames, &error);
                }
                String::new()
            }
        }
    }

    /// `EvaluateSplitConfigGenex` of cmCustomCommandGenerator.cxx (single
    /// config): evaluates `text` as `cge->Evaluate(lg, config, target)` per
    /// top-level expression and records the targets the expressions depend
    /// on (`cge->GetTargets()`) with their cross flag and compiled
    /// expression backtrace into `utilities`.
    /// `cmCustomCommandGenerator`'s split-config evaluation: `output_config`
    /// is where the evaluated paths will be consumed, `command_config` is
    /// the configuration of the ninja file holding the command.
    #[allow(clippy::too_many_arguments)]
    pub fn genex_command(
        &self,
        text: &str,
        dir: usize,
        target: Option<&str>,
        use_output_config: bool,
        output_config: &str,
        command_config: &str,
        backtrace: &[Frame],
        utilities: Option<&mut Vec<BacktracedUtility>>,
    ) -> String {
        if !text.contains("$<") {
            return text.to_owned();
        }
        let mut ectx = crate::genex::EvalContext {
            config: if use_output_config {
                output_config
            } else {
                command_config
            },
            head_target: target,
            current_target: target,
            // cmCompiledGeneratorExpression: the backtrace of the command
            // that created the expression travels with it, so diagnostics
            // at generate time cite the originating add_custom_command,
            // add_custom_target, or test.
            backtrace: (!backtrace.is_empty()).then(|| self.intern_backtrace(backtrace.to_vec())),
            ..crate::genex::EvalContext::default()
        };
        let mut host = super::genex_host::CtxHost::new(self, dir);
        let mut dependencies = std::collections::BTreeSet::new();
        let result = crate::genex::evaluate_custom_command(
            text,
            &mut ectx,
            &mut host,
            output_config,
            command_config,
            use_output_config,
            &mut dependencies,
        );
        self.report_warnings(&ectx);
        if let Some(utilities) = utilities {
            for dependency in dependencies {
                let name = self
                    .target_at(dir, &dependency.target)
                    .map_or(dependency.target.clone(), |target| target.name.clone());
                if !utilities
                    .iter()
                    .any(|utility| utility.name == name && utility.cross == dependency.cross)
                {
                    utilities.push(BacktracedUtility {
                        name,
                        cross: dependency.cross,
                        backtrace: Rc::new(self.backtrace(dependency.backtrace)),
                    });
                }
            }
        }
        match result {
            Ok(value) => value,
            Err(error) => {
                if !error.quiet {
                    let frames = error
                        .backtrace
                        .map(|id| self.backtrace(Some(id)))
                        .filter(|frames| !frames.is_empty())
                        .unwrap_or_else(|| backtrace.to_vec());
                    self.genex_error(frames, &error);
                }
                String::new()
            }
        }
    }

    /// Runs the rest of the generate step; returns whether
    /// `cmGlobalGenerator::Compute` succeeded and the diagnostics raised.
    /// The caller reports them and decides failure from their severity.
    pub fn check_and_generate(
        &self,
        autogen: &[super::autogen::Initializer],
    ) -> (bool, Vec<Diagnostic>) {
        // ComputeTargetCompileFeatures already ran in cmGlobalGenerator::Compute
        // before automatic-source mutation and dependency tracing; Generate does
        // not compute the language standards a second time.
        // cmGlobalGenerator::Compute: source resolution diagnostics surface
        // during the pre-generation target computations, and
        // CheckTargetsForMissingSources stops generation before any build
        // files are written.
        if super::target::check_targets_for_missing_sources(self) {
            return (false, self.errors.take());
        }
        super::link::compute_manifest(self);
        // cmGlobalGenerator::Compute: a failed ComputeTargetDepends (a
        // forbidden dependency cycle) also ends it before Generate.
        if !super::link::compute_target_depends(self) {
            return (false, self.errors.take());
        }
        (true, self.generate(autogen))
    }

    /// `cmGlobalGenerator::Generate`.
    fn generate(&self, autogen: &[super::autogen::Initializer]) -> Vec<Diagnostic> {
        // cmGlobalGenerator::Generate: evaluation files first.
        super::evaluation_files::generate(self);
        // cmGlobalGenerator::Generate: QtAutoGen->SetupCustomTargets.
        if !super::autogen::write_info_files(self, autogen) {
            return self.errors.take();
        }
        // cmGlobalGenerator::Generate order: each local generator's targets
        // (link computations and their diagnostics), then its install rules
        // and test files; after the loop the build export sets; then the
        // extra generator.
        super::install::warn_skipped_install_rules(self);
        let report = |result: std::io::Result<()>| {
            if let Err(error) = result {
                self.error(Vec::new(), format!("Unable to write build files: {error}"));
            }
        };
        if super::make_flavor::is_makefile_generator(
            self.interp.get_def("CMAKE_GENERATOR").unwrap_or(""),
        ) {
            // cmGlobalGenerator::Generate runs every local generator even
            // after an earlier error (for example from an evaluation file).
            let views = self.directory_views();
            let mut makefile = super::makefile::MakefileGenerator::new(self, &views);
            makefile.generate_with(
                &mut |dir| {
                    report(super::install::write_install_script(self, dir));
                    report(super::tests::write_test_file(self, dir));
                },
                &mut || report(super::export::write_build_exports(self)),
            );
            // cmGlobalGenerator::Generate finishes by invoking the extra
            // (IDE project file) generator, if one was selected.
            let globals = super::makefile::global_targets(self);
            super::extra::generate(self, &globals);
        } else if super::ghs::is_ghs_multi(self.interp.get_def("CMAKE_GENERATOR").unwrap_or("")) {
            // cmGlobalGhsMultiGenerator::Generate -> cmGlobalGenerator::Generate:
            // each local generator writes its targets, install rules and
            // test files; then the build export sets; then the summary and
            // the top-level projects.
            // cmGlobalGenerator::CreateGenerationObjects: CheckTargetProperties.
            super::check_target_properties(self);
            super::ghs::begin(self);
            let order = super::target_order_index(self);
            for dir in 0..self.interp.makefiles.len() {
                report(super::ghs::generate_directory(self, &order, dir));
                report(super::install::write_install_script(self, dir));
                report(super::tests::write_test_file(self, dir));
            }
            report(super::export::write_build_exports(self));
            report(super::ghs::finish(self));
        } else if super::visualstudio::is_visual_studio(
            self.interp.get_def("CMAKE_GENERATOR").unwrap_or(""),
        ) {
            // cmGlobalGenerator::CreateGenerationObjects: CheckTargetProperties.
            super::check_target_properties(self);
            // The Visual Studio project writers run after the build export
            // sets, so the local generators' linker-language check (in
            // directory order) is made first.  The Makefile and Ninja
            // generators report it while generating each target.
            for dir in 0..self.interp.makefiles.len() {
                for target in self.directory_targets(dir).iter() {
                    if !target.imported
                        && target.alias_of.is_none()
                        && matches!(
                            target.kind,
                            TargetKind::Executable
                                | TargetKind::StaticLibrary
                                | TargetKind::SharedLibrary
                                | TargetKind::ModuleLibrary
                                | TargetKind::ObjectLibrary
                        )
                    {
                        self.for_directory(dir)
                            .report_unknown_linker_language(target);
                    }
                }
            }
            // Local generation (install and test files) precedes the global
            // Visual Studio project writers, matching cmGlobalGenerator.
            for dir in 0..self.interp.makefiles.len() {
                report(super::install::write_install_script(self, dir));
                report(super::tests::write_test_file(self, dir));
            }
            report(super::export::write_build_exports(self));
            report(super::visualstudio::generate::generate(self));
        } else if self.interp.get_def("CMAKE_GENERATOR") == Some("Xcode") {
            // cmGlobalGenerator::CreateGenerationObjects: CheckTargetProperties.
            super::check_target_properties(self);
            for dir in 0..self.interp.makefiles.len() {
                report(super::install::write_install_script(self, dir));
                report(super::tests::write_test_file(self, dir));
            }
            report(super::export::write_build_exports(self));
            // cmGlobalXCodeGenerator::Generate writes no project after an
            // error of the common generate step.
            let failed = self
                .errors
                .borrow()
                .iter()
                .any(|diagnostic| diagnostic.is_error(false));
            if !failed {
                report(super::xcode::generate(self));
            }
        } else {
            // cmGlobalGenerator::Generate runs every local generator and
            // writes TargetDirectories.txt even after an earlier error (for
            // example from an evaluation file); the Ninja generator then
            // leaves its build files unwritten.
            let mut ninja = super::ninja::NinjaGenerator::new(self);
            let result = ninja.generate_with(
                &mut |dir| {
                    report(super::install::write_install_script(self, dir));
                    report(super::tests::write_test_file(self, dir));
                },
                &mut || report(super::export::write_build_exports(self)),
                &mut |globals| {
                    // cmGlobalGenerator::Generate finishes by invoking the
                    // extra (IDE project file) generator, if one was
                    // selected.
                    super::extra::generate(self, globals);
                    self.finish_generate();
                },
            );
            report(result);
            return std::mem::take(&mut *self.errors.borrow_mut());
        }
        self.finish_generate();
        std::mem::take(&mut *self.errors.borrow_mut())
    }

    /// The end of `cmGlobalGenerator::Generate`, after the extra generator.
    fn finish_generate(&self) {
        super::cpack_properties::generate(self);
        // cmGlobalGenerator::Generate ends with CheckTargetLinkLibraries:
        // validation of the link structures memoized during generation.
        super::link::check_link_libraries(self);
        // cmGlobalGenerator::Generate: the CMP0068 warning names every
        // target whose install_name was still affected by RPATH settings.
        let warn_targets = std::mem::take(&mut *self.cmp0068_warn_targets.borrow_mut());
        if !warn_targets.is_empty() {
            let mut text = format!(
                "{}\nFor compatibility with older versions of CMake, the install_name fields for the following targets are still affected by RPATH settings:\n",
                crate::policy::policy_warning(crate::policy::index_of("CMP0068").unwrap())
            );
            for name in &warn_targets {
                text.push_str(&format!(" {name}\n"));
            }
            self.warning(Vec::new(), text);
        }
    }
}

/// The memo key of `cmGeneratorTarget::MaxLanguageStandards[lang]`.
pub(super) fn max_language_standard_key(target_key: &str, lang: &str) -> String {
    format!("max-language-standard\0{target_key}\0{lang}")
}
