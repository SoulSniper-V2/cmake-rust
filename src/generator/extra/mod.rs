//! Deprecated "Extra Generators" (cmExternalMakefileProjectGenerator and
//! the five IDE project file generators), wrapping Ninja or Unix Makefiles.

mod codeblocks;
mod codelite;
mod eclipse;
mod kate;
mod sublime;
pub mod xml;

use crate::util::relative_path;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::ctx::GenCtx;
use super::ninja::GlobalTarget;
use super::target::{self, SourceInfo};
use crate::state::Target;
use crate::util;

/// One entry of `lg->GetGeneratorTargets()`.
#[derive(Clone, Copy)]
pub(super) enum GeneratorTarget<'a> {
    Target(&'a Target),
    /// A GLOBAL_TARGET copy (`edit_cache`, `install`, ...).
    Global(&'a str),
}

/// `cmExternalMakefileProjectGeneratorFactory` registry entry.
pub struct ExtraGeneratorInfo {
    pub name: &'static str,
    /// Factory documentation string (the `--help` text lives in
    /// `cmcmd/generators.txt`).
    #[allow(dead_code)]
    pub doc: &'static str,
    /// `GetSupportedGlobalGenerators` on this platform.
    pub supported: &'static [&'static str],
}

/// `cmake::AddDefaultExtraGenerators` order.
#[cfg(windows)]
pub const EXTRA_GENERATORS: &[ExtraGeneratorInfo] = &[
    ExtraGeneratorInfo {
        name: "CodeBlocks",
        doc: "Generates CodeBlocks project files (deprecated).",
        supported: &[
            "MinGW Makefiles",
            "NMake Makefiles",
            "NMake Makefiles JOM",
            "Ninja",
            "Unix Makefiles",
        ],
    },
    ExtraGeneratorInfo {
        name: "CodeLite",
        doc: "Generates CodeLite project files (deprecated).",
        supported: &[
            "MinGW Makefiles",
            "NMake Makefiles",
            "Ninja",
            "Unix Makefiles",
        ],
    },
    ExtraGeneratorInfo {
        name: "Eclipse CDT4",
        doc: "Generates Eclipse CDT 4.0 project files (deprecated).",
        supported: &[
            "NMake Makefiles",
            "MinGW Makefiles",
            "Ninja",
            "Unix Makefiles",
        ],
    },
    ExtraGeneratorInfo {
        name: "Kate",
        doc: "Generates Kate project files (deprecated).",
        supported: &[
            "MinGW Makefiles",
            "NMake Makefiles",
            "Ninja",
            "Ninja Multi-Config",
            "Unix Makefiles",
        ],
    },
    ExtraGeneratorInfo {
        name: "Sublime Text 2",
        doc: "Generates Sublime Text 2 project files (deprecated).",
        supported: &[
            "MinGW Makefiles",
            "NMake Makefiles",
            "Ninja",
            "Unix Makefiles",
        ],
    },
];

/// `cmake::AddDefaultExtraGenerators` order.
#[cfg(not(windows))]
pub const EXTRA_GENERATORS: &[ExtraGeneratorInfo] = &[
    ExtraGeneratorInfo {
        name: "CodeBlocks",
        doc: "Generates CodeBlocks project files (deprecated).",
        supported: &["Ninja", "Unix Makefiles"],
    },
    ExtraGeneratorInfo {
        name: "CodeLite",
        doc: "Generates CodeLite project files (deprecated).",
        supported: &["Ninja", "Unix Makefiles"],
    },
    ExtraGeneratorInfo {
        name: "Eclipse CDT4",
        doc: "Generates Eclipse CDT 4.0 project files (deprecated).",
        supported: &["Ninja", "Unix Makefiles"],
    },
    ExtraGeneratorInfo {
        name: "Kate",
        doc: "Generates Kate project files (deprecated).",
        supported: &["Ninja", "Ninja Multi-Config", "Unix Makefiles"],
    },
    ExtraGeneratorInfo {
        name: "Sublime Text 2",
        doc: "Generates Sublime Text 2 project files (deprecated).",
        supported: &["Ninja", "Unix Makefiles"],
    },
];

/// `cmExternalMakefileProjectGenerator::CreateFullGeneratorName`.
pub fn create_full_generator_name(global: &str, extra: &str) -> String {
    if extra.is_empty() {
        global.to_owned()
    } else {
        format!("{extra} - {global}")
    }
}

/// `createExtraGenerator` (cmake.cxx): resolves an extra generator alias or
/// a full `"<extra> - <global>"` name into `(extra name, global name)`.
/// The bare alias picks the factory's first supported global generator.
pub fn split_generator_name(name: &str) -> Option<(String, String)> {
    for info in EXTRA_GENERATORS {
        if info.name == name {
            return Some((info.name.to_owned(), info.supported[0].to_owned()));
        }
        for global in info.supported {
            let full = create_full_generator_name(global, info.name);
            if full == name {
                return Some((info.name.to_owned(), (*global).to_owned()));
            }
        }
    }
    None
}

