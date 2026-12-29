//! [`Dict`] 的各类迭代器。
//!
//! 与标准库保持一致，提供 7 种视图：
//!
//! | 类型 | `Item` | 通过 |
//! |---|---|---|
//! | [`Iter`] | `(&K, &V)` | `dict.iter()` |
//! | [`IterMut`] | `(&K, &mut V)` | `dict.iter_mut()` |
//! | [`IntoIter`] | `(K, V)` | `dict.into_iter()` |
//! | [`Keys`] | `&K` | `dict.keys()` |
//! | [`Values`] | `&V` | `dict.values()` |
//! | [`ValuesMut`] | `&mut V` | `dict.values_mut()` |
//! | [`Drain`] | `(K, V)` | `dict.drain()` |
//!
//! 所有迭代器都实现了 [`ExactSizeIterator`] 与 [`DoubleEndedIterator`]，
//! 因此 `.rev()`、`.len()`、`.collect()` 都能正常工作。
//!
//! ```
//! use panda_dict::Dict;
//!
//! let mut dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
//! dict.values_mut().for_each(|v| *v *= 10);
//!
//! let mut values: Vec<i32> = dict.values().copied().collect();
//! values.sort_unstable();
//! assert_eq!(values, vec![10, 20, 30]);
//! assert_eq!(dict.iter().len(), 3);
//! ```

use std::collections::hash_map::RandomState;
use std::fmt;
use std::iter::FusedIterator;
use std::marker::PhantomData;
use std::slice;
use std::vec;

use crate::map::{Dict, Node};

/// 不可变迭代器，产出 `(&K, &V)`。
///
/// 由 [`Dict::iter`](crate::Dict::iter) 创建。
pub struct Iter<'a, K: 'a, V: 'a> {
    pub(crate) inner: slice::Iter<'a, Node<K, V>>,
}

impl<K, V> Clone for Iter<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|node| (&node.key, &node.value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for Iter<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|node| (&node.key, &node.value))
    }
}

impl<K, V> ExactSizeIterator for Iter<'_, K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for Iter<'_, K, V> {}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for Iter<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.inner.clone().map(|n| (&n.key, &n.value)))
            .finish()
    }
}

/// 可变迭代器，产出 `(&K, &mut V)`。
///
/// 由 [`Dict::iter_mut`](crate::Dict::iter_mut) 创建。
pub struct IterMut<'a, K: 'a, V: 'a> {
    pub(crate) inner: slice::IterMut<'a, Node<K, V>>,
}

impl<'a, K, V> Iterator for IterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|node| (&node.key, &mut node.value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for IterMut<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner
            .next_back()
            .map(|node| (&node.key, &mut node.value))
    }
}

impl<K, V> ExactSizeIterator for IterMut<'_, K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for IterMut<'_, K, V> {}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for IterMut<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IterMut")
            .field("remaining", &self.inner.len())
            .finish()
    }
}

/// 消费型迭代器，产出 `(K, V)`。
///
/// 由 `dict.into_iter()`（[`IntoIterator for Dict`](crate::Dict#impl-IntoIterator-for-Dict<K,+V,+S>)）创建。
pub struct IntoIter<K, V, S = RandomState> {
    pub(crate) inner: vec::IntoIter<Node<K, V>>,
    pub(crate) _marker: PhantomData<S>,
}

impl<K, V, S> Iterator for IntoIter<K, V, S> {
    type Item = (K, V);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|node| (node.key, node.value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V, S> DoubleEndedIterator for IntoIter<K, V, S> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|node| (node.key, node.value))
    }
}

impl<K, V, S> ExactSizeIterator for IntoIter<K, V, S> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V, S> FusedIterator for IntoIter<K, V, S> {}

impl<K, V, S> fmt::Debug for IntoIter<K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IntoIter")
            .field("remaining", &self.inner.len())
            .finish()
    }
}

/// 键的迭代器，产出 `&K`。
///
/// 由 [`Dict::keys`](crate::Dict::keys) 创建。
#[derive(Debug)]
pub struct Keys<'a, K: 'a, V: 'a> {
    pub(crate) inner: Iter<'a, K, V>,
}

impl<K, V> Clone for Keys<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<'a, K, V> Iterator for Keys<'a, K, V> {
    type Item = &'a K;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(k, _)| k)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for Keys<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(k, _)| k)
    }
}

impl<K, V> ExactSizeIterator for Keys<'_, K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for Keys<'_, K, V> {}

/// 值的不可变迭代器，产出 `&V`。
///
/// 由 [`Dict::values`](crate::Dict::values) 创建。
#[derive(Debug)]
pub struct Values<'a, K: 'a, V: 'a> {
    pub(crate) inner: Iter<'a, K, V>,
}

impl<K, V> Clone for Values<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<'a, K, V> Iterator for Values<'a, K, V> {
    type Item = &'a V;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(_, v)| v)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for Values<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(_, v)| v)
    }
}

impl<K, V> ExactSizeIterator for Values<'_, K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for Values<'_, K, V> {}

/// 值的可变迭代器，产出 `&mut V`。
///
/// 由 [`Dict::values_mut`](crate::Dict::values_mut) 创建。
#[derive(Debug)]
pub struct ValuesMut<'a, K: 'a, V: 'a> {
    pub(crate) inner: IterMut<'a, K, V>,
}

impl<'a, K, V> Iterator for ValuesMut<'a, K, V> {
    type Item = &'a mut V;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(_, v)| v)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for ValuesMut<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(_, v)| v)
    }
}

