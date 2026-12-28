//! Target-level dependencies and static-library cycle linearization.

use std::collections::{BTreeMap, BTreeSet};

use crate::fasthash::{FastHashMap as HashMap, FastHashSet as HashSet};
use std::rc::Rc;

use crate::messages::Frame;
use crate::util;

use super::dependencies::Components;
use super::*;

#[derive(Clone)]
struct Edge {
    to: usize,
    strong: bool,
    /// `cmGraphEdge::IsCross`: a cross-configuration dependency (a custom
    /// command naming the target, evaluated in the command config).
    cross: bool,
    /// `cmGraphEdge::Backtrace`: the call site that created this dependency.
    backtrace: Rc<Vec<Frame>>,
}

/// A `cmComputeTargetDepends::FinalGraph` edge.
#[derive(Clone)]
pub(crate) struct DepEdge {
    pub to: usize,
    pub strong: bool,
    pub cross: bool,
    pub backtrace: Rc<Vec<Frame>>,
}

/// `cmTargetDepend`: the combination of all the final edges to one dependee.
pub struct TargetDepend {
    /// The dependee's `ext.targets` key.
    pub key: String,
    /// `IsLink`: some edge is a (weak) link dependency.
    pub link: bool,
    /// `IsCross`, as the last edge set it.
    pub cross: bool,
    /// As the last edge set it.
    pub backtrace: Rc<Vec<Frame>>,
}

/// The whole `cmComputeTargetDepends` result: the in-build-system targets in
/// `cmGlobalGenerator`'s target order plus each one's `FinalGraph` edges.
pub(crate) struct DepGraph<'i> {
    pub targets: Vec<&'i Target>,
    pub edges: Vec<Vec<DepEdge>>,
    /// The targets of each dependency cycle, from its tail to its head.
    pub chains: Vec<Vec<usize>>,
    /// `cmComputeTargetDepends::Compute` returned false (a cycle that
    /// cannot be broken).
    pub failed: bool,
}

/// `cmGlobalGenerator::ComputeTargetDepends`: compute (and cache) the
/// whole inter-target graph now; false when a cycle could not be broken,
/// which stops generation before any file is written. (Link-item
/// diagnostics issued while computing it do not fail it.)
pub(crate) fn compute_target_depends(ctx: &GenCtx) -> bool {
    if ctx.dep_graph.borrow().is_some() {
        return true;
    }
    let (graph, failed) = compute_all(ctx);
    *ctx.dep_graph.borrow_mut() = Some(Rc::new(graph));
    !failed
}

/// `cmComputeTargetDepends::ComputeFinalDepends` orders the targets of a
/// dependency cycle in a chain.  Only its head is a dependee of targets
/// outside of the cycle, and only its tail depends on them.  Returns whether
/// `target` is the head and the tail of its chain.
pub(crate) fn chain_ends(ctx: &GenCtx, target: &Target) -> (bool, bool) {
    compute_target_depends(ctx);
    let graph = ctx.dep_graph.borrow().clone().expect("the graph");
    let target = std::ptr::from_ref(target) as usize;
    graph
        .cycles
        .get(&target)
        .map_or((true, true), |(head, tail)| {
            (*head == target, *tail == target)
        })
}

/// `cmGlobalGenerator::GetTargetDirectDepends`: `head`'s dependees in the
/// global generator's target order. The graph unites all configurations.
pub(crate) fn direct_depends(ctx: &GenCtx, head: &Target) -> Rc<Vec<TargetDepend>> {
    let cached = ctx.dep_graph.borrow().clone();
    let graph = cached.unwrap_or_else(|| {
        let graph = Rc::new(compute_all(ctx).0);
        *ctx.dep_graph.borrow_mut() = Some(graph.clone());
        graph
    });
    graph
        .depends
        .get(&(std::ptr::from_ref(head) as usize))
        .cloned()
        .unwrap_or_default()
}

