use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

use super::*;
use crate::install_model::{InstallAction, InstallRule, Namelink};
use crate::interp::{Interp, Makefile, Mode};
use crate::props::Props;

const ROOT: &str = "/tmp/cmake-link-oracle-00000000";

#[derive(Deserialize)]
struct Fixture {
    config: String,
    policy: String,
    target_order: Vec<String>,
    targets: BTreeMap<String, Model>,
    variables: HashMap<String, String>,
    edges: BTreeMap<String, Edge>,
    failure: Option<String>,
}

#[derive(Deserialize)]
struct Model {
    kind: String,
    imported: bool,
    directory: String,
    properties: BTreeMap<String, String>,
    source_language: Option<String>,
}

#[derive(Deserialize)]
struct Edge {
    #[serde(rename = "LINK_LIBRARIES")]
    libraries: String,
    #[serde(rename = "LINK_PATH")]
    link_path: String,
    explicit: Vec<String>,
    implicit: Vec<String>,
    order_only: Vec<String>,
}

struct FixtureGenerator;

impl GeneratorQueries for FixtureGenerator {
    fn artifact(
        &self,
        ctx: &GenCtx,
        target: &Target,
        config: &str,
        _artifact: ArtifactType,
        real: bool,
    ) -> String {
        if target.imported {
            return import_property(target, config, "IMPORTED_LOCATION")
                .unwrap_or_default()
                .to_owned();
        }
        let binary = &ctx.interp.makefiles[target.makefile].binary_dir;
        let (directory, prefix, suffix) = match target.kind {
            TargetKind::StaticLibrary => ("ARCHIVE_OUTPUT_DIRECTORY", "lib", ".a"),
            TargetKind::SharedLibrary | TargetKind::ModuleLibrary => {
                ("LIBRARY_OUTPUT_DIRECTORY", "lib", ".so")
            }
            _ => ("RUNTIME_OUTPUT_DIRECTORY", "", ""),
        };
        let directory = target.props.get(directory).unwrap_or(binary);
        let version = if real {
            target.props.get("VERSION")
        } else {
            None
        };
        let version = version.map_or_else(String::new, |version| format!(".{version}"));
        format!("{directory}/{prefix}{}{suffix}{version}", target.name)
    }

    fn soname(&self, _ctx: &GenCtx, target: &Target, config: &str) -> Option<String> {
        if target.imported {
            return import_property(target, config, "IMPORTED_SONAME").map(str::to_owned);
        }
        let version = target
            .props
            .get("SOVERSION")
            .map_or_else(String::new, |version| format!(".{version}"));
        Some(format!("lib{}.so{version}", target.name))
    }

    fn language(&self, _ctx: &GenCtx, _target: &Target, _config: &str) -> String {
        "C".into()
    }

    fn closure_languages(&self, ctx: &GenCtx, target: &Target, config: &str) -> Vec<String> {
        let query = Query {
            generator: self,
            ..Query::new(ctx, config, "C")
        };
        let mut languages = dependency_languages(target, &query);
        let mut pending = implementation(&query, target);
        let mut seen = std::collections::HashSet::new();
        while let Some(item) = pending.pop() {
            let Some(dep) = item.target.filter(|dep| seen.insert(dep.name.clone())) else {
                continue;
            };
            if dep.kind == TargetKind::StaticLibrary {
                languages.extend(dependency_languages(dep, &query));
            }
            pending.extend(interface(&query, dep, target).libraries);
        }
        unique(languages)
    }

    fn directory_contents(&self, query: &Query<'_, '_>) -> Rc<RefCell<DirectoryContents>> {
        let mut contents = DirectoryContents::default();
        for target in query.ctx.targets_in_order() {
            if target.imported || target.kind != TargetKind::SharedLibrary {
                continue;
            }
            let path =
                |real| self.artifact(query.ctx, target, query.config, ArtifactType::Runtime, real);
            let dir = crate::util::filename_path(&path(false));
            contents.add(&dir, crate::util::filename_name(&path(false)));
            contents.add(&dir, crate::util::filename_name(&path(true)));
            contents.add(
                &dir,
                self.soname(query.ctx, target, query.config)
                    .unwrap_or_default(),
            );
        }
        Rc::new(RefCell::new(contents))
    }

    fn object_dir(&self, ctx: &GenCtx, target: &Target, _config: &str) -> String {
        format!(
            "{}/CMakeFiles/{}.dir/",
            ctx.interp.makefiles[target.makefile].binary_dir, target.name
        )
    }

