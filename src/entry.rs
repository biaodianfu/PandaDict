//! 原地修改字典的 Entry API。
//!
//! 典型场景是「读 → 判断 → 写」，比如计数器累加。
//! 朴素写法需要两次哈希查找（`get` 一次、`insert` 一次），
//! 而 Entry API 只查找一次。
//!
//! ```
//! use panda_dict::Dict;
//!
//! let words = ["a", "b", "a", "c", "a"];
//! let mut counter: Dict<&str, usize> = Dict::new();
//! for w in words {
//!     *counter.entry(w).or_insert(0) += 1; // 只查一次哈希
//! }
//! assert_eq!(counter["a"], 3);
//! assert_eq!(counter["b"], 1);
//! ```

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hash};
use std::mem;

use crate::map::{as_index, Dict, Node};

/// 一个键值对在字典中的「槽位」视图：要么已被占用，要么空闲。
///
/// 由 [`Dict::entry`] 创建。
///
/// ```
/// use panda_dict::Dict;
///
/// let mut dict: Dict<&str, i32> = Dict::new();
/// let entry = dict.entry("answer");
/// assert_eq!(entry.key(), &"answer");
/// entry.or_insert(42);
/// assert_eq!(dict["answer"], 42);
/// ```
pub enum Entry<'a, K, V, S = RandomState> {
    /// 键已存在，槽位被占用。
    Occupied(OccupiedEntry<'a, K, V, S>),
    /// 键不存在，槽位空闲。
    Vacant(VacantEntry<'a, K, V, S>),
}

/// 已被占用的槽位，可以读取、修改或删除其中的值。
pub struct OccupiedEntry<'a, K, V, S = RandomState> {
    pub(crate) dict: &'a mut Dict<K, V, S>,
    pub(crate) index: usize,
    pub(crate) hash: u64,
}

/// 空闲的槽位，可以插入新值。
pub struct VacantEntry<'a, K, V, S = RandomState> {
    pub(crate) dict: &'a mut Dict<K, V, S>,
    pub(crate) key: K,
    pub(crate) hash: u64,
}

impl<'a, K, V, S> Entry<'a, K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
{
    /// 若键不存在则插入默认值，最终返回值的可变引用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<&str, i32> = Dict::new();
    /// dict.entry("a").or_insert(1);
    /// dict.entry("a").or_insert(99); // 已存在，不覆盖
    /// assert_eq!(dict["a"], 1);
    /// ```
    pub fn or_insert(self, default: V) -> &'a mut V {
        match self {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(default),
        }
    }

    /// 若键不存在则用闭包生成值并插入。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<&str, Vec<i32>> = Dict::new();
    /// dict.entry("a").or_insert_with(Vec::new).push(1);
    /// dict.entry("a").or_insert_with(Vec::new).push(2);
    /// assert_eq!(dict["a"], vec![1, 2]);
    /// ```
    pub fn or_insert_with<F: FnOnce() -> V>(self, default: F) -> &'a mut V {
        match self {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(default()),
        }
    }

    /// 若键不存在则用「以键为参数」的闭包生成值并插入。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<&str, String> = Dict::new();
    /// dict.entry("a").or_insert_with_key(|k| k.to_uppercase());
    /// assert_eq!(dict["a"], "A");
    /// ```
    pub fn or_insert_with_key<F: FnOnce(&K) -> V>(self, default: F) -> &'a mut V {
        match self {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let value = default(entry.key());
                entry.insert(value)
            }
        }
    }

    /// 若键已被占用，则先用闭包修改它，再把槽位交还（便于链式调用）。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<&str, i32> = Dict::new();
    /// dict.entry("a").and_modify(|v| *v += 1).or_insert(10);
    /// assert_eq!(dict["a"], 10);
    /// dict.entry("a").and_modify(|v| *v += 1).or_insert(10);
    /// assert_eq!(dict["a"], 11);
    /// ```
    #[must_use]
    pub fn and_modify<F: FnOnce(&mut V)>(self, f: F) -> Self {
        match self {
            Entry::Occupied(mut entry) => {
                f(entry.get_mut());
                Entry::Occupied(entry)
            }
            Entry::Vacant(entry) => Entry::Vacant(entry),
        }
    }

    /// 返回该槽位对应的键。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.entry("a").key(), &"a");
    /// assert_eq!(dict.entry("b").key(), &"b");
    /// ```
    #[must_use]
    pub fn key(&self) -> &K {
        match self {
            Entry::Occupied(entry) => entry.key(),
            Entry::Vacant(entry) => entry.key(),
        }
    }
}