fn compute_all(ctx: &GenCtx) -> (crate::generator::ctx::DepGraph, bool) {
    let contexts: Vec<GenCtx> = if ctx.multi_config {
        ctx.configs
            .iter()
            .map(|config| ctx.for_config(config))
            .collect()
    } else {
        vec![ctx.clone()]
    };
    let queries: Vec<Query> = contexts
        .iter()
        .map(|ctx| Query::new(ctx, &ctx.config, ""))
        .collect();
    // Single-config directories with their own CMAKE_BUILD_TYPE.
    let views = ctx.directory_views();
    let directory_queries: Vec<(usize, Query)> = views
        .iter()
        .map(|(dir, ctx)| (*dir, Query::new(ctx, &ctx.config, "")))
        .collect();
    let graph = compute_with(&queries, &directory_queries);
    // Target pointers to their `ext.targets` keys (which can be the
    // scoped `[dir]name` form for imported/duplicate targets).
    let keys: HashMap<usize, &str> = ctx
        .interp
        .ext
        .targets
        .iter()
        .map(|(key, target)| (std::ptr::from_ref(target) as usize, key.as_str()))
        .collect();
    let mut result = HashMap::default();
    for (target, edges) in graph.targets.iter().zip(&graph.edges) {
        let mut depends: BTreeMap<usize, TargetDepend> = BTreeMap::new();
        for edge in edges {
            let dependee = std::ptr::from_ref(graph.targets[edge.to]) as usize;
            let Some(key) = keys.get(&dependee) else {
                continue;
            };
            let depend = depends.entry(edge.to).or_insert_with(|| TargetDepend {
                key: (*key).to_owned(),
                link: false,
                cross: false,
                backtrace: Rc::default(),
            });
            depend.link |= !edge.strong;
            depend.cross = edge.cross;
            depend.backtrace = edge.backtrace.clone();
        }
        result.insert(
            std::ptr::from_ref(*target) as usize,
            Rc::new(depends.into_values().collect()),
        );
    }
    let address = |index: usize| std::ptr::from_ref(graph.targets[index]) as usize;
    let cycles = graph
        .chains
        .iter()
        .flat_map(|chain| {
            let ends = chain.first().zip(chain.last());
            let (tail, head) = ends.expect("a chain has targets");
            let ends = (address(*head), address(*tail));
            chain.iter().map(move |&index| (address(index), ends))
        })
        .collect();
    let graph_failed = graph.failed;
    let depends = result;
    (
        crate::generator::ctx::DepGraph { depends, cycles },
        graph_failed,
    )
}

/// `cmComputeTargetDepends::Compute`, with one query per configuration.
#[cfg(test)]
pub(crate) fn compute<'i>(queries: &[Query<'_, 'i>]) -> DepGraph<'i> {
    compute_with(queries, &[])
}

/// `target->Makefile->GetGeneratorConfigs(IncludeEmptyConfig)`: the queries
/// of `target`'s directory (its own build type in single-config
/// directories listed in `directories`).
fn target_queries<'q, 'c, 'i>(
    queries: &'q [Query<'c, 'i>],
    directories: &'q [(usize, Query<'c, 'i>)],
    target: &Target,
) -> &'q [Query<'c, 'i>] {
    directories
        .iter()
        .find(|(dir, _)| *dir == target.makefile)
        .map_or(queries, |(_, query)| std::slice::from_ref(query))
}