    fn sources(&self, ctx: &GenCtx, target: &Target, _config: &str) -> Vec<SourceInfo> {
        let src = if target.kind == TargetKind::Executable {
            "main.c"
        } else {
            "empty.c"
        };
        let subdir = target.makefile != 0;
        vec![SourceInfo {
            path: format!("{}/{src}", ctx.interp.makefiles[0].source_dir),
            language: target
                .props
                .get("FIXTURE_SOURCE_LANGUAGE")
                .unwrap_or("C")
                .into(),
            kind: target::SourceKind::ObjectSource,
            object_name: format!("{}{src}.o", if subdir { "__/" } else { "" }),
            generated: false,
            object_library: None,
            backtrace: Vec::new(),
        }]
    }
}

fn model(fixture: &Fixture) -> Interp {
    let mut interp = Interp::new(
        Mode::Project,
        &format!("{ROOT}/src"),
        &format!("{ROOT}/build"),
        "",
    );
    let mut dirs = HashMap::from([(String::new(), 0)]);
    for name in &fixture.target_order {
        let record = &fixture.targets[name];
        let next = dirs.len();
        let directory = *dirs.entry(record.directory.clone()).or_insert(next);
        if directory == interp.makefiles.len() {
            interp.makefiles.push(Makefile {
                source_dir: format!("{ROOT}/src/{}", record.directory),
                binary_dir: format!("{ROOT}/build/{}", record.directory),
                parent: Some(0),
                props: Props::default(),
                policies: interp.makefiles[0].policies.clone(),
                list_files: Vec::new(),
                output_files: Vec::new(),
                targets: Vec::new(),
                children: Vec::new(),
                exclude_from_all: false,
                deferred: Vec::new(),
                defer_counter: 0,
                backtrace: Vec::new(),
            });
        }
        let kind = match record.kind.as_str() {
            "EXECUTABLE" => TargetKind::Executable,
            "STATIC" => TargetKind::StaticLibrary,
            "SHARED" => TargetKind::SharedLibrary,
            "MODULE" => TargetKind::ModuleLibrary,
            "OBJECT" => TargetKind::ObjectLibrary,
            "INTERFACE" => TargetKind::InterfaceLibrary,
            "UTILITY" => TargetKind::Utility,
            kind => panic!("unsupported fixture kind {kind}"),
        };
        let mut props = Props::default();
        for (key, value) in &record.properties {
            if key == "HAVE_INSTALL_RULE" {
                interp
                    .ext
                    .install
                    .rules
                    .entry(directory)
                    .or_default()
                    .push(InstallRule {
                        options: Default::default(),
                        action: InstallAction::Target {
                            name: name.clone(),
                            namelink: Namelink::None,
                            importlink: Namelink::None,
                            implib: false,
                            imported: false,
                        },
                        preceding_children: 0,
                        backtrace: Vec::new(),
                    });
            } else {
                props.set(key, value.replace("@ROOT@", ROOT));
            }
        }
        if let Some(language) = &record.source_language {
            props.set("FIXTURE_SOURCE_LANGUAGE", language.clone());
        }
        let target = Target {
            name: name.clone(),
            kind,
            makefile: directory,
            imported: record.imported,
            imported_global: false,
            alias_of: None,
            props,
            backtrace: Vec::new(),
            provenance: BTreeMap::new(),
            ..Target::new("", TargetKind::Executable, 0)
        };
        let mut target = target;
        // install(TARGETS) marks the target (cmTarget::SetHaveInstallRule).
        target.have_install_rule = record
            .properties
            .iter()
            .any(|(key, _)| key == "HAVE_INSTALL_RULE");
        crate::state::register_target(&mut interp, target);
    }
    let active = |policy, old| {
        (
            index_of(policy).unwrap(),
            if old {
                PolicyStatus::Old
            } else {
                PolicyStatus::New
            },
        )
    };
    for mf in &mut interp.makefiles {
        let frame = mf.policies.last_mut().unwrap();
        for (index, status) in [
            active("CMP0156", fixture.policy == "CMP0156_OLD"),
            active("CMP0179", fixture.policy == "OLD"),
            active("CMP0081", false),
        ] {
            frame.map.set(index, status);
        }
    }
    // cmTarget records the directory's policies when the target is created.
    for target in interp.ext.targets.values_mut() {
        let mut map = crate::policy::PolicyMap::default();
        for frame in &interp.makefiles[target.makefile].policies {
            map.overlay(&frame.map);
        }
        target.policies = map;
    }
    let vars = fixture
        .variables
        .iter()
        .map(|(key, value)| (key.clone(), Some(value.replace("@ROOT@", ROOT))))
        .collect::<crate::fasthash::FastHashMap<_, _>>();
    interp.dir_final_vars = vec![vars; interp.makefiles.len()];
    interp
}

