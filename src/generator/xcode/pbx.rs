//! OpenStep property list objects written by cmXCodeObject and cmXCode21Object.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Read as _};

use sha2::{Digest, Sha256};

/// Numeric values are part of the keyed ID hash in GetObjectId.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub(super) enum Kind {
    Group = 0,
    BuildStyle = 1,
    Project = 2,
    Headers = 3,
    Sources = 4,
    Frameworks = 5,
    NativeTarget = 6,
    FileReference = 7,
    BuildFile = 8,
    ContainerItemProxy = 9,
    TargetDependency = 10,
    ShellScript = 11,
    Resources = 12,
    AggregateTarget = 18,
    BuildConfiguration = 19,
    ConfigurationList = 20,
    CopyFiles = 21,
}

impl Kind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Group => "PBXGroup",
            Self::BuildStyle => "PBXBuildStyle",
            Self::Project => "PBXProject",
            Self::Headers => "PBXHeadersBuildPhase",
            Self::Sources => "PBXSourcesBuildPhase",
            Self::Frameworks => "PBXFrameworksBuildPhase",
            Self::NativeTarget => "PBXNativeTarget",
            Self::FileReference => "PBXFileReference",
            Self::BuildFile => "PBXBuildFile",
            Self::ContainerItemProxy => "PBXContainerItemProxy",
            Self::TargetDependency => "PBXTargetDependency",
            Self::ShellScript => "PBXShellScriptBuildPhase",
            Self::Resources => "PBXResourcesBuildPhase",
            Self::AggregateTarget => "PBXAggregateTarget",
            Self::BuildConfiguration => "XCBuildConfiguration",
            Self::ConfigurationList => "XCConfigurationList",
            Self::CopyFiles => "PBXCopyFilesBuildPhase",
        }
    }

    pub(super) fn id(self, key: &str) -> io::Result<String> {
        if key.is_empty() {
            let mut uuid = [0; 16];
            std::fs::File::open("/dev/urandom")?.read_exact(&mut uuid)?;
            uuid[6] = (uuid[6] & 0x0f) | 0x40;
            uuid[8] = (uuid[8] & 0x3f) | 0x80;
            Ok(hex_id(&uuid[..12]))
        } else {
            let mut hash = Sha256::new();
            hash.update((self as u32).to_ne_bytes());
            hash.update(crate::bytes::encode(key));
            Ok(hex_id(&hash.finalize()[..12]))
        }
    }
}

fn hex_id(bytes: &[u8]) -> String {
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(result, "{byte:02X}").unwrap();
    }
    result
}

const SECTIONS: &[Kind] = &[
    Kind::AggregateTarget,
    Kind::BuildFile,
    Kind::BuildStyle,
    Kind::ContainerItemProxy,
    Kind::FileReference,
    Kind::Frameworks,
    Kind::Group,
    Kind::Headers,
    Kind::NativeTarget,
    Kind::Project,
    Kind::ShellScript,
    Kind::Resources,
    Kind::Sources,
    Kind::CopyFiles,
    Kind::TargetDependency,
    Kind::BuildConfiguration,
    Kind::ConfigurationList,
];

pub(super) type Attributes = BTreeMap<String, Value>;
pub(super) type Index = usize;