/// [`compute`] with per-directory queries for single-config directories
/// whose build type differs from the top directory's.
fn compute_with<'i>(
    queries: &[Query<'_, 'i>],
    directories: &[(usize, Query<'_, 'i>)],
) -> DepGraph<'i> {
    let query = &queries[0];
    let mut targets = query.ctx.targets_in_order();
    targets.retain(|target| in_build_system(target));
    targets.sort_by_key(|target| target.makefile);
    let indices: HashMap<_, _> = targets
        .iter()
        .enumerate()
        .map(|(index, &target)| (std::ptr::from_ref(target) as usize, index))
        .collect();

    let mut initial = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        // CollectTargetDepends: the union over all configurations.
        let mut edges = Vec::new();
        let mut emitted = HashSet::default();
        emitted.insert(std::ptr::from_ref(*target) as usize);
        let mut utility_followed = HashSet::default();
        for (config, query) in target_queries(queries, directories, target)
            .iter()
            .enumerate()
        {
            let language = query.generator.language(query.ctx, target, query.config);
            let query = Query {
                language: &language,
                ..*query
            };
            let mut collector = Collector {
                query: &query,
                head: target,
                head_index: index,
                indices: &indices,
                emitted,
                utility_followed,
                edges,
            };
            let links = implementation(&query, target);
            collector.follow_interface(&links, None);
            if config == 0 {
                collector.follow_utilities(target, true);
            }
            for source in target::sources(query.ctx, target, query.config).iter() {
                if source.kind == target::SourceKind::ExternalObject {
                    collector.add_object_source(&source.path);
                }
            }
            Collector {
                emitted,
                utility_followed,
                edges,
                ..
            } = collector;
        }
        initial.push(edges);
    }

    let debug_mode = is_on_opt(
        query
            .ctx
            .interp
            .global_props
            .get("GLOBAL_DEPENDS_DEBUG_MODE"),
    );
    let debug_layout = debug_target_layout(query, &targets);
    if debug_mode {
        display_graph(&debug_layout, &initial, "initial");
    }

    let components = self::components(&initial);
    let no_cycles = is_on_opt(
        query
            .ctx
            .interp
            .global_props
            .get("GLOBAL_DEPENDS_NO_CYCLES"),
    );
    if let Some(component) = invalid_component(&components, &targets, no_cycles) {
        cycle_error(
            query,
            &targets,
            &initial,
            &components,
            component,
            no_cycles,
            false,
        );
        return DepGraph {
            targets,
            edges: Vec::new(),
            chains: Vec::new(),
            failed: true,
        };
    }

    // cmComputeTargetDepends::CollectSideEffects: each target's side-effect
    // sets contain itself (when it produces side effects) plus the union of
    // all transitively reachable dependees' sets.
    let count = targets.len();
    let mut cc_side: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count];
    let mut lang_side: Vec<HashMap<String, BTreeSet<usize>>> = vec![HashMap::default(); count];
    {
        let mut visited = vec![false; count];
        for index in 0..count {
            collect_side_effects(
                queries,
                directories,
                &targets,
                &initial,
                index,
                &mut visited,
                &mut cc_side,
                &mut lang_side,
            );
        }
    }

    let mut intermediate = initial.clone();
    for (index, target) in targets.iter().enumerate() {
        if matches!(
            target.kind,
            TargetKind::StaticLibrary | TargetKind::ObjectLibrary
        ) && on(target, "OPTIMIZE_DEPENDENCIES")
        {
            let mut optimized = Vec::new();
            let mut emitted = HashSet::default();
            for edge in &initial[index] {
                if edge.strong {
                    optimized.push(edge.clone());
                    continue;
                }
                // cmComputeTargetDepends::OptimizeLinkDependencies: keep
                // edges to transitive dependees with custom-command side
                // effects or side effects in the depender's languages.
                for &dep in &cc_side[edge.to] {
                    if emitted.insert(dep) {
                        optimized.push(Edge {
                            to: dep,
                            strong: false,
                            cross: edge.cross,
                            backtrace: edge.backtrace.clone(),
                        });
                    }
                }
                for lang in compile_languages(target_queries(queries, directories, target), target)
                {
                    if let Some(set) = lang_side[edge.to].get(&lang) {
                        for &dep in set {
                            if emitted.insert(dep) {
                                optimized.push(Edge {
                                    to: dep,
                                    strong: false,
                                    cross: edge.cross,
                                    backtrace: edge.backtrace.clone(),
                                });
                            }
                        }
                    }
                }
            }
            intermediate[index] = optimized;
        }
    }

    if debug_mode {
        display_side_effects(&debug_layout, &cc_side, &lang_side);
        display_graph(&debug_layout, &intermediate, "intermediate");
    }

    let components = self::components(&intermediate);
    if debug_mode {
        display_components(&debug_layout, &intermediate, "intermediate");
    }
    let mut heads = vec![0; components.members.len()];
    let mut tails = vec![0; components.members.len()];
    let mut chains = Vec::new();
    let mut result: Vec<Vec<DepEdge>> = vec![Vec::new(); targets.len()];
    for (component, nodes) in components.members.iter().enumerate() {
        let mut linear = LinearComponent {
            component,
            components: &components,
            edges: &intermediate,
            emitted: HashSet::default(),
            active: HashSet::default(),
            order: Vec::with_capacity(nodes.len()),
            result: &mut result,
        };
        for &node in nodes.iter().rev() {
            if !linear.visit(node) {
                cycle_error(
                    query,
                    &targets,
                    &initial,
                    &components,
                    component,
                    no_cycles,
                    true,
                );
                return DepGraph {
                    targets,
                    edges: Vec::new(),
                    chains: Vec::new(),
                    failed: true,
                };
            }
        }
        if let Some(&tail) = linear.order.first() {
            tails[component] = tail;
        }
        if let Some(&head) = linear.order.last() {
            heads[component] = head;
        }
        let order = linear.order;
        for pair in order.windows(2) {
            // The linking edges that linearize a component carry no
            // backtrace (`cmListFileBacktrace()` in IntraComponent).
            result[pair[1]].push(DepEdge {
                to: pair[0],
                strong: false,
                cross: false,
                backtrace: Rc::default(),
            });
        }
        if order.len() > 1 {
            chains.push(order);
        }
    }
    for (node, edges) in intermediate.iter().enumerate() {
        let source = components.index[node];
        for edge in edges {
            let dest = components.index[edge.to];
            if source != dest {
                result[tails[source]].push(DepEdge {
                    to: heads[dest],
                    strong: edge.strong,
                    cross: edge.cross,
                    backtrace: edge.backtrace.clone(),
                });
            }
        }
    }
    if debug_mode {
        display_graph(&debug_layout, &result, "final");
    }
    DepGraph {
        targets,
        edges: result,
        chains,
        failed: false,
    }
}