fn dependency_languages(target: &Target, query: &Query<'_, '_>) -> Vec<String> {
    if target.imported {
        return expand_list(
            import_property(target, query.config, "IMPORTED_LINK_INTERFACE_LANGUAGES")
                .unwrap_or_default(),
            false,
        );
    }
    if !matches!(
        target.kind,
        TargetKind::Executable
            | TargetKind::StaticLibrary
            | TargetKind::SharedLibrary
            | TargetKind::ModuleLibrary
            | TargetKind::ObjectLibrary
    ) {
        return Vec::new();
    }
    query
        .generator
        .sources(query.ctx, target, query.config)
        .into_iter()
        .filter(|source| {
            source.kind == target::SourceKind::ObjectSource && !source.language.is_empty()
        })
        .map(|source| source.language)
        .collect()
}

fn line(query: &Query<'_, '_>, target: &Target) -> LinkLine {
    information::compute(query, target)
        .filter(|_| target.kind != TargetKind::StaticLibrary)
        .map(|info| information::line(query, target, &info))
        .unwrap_or_default()
}

fn ninja_dep(query: &Query<'_, '_>, path: &str) -> String {
    let path = query
        .ninja_path(path)
        .replace('$', "$$")
        .replace(' ', "$ ")
        .replace(':', "$:");
    // ConvertToNinjaPath has already turned ROOT's slashes into backslashes
    // on Windows. Normalize either spelling back to the fixture placeholder.
    if cfg!(windows) {
        path.replace(&ROOT.replace('/', "\\"), "@ROOT@")
    } else {
        path.replace(ROOT, "@ROOT@")
    }
}

/// Apply the path spelling part of the Windows shell conversion to a
/// Linux-recorded LINK_LIBRARIES fixture. Linker flags (starting with '-') are
/// not paths and keep their slashes; path tokens use backslashes on Windows.
fn shell_libraries_want(want: String) -> String {
    if !cfg!(windows) {
        return want;
    }
    let mut out = String::new();
    let mut token = String::new();
    let convert = |token: &mut String, out: &mut String| {
        if !token.is_empty() {
            let first = token.trim_start_matches(['\'', '"']).chars().next();
            if first != Some('-') {
                out.push_str(&token.replace('/', "\\"));
            } else {
                out.push_str(token);
            }
            token.clear();
        }
    };
    for ch in want.chars() {
        if ch.is_whitespace() {
            convert(&mut token, &mut out);
            out.push(ch);
        } else {
            token.push(ch);
        }
    }
    convert(&mut token, &mut out);
    out
}

fn target_artifact(query: &Query<'_, '_>, target: &Target) -> String {
    match target.kind {
        TargetKind::ObjectLibrary | TargetKind::Utility | TargetKind::InterfaceLibrary => {
            format!(
                "{}/{}",
                query.ctx.interp.makefiles[target.makefile].binary_dir, target.name
            )
        }
        _ => query.generator.artifact(
            query.ctx,
            target,
            query.config,
            ArtifactType::Runtime,
            false,
        ),
    }
}