impl<K, V> ExactSizeIterator for ValuesMut<'_, K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for ValuesMut<'_, K, V> {}

/// draining 迭代器：把条目从字典中搬走。
///
/// 与 [`std::collections::HashMap::drain`] 一致：调用 [`Dict::drain`](crate::Dict::drain)
/// 时字典立刻在逻辑上变空，但底层节点缓冲区与桶数组已分配的**容量会保留**供后续复用。
/// 即使迭代器中途提前 `drop`，未取出的条目也只会被丢弃，不会回到字典里。
///
/// ```
/// use panda_dict::Dict;
///
/// let mut dict = Dict::from([("a", 1), ("b", 2)]);
/// let drained: Vec<(&str, i32)> = dict.drain().collect();
/// assert_eq!(drained.len(), 2);
/// assert!(dict.is_empty());
/// ```
pub struct Drain<'a, K, V, S = RandomState> {
    pub(crate) inner: vec::Drain<'a, Node<K, V>>,
    pub(crate) _marker: PhantomData<&'a mut Dict<K, V, S>>,
}

impl<K, V, S> Iterator for Drain<'_, K, V, S> {
    type Item = (K, V);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|node| (node.key, node.value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V, S> DoubleEndedIterator for Drain<'_, K, V, S> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|node| (node.key, node.value))
    }
}

impl<K, V, S> ExactSizeIterator for Drain<'_, K, V, S> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V, S> FusedIterator for Drain<'_, K, V, S> {}

impl<K, V, S> fmt::Debug for Drain<'_, K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Drain")
            .field("remaining", &self.inner.len())
            .finish()
    }
}

// 让 `Keys` / `Values` / `ValuesMut` 的 `#[derive(Debug)]` 在 K/V 没有 Debug 时也能工作：
// 派生实现会要求 K: Debug, V: Debug，这与标准库行为一致，这里不做特殊处理。
#[cfg(test)]
mod tests {
    use crate::Dict;

    #[test]
    fn iterators_are_double_ended_and_sized() {
        let dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
        assert_eq!(dict.iter().len(), 3);
        assert_eq!(dict.iter().count(), 3);
        assert_eq!(dict.keys().rev().count(), 3);
        assert_eq!(dict.values().len(), 3);
    }

    #[test]
    fn values_mut_can_transform_in_place() {
        let mut dict = Dict::from([("a", 1), ("b", 2)]);
        for v in dict.values_mut() {
            *v += 100;
        }
        let mut got: Vec<i32> = dict.values().copied().collect();
        got.sort_unstable();
        assert_eq!(got, vec![101, 102]);
    }

    #[test]
    fn iter_mut_keeps_keys_borrowed() {
        let mut dict = Dict::from([("a", 1), ("b", 2)]);
        for (k, v) in &mut dict {
            if *k == "a" {
                *v = 99;
            }
        }
        assert_eq!(dict.get("a"), Some(&99));
        assert_eq!(dict.get("b"), Some(&2));
    }

    #[test]
    fn into_iter_yields_owned_pairs() {
        let dict = Dict::from([("a", 1), ("b", 2)]);
        let mut pairs: Vec<(&str, i32)> = dict.into_iter().collect();
        pairs.sort_unstable();
        assert_eq!(pairs, vec![("a", 1), ("b", 2)]);
    }

    #[test]
    fn drain_empties_the_dict() {
        let mut dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
        let mut out: Vec<(&str, i32)> = dict.drain().collect();
        out.sort_unstable();
        assert_eq!(out, vec![("a", 1), ("b", 2), ("c", 3)]);
        assert!(dict.is_empty());
        // drain 之后仍然可用
        dict.insert("d", 4);
        assert_eq!(dict.len(), 1);
    }

    #[test]
    fn drain_moves_everything_out_upfront() {
        // 与 std::collections::HashMap::drain 一致：
        // 调用 drain() 时字典立刻变空，未消费完的条目会被丢弃而不是回到字典；
        // 已分配的桶与节点缓冲区容量保留下来供后续复用。
        let mut dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
        let before_capacity = dict.capacity();
        let before_nodes_capacity = dict.nodes.capacity();
        {
            let mut drain = dict.drain();
            assert!(drain.next().is_some());
        }
        assert_eq!(dict.len(), 0);
        assert!(dict.is_empty());
        assert_eq!(dict.capacity(), before_capacity);
        assert_eq!(dict.nodes.capacity(), before_nodes_capacity);
        // 不保留旧节点的桶链：所有键都查不到，插入后也不会撞上失效下标。
        assert!(dict.get("a").is_none());
        assert!(dict.get("b").is_none());
        assert!(dict.get("c").is_none());
        dict.insert("d", 4);
        assert_eq!(dict.get("d"), Some(&4));
    }

    #[test]
    fn drain_debug_impl_does_not_panic() {
        let mut dict = Dict::from([("a", 1)]);
        assert_ne!(format!("{:?}", dict.drain()), "");
    }

    #[test]
    fn debug_impls_do_not_panic() {
        let dict = Dict::from([("a", 1)]);
        assert_ne!(format!("{:?}", dict.iter()), "");
        assert_ne!(format!("{:?}", dict.keys()), "");
        assert_ne!(format!("{:?}", dict.values()), "");
        assert_ne!(format!("{:?}", dict.clone().into_iter()), "");
    }
}