trait DebugEdge {
    fn to(&self) -> usize;
    fn strong(&self) -> bool;
}

impl DebugEdge for Edge {
    fn to(&self) -> usize {
        self.to
    }
    fn strong(&self) -> bool {
        self.strong
    }
}

impl DebugEdge for DepEdge {
    fn to(&self) -> usize {
        self.to
    }
    fn strong(&self) -> bool {
        self.strong
    }
}

struct SimpleEdge {
    to: usize,
    strong: bool,
}

impl DebugEdge for SimpleEdge {
    fn to(&self) -> usize {
        self.to
    }
    fn strong(&self) -> bool {
        self.strong
    }
}

struct DebugLayout {
    names: Vec<String>,
    model_to_display: Vec<usize>,
    display_to_model: Vec<Option<usize>>,
    custom_commands: Vec<bool>,
}

fn default_global_target_names(query: &Query<'_, '_>) -> Vec<&'static str> {
    let interp = query.ctx.interp;
    // Green Hills MULTI creates its global targets (PACKAGE, RUN_TESTS,
    // INSTALL, ...) as real targets, which are already in the graph.
    if crate::generator::ghs::is_ghs_multi(interp.get_def("CMAKE_GENERATOR").unwrap_or("")) {
        return Vec::new();
    }
    let root_binary = &interp.makefiles[0].binary_dir;
    let mut names = Vec::new();
    if std::path::Path::new(&format!("{root_binary}/CPackConfig.cmake")).exists() {
        names.push("package");
    }
    if std::path::Path::new(&format!("{root_binary}/CPackSourceConfig.cmake")).exists() {
        names.push("package_source");
    }
    if query
        .ctx
        .var(0, "CMAKE_TESTING_ENABLED")
        .is_some_and(|value| util::is_on(&value))
    {
        names.push("test");
    }
    names.push("edit_cache");
    names.push("rebuild_cache");
    let skip_install = query
        .ctx
        .var(0, "CMAKE_SKIP_INSTALL_RULES")
        .is_some_and(|value| util::is_on(&value));
    if interp.ext.misc.contains_key("install-target-enabled") && !skip_install {
        if !query.ctx.multi_config {
            names.push("list_install_components");
        }
        names.push("install");
        names.push("install/local");
        if query.ctx.var(0, "CMAKE_STRIP").is_some() {
            names.push("install/strip");
        }
    }
    names
}