impl<'a, K, V, S> Entry<'a, K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
    V: Default,
{
    /// 若键不存在则插入 `V::default()`。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<&str, Vec<i32>> = Dict::new();
    /// dict.entry("a").or_default().push(7);
    /// assert_eq!(dict["a"], vec![7]);
    /// ```
    pub fn or_default(self) -> &'a mut V {
        match self {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(V::default()),
        }
    }
}

impl<'a, K, V, S> OccupiedEntry<'a, K, V, S> {
    /// 返回该槽位中的键。
    #[must_use]
    pub fn key(&self) -> &K {
        &self.dict.nodes[self.index].key
    }

    /// 返回值的不可变引用。
    #[must_use]
    pub fn get(&self) -> &V {
        &self.dict.nodes[self.index].value
    }

    /// 返回值的可变引用。
    ///
    /// ```
    /// use panda_dict::{Dict, Entry};
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// match dict.entry("a") {
    ///     Entry::Occupied(mut e) => *e.get_mut() += 41,
    ///     Entry::Vacant(_) => unreachable!(),
    /// }
    /// assert_eq!(dict["a"], 42);
    /// ```
    pub fn get_mut(&mut self) -> &mut V {
        &mut self.dict.nodes[self.index].value
    }

    /// 把值转换为 `&'a mut V`，生命周期脱离 Entry 本身。
    #[must_use]
    pub fn into_mut(self) -> &'a mut V {
        &mut self.dict.nodes[self.index].value
    }

    /// 覆盖值并返回旧值。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// match dict.entry("a") {
    ///     panda_dict::Entry::Occupied(mut e) => assert_eq!(e.insert(9), 1),
    ///     panda_dict::Entry::Vacant(_) => unreachable!(),
    /// }
    /// assert_eq!(dict["a"], 9);
    /// ```
    pub fn insert(&mut self, value: V) -> V {
        mem::replace(self.get_mut(), value)
    }

    /// 从字典中删除该条目并返回其值。
    ///
    /// ```
    /// use panda_dict::{Dict, Entry};
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// let removed = match dict.entry("a") {
    ///     Entry::Occupied(e) => e.remove(),
    ///     Entry::Vacant(_) => unreachable!(),
    /// };
    /// assert_eq!(removed, 1);
    /// assert!(dict.is_empty());
    /// ```
    #[must_use]
    pub fn remove(self) -> V {
        self.remove_entry().1
    }

    /// 从字典中删除该条目并返回完整的键值对。
    #[must_use]
    pub fn remove_entry(self) -> (K, V) {
        self.dict.remove_node_at(self.index, self.hash)
    }
}

impl<'a, K, V, S> VacantEntry<'a, K, V, S> {
    /// 返回即将插入的键。
    #[must_use]
    pub fn key(&self) -> &K {
        &self.key
    }

    /// 交出键的所有权（放弃插入）。
    #[must_use]
    pub fn into_key(self) -> K {
        self.key
    }

    /// 插入值，返回其可变引用。
    ///
    /// ```
    /// use panda_dict::{Dict, Entry};
    ///
    /// let mut dict: Dict<&str, i32> = Dict::new();
    /// match dict.entry("a") {
    ///     Entry::Vacant(e) => {
    ///         assert_eq!(*e.insert(5), 5);
    ///     }
    ///     Entry::Occupied(_) => unreachable!(),
    /// }
    /// ```
    pub fn insert(self, value: V) -> &'a mut V
    where
        K: Hash + Eq,
        S: BuildHasher,
    {
        let hash = self.hash;
        let dict = self.dict;
        dict.ensure_one_slot();
        let bucket = dict.bucket_index(hash);
        let index = as_index(dict.nodes.len());
        dict.nodes.push(Node {
            hash,
            key: self.key,
            value,
            next: dict.buckets[bucket],
        });
        dict.buckets[bucket] = index;
        let last = dict.nodes.len() - 1;
        &mut dict.nodes[last].value
    }
}

impl<K: fmt::Debug, V: fmt::Debug, S> fmt::Debug for Entry<'_, K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Entry::Occupied(entry) => f
                .debug_struct("Entry::Occupied")
                .field("key", entry.key())
                .field("value", entry.get())
                .finish(),
            Entry::Vacant(entry) => f
                .debug_struct("Entry::Vacant")
                .field("key", entry.key())
                .finish(),
        }
    }
}

