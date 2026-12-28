//! `source_group()` and the groups every directory starts with.

use std::collections::BTreeSet;

use super::ctx::GenCtx;
use crate::cmregex::Regex;
use crate::state::SourceGroup;

/// A `cmSourceGroup`.
pub struct GroupNode {
    name: String,
    pub full_name: String,
    /// `None` for a group without an expression, which matches no source.
    regex: Option<Regex>,
    files: BTreeSet<String>,
    children: Vec<GroupNode>,
}

impl GroupNode {
    fn new(name: &str, regex: Option<&str>, parent_name: &str) -> Self {
        let full_name = if parent_name.is_empty() {
            name.to_owned()
        } else {
            format!("{parent_name}\\{name}")
        };
        Self {
            name: name.to_owned(),
            full_name,
            regex: regex.and_then(|regex| Regex::new(regex).ok()),
            files: BTreeSet::new(),
            children: Vec::new(),
        }
    }

    fn matches_files(&self, source: &str) -> bool {
        self.files.contains(source)
    }

    fn matches_regex(&self, source: &str) -> bool {
        self.regex
            .as_ref()
            .is_some_and(|regex| regex.find(source).is_some())
    }

    fn match_files<'g>(&'g self, source: &str) -> Option<&'g GroupNode> {
        if self.matches_files(source) {
            return Some(self);
        }
        self.children
            .iter()
            .find_map(|group| group.match_files(source))
    }

    fn match_regex<'g>(&'g self, source: &str) -> Option<&'g GroupNode> {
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
fn insert_group(groups: &mut Vec<GroupNode>, name: &str, sg: &SourceGroup) {
    let parts: Vec<&str> = name.split('\\').filter(|part| !part.is_empty()).collect();
    if parts.is_empty() {
        groups[0].files.extend(sg.files.iter().cloned());
        if let Some(regex) = &sg.regex {
            groups[0].regex = Regex::new(regex).ok();
        }
        return;
    }
    let mut index = groups
        .iter()
        .position(|group| group.name == parts[0])
        .unwrap_or_else(|| {
            groups.push(GroupNode::new(parts[0], None, ""));
            groups.len() - 1
        });
    let mut node = &mut groups[index];
    for part in &parts[1..] {
        index = node.lookup_child(part).unwrap_or_else(|| {
            let full = node.full_name.clone();
            node.children.push(GroupNode::new(part, None, &full));
            node.children.len() - 1
        });
        node = &mut node.children[index];
    }
    if let Some(regex) = &sg.regex {
        node.regex = Regex::new(regex).ok();
    }
    node.files.extend(sg.files.iter().cloned());
}

/// `cmMakefile::GetSourceGroups` for one directory.
pub fn source_groups(ctx: &GenCtx<'_>, dir: usize) -> Vec<GroupNode> {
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
    let mut groups: Vec<GroupNode> = DEFAULTS
        .iter()
        .map(|(name, regex)| GroupNode::new(name, Some(regex), ""))
        .collect();
    if let Some(user) = ctx.interp.ext.source_groups.get(&dir) {
        let mut user: Vec<_> = user.iter().collect();
        user.sort_by_key(|(_, group)| group.seq);
        for (name, group) in user {
            insert_group(&mut groups, name, group);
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
pub fn find_source_group<'g>(groups: &'g [GroupNode], source: &str) -> &'g GroupNode {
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