fn debug_target_layout(query: &Query<'_, '_>, targets: &[&Target]) -> DebugLayout {
    let interp = query.ctx.interp;
    let globals = default_global_target_names(query);
    let mut by_directory = vec![Vec::new(); interp.makefiles.len()];
    for (index, target) in targets.iter().enumerate() {
        by_directory[target.makefile].push(index);
    }
    let mut names = Vec::new();
    let mut model_to_display = vec![0; targets.len()];
    let mut display_to_model = Vec::new();
    let mut custom_commands = Vec::new();
    for directory in &by_directory {
        for &index in directory {
            model_to_display[index] = names.len();
            names.push(targets[index].name.clone());
            display_to_model.push(Some(index));
            custom_commands.push(false);
        }
        for name in &globals {
            names.push((*name).to_owned());
            display_to_model.push(None);
            custom_commands.push(true);
        }
    }
    DebugLayout {
        names,
        model_to_display,
        display_to_model,
        custom_commands,
    }
}

fn display_edges<E: DebugEdge>(layout: &DebugLayout, graph: &[Vec<E>]) -> Vec<Vec<SimpleEdge>> {
    let mut displayed = Vec::new();
    displayed.resize_with(layout.names.len(), Vec::new);
    for (model_index, edges) in graph.iter().enumerate() {
        let from = layout.model_to_display[model_index];
        displayed[from] = edges
            .iter()
            .map(|edge| SimpleEdge {
                to: layout.model_to_display[edge.to()],
                strong: edge.strong(),
            })
            .collect();
    }
    displayed
}

fn display_graph<E: DebugEdge>(layout: &DebugLayout, graph: &[Vec<E>], label: &str) {
    let graph = display_edges(layout, graph);
    eprintln!("The {label} target dependency graph is:");
    for (index, name) in layout.names.iter().enumerate() {
        eprintln!("target {index} is [{name}]");
        for edge in &graph[index] {
            eprintln!(
                "  depends on target {} [{}] ({})",
                edge.to,
                layout.names[edge.to],
                if edge.strong { "strong" } else { "weak" }
            );
        }
    }
    eprintln!();
}

fn display_side_effects(
    layout: &DebugLayout,
    cc_side: &[BTreeSet<usize>],
    lang_side: &[HashMap<String, BTreeSet<usize>>],
) {
    eprintln!("The side effects are:");
    for (index, name) in layout.names.iter().enumerate() {
        eprintln!("target {index} is [{name}]");
        let model = layout.display_to_model[index];
        let custom_commands = if let Some(model) = model {
            cc_side[model].iter().copied().collect::<Vec<_>>()
        } else if layout.custom_commands[index] {
            vec![index]
        } else {
            Vec::new()
        };
        if !custom_commands.is_empty() {
            eprintln!("  custom commands");
            for dependee in custom_commands {
                eprintln!("    from target {dependee} [{}]", layout.names[dependee]);
            }
        }
        if let Some(model) = model {
            let mut languages = lang_side[model].keys().collect::<Vec<_>>();
            languages.sort();
            for language in languages {
                eprintln!("  language {language}");
                for dependee in &lang_side[model][language] {
                    let dependee = layout.model_to_display[*dependee];
                    eprintln!("    from target {dependee} [{}]", layout.names[dependee]);
                }
            }
        }
    }
    eprintln!();
}

