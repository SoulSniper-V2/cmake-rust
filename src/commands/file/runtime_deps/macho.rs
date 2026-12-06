//! macOS Mach-O runtime dependency resolution and the otool reader.

use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;

use super::{Archive, get_dependencies_command, path_exists, same_file};
use crate::util::{filename_name, filename_path, is_full_path};

#[derive(Default)]
struct FileInfo {
    libraries: Vec<String>,
    rpaths: Vec<String>,
}

#[derive(Default)]
pub(super) struct Scanner {
    command: Vec<String>,
    scanned: HashMap<String, Rc<FileInfo>>,
}

impl Scanner {
    pub(super) fn scan(
        &mut self,
        archive: &mut Archive<'_>,
        file: &str,
        executable: &str,
    ) -> Result<(), String> {
        let executable_path = filename_path(executable);
        let info = self.info(archive, file)?;
        self.scan_file(archive, file, &info, &info.rpaths, &executable_path)
    }

    fn info(&mut self, archive: &Archive<'_>, file: &str) -> Result<Rc<FileInfo>, String> {
        if let Some(info) = self.scanned.get(file) {
            return Ok(Rc::clone(info));
        }
        if self.command.is_empty() {
            self.command = get_dependencies_command(archive.interp, "otool");
            if self.command.is_empty() {
                return Err("Could not find otool".to_owned());
            }
        }
        let info = Rc::new(read_otool(&self.command, file)?);
        self.scanned.insert(file.to_owned(), Rc::clone(&info));
        Ok(info)
    }

    fn scan_file(
        &mut self,
        archive: &mut Archive<'_>,
        file: &str,
        info: &FileInfo,
        rpaths: &[String],
        executable_path: &str,
    ) -> Result<(), String> {
        let loader_path = filename_path(file);
        for name in &info.libraries {
            if archive.is_pre_excluded(name) {
                continue;
            }
            let Some(path) = resolve(name, executable_path, &loader_path, rpaths) else {
                archive.unresolved_paths.insert(name.clone());
                continue;
            };
            if !is_full_path(&path) {
                return Err("Resolved path is not absolute".to_owned());
            }
            if archive.is_post_excluded(&path) || missing_system_dylib(&path) {
                continue;
            }

            let dependency = self.info(archive, &path)?;
            let paths = archive
                .resolved_paths
                .entry(filename_name(&path))
                .or_default();
            let unique = !paths.iter().any(|existing| same_file(existing, &path));
            paths.insert(path.clone());
            archive
                .rpaths
                .entry(path.clone())
                .or_insert_with(|| dependency.rpaths.clone());
            if unique {
                let mut combined = dependency.rpaths.clone();
                combined.extend_from_slice(rpaths);
                self.scan_file(archive, &path, &dependency, &combined, executable_path)?;
            }
        }
        Ok(())
    }
}

/// macOS 11 and later can load system libraries from the dyld shared cache.
fn missing_system_dylib(path: &str) -> bool {
    (path.starts_with("/System/Library/") || path.starts_with("/usr/lib/")) && !path_exists(path)
}

fn resolve(name: &str, executable: &str, loader: &str, rpaths: &[String]) -> Option<String> {
    if let Some(rest) = name.strip_prefix("@rpath/") {
        rpaths.iter().find_map(|path| {
            let candidate = format!("{path}/{rest}");
            let expanded = match substitute(&candidate, executable, loader) {
                Some(expanded) => expanded?,
                None => candidate,
            };
            path_exists(&expanded).then_some(expanded)
        })
    } else if let Some(expanded) = substitute(name, executable, loader) {
        expanded.filter(|path| path_exists(path))
    } else {
        Some(name.to_owned())
    }
}

/// A loader or executable token may fail to expand if it has no base.
fn substitute(path: &str, executable: &str, loader: &str) -> Option<Option<String>> {
    for (prefix, base) in [("@loader_path/", loader), ("@executable_path/", executable)] {
        if let Some(remainder) = path.strip_prefix(prefix) {
            return Some((!base.is_empty()).then(|| format!("{base}/{remainder}")));
        }
    }
    None
}

/// cmBinUtilsMacOSMachOOToolGetRuntimeDependenciesTool::GetFileInfo.
fn read_otool(argv: &[String], file: &str) -> Result<FileInfo, String> {
    let output = Command::new(crate::bytes::encode_os(&argv[0]))
        .args(argv[1..].iter().map(|arg| crate::bytes::encode_os(arg)))
        .arg("-l")
        .arg(crate::bytes::encode_os(file))
        .output()
        .map_err(|_| format!("Failed to start otool process for:\n  {file}"))?;
    let mut info = FileInfo::default();
    let text = crate::bytes::decode(&output.stdout);
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let (prefix, values) = match line.trim_start_matches(' ') {
            "cmd LC_RPATH" => ("path ", &mut info.rpaths),
            "cmd LC_LOAD_DYLIB" | "cmd LC_LOAD_WEAK_DYLIB" => ("name ", &mut info.libraries),
            _ => continue,
        };
        let path = lines
            .nth(1)
            .and_then(|line| line.trim_start_matches(' ').strip_prefix(prefix))
            .and_then(|line| line.rsplit_once(" (offset "))
            .and_then(|(name, offset)| {
                let value = offset.strip_suffix(')')?;
                (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
                    .then_some(name)
            })
            .ok_or_else(|| "Invalid output from otool".to_owned())?;
        values.push(path.to_owned());
    }
    if !output.status.success() {
        return Err(format!("Failed to run otool on:\n  {file}"));
    }
    Ok(info)
}