/// `cmGlobalGenerator::Generate`'s extra generator step: invoked after the
/// normal generator has written the build files.
pub fn generate(ctx: &GenCtx, globals: &[GlobalTarget]) {
    let Some(name) = ctx.interp.ext.extra_generator.clone() else {
        return;
    };
    match name.as_str() {
        "CodeBlocks" => codeblocks::generate(ctx, globals),
        "CodeLite" => codelite::generate(ctx, globals),
        "Eclipse CDT4" => eclipse::generate(ctx, globals),
        "Kate" => kate::generate(ctx, globals),
        "Sublime Text 2" => sublime::generate(ctx, globals),
        _ => ctx.system_error(format!("Unsupported extra generator: {name}")),
    }
}

/// `cmSystemTools::GetFilenamePath`.
fn filename_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// `cmSystemTools::GetFilenameName`.
fn filename_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `cmSystemTools::GetFilenameWithoutExtension` (the longest extension,
/// starting at the first `.`, is removed).
fn filename_without_extension(path: &str) -> &str {
    let name = filename_name(path);
    name.split_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map_or(name, |(stem, _)| stem)
}

/// `cmake::CLikeSourceFileExtensions` (cmake.cxx).
const C_LIKE_SOURCE_EXTENSIONS: &[&str] = &[
    "c", "C", "c++", "cc", "cpp", "cxx", "cu", "mpp", "m", "M", "mm", "ixx", "cppm", "ccm", "cxxm",
    "c++m",
];

/// `cmake::GetHeaderExtensions` (cmake.cxx's fixed list).
const HEADER_EXTENSIONS: &[&str] = &["h", "hh", "h++", "hm", "hpp", "hxx", "in", "txx"];

/// `cmake::IsACLikeSourceExtension`.
fn is_c_like_source_extension(ext: &str) -> bool {
    C_LIKE_SOURCE_EXTENSIONS.contains(&ext)
}

/// `cmake::IsAKnownSourceExtension`: the C-like, CUDA, Fortran, HIP and
/// ISPC extension sets.
fn is_known_source_extension(ext: &str) -> bool {
    is_c_like_source_extension(ext)
        || matches!(
            ext,
            "cu" | "f" | "F" | "for" | "f77" | "f90" | "f95" | "f03" | "hip" | "ispc"
        )
}

/// `cmSourceFile::GetExtension`: the last extension of the file name.
fn source_extension(path: &str) -> &str {
    let name = filename_name(path);
    name.rfind('.').map_or("", |dot| &name[dot + 1..])
}

fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

fn file_is_dir(path: &str) -> bool {
    std::path::Path::new(path).is_dir()
}

fn write_file(path: &str, content: &str) {
    let _ = std::fs::write(path, content);
}

/// The shared "local generator" view of a configured directory.
pub(super) struct Shared<'a> {
    pub ctx: &'a GenCtx<'a>,
    /// The Ninja GLOBAL_TARGET copies (per directory).
    pub globals: &'a [GlobalTarget],
}