fn display_components<E: DebugEdge>(layout: &DebugLayout, graph: &[Vec<E>], label: &str) {
    let graph = display_edges(layout, graph);
    let components = Components::new(
        &graph
            .iter()
            .map(|edges| edges.iter().map(|edge| edge.to).collect())
            .collect::<Vec<_>>(),
    );
    eprintln!("The strongly connected components for the {label} graph are:");
    for (component, members) in components.members.iter().enumerate() {
        eprintln!("Component ({component}):");
        for &index in members {
            eprintln!("  contains target {index} [{}]", layout.names[index]);
        }
    }
    eprintln!();
}

pub(crate) fn in_build_system(target: &Target) -> bool {
    !target.imported
        && target.alias_of.is_none()
        && match target.kind {
            TargetKind::UnknownLibrary => false,
            // SOURCES set to an empty value still adds a source entry.
            TargetKind::InterfaceLibrary => ["SOURCES", "HEADER_SETS", "CXX_MODULE_SETS"]
                .into_iter()
                .any(|key| target.props.contains(key)),
            _ => true,
        }
}

fn components(graph: &[Vec<Edge>]) -> Components {
    Components::new(
        &graph
            .iter()
            .map(|edges| edges.iter().map(|edge| edge.to).collect())
            .collect::<Vec<_>>(),
    )
}

fn invalid_component(
    components: &Components,
    targets: &[&Target],
    no_cycles: bool,
) -> Option<usize> {
    components.members.iter().position(|nodes| {
        nodes.len() > 1
            && (no_cycles
                || nodes
                    .iter()
                    .any(|&index| targets[index].kind != TargetKind::StaticLibrary))
    })
}

fn cycle_error(
    query: &Query<'_, '_>,
    targets: &[&Target],
    graph: &[Vec<Edge>],
    components: &Components,
    component: usize,
    no_cycles: bool,
    strong: bool,
) {
    use std::fmt::Write as _;
    let mut message = String::from(
        "The inter-target dependency graph contains the following strongly connected component (cycle):\n",
    );
    for &index in &components.members[component] {
        let target = targets[index];
        let _ = writeln!(
            message,
            "  \"{}\" of type {}",
            target.name,
            target.kind.type_name()
        );
        for edge in graph[index]
            .iter()
            .filter(|edge| components.index[edge.to] == component)
        {
            let _ = writeln!(
                message,
                "    depends on \"{}\" ({})",
                targets[edge.to].name,
                if edge.strong { "strong" } else { "weak" }
            );
        }
    }
    message.push_str(if strong {
        "The component contains at least one cycle consisting of strong dependencies (created by add_dependencies) that cannot be broken."
    } else if no_cycles {
        "The GLOBAL_DEPENDS_NO_CYCLES global property is enabled, so cyclic dependencies are not allowed even among static libraries."
    } else {
        "At least one of these targets is not a STATIC_LIBRARY.  Cyclic dependencies are allowed only among static libraries."
    });
    if !query
        .ctx
        .errors
        .borrow()
        .iter()
        .any(|error| error.text() == message)
    {
        query.ctx.system_error(message);
    }
}

struct LinearComponent<'a> {
    component: usize,
    components: &'a Components,
    edges: &'a [Vec<Edge>],
    emitted: HashSet<usize>,
    active: HashSet<usize>,
    order: Vec<usize>,
    result: &'a mut [Vec<DepEdge>],
}

impl LinearComponent<'_> {
    fn visit(&mut self, node: usize) -> bool {
        if self.active.contains(&node) {
            return false;
        }
        if !self.emitted.insert(node) {
            return true;
        }
        self.active.insert(node);
        for edge in &self.edges[node] {
            if !edge.strong || self.components.index[edge.to] != self.component {
                continue;
            }
            self.result[node].push(DepEdge {
                to: edge.to,
                strong: true,
                cross: edge.cross,
                backtrace: edge.backtrace.clone(),
            });
            if !self.visit(edge.to) {
                return false;
            }
        }
        self.active.remove(&node);
        self.order.push(node);
        true
    }
}