#[test]
fn cmake_4_1_ninja_edges() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/generator/link");
    let files = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|file| file.path())
        .filter(|file| file.extension().is_some_and(|ext| ext == "json"))
        .collect::<Vec<_>>();
    assert!(files.len() >= 60);
    let mut failures = Vec::new();
    for file in files {
        let case = file.file_stem().unwrap().to_string_lossy();
        let fixture: Fixture = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        let interp = model(&fixture);
        let ctx = GenCtx::new(&interp);
        let query = Query {
            ctx: &ctx,
            config: &fixture.config,
            language: "C",
            generator: &FixtureGenerator,
            compile_usage: false,
            base_computer: false,
            local_binary: None,
            link_script_shell: false,
            for_response: false,
            use_watcom_quote: false,
        };
        // The fixtures hold evaluated expressions: record the objects that
        // $<TARGET_OBJECTS> names.
        for target in ctx.targets_in_order() {
            if target.kind != TargetKind::ObjectLibrary {
                continue;
            }
            for source in query.generator.sources(&ctx, target, query.config) {
                let dir = query.generator.object_dir(&ctx, target, query.config);
                for directory in 0..ctx.interp.makefiles.len() {
                    ctx.target_objects.borrow_mut().insert(
                        (directory, format!("{dir}{}", source.object_name)),
                        target.name.clone(),
                    );
                }
            }
        }
        let graph = target_graph::compute(std::slice::from_ref(&query));
        if let Some(failure) = fixture.failure {
            for target in ctx.targets_in_order() {
                information::compute(&query, target);
            }
            // Link-item verification is cmGlobalGenerator's final
            // CheckTargetLinkLibraries pass over the memoized structures.
            super::check_link_libraries(&ctx);
            let diagnostics = ctx.errors.borrow();
            assert!(
                diagnostics.iter().any(|d| {
                    d.text()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .contains(&failure)
                }),
                "{case}: expected {failure:?}, got {diagnostics:?}"
            );
            continue;
        }
        for (name, mut expected) in fixture.edges {
            if cfg!(windows) && case == "rpath_origin" {
                // The Windows shell does not quote or backslash-escape '$'.
                // Ninja still doubles it for its own variable syntax. Oracle
                // evidence: -Wl,-rpath,$$ORIGIN/lib.
                expected.libraries = expected
                    .libraries
                    .replace("\"\\$$ORIGIN/lib\"", "$$ORIGIN/lib");
            }
            if cfg!(windows) && case == "link_full" {
                // The Linux fixture machine has libm.so.6 and therefore its
                // SONAME suppresses CMAKE_PLATFORM_USES_PATH_WHEN_NO_SONAME.
                // The file is absent on Windows, so upstream's no-soname
                // fallback asks the linker to search for the library instead
                // of depending on the full path.
                expected.libraries = "-lm".into();
            }
            let target = ctx.target(&name).unwrap();
            let line = line(&query, target);
            if on(target, "BUILD_WITH_INSTALL_RPATH") {
                assert!(line.rpath_change.is_none());
            }
            let index = graph
                .targets
                .iter()
                .position(|head| head.name == name)
                .unwrap();
            let mut seen = std::collections::HashSet::new();
            let mut order_only = graph.edges[index]
                .iter()
                .filter(|edge| seen.insert(edge.to))
                .map(|edge| target_artifact(&query, graph.targets[edge.to]))
                .collect::<Vec<_>>();
            order_only.sort();
            order_only.extend(
                line.shared_symlinks
                    .iter()
                    .filter(|file| !line.depends.contains(file))
                    .cloned(),
            );
            let mut explicit = information::objects(&query, target);
            explicit.extend(
                query
                    .generator
                    .sources(&ctx, target, query.config)
                    .into_iter()
                    .map(|src| {
                        format!(
                            "{}{}",
                            query.generator.object_dir(&ctx, target, query.config),
                            src.object_name
                        )
                    }),
            );
            let mut check = |key, actual: Vec<String>, want: Vec<String>| {
                if actual != want {
                    failures.push(format!(
                        "{case}/{name} {key}\n  actual: {actual:?}\n    want: {want:?}"
                    ));
                }
            };
            check(
                "LINK_LIBRARIES",
                vec![line.libraries.replace(ROOT, "@ROOT@")],
                vec![shell_libraries_want(expected.libraries)],
            );
            check(
                "LINK_PATH",
                vec![line.link_path.replace(ROOT, "@ROOT@")],
                vec![expected.link_path],
            );
            let ninja_want = |want: Vec<String>| {
                if cfg!(windows) {
                    want.into_iter()
                        .map(|path| path.replace('/', "\\"))
                        .collect()
                } else {
                    want
                }
            };
            check(
                "implicit deps",
                line.depends
                    .iter()
                    .chain(&line.link_depends)
                    .map(|dep| ninja_dep(&query, dep))
                    .collect(),
                ninja_want(expected.implicit),
            );
            check(
                "order-only deps",
                order_only
                    .iter()
                    .map(|dep| ninja_dep(&query, dep))
                    .collect(),
                ninja_want(expected.order_only),
            );
            check(
                "explicit deps",
                explicit.iter().map(|dep| ninja_dep(&query, dep)).collect(),
                ninja_want(expected.explicit),
            );
        }
        if !ctx.errors.borrow().is_empty() {
            failures.push(format!("{case} diagnostics: {:?}", ctx.errors.borrow()));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