impl<'a> Shared<'a> {
    pub fn new(ctx: &'a GenCtx, globals: &'a [GlobalTarget]) -> Shared<'a> {
        Shared { ctx, globals }
    }

    pub fn makefile_count(&self) -> usize {
        self.ctx.interp.makefiles.len()
    }

    /// `cmStateSnapshot::GetProjectName`: the directory's own project name
    /// or the nearest ancestor's.
    pub fn project_name(&self, dir: usize) -> String {
        let mut current = Some(dir);
        while let Some(index) = current {
            if let Some(name) = self.ctx.interp.makefiles[index].props.get("PROJECT_NAME") {
                return name.to_owned();
            }
            current = self.ctx.interp.makefiles[index].parent;
        }
        String::new()
    }

    /// `cmGlobalGenerator::FillProjectMap`.
    pub fn project_map(&self) -> BTreeMap<String, Vec<usize>> {
        let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for dir in 0..self.makefile_count() {
            let mut name = String::new();
            let mut current = Some(dir);
            while let Some(index) = current {
                let level_name = self.project_name(index);
                if name != level_name {
                    name = level_name;
                    map.entry(name.clone()).or_default().push(dir);
                }
                current = self.ctx.interp.makefiles[index].parent;
            }
        }
        map
    }

    pub fn source_dir(&self, dir: usize) -> &str {
        &self.ctx.interp.makefiles[dir].source_dir
    }

    pub fn binary_dir(&self, dir: usize) -> &str {
        &self.ctx.interp.makefiles[dir].binary_dir
    }

    pub fn home_source(&self) -> &str {
        &self.ctx.interp.home_source
    }

    pub fn home_binary(&self) -> &str {
        &self.ctx.interp.home_binary
    }

    pub fn var(&self, dir: usize, name: &str) -> Option<String> {
        self.ctx.var(dir, name)
    }

    pub fn var_safe(&self, dir: usize, name: &str) -> String {
        self.ctx.var_safe(dir, name)
    }

    pub fn build_type(&self, dir: usize) -> String {
        self.var_safe(dir, "CMAKE_BUILD_TYPE")
    }

    /// `cmGlobalGenerator::GetLanguageEnabled`.
    pub fn lang_enabled(&self, lang: &str) -> bool {
        self.ctx
            .interp
            .langs
            .enabled
            .iter()
            .any(|l| l.as_str() == lang)
    }

    /// `cmMakefile::GetListFiles`.  The extra generator runs after the
    /// local generators, so the list includes files added during generation
    /// by `cmMakefile::AddCMakeDependFile` (file(GENERATE) inputs), which
    /// this implementation appends to the makefiles once generation ends.
    pub fn list_files(&self, dir: usize) -> Vec<String> {
        let mut files = self.ctx.interp.makefiles[dir].list_files.clone();
        files.extend(
            self.ctx
                .cmake_depend_files
                .borrow()
                .iter()
                .filter(|(index, _)| *index == dir)
                .map(|(_, file)| file.clone()),
        );
        files
    }

    /// `cmMakefile::GetProperty`.
    pub fn prop(&self, dir: usize, name: &str) -> Option<String> {
        self.ctx.interp.makefiles[dir]
            .props
            .get(name)
            .map(str::to_owned)
    }

    /// The `Target`s of `lg->GetGeneratorTargets()`: the directory's
    /// configured targets, then those the generator added (autogen, header
    /// set verification, ...). Imported targets are not among them.
    pub fn targets(&self, dir: usize) -> Vec<&'a Target> {
        let targets = self.ctx.directory_targets(dir);
        targets
            .configured
            .into_iter()
            .chain(targets.generated)
            .filter(|target| !target.imported)
            .collect()
    }

    /// `lg->GetGeneratorTargets()` in order: the configured targets, the
    /// GLOBAL_TARGET copies (names only; they have no `Target` entry), then
    /// the targets the generator added. Imported targets are not among them.
    pub fn generator_targets(&self, dir: usize) -> Vec<GeneratorTarget<'a>> {
        let targets = self.ctx.directory_targets(dir);
        let real = |targets: Vec<&'a Target>| {
            targets
                .into_iter()
                .filter(|target| !target.imported)
                .map(GeneratorTarget::Target)
        };
        real(targets.configured)
            .chain(
                self.global_target_names(dir)
                    .into_iter()
                    .map(GeneratorTarget::Global),
            )
            .chain(real(targets.generated))
            .collect()
    }

    /// Names of the global targets created for `dir`.
    pub fn global_target_names(&self, dir: usize) -> Vec<&'a str> {
        self.globals
            .iter()
            .filter(|g| g.makefile == dir)
            .map(|g| g.name.as_str())
            .collect()
    }

    /// `cmGeneratorTarget::GetSourceFiles(config)`.
    pub fn target_sources(&self, target: &Target, config: &str) -> Rc<Vec<SourceInfo>> {
        target::sources(self.ctx, target, config)
    }

    /// `cmGeneratorTarget::GetLocation(config)`.
    pub fn target_location(&self, target: &Target, config: &str) -> String {
        target::full_path(
            self.ctx,
            target,
            config,
            target::ArtifactType::Runtime,
            false,
        )
    }

    /// `lg->GetObjectOutputRoot()`.
    pub fn object_output_root(&self, dir: usize) -> String {
        format!("{}/CMakeFiles", self.binary_dir(dir))
    }

    /// `lg->GetTargetDirectory(target)` under the object output root.
    pub fn target_dir(&self, dir: usize, target: &Target) -> String {
        format!("{}/{}.dir", self.object_output_root(dir), target.name)
    }

    /// `cmSystemTools::RelativePath(local, remote)`: both must be full
    /// paths, or a bare `CMake Error:` is reported (the result is still
    /// computed).
    pub fn system_relative_path(&self, local: &str, remote: &str) -> String {
        if !util::is_full_path(local) {
            self.ctx.system_error(format!(
                "RelativePath must be passed a full path to local: {local}"
            ));
        }
        if !util::is_full_path(remote) {
            self.ctx.system_error(format!(
                "RelativePath must be passed a full path to remote: {remote}"
            ));
        }
        relative_path(local, remote)
    }

    /// `lg->MaybeRelativeToTopBinDir(path)`: `path` relative to the top
    /// binary dir when it is underneath it.
    pub fn maybe_relative_to_top_bin_dir(&self, path: &str) -> String {
        let top = self.home_binary();
        if path == top {
            ".".to_owned()
        } else if util::is_subdirectory(path, top) {
            relative_path(top, path)
        } else {
            path.to_owned()
        }
    }
}
