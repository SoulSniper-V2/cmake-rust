//! cmVisualStudioGeneratorOptions and the cmIDEOptions flag-table parser.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use super::VsGeneratorState;
use super::xml::Elem;
use crate::generator::ctx::GenCtx;
use crate::outconv::{FLAG_ALLOW_MAKE_VARIABLES, FLAG_VSIDE, shell_get_argument};
use crate::util::{CompareOp, version_compare};

const USER_VALUE: u32 = 1;
const USER_IGNORED: u32 = 2;
const USER_REQUIRED: u32 = 4;
const CONTINUE: u32 = 8;
const SEMICOLON_APPENDABLE: u32 = 16;
const USER_FOLLOWING: u32 = 32;
const CASE_INSENSITIVE: u32 = 64;
const SPACE_APPENDABLE: u32 = 128;
const COMMA_APPENDABLE: u32 = 256;

#[derive(Clone, Debug)]
pub struct FlagTableEntry {
    pub name: String,
    pub switch: String,
    pub value: String,
    pub special: u32,
}

#[derive(Clone, Debug, Default)]
pub struct FlagValue(Vec<String>);

impl FlagValue {
    fn set(&mut self, value: String) {
        self.0.clear();
        self.0.push(value);
    }
    fn push(&mut self, value: String) {
        self.0.push(value);
    }
    fn append_with_space(&mut self, value: &str) {
        if self.0.is_empty() {
            self.0.push(value.to_owned());
        } else {
            self.0[0].push(' ');
            self.0[0].push_str(value);
        }
    }
    fn append_with_comma(&mut self, value: &str) {
        if self.0.is_empty() {
            self.0.push(value.to_owned());
        } else {
            self.0[0].push(',');
            self.0[0].push_str(value);
        }
    }
    pub fn single(&self) -> Option<&str> {
        (self.0.len() == 1).then_some(self.0[0].as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Compiler,
    ResourceCompiler,
    Linker,
}

pub struct Options {
    pub tool: Tool,
    table: Rc<Vec<FlagTableEntry>>,
    pub defines: Vec<String>,
    pub includes: Vec<String>,
    pub flags: BTreeMap<String, FlagValue>,
    doing_define: bool,
    doing_include: bool,
    doing_following: Option<usize>,
    unknown_field: String,
}

impl Options {
    pub fn new(tool: Tool, table: Rc<Vec<FlagTableEntry>>) -> Self {
        Self {
            tool,
            table,
            defines: Vec::new(),
            includes: Vec::new(),
            flags: BTreeMap::new(),
            doing_define: false,
            doing_include: false,
            doing_following: None,
            unknown_field: "AdditionalOptions".to_owned(),
        }
    }

    /// cmVisualStudioGeneratorOptions::FixExceptionHandlingDefault.  The
    /// whitespace is significant: it makes the empty element multiline.
    pub fn fix_exception_handling_default(&mut self) {
        self.add_flag("ExceptionHandling", "\n      ");
    }

    pub fn parse(&mut self, flags: &str) {
        for flag in crate::util::parse_windows_command_line(flags) {
            self.handle_flag(&flag);
        }
    }

    fn handle_flag(&mut self, flag: &str) {
        if self.doing_define {
            self.doing_define = false;
            self.defines.push(flag.to_owned());
            return;
        }
        if self.doing_include {
            self.doing_include = false;
            self.includes.push(flag.to_owned());
            return;
        }
        if let Some(index) = self.doing_following.take() {
            let entry = self.table[index].clone();
            self.flag_map_update(&entry, flag.to_owned());
            return;
        }
        let bytes = flag.as_bytes();
        if !bytes.is_empty() && matches!(bytes[0], b'-' | b'/') {
            if self.tool != Tool::Linker && bytes.len() > 1 && bytes[1] == b'D' {
                if bytes.len() <= 2 {
                    self.doing_define = true;
                } else {
                    self.defines.push(flag[2..].to_owned());
                }
                return;
            }
            if self.tool != Tool::Linker && bytes.len() > 1 && bytes[1] == b'I' {
                if bytes.len() <= 2 {
                    self.doing_include = true;
                } else {
                    self.includes.push(flag[2..].to_owned());
                }
                return;
            }
            let body = &flag[1..];
            let mut handled = false;
            let table = self.table.clone();
            for (index, entry) in table.iter().enumerate() {
                if entry.name.is_empty() {
                    break;
                }
                let mut found = false;
                if entry.special & USER_VALUE != 0 {
                    let n = entry.switch.len();
                    let matches = body.len() >= n
                        && if entry.special & CASE_INSENSITIVE != 0 {
                            body[..n].eq_ignore_ascii_case(&entry.switch)
                        } else {
                            body.starts_with(&entry.switch)
                        };
                    if matches && (entry.special & USER_REQUIRED == 0 || body.len() > n) {
                        let value = body[n..].to_owned();
                        self.flag_map_update(entry, value);
                        found = true;
                    }
                } else {
                    let matches = if entry.special & CASE_INSENSITIVE != 0 {
                        body.eq_ignore_ascii_case(&entry.switch)
                    } else {
                        body == entry.switch
                    };
                    if matches {
                        if entry.special & USER_FOLLOWING != 0 {
                            self.doing_following = Some(index);
                        } else {
                            self.flags
                                .entry(entry.name.clone())
                                .or_default()
                                .set(entry.value.clone());
                        }
                        found = true;
                    }
                }
                if found && entry.special & CONTINUE == 0 {
                    return;
                }
                handled |= found;
            }
            if handled {
                return;
            }
        }
        self.store_unknown_flag(flag);
    }

    fn flag_map_update(&mut self, entry: &FlagTableEntry, value: String) {
        let slot = self.flags.entry(entry.name.clone()).or_default();
        if entry.special & USER_IGNORED != 0 {
            slot.set(entry.value.clone());
        } else if entry.special & SEMICOLON_APPENDABLE != 0 {
            slot.push(value);
        } else if entry.special & SPACE_APPENDABLE != 0 {
            slot.append_with_space(&value);
        } else if entry.special & COMMA_APPENDABLE != 0 {
            slot.append_with_comma(&value);
        } else {
            slot.set(value);
        }
    }

    fn store_unknown_flag(&mut self, flag: &str) {
        self.append_flag_string(
            &self.unknown_field.clone(),
            &shell_get_argument(flag, FLAG_ALLOW_MAKE_VARIABLES | FLAG_VSIDE),
        );
    }

    pub fn add_define(&mut self, define: impl Into<String>) {
        self.defines.push(define.into());
    }
    pub fn add_defines(&mut self, defines: impl IntoIterator<Item = String>) {
        self.defines.extend(defines);
    }
    pub fn add_includes(&mut self, includes: impl IntoIterator<Item = String>) {
        self.includes.extend(includes);
    }
    pub fn add_flag(&mut self, key: &str, value: &str) {
        self.flags
            .entry(key.to_owned())
            .or_default()
            .set(value.to_owned());
    }
    pub fn append_flag(&mut self, key: &str, value: &str) {
        self.flags
            .entry(key.to_owned())
            .or_default()
            .push(value.to_owned());
    }
    pub fn append_flag_string(&mut self, key: &str, value: &str) {
        self.flags
            .entry(key.to_owned())
            .or_default()
            .append_with_space(value);
    }
    pub fn remove_flag(&mut self, key: &str) {
        self.flags.remove(key);
    }
    pub fn has_flag(&self, key: &str) -> bool {
        self.flags.contains_key(key)
    }
    pub fn get_flag(&self, key: &str) -> Option<&str> {
        self.flags.get(key).and_then(FlagValue::single)
    }
    pub fn prepend_inherited_string(&mut self, key: &str) {
        if let Some(value) = self.flags.get_mut(key)
            && value.0.len() == 1
        {
            value.0[0] = format!("%({key}) {}", value.0[0]);
        }
    }
    pub fn set_flag(&mut self, key: &str, values: Vec<String>) {
        self.flags.insert(key.to_owned(), FlagValue(values));
    }

    /// Whether `name` is defined, with or without a value.
    pub fn has_define(&self, name: &str) -> bool {
        self.defines.iter().any(|define| {
            define
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
        })
    }

    /// `FixManifestUACFlags`.
    pub fn fix_manifest_uac_flags(&mut self) {
        let Some(flag) = self.get_flag("EnableUAC").map(str::to_owned) else {
            return;
        };
        let options: Vec<&str> = flag
            .split(' ')
            .filter(|option| !option.is_empty())
            .collect();
        if options == ["NO"] {
            self.add_flag("EnableUAC", "false");
            return;
        }
        for option in options {
            let Some((key, value)) = option.split_once('=') else {
                continue;
            };
            let value = value
                .strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
                .unwrap_or(value);
            match (key, value) {
                ("level", "asInvoker") => self.add_flag("UACExecutionLevel", "AsInvoker"),
                ("level", "highestAvailable") => {
                    self.add_flag("UACExecutionLevel", "HighestAvailable");
                }
                ("level", "requireAdministrator") => {
                    self.add_flag("UACExecutionLevel", "RequireAdministrator");
                }
                ("uiAccess", "true" | "false") => self.add_flag("UACUIAccess", value),
                _ => {}
            }
        }
        self.add_flag("EnableUAC", "true");
    }

    /// `OutputPreprocessorDefinitions`.
    pub fn output_defines(&self, element: &mut Elem<'_>, lang: &str, condition: Option<&str>) {
        if self.defines.is_empty() {
            return;
        }
        let mut value = String::from("%(PreprocessorDefinitions)");
        let mut seen = HashSet::new();
        for define in self.defines.iter().filter(|define| seen.insert(*define)) {
            let define = escape_msbuild(define);
            value.push(';');
            if lang == "RC" {
                value.push_str(&define.replace('"', "\\\""));
            } else {
                value.push_str(&define);
            }
        }
        output_flag(element, "PreprocessorDefinitions", &value, condition);
    }

    /// `OutputAdditionalIncludeDirectories`.
    pub fn output_includes(&self, element: &mut Elem<'_>, lang: &str, condition: Option<&str>) {
        if self.includes.is_empty() {
            return;
        }
        let tag = if matches!(lang, "ASM_MASM" | "ASM_NASM") {
            "IncludePaths"
        } else {
            "AdditionalIncludeDirectories"
        };
        let mut value = String::new();
        for include in &self.includes {
            let mut include = include.replace('/', "\\");
            if lang == "ASM_NASM" {
                include.push('\\');
            }
            value.push_str(&escape_msbuild(&include));
            value.push(';');
        }
        value.push_str(&format!("%({tag})"));
        output_flag(element, tag, &value, condition);
    }

    /// `OutputFlagMap`.
    pub fn output_flag_map(&self, element: &mut Elem<'_>, condition: Option<&str>) {
        for (name, values) in &self.flags {
            let values: Vec<String> = values.0.iter().map(|value| escape_msbuild(value)).collect();
            output_flag(element, name, &values.join(";"), condition);
        }
    }

    pub fn using_debug_info(&self) -> bool {
        self.flags.contains_key("DebugInformationFormat")
    }
}

/// `OutputFlag`: `condition` is set for the options of one source.
fn output_flag(element: &mut Elem<'_>, tag: &str, value: &str, condition: Option<&str>) {
    match condition {
        Some(condition) => element.platform_config_tag(tag, condition, value),
        None => element.element(tag, value),
    }
}

pub fn escape_msbuild(value: &str) -> String {
    value.replace(';', "%3B")
}

/// `cmLoadFlagTableJson`.
fn read_flag_table(path: &str, instance_version: &str) -> Option<Vec<FlagTableEntry>> {
    let text = std::fs::read_to_string(path).ok()?;
    let json = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    let mut result = Vec::new();
    for item in json.as_array()? {
        let string = |name: &str| {
            item.get(name)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned()
        };
        let minimum = string("vsmin");
        if !minimum.is_empty()
            && (instance_version.is_empty()
                || version_compare(CompareOp::Less, instance_version, &minimum))
        {
            continue;
        }
        let mut special = 0;
        for flag in item
            .get("flags")
            .and_then(|value| value.as_array())
            .into_iter()
            .flatten()
        {
            special |= match flag.as_str().unwrap_or_default() {
                "UserValue" => USER_VALUE,
                "UserIgnored" => USER_IGNORED,
                "UserRequired" => USER_REQUIRED,
                "Continue" => CONTINUE,
                "SemicolonAppendable" => SEMICOLON_APPENDABLE,
                "UserFollowing" => USER_FOLLOWING,
                "CaseInsensitive" => CASE_INSENSITIVE,
                "SpaceAppendable" => SPACE_APPENDABLE,
                "CommaAppendable" => COMMA_APPENDABLE,
                _ => 0,
            };
        }
        result.push(FlagTableEntry {
            name: string("name"),
            switch: string("switch"),
            value: string("value"),
            special,
        });
    }
    Some(result)
}

/// The table name for a known toolset, or an empty string
/// (`GetClFlagTableName` and its siblings).
fn toolset_table_name(toolset: &str, table: &str) -> &'static str {
    let canonical = toolset.strip_suffix("_xp").unwrap_or(toolset);
    // Only CL compares the newer toolsets without removing the suffix.
    let newer = if table == "CL" { toolset } else { canonical };
    match table {
        "CL" | "Link" if newer == "v142" => "v142",
        "CL" | "Link" if newer == "v141" => "v141",
        "CL" | "Link" if canonical == "v140" => "v140",
        "RC" | "LIB" | "MASM" if matches!(canonical, "v140" | "v141" | "v142") => "v14",
        "CL" | "Link" | "RC" | "LIB" | "MASM" => match canonical {
            "v120" => "v12",
            "v110" => "v11",
            "v100" => "v10",
            _ => "",
        },
        _ => "",
    }
}

/// `cmGlobalVisualStudio10Generator::LoadFlagTable`.
pub fn load_flag_table(
    ctx: &GenCtx<'_>,
    state: &VsGeneratorState,
    table: &str,
) -> Result<Vec<FlagTableEntry>, String> {
    let find = |name: &str| {
        let platform = state.platform_name();
        let custom = &state.custom_flag_table_dir;
        let mut candidates = Vec::new();
        if !custom.is_empty() {
            candidates.push(format!("{custom}/{platform}_{name}_{table}.json"));
            candidates.push(format!("{custom}/{platform}_{table}.json"));
        }
        let root = ctx.var_safe(0, "CMAKE_ROOT");
        candidates.push(format!(
            "{root}/Templates/MSBuild/FlagTables/{name}_{table}.json"
        ));
        candidates
            .into_iter()
            .find(|path| std::path::Path::new(path).exists())
    };
    let toolset = state.platform_toolset();
    let specific = toolset_table_name(toolset, table);
    let path = if specific.is_empty() {
        let generic = toolset.strip_suffix("_xp").unwrap_or(toolset);
        let default = match (table, state.version) {
            ("MARMASM" | "NASM", _) => "v10",
            ("RC" | "LIB" | "MASM", _) | (_, 14) => "v14",
            (_, 15) => "v141",
            (_, 16) => "v142",
            _ => "v143",
        };
        let default = if state.version == 14 && matches!(table, "CL" | "Link") {
            "v140"
        } else {
            default
        };
        find(generic).or_else(|| find(default)).ok_or_else(|| {
            format!("JSON flag table for {table} not found for toolset {generic} {default}")
        })?
    } else {
        find(specific).ok_or_else(|| {
            format!("JSON flag table for {table} not found for toolset {specific}")
        })?
    };
    read_flag_table(&path, &state.instance_version)
        .ok_or_else(|| format!("JSON flag table could not be loaded:\n  {path}"))
}
