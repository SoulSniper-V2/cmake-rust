//! cmVisualStudioGeneratorOptions and the cmIDEOptions flag-table parser.

use std::collections::BTreeMap;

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
    #[allow(dead_code)]
    pub fn single(&self) -> Option<&str> {
        (self.0.len() == 1).then_some(self.0[0].as_str())
    }
    pub fn joined(&self) -> String {
        self.0.join(";")
    }
    pub fn values(&self) -> &[String] {
        &self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Compiler,
    ResourceCompiler,
    Linker,
    #[allow(dead_code)]
    Librarian,
}

pub struct Options {
    pub tool: Tool,
    table: Vec<FlagTableEntry>,
    pub defines: Vec<String>,
    pub includes: Vec<String>,
    pub flags: BTreeMap<String, FlagValue>,
    doing_define: bool,
    doing_include: bool,
    doing_following: Option<usize>,
    unknown_field: String,
}

impl Options {
    pub fn new(tool: Tool, table: Vec<FlagTableEntry>) -> Self {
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
            for (index, entry) in self.table.clone().iter().enumerate() {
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
        self.append_flag_string(&self.unknown_field.clone(), &escape_vshell(flag));
    }

    #[allow(dead_code)]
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
    #[allow(dead_code)]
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
    #[allow(dead_code)]
    pub fn get_flag(&self, key: &str) -> Option<&str> {
        self.flags.get(key).and_then(FlagValue::single)
    }
    #[allow(dead_code)]
    pub fn prepend_inherited_string(&mut self, key: &str) {
        if let Some(value) = self.flags.get_mut(key)
            && value.0.len() == 1
        {
            value.0[0] = format!("%({key}) {}", value.0[0]);
        }
    }
    pub fn using_debug_info(&self) -> bool {
        self.flags.contains_key("DebugInformationFormat")
    }
}

fn escape_vshell(flag: &str) -> String {
    // cmOutputConverter::EscapeWindowsShellArgument with Shell_Flag_VSIDE.
    if flag.is_empty() {
        return "\"\"".to_owned();
    }
    if !flag.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"')) {
        return flag.to_owned();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for ch in flag.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else {
            if ch == '"' {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
            } else {
                out.push_str(&"\\".repeat(backslashes));
                out.push(ch);
            }
            backslashes = 0;
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

pub fn escape_msbuild(value: &str) -> String {
    value.replace(';', "%3B")
}

pub fn load_flag_table(cmake_root: &str, toolset: &str, table: &str) -> Vec<FlagTableEntry> {
    let mut candidates = Vec::new();
    if table == "LIB" || table == "RC" || table == "MASM" {
        let major = match toolset {
            "v140" => "v14",
            "v141" => "v14",
            "v142" => "v14",
            "v143" => "v14",
            other => other,
        };
        candidates.push(format!(
            "{cmake_root}/Templates/MSBuild/FlagTables/{major}_{table}.json"
        ));
    }
    candidates.push(format!(
        "{cmake_root}/Templates/MSBuild/FlagTables/{toolset}_{table}.json"
    ));
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let mut result = Vec::new();
        for item in json.as_array().into_iter().flatten() {
            let mut special = 0;
            for flag in item
                .get("flags")
                .and_then(|v| v.as_array())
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
                name: item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                switch: item
                    .get("switch")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                value: item
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                special,
            });
        }
        return result;
    }
    Vec::new()
}