impl<K: fmt::Debug, V: fmt::Debug, S> fmt::Debug for OccupiedEntry<'_, K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OccupiedEntry")
            .field("key", self.key())
            .field("value", self.get())
            .finish()
    }
}

impl<K: fmt::Debug, V, S> fmt::Debug for VacantEntry<'_, K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VacantEntry")
            .field("key", self.key())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dict;

    #[test]
    fn or_insert_does_not_overwrite() {
        let mut dict: Dict<&str, i32> = Dict::new();
        assert_eq!(*dict.entry("a").or_insert(1), 1);
        assert_eq!(*dict.entry("a").or_insert(2), 1);
        assert_eq!(dict.len(), 1);
    }

    #[test]
    fn or_insert_with_and_with_key() {
        let mut dict: Dict<String, String> = Dict::new();
        dict.entry("a".to_string())
            .or_insert_with(|| "generated".to_string());
        dict.entry("b".to_string())
            .or_insert_with_key(|k| k.to_uppercase());
        assert_eq!(dict.get("a").unwrap(), "generated");
        assert_eq!(dict.get("b").unwrap(), "B");
    }

    #[test]
    fn or_default_appends() {
        let mut dict: Dict<&str, Vec<i32>> = Dict::new();
        dict.entry("a").or_default().push(1);
        dict.entry("a").or_default().push(2);
        assert_eq!(dict["a"], vec![1, 2]);
    }

    #[test]
    fn and_modify_only_touches_occupied_entries() {
        let mut dict: Dict<&str, i32> = Dict::new();
        dict.entry("a").and_modify(|v| *v += 1).or_insert(1);
        assert_eq!(dict["a"], 1);
        dict.entry("a").and_modify(|v| *v += 1).or_insert(1);
        assert_eq!(dict["a"], 2);
    }

    #[test]
    fn occupied_entry_read_write_remove() {
        let mut dict = Dict::from([("a", 1), ("b", 2)]);
        match dict.entry("a") {
            Entry::Occupied(mut e) => {
                assert_eq!(e.key(), &"a");
                assert_eq!(e.get(), &1);
                assert_eq!(e.insert(10), 1);
                assert_eq!(e.get(), &10);
                *e.get_mut() += 1;
            }
            Entry::Vacant(_) => panic!("应命中已占用槽位"),
        }
        assert_eq!(dict["a"], 11);

        match dict.entry("a") {
            Entry::Occupied(e) => assert_eq!(e.remove(), 11),
            Entry::Vacant(_) => panic!("应命中已占用槽位"),
        }
        assert_eq!(dict.len(), 1);
    }

    #[test]
    fn occupied_entry_remove_entry_returns_pair() {
        let mut dict = Dict::from([("a", 1)]);
        match dict.entry("a") {
            Entry::Occupied(e) => assert_eq!(e.remove_entry(), ("a", 1)),
            Entry::Vacant(_) => panic!("应命中已占用槽位"),
        }
        assert!(dict.is_empty());
    }

    #[test]
    fn occupied_entry_into_mut_outlives_the_entry() {
        let mut dict: Dict<&str, i32> = Dict::new();
        let value: &mut i32 = match dict.entry("a") {
            Entry::Vacant(e) => e.insert(0),
            Entry::Occupied(e) => e.into_mut(),
        };
        // 写入的引用生命周期已经脱离 Entry，可以持续使用
        *value = 42;
        assert_eq!(dict["a"], 42);
    }

    #[test]
    fn vacant_entry_key_and_into_key() {
        let mut dict: Dict<&str, i32> = Dict::new();
        match dict.entry("a") {
            Entry::Vacant(e) => {
                assert_eq!(e.key(), &"a");
                assert_eq!(e.into_key(), "a");
            }
            Entry::Occupied(_) => panic!("应命中空闲槽位"),
        }
        assert!(dict.is_empty());
    }

    #[test]
    fn entry_insertion_triggers_resize_correctly() {
        let mut dict: Dict<i32, i32> = Dict::new();
        for i in 0..100 {
            *dict.entry(i).or_insert(0) += 1;
        }
        assert_eq!(dict.len(), 100);
        for i in 0..100 {
            assert_eq!(dict.get(&i), Some(&1));
        }
    }

    #[test]
    fn entry_key_is_available_for_both_variants() {
        let mut dict = Dict::from([("a", 1)]);
        assert_eq!(dict.entry("a").key(), &"a");
        assert_eq!(dict.entry("z").key(), &"z");
    }
}