#[derive(Clone)]
pub(super) enum Value {
    Text(String),
    Ref(Index),
    List(Vec<Value>),
    Group(Attributes),
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

pub(super) fn attributes<const N: usize>(entries: [(&str, Value); N]) -> Attributes {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

pub(super) fn references(indices: impl IntoIterator<Item = Index>) -> Value {
    Value::List(indices.into_iter().map(Value::Ref).collect())
}

struct Object {
    kind: Kind,
    id: String,
    comment: Option<String>,
    attributes: Attributes,
}

#[derive(Default)]
pub(super) struct Graph {
    objects: Vec<Object>,
}

impl Graph {
    pub(super) fn add(
        &mut self,
        kind: Kind,
        key: &str,
        comment: Option<String>,
        attributes: Attributes,
    ) -> io::Result<Index> {
        let index = self.objects.len();
        self.objects.push(Object {
            kind,
            id: kind.id(key)?,
            comment,
            attributes,
        });
        Ok(index)
    }

    pub(super) fn id(&self, index: Index) -> &str {
        &self.objects[index].id
    }

    pub(super) fn set_id(&mut self, index: Index, id: String) {
        self.objects[index].id = id;
    }

    pub(super) fn remove_attribute(&mut self, index: Index, name: &str) {
        self.objects[index].attributes.remove(name);
    }

    pub(super) fn get(&self, index: Index, name: &str) -> Option<&Value> {
        self.objects[index].attributes.get(name)
    }

    pub(super) fn set(&mut self, index: Index, name: &str, value: Value) {
        self.objects[index]
            .attributes
            .insert(name.to_owned(), value);
    }

    pub(super) fn render(&self, root: Index) -> io::Result<String> {
        let mut ids: Vec<_> = (0..self.objects.len()).collect();
        ids.sort_by_key(|&id| self.id(id));
        if ids
            .windows(2)
            .any(|pair| self.id(pair[0]) == self.id(pair[1]))
        {
            return Err(io::Error::other(
                "Xcode generator: duplicate object ids not allowed",
            ));
        }
        let mut out = String::from(
            "// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tclasses = {\n\t};\n\tobjectVersion = 46;\n\tobjects = {\n",
        );
        for &kind in SECTIONS {
            let group = || {
                ids.iter()
                    .copied()
                    .filter(|&id| self.objects[id].kind == kind)
            };
            if group().next().is_none() {
                continue;
            }
            let kind_name = kind.name();
            writeln!(out, "\n/* Begin {kind_name} section */").unwrap();
            for id in group() {
                let object = &self.objects[id];
                out.push_str("\t\t");
                self.reference(&mut out, id, true);
                out.push_str(" = {");
                let inline = matches!(kind, Kind::FileReference | Kind::BuildFile);
                let separator = if inline { " " } else { "\n" };
                let depth = if inline { 0 } else { 3 };
                if !inline {
                    out.push('\n');
                }
                indent(&mut out, depth);
                write!(out, "isa = {kind_name};{separator}").unwrap();
                for (name, value) in &object.attributes {
                    self.attribute(&mut out, name, value, depth, separator, false);
                }
                if !inline {
                    indent(&mut out, 2);
                }
                out.push_str("};\n");
            }
            writeln!(out, "/* End {kind_name} section */").unwrap();
        }
        writeln!(
            out,
            "\t}};\n\trootObject = {} /* Project object */;\n}}",
            self.id(root)
        )
        .unwrap();
        Ok(out)
    }

    fn reference(&self, out: &mut String, index: Index, with_name: bool) {
        let item = &self.objects[index];
        out.push_str(&item.id);
        if let Some(comment) = &item.comment {
            write!(out, " /* {comment} */").unwrap();
        } else if with_name
            && let Some(Value::Text(name)) = item.attributes.get("name")
            && !name.is_empty()
        {
            write!(out, " /* {} */", name.replace('"', "")).unwrap();
        }
    }

    fn attribute(
        &self,
        out: &mut String,
        name: &str,
        value: &Value,
        depth: usize,
        separator: &str,
        in_group: bool,
    ) {
        indent(out, depth);
        if matches!(value, Value::Text(_) | Value::Ref(_)) {
            print_string(out, name);
        } else {
            out.push_str(name);
        }
        out.push_str(" = ");
        match value {
            Value::Text(text) => print_string(out, text),
            Value::Ref(index) => {
                if name == "remoteGlobalIDString" {
                    out.push_str(self.id(*index));
                } else {
                    self.reference(out, *index, false);
                }
            }
            Value::List(values) => {
                out.push('(');
                if !in_group {
                    out.push_str(separator);
                }
                for (position, value) in values.iter().enumerate() {
                    if let Value::Text(text) = value {
                        print_string(out, text);
                        if position + 1 < values.len() {
                            out.push(',');
                        }
                    } else if let Value::Ref(index) = value {
                        indent(out, depth + usize::from(separator == "\n"));
                        self.reference(out, *index, true);
                        out.push(',');
                        out.push_str(separator);
                    }
                }
                if !in_group {
                    indent(out, depth);
                }
                out.push(')');
            }
            Value::Group(group) => {
                out.push('{');
                if separator == "\n" {
                    out.push_str(separator);
                }
                for (key, item) in group {
                    self.attribute(
                        out,
                        key,
                        item,
                        depth + usize::from(separator == "\n"),
                        separator,
                        true,
                    );
                }
                indent(out, depth);
                out.push('}');
            }
        }
        out.push(';');
        out.push_str(separator);
    }
}

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push('\t');
    }
}

fn print_string(out: &mut String, text: &str) {
    let quote = text.is_empty()
        || text.contains("//")
        || text
            .bytes()
            .any(|b| !b.is_ascii_alphanumeric() && !b"$_./".contains(&b));
    if quote {
        out.push('"');
    }
    for character in text.chars() {
        if matches!(character, '\\' | '"') {
            out.push('\\');
        }
        out.push(character);
    }
    if quote {
        out.push('"');
    }
}

#[cfg(all(test, target_endian = "little"))]
#[test]
fn keyed_native_target_id_matches_xcode_oracle() {
    assert_eq!(
        Kind::NativeTarget.id("PBXNativeTarget:main:main").unwrap(),
        "09180B84A58F0F386124BCEE"
    );
}
