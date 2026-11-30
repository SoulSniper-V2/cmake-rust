//! Fast non-cryptographic hashing for internal memoization tables.
//!
//! CMake project files already control execution during the build, so these
//! tables are not a security boundary.  Iteration order of hash maps remains
//! unspecified; output-producing code sorts or otherwise orders its output.

use std::hash::{BuildHasherDefault, Hasher};

pub type FastBuildHasher = BuildHasherDefault<FxHasher>;
pub type FastHashMap<K, V> = std::collections::HashMap<K, V, FastBuildHasher>;
pub type FastHashSet<T> = std::collections::HashSet<T, FastBuildHasher>;

const SEED: usize = 0x51_7c_c1_b7_27_22_0a_95;

#[derive(Default)]
pub struct FxHasher {
    hash: usize,
}

impl FxHasher {
    #[inline]
    fn add(&mut self, word: usize) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash as u64
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= std::mem::size_of::<usize>() {
            let (word, rest) = bytes.split_at(std::mem::size_of::<usize>());
            self.add(usize::from_le_bytes(word.try_into().unwrap_or_default()));
            bytes = rest;
        }
        if bytes.len() >= 4 {
            let (word, rest) = bytes.split_at(4);
            self.add(u32::from_le_bytes(word.try_into().unwrap_or_default()) as usize);
            bytes = rest;
        }
        if bytes.len() >= 2 {
            let (word, rest) = bytes.split_at(2);
            self.add(u16::from_le_bytes(word.try_into().unwrap_or_default()) as usize);
            bytes = rest;
        }
        if let [byte] = bytes {
            self.add(usize::from(*byte));
        }
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.add(usize::from(value));
    }

    #[inline]
    fn write_u16(&mut self, value: u16) {
        self.add(usize::from(value));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.add(value as usize);
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.add(value as usize);
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.add(value);
    }
}