struct Collector<'a, 'q, 'i> {
    query: &'a Query<'q, 'i>,
    head: &'a Target,
    head_index: usize,
    indices: &'a HashMap<usize, usize>,
    emitted: HashSet<usize>,
    utility_followed: HashSet<usize>,
    edges: Vec<Edge>,
}

impl<'i> Collector<'_, '_, 'i> {
    /// `cmComputeTargetDepends::AddInterfaceDepends`. `inherited` is the
    /// backtrace of the top-level link dependency whose interface is being
    /// followed, which CMake injects into every transitive entry.
    fn follow_interface(&mut self, items: &[Item<'i>], inherited: Option<Rc<Vec<Frame>>>) {
        for item in items {
            let Some(target) = item.target else {
                continue;
            };
            if self.emitted.insert(std::ptr::from_ref(target) as usize) {
                let backtrace = inherited
                    .clone()
                    .unwrap_or_else(|| Rc::new(item.backtrace.to_vec()));
                // A linked executable without exports is treated as an
                // external file, not a target dependency.
                let no_exports = target.kind == TargetKind::Executable
                    && !is_on_opt(target.props.get("ENABLE_EXPORTS"))
                    && !is_on_opt(target.props.get("WINDOWS_EXPORT_ALL_SYMBOLS"))
                    && !is_on_opt(target.props.get("CYGWIN_EXPORT_ALL_SYMBOLS"));
                if !no_exports {
                    self.add(target, false, backtrace.clone());
                    self.follow_interface(
                        &interface_full(self.query, target, self.head).libraries,
                        Some(backtrace),
                    );
                }
            }
        }
        for item in items.iter().filter(|item| item.object) {
            self.add_object_source(&item.text);
        }
    }

    fn add(&mut self, target: &Target, strong: bool, backtrace: Rc<Vec<Frame>>) {
        self.add_edge(target, strong, false, backtrace);
    }

    fn add_edge(&mut self, target: &Target, strong: bool, cross: bool, backtrace: Rc<Vec<Frame>>) {
        if let Some(&to) = self.indices.get(&(std::ptr::from_ref(target) as usize)) {
            if to != self.head_index {
                self.edges.push(Edge {
                    to,
                    strong,
                    cross,
                    backtrace,
                });
            }
        } else {
            self.follow_utilities(target, false);
        }
    }

    fn follow_utilities(&mut self, target: &Target, report_missing: bool) {
        if !self
            .utility_followed
            .insert(std::ptr::from_ref(target) as usize)
        {
            return;
        }
        // cmGeneratorTarget::GetUtilityItems: add_dependencies plus the
        // utilities found by dependency tracing.
        {
            // std::set<BT<std::pair<std::string, bool>>>: one item per
            // (name, cross) pair, ordered by name then cross.
            let mut deps: Vec<(String, bool, Rc<Vec<Frame>>)> = expand_list(
                target
                    .props
                    .get("MANUALLY_ADDED_DEPENDENCIES")
                    .unwrap_or_default(),
                false,
            )
            .into_iter()
            .map(|name| {
                let backtrace = target
                    .dependencies
                    .get(name.as_str())
                    .map(Rc::clone)
                    .unwrap_or_default();
                (name, false, backtrace)
            })
            .collect();
            deps.extend(target.traced_utilities.iter().map(|utility| {
                (
                    utility.name.clone(),
                    utility.cross,
                    Rc::clone(&utility.backtrace),
                )
            }));
            deps.sort_by(|(a, ac, _), (b, bc, _)| (a, ac).cmp(&(b, bc)));
            deps.dedup_by(|(a, ac, _), (b, bc, _)| a == b && ac == bc);
            for (name, cross, backtrace) in deps {
                if let Some(dependee) = self.query.resolve(target.makefile, &name) {
                    self.add_edge(dependee, true, cross, backtrace);
                } else if report_missing && target.kind != TargetKind::GlobalTarget {
                    // cmComputeTargetDepends::CheckTarget uses the
                    // dependee name's recorded add_dependencies backtrace.
                    self.query.error_at(
                        (*backtrace).clone(),
                        format!(
                            "The dependency target \"{name}\" of target \"{}\" does not exist.",
                            target.name
                        ),
                    );
                }
            }
        }
    }

    /// `cmComputeTargetDepends::AddObjectDepends`.
    fn add_object_source(&mut self, path: &str) {
        let directory = self.head.makefile;
        let library = target::target_object_library(self.query.ctx, directory, path)
            .and_then(|name| self.query.resolve(directory, &name));
        // ResolveLinkItem runs for every object before the emitted check.
        if let Some(library) = library {
            super::warn_deprecated(self.query.ctx, library, Vec::new());
        }
        if let Some(library) = library
            && self.emitted.insert(std::ptr::from_ref(library) as usize)
        {
            // AddObjectDepends records a utility dependency captured after
            // configure; its backtrace is empty.
            self.add(library, true, Rc::new(Vec::new()));
        }
    }
}

/// `cmGeneratorTarget::AppendCustomCommandSideEffects`: the target produces
/// build side effects if it has target-level custom commands or a source
/// with an attached custom command.
fn has_custom_command_side_effect(queries: &[Query<'_, '_>], target: &Target) -> bool {
    if !target.custom_commands.is_empty() {
        return true;
    }
    queries.iter().any(|query| {
        target::sources(query.ctx, target, query.config)
            .iter()
            .any(|source| {
                crate::commands::target::find_known_source(
                    query.ctx.interp,
                    target.makefile,
                    &source.path,
                )
                .is_some_and(|index| {
                    query.ctx.interp.ext.sources[&target.makefile][index]
                        .custom_command
                        .is_some()
                })
            })
    })
}

/// `cmGeneratorTarget::GetAllConfigCompileLanguages` restricted to the
/// languages that do not have side effects of their own.
fn compile_languages(queries: &[Query<'_, '_>], target: &Target) -> BTreeSet<String> {
    queries
        .iter()
        .flat_map(|query| {
            target::sources(query.ctx, target, query.config)
                .iter()
                .map(|source| source.language.clone())
                .collect::<Vec<_>>()
        })
        .filter(|language| !language.is_empty())
        .collect()
}

/// `cmComputeTargetDepends::CollectSideEffectsForTarget`.
#[allow(clippy::too_many_arguments, reason = "mirrors the C++ accumulation")]
fn collect_side_effects(
    queries: &[Query<'_, '_>],
    directories: &[(usize, Query<'_, '_>)],
    targets: &[&Target],
    initial: &[Vec<Edge>],
    index: usize,
    visited: &mut [bool],
    cc_side: &mut [BTreeSet<usize>],
    lang_side: &mut [HashMap<String, BTreeSet<usize>>],
) {
    const NO_SIDE_EFFECT: [&str; 6] = ["C", "CXX", "OBJC", "OBJCXX", "ASM", "CUDA"];
    if visited[index] {
        return;
    }
    visited[index] = true;
    let target_queries = target_queries(queries, directories, targets[index]);
    if has_custom_command_side_effect(target_queries, targets[index]) {
        cc_side[index].insert(index);
    }
    for language in compile_languages(target_queries, targets[index]) {
        if !NO_SIDE_EFFECT.contains(&language.as_str()) && language != "HIP" {
            lang_side[index].entry(language).or_default().insert(index);
        }
    }
    for edge in &initial[index] {
        collect_side_effects(
            queries,
            directories,
            targets,
            initial,
            edge.to,
            visited,
            cc_side,
            lang_side,
        );
        let transitive_cc: Vec<usize> = cc_side[edge.to].iter().copied().collect();
        cc_side[index].extend(transitive_cc);
        let transitive_lang: Vec<(String, Vec<usize>)> = lang_side[edge.to]
            .iter()
            .map(|(language, set)| (language.clone(), set.iter().copied().collect()))
            .collect();
        for (language, set) in transitive_lang {
            lang_side[index].entry(language).or_default().extend(set);
        }
    }
}
