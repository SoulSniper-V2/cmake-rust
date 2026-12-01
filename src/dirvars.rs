//! Per-directory final variable snapshots (`cmMakefile` definitions after
//! configure).
//!
//! Large projects record one snapshot per directory, and most bindings repeat
//! across directories (LLVM: ~1300 directories x ~1600 bindings).  Names and
//! values are interned so every snapshot shares one copy of each string.

use std::rc::Rc;

use crate::fasthash::{FastHashMap, FastHashSet};

/// Shared string storage for directory snapshots.
#[derive(Default, Debug)]
pub struct Interner(FastHashSet<Rc<str>>);

impl Interner {
    pub fn intern(&mut self, text: &str) -> Rc<str> {
        if let Some(found) = self.0.get(text) {
            return found.clone();
        }
        let rc: Rc<str> = Rc::from(text);
        self.0.insert(rc.clone());
        rc
    }
}

/// One directory's final normal-variable bindings; `None` records an unset
/// binding that hides any cache entry of the same name.
#[derive(Clone, Default, Debug)]
pub struct DirVars(FastHashMap<Rc<str>, Option<Rc<str>>>);

impl DirVars {
    pub fn snapshot<'a>(
        interner: &mut Interner,
        bindings: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    ) -> DirVars {
        let bindings = bindings.into_iter();
        let mut map = FastHashMap::default();
        map.reserve(bindings.size_hint().0);
        for (name, value) in bindings {
            map.insert(
                interner.intern(name),
                value.map(|value| interner.intern(value)),
            );
        }
        DirVars(map)
    }

    /// Binds `name` unless it is already bound (outer scopes visited after
    /// inner ones).
    pub fn insert_new(&mut self, interner: &mut Interner, name: &str, value: Option<&str>) {
        if !self.0.contains_key(name) {
            self.0.insert(
                interner.intern(name),
                value.map(|value| interner.intern(value)),
            );
        }
    }

    pub fn get(&self, name: &str) -> Option<Option<&str>> {
        self.0.get(name).map(Option::as_deref)
    }

    pub fn insert(&mut self, name: String, value: Option<String>) {
        self.0.insert(Rc::from(name), value.map(Rc::from));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.0
            .iter()
            .map(|(name, value)| (&**name, value.as_deref()))
    }
}

impl FromIterator<(String, Option<String>)> for DirVars {
    fn from_iter<I: IntoIterator<Item = (String, Option<String>)>>(iter: I) -> DirVars {
        DirVars(
            iter.into_iter()
                .map(|(name, value)| (Rc::from(name), value.map(Rc::from)))
                .collect(),
        )
    }
}
