//! 基于有序数组实现的字典 [`OrderedDict`]。
//!
//! 与哈希字典 [`Dict`](crate::Dict) 的取舍：
//!
//! | 维度 | [`Dict`](crate::Dict) | [`OrderedDict`] |
//! |---|---|---|
//! | 键的约束 | `Eq + Hash` | `Ord` |
//! | 查找 | 均摊 O(1) | O(log n) |
//! | 插入 | 均摊 O(1) | O(n)（需要搬移元素） |
//! | 遍历顺序 | 不确定 | **按键升序** |
//! | 额外能力 | — | 区间查询、最值、排名、分位 |
//!
//! 因此：写多读少且需要排序/区间/最值时用 `OrderedDict`；
//! 大规模随机读写用 `Dict`。
//!
//! ```
//! use panda_dict::OrderedDict;
//!
//! let mut scores = OrderedDict::new();
//! scores.insert("bob", 80);
//! scores.insert("alice", 95);
//! scores.insert("carol", 88);
//!
//! // 遍历顺序始终是键的升序
//! let names: Vec<&str> = scores.keys().copied().collect();
//! assert_eq!(names, vec!["alice", "bob", "carol"]);
//!
//! // min / max 比较的是「键」，而不是值
//! assert_eq!(scores.min().unwrap(), (&"alice", &95));
//! assert_eq!(scores.max().unwrap(), (&"carol", &88));
//! ```

use std::borrow::Borrow;
use std::fmt;
use std::mem;
use std::ops::{Bound, RangeBounds};

use crate::error::{DictError, DictResult};
use crate::traits::Dictionary;

/// 一个按键升序维护的泛型字典。
///
/// 内部是一个紧凑的 `Vec<(K, V)>`：查找用二分，插入/删除用 `Vec::insert`/`Vec::remove`。
/// 由于数据完全连续，遍历时的缓存命中率极高，非常适合「小字典 + 高频遍历」的场景。
///
/// # 泛型参数
///
/// * `K` —— 键类型，要求 [`Ord`]。
/// * `V` —— 值类型，无任何约束。
///
/// # 示例
///
/// ```
/// use panda_dict::OrderedDict;
///
/// let dict = OrderedDict::from([(3, "c"), (1, "a"), (2, "b")]);
/// // 遍历按 1, 2, 3 排序
/// assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
/// ```
#[derive(Clone)]
pub struct OrderedDict<K, V> {
    items: Vec<(K, V)>,
}

impl<K, V> OrderedDict<K, V> {
    /// 创建一个空的有序字典。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict: OrderedDict<i32, i32> = OrderedDict::new();
    /// assert!(dict.is_empty());
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// 创建一个带有初始容量的有序字典。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict: OrderedDict<i32, i32> = OrderedDict::with_capacity(10);
    /// assert!(dict.capacity() >= 10);
    /// ```
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            items: Vec::with_capacity(capacity),
        }
    }

    /// 从键值对**批量**构建有序字典（内部排序 + 按 key 去重），重复键保留**最后一次**出现的值。
    ///
    /// 逐条 [`OrderedDict::insert`] 用 `Vec::insert` 维持有序，单次 O(n)；
    /// 构建 N 个词头的索引就是 O(N²)。实测 180 MB 的 `TLD.mdx` 因此打开
    /// 超过 27 分钟——批量排序把它降到 O(N log N)。
    ///
    /// 重复 key 以输入中**最后一条**为准，与逐条 [`OrderedDict::insert`]、
    /// [`Extend`]、[`FromIterator`] 和 [`OrderedDict::append`] 的「后写覆盖先写」
    /// 语义一致。排序是稳定的，因此同一键的多个条目会保持输入中的相对顺序。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let d = OrderedDict::from_vec(vec![(2, "b"), (1, "a"), (3, "c")]);
    /// assert_eq!(d.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    /// ```
    #[must_use]
    pub fn from_vec(mut items: Vec<(K, V)>) -> Self
    where
        K: Ord,
    {
        items.sort_by(|a, b| a.0.cmp(&b.0));
        // 稳定排序后相等的键紧挨在一起。这里显式做原地去重：
        // 遇到重复键时把后出现的值换到已保留的位置，再丢弃旧值，
        // 从而保证与逐条 insert 一样「最后一次写入生效」。
        let mut write = 0usize;
        for read in 0..items.len() {
            if write > 0 && items[write - 1].0.cmp(&items[read].0) == std::cmp::Ordering::Equal {
                items.swap(write - 1, read);
            } else {
                if write != read {
                    items.swap(write, read);
                }
                write += 1;
            }
        }
        items.truncate(write);
        Self { items }
    }

    /// 返回条目数量。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(1, "a")]);
    /// assert_eq!(dict.len(), 1);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// 判断是否为空。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict: OrderedDict<i32, i32> = OrderedDict::new();
    /// assert!(dict.is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 返回无需重新分配即可容纳的条目数量。
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.items.capacity()
    }

    /// 预留容量。
    pub fn reserve(&mut self, additional: usize) {
        self.items.reserve(additional);
    }

    /// 收缩容量到刚好容纳当前条目。
    pub fn shrink_to_fit(&mut self) {
        self.items.shrink_to_fit();
    }

    /// 清空所有条目（保留容量）。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(1, "a")]);
    /// dict.clear();
    /// assert!(dict.is_empty());
    /// ```
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// 遍历所有 `(&K, &V)`，顺序为键的升序。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(2, "b"), (1, "a")]);
    /// let pairs: Vec<(&i32, &&str)> = dict.iter().collect();
    /// assert_eq!(pairs[0].0, &1);
    /// ```
    #[must_use]
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter {
            inner: self.items.iter(),
        }
    }

    /// 可变遍历所有 `(&K, &mut V)`，顺序为键的升序。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(1, 10), (2, 20)]);
    /// for (_, v) in dict.iter_mut() {
    ///     *v *= 2;
    /// }
    /// assert_eq!(dict.get(&2), Some(&40));
    /// ```
    #[must_use]
    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        IterMut {
            inner: self.items.iter_mut(),
        }
    }

    /// 升序遍历所有键。
    #[must_use]
    pub fn keys(&self) -> Keys<'_, K, V> {
        Keys { inner: self.iter() }
    }

    /// 按键升序遍历所有值的不可变引用。
    #[must_use]
    pub fn values(&self) -> Values<'_, K, V> {
        Values { inner: self.iter() }
    }

    /// 按键升序遍历所有值的可变引用。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(1, 1), (2, 2)]);
    /// for v in dict.values_mut() {
    ///     *v += 1;
    /// }
    /// assert_eq!(dict.values().copied().collect::<Vec<_>>(), vec![2, 3]);
    /// ```
    #[must_use]
    pub fn values_mut(&mut self) -> ValuesMut<'_, K, V> {
        ValuesMut {
            inner: self.iter_mut(),
        }
    }

    /// 二分查找键的位置，返回 `Ok(index)` 或 `Err(插入点)`。
    fn position<Q>(&self, key: &Q) -> Result<usize, usize>
    where
        K: Borrow<Q> + Ord,
        Q: Ord + ?Sized,
    {
        self.items.binary_search_by(|(k, _)| k.borrow().cmp(key))
    }
}

impl<K, V> OrderedDict<K, V>
where
    K: Ord,
{
    /// 插入或覆盖一个键值对，返回被覆盖的旧值。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::new();
    /// assert_eq!(dict.insert(1, "a"), None);
    /// assert_eq!(dict.insert(1, "A"), Some("a"));
    /// ```
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        match self.position(&key) {
            Ok(index) => Some(mem::replace(&mut self.items[index].1, value)),
            Err(index) => {
                self.items.insert(index, (key, value));
                None
            }
        }
    }

    /// 仅当键不存在时插入，返回新值的可变引用。
    ///
    /// # 错误
    ///
    /// * [`DictError::KeyAlreadyExists`] —— 键已存在。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::new();
    /// assert_eq!(dict.try_insert(1, "a").map(|v| *v), Ok("a"));
    /// assert!(dict.try_insert(1, "b").is_err());
    /// ```
    pub fn try_insert(&mut self, key: K, value: V) -> DictResult<&mut V>
    where
        K: fmt::Debug,
    {
        match self.position(&key) {
            Ok(index) => Err(DictError::key_already_exists(&self.items[index].0)),
            Err(index) => {
                self.items.insert(index, (key, value));
                Ok(&mut self.items[index].1)
            }
        }
    }

    /// 删除并返回键对应的值。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(1, "a")]);
    /// assert_eq!(dict.remove(&1), Some("a"));
    /// assert_eq!(dict.remove(&1), None);
    /// ```
    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        match self.position(key) {
            Ok(index) => Some(self.items.remove(index).1),
            Err(_) => None,
        }
    }

    /// 删除并返回完整的键值对。
    #[must_use]
    pub fn remove_entry<Q>(&mut self, key: &Q) -> Option<(K, V)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        match self.position(key) {
            Ok(index) => Some(self.items.remove(index)),
            Err(_) => None,
        }
    }

    /// 删除并返回键对应的值，键不存在时返回错误。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(1, "a")]);
    /// assert_eq!(dict.take(&1).unwrap(), "a");
    /// assert!(dict.take(&1).is_err());
    /// ```
    pub fn take<Q>(&mut self, key: &Q) -> DictResult<V>
    where
        K: Borrow<Q> + fmt::Debug,
        Q: Ord + fmt::Debug + ?Sized,
    {
        self.remove(key)
            .ok_or_else(|| DictError::key_not_found(key, self.len()))
    }

    /// 就地把已有键的值替换为 `value` 并返回旧值。
    ///
    /// # 错误
    ///
    /// * [`DictError::KeyNotFound`] —— 键不存在。
    pub fn replace<Q>(&mut self, key: &Q, value: V) -> DictResult<V>
    where
        K: Borrow<Q> + fmt::Debug,
        Q: Ord + fmt::Debug + ?Sized,
    {
        match self.position(key) {
            Ok(index) => Ok(mem::replace(&mut self.items[index].1, value)),
            Err(_) => Err(DictError::key_not_found(key, self.len())),
        }
    }

    /// 用闭包就地更新已有键的值。
    ///
    /// # 错误
    ///
    /// * [`DictError::KeyNotFound`] —— 键不存在。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([("a", 1)]);
    /// dict.update("a", |v| *v += 1).unwrap();
    /// assert_eq!(dict.get("a"), Some(&2));
    /// ```
    pub fn update<Q, F>(&mut self, key: &Q, f: F) -> DictResult<()>
    where
        K: Borrow<Q> + fmt::Debug,
        Q: Ord + fmt::Debug + ?Sized,
        F: FnOnce(&mut V),
    {
        match self.position(key) {
            Ok(index) => {
                f(&mut self.items[index].1);
                Ok(())
            }
            Err(_) => Err(DictError::key_not_found(key, self.len())),
        }
    }

    /// 获取值的不可变引用。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(1, "a")]);
    /// assert_eq!(dict.get(&1), Some(&"a"));
    /// assert_eq!(dict.get(&2), None);
    /// ```
    #[must_use]
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.position(key).ok().map(|index| &self.items[index].1)
    }

    /// 可失败版本的 [`OrderedDict::get`]。
    ///
    /// ```
    /// use panda_dict::{DictError, OrderedDict};
    ///
    /// let dict = OrderedDict::from([(1, "a")]);
    /// assert_eq!(dict.try_get(&1).unwrap(), &"a");
    /// assert!(matches!(dict.try_get(&2), Err(DictError::KeyNotFound { .. })));
    /// ```
    pub fn try_get<Q>(&self, key: &Q) -> DictResult<&V>
    where
        K: Borrow<Q> + fmt::Debug,
        Q: Ord + fmt::Debug + ?Sized,
    {
        self.get(key)
            .ok_or_else(|| DictError::key_not_found(key, self.len()))
    }

    /// 获取值的可变引用。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(1, "a")]);
    /// *dict.get_mut(&1).unwrap() = "A";
    /// assert_eq!(dict.get(&1), Some(&"A"));
    /// ```
    #[must_use]
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        match self.position(key) {
            Ok(index) => Some(&mut self.items[index].1),
            Err(_) => None,
        }
    }

    /// 判断是否包含指定键。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(1, "a")]);
    /// assert!(dict.contains_key(&1));
    /// assert!(!dict.contains_key(&9));
    /// ```
    #[must_use]
    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.position(key).is_ok()
    }

    /// 获取键与值的引用对。
    #[must_use]
    pub fn get_key_value<Q>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.position(key)
            .ok()
            .map(|index| (&self.items[index].0, &self.items[index].1))
    }

    /// 返回最小的键值对。
    ///
    /// # 错误
    ///
    /// * [`DictError::EmptyDict`] —— 字典为空。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(3, "c"), (1, "a")]);
    /// assert_eq!(dict.min().unwrap(), (&1, &"a"));
    /// ```
    pub fn min(&self) -> DictResult<(&K, &V)> {
        self.items
            .first()
            .map(|(k, v)| (k, v))
            .ok_or_else(|| DictError::empty_dict("min"))
    }

    /// 返回最大的键值对。
    ///
    /// # 错误
    ///
    /// * [`DictError::EmptyDict`] —— 字典为空。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(3, "c"), (1, "a")]);
    /// assert_eq!(dict.max().unwrap(), (&3, &"c"));
    /// ```
    pub fn max(&self) -> DictResult<(&K, &V)> {
        self.items
            .last()
            .map(|(k, v)| (k, v))
            .ok_or_else(|| DictError::empty_dict("max"))
    }

    /// 返回最小/最大键值对（不报错版本）。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let empty: OrderedDict<i32, i32> = OrderedDict::new();
    /// assert_eq!(empty.first_key_value(), None);
    /// assert_eq!(empty.last_key_value(), None);
    /// ```
    #[must_use]
    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        self.items.first().map(|(k, v)| (k, v))
    }

    /// 返回最大的键值对（不报错版本）。
    #[must_use]
    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        self.items.last().map(|(k, v)| (k, v))
    }

    /// 弹出最小的键值对。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(2, "b"), (1, "a")]);
    /// assert_eq!(dict.pop_first(), Some((1, "a")));
    /// assert_eq!(dict.len(), 1);
    /// ```
    pub fn pop_first(&mut self) -> Option<(K, V)> {
        if self.is_empty() {
            None
        } else {
            Some(self.items.remove(0))
        }
    }

    /// 弹出最大的键值对。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(2, "b"), (1, "a")]);
    /// assert_eq!(dict.pop_last(), Some((2, "b")));
    /// ```
    pub fn pop_last(&mut self) -> Option<(K, V)> {
        self.items.pop()
    }

    /// 返回 `<= key` 的最大键值对（前驱）。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(1, "a"), (3, "c"), (5, "e")]);
    /// assert_eq!(dict.floor_key_value(&4), Some((&3, &"c")));
    /// assert_eq!(dict.floor_key_value(&1), Some((&1, &"a")));
    /// assert_eq!(dict.floor_key_value(&0), None);
    /// ```
    #[must_use]
    pub fn floor_key_value<Q>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        match self.position(key) {
            Ok(index) => Some((&self.items[index].0, &self.items[index].1)),
            Err(0) => None,
            Err(index) => Some((&self.items[index - 1].0, &self.items[index - 1].1)),
        }
    }

    /// 返回 `>= key` 的最小键值对（后继）。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([(1, "a"), (3, "c"), (5, "e")]);
    /// assert_eq!(dict.ceil_key_value(&2), Some((&3, &"c")));
    /// assert_eq!(dict.ceil_key_value(&6), None);
    /// ```
    #[must_use]
    pub fn ceil_key_value<Q>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        match self.position(key) {
            Ok(index) => Some((&self.items[index].0, &self.items[index].1)),
            Err(index) if index < self.items.len() => {
                Some((&self.items[index].0, &self.items[index].1))
            }
            Err(_) => None,
        }
    }

    /// 返回键在升序序列中的排名（从 0 开始）；不存在则返回 `None`。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let dict = OrderedDict::from([("a", 1), ("b", 2), ("c", 3)]);
    /// assert_eq!(dict.rank("c"), Some(2));
    /// assert_eq!(dict.rank("z"), None);
    /// ```
    #[must_use]
    pub fn rank<Q>(&self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.position(key).ok()
    }

    /// 按下标随机访问第 `index` 个键值对。
    ///
    /// # 错误
    ///
    /// * [`DictError::IndexOutOfBounds`] —— 下标越界。
    ///
    /// ```
    /// use panda_dict::{DictError, OrderedDict};
    ///
    /// let dict = OrderedDict::from([(1, "a"), (2, "b")]);
    /// assert_eq!(dict.get_index(1).unwrap(), (&2, &"b"));
    /// assert!(matches!(
    ///     dict.get_index(9),
    ///     Err(DictError::IndexOutOfBounds { .. })
    /// ));
    /// ```
    pub fn get_index(&self, index: usize) -> DictResult<(&K, &V)> {
        self.items
            .get(index)
            .map(|(k, v)| (k, v))
            .ok_or_else(|| DictError::index_out_of_bounds(index, self.len()))
    }

    /// 返回键所在的区间切片，语义与 [`RangeBounds`] 一致。
    ///
    /// 与 [`BTreeMap::range`](std::collections::BTreeMap::range) 类似，
    /// 但这里直接返回切片，因此是零拷贝的。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    /// use std::ops::Bound;
    ///
    /// let dict = OrderedDict::from([(1, "a"), (2, "b"), (3, "c"), (4, "d")]);
    /// let slice = dict.range(2..=3);
    /// assert_eq!(slice.len(), 2);
    /// assert_eq!(slice[0].0, 2);
    /// assert_eq!(dict.range((Bound::Excluded(&1), Bound::Unbounded)).len(), 3);
    /// ```
    #[must_use]
    pub fn range<Q, R>(&self, range: R) -> &[(K, V)]
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
        R: RangeBounds<Q>,
    {
        // `position` 返回 Ok(命中下标) 或 Err(插入点)。
        // 对「闭下界」与「开上界」而言，两种情况取到的下标恰好相同，故可直接合并。
        let start = match range.start_bound() {
            Bound::Included(key) => self.position(key).unwrap_or_else(|index| index),
            Bound::Excluded(key) => match self.position(key) {
                Ok(index) => index + 1,
                Err(index) => index,
            },
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(key) => match self.position(key) {
                Ok(index) => index + 1,
                Err(index) => index,
            },
            Bound::Excluded(key) => self.position(key).unwrap_or_else(|index| index),
            Bound::Unbounded => self.items.len(),
        };
        if start >= end || start > self.items.len() {
            return &[];
        }
        &self.items[start..end.min(self.items.len())]
    }

    /// 保留满足谓词的条目。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut dict = OrderedDict::from([(1, 10), (2, 20), (3, 30)]);
    /// dict.retain(|k, _| *k % 2 == 1);
    /// assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![1, 3]);
    /// ```
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&K, &mut V) -> bool,
    {
        self.items.retain_mut(|(k, v)| f(k, v));
    }

    /// 把另一个有序字典的内容合并进来，冲突时以 `other` 为准。
    ///
    /// ```
    /// use panda_dict::OrderedDict;
    ///
    /// let mut a = OrderedDict::from([(1, "a"), (2, "b")]);
    /// let b = OrderedDict::from([(2, "B"), (3, "c")]);
    /// a.append(b);
    /// assert_eq!(a.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    /// assert_eq!(a.get(&2), Some(&"B"));
    /// ```
    pub fn append(&mut self, other: Self) {
        // 两个有序序列直接拼接后再批量排序去重：`other` 排在后面，
        // 因此同键冲突时保留的正是 `other` 的值（与逐条 insert 一致），
        // 但同时避免了对每个条目做一次 O(n) 的 Vec::insert。
        let mut items = mem::take(&mut self.items);
        items.extend(other.items);
        *self = Self::from_vec(items);
    }
}

// ---------------------------------------------------------------------------
// 迭代器
// ---------------------------------------------------------------------------

/// 有序字典的不可变迭代器（键升序）。
pub struct Iter<'a, K: 'a, V: 'a> {
    inner: std::slice::Iter<'a, (K, V)>,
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
        self.inner.next().map(|(k, v)| (k, v))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for Iter<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(k, v)| (k, v))
    }
}

impl<K, V> ExactSizeIterator for Iter<'_, K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> std::iter::FusedIterator for Iter<'_, K, V> {}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for Iter<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.inner.clone()).finish()
    }
}

/// 有序字典的可变迭代器（键升序）。
pub struct IterMut<'a, K: 'a, V: 'a> {
    inner: std::slice::IterMut<'a, (K, V)>,
}

impl<'a, K, V> Iterator for IterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(k, v)| (&*k, v))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for IterMut<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(k, v)| (&*k, v))
    }
}

impl<K, V> ExactSizeIterator for IterMut<'_, K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> std::iter::FusedIterator for IterMut<'_, K, V> {}

impl<K, V> fmt::Debug for IterMut<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IterMut")
            .field("remaining", &self.inner.len())
            .finish()
    }
}

/// 有序字典的消费型迭代器（键升序）。
pub struct IntoIter<K, V> {
    inner: std::vec::IntoIter<(K, V)>,
}

impl<K, V> Iterator for IntoIter<K, V> {
    type Item = (K, V);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for IntoIter<K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back()
    }
}

impl<K, V> ExactSizeIterator for IntoIter<K, V> {
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> std::iter::FusedIterator for IntoIter<K, V> {}

/// 有序字典的键迭代器（升序）。
#[derive(Debug)]
pub struct Keys<'a, K: 'a, V: 'a> {
    inner: Iter<'a, K, V>,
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

impl<K, V> std::iter::FusedIterator for Keys<'_, K, V> {}

/// 有序字典的值迭代器（按键升序）。
#[derive(Debug)]
pub struct Values<'a, K: 'a, V: 'a> {
    inner: Iter<'a, K, V>,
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

impl<K, V> std::iter::FusedIterator for Values<'_, K, V> {}

/// 有序字典的值可变迭代器（按键升序）。
#[derive(Debug)]
pub struct ValuesMut<'a, K: 'a, V: 'a> {
    inner: IterMut<'a, K, V>,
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

impl<K, V> std::iter::FusedIterator for ValuesMut<'_, K, V> {}

// ---------------------------------------------------------------------------
// trait 实现
// ---------------------------------------------------------------------------

impl<K, V> Dictionary<K, V> for OrderedDict<K, V>
where
    K: Ord,
{
    type Iter<'a>
        = Iter<'a, K, V>
    where
        Self: 'a,
        K: 'a,
        V: 'a;

    fn len(&self) -> usize {
        self.items.len()
    }

    fn contains_key(&self, key: &K) -> bool {
        OrderedDict::contains_key(self, key)
    }

    fn get(&self, key: &K) -> Option<&V> {
        OrderedDict::get(self, key)
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        OrderedDict::get_mut(self, key)
    }

    fn insert(&mut self, key: K, value: V) -> Option<V> {
        OrderedDict::insert(self, key, value)
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        OrderedDict::remove(self, key)
    }

    fn clear(&mut self) {
        OrderedDict::clear(self);
    }

    fn iter(&self) -> Self::Iter<'_> {
        OrderedDict::iter(self)
    }
}

impl<K, V> Default for OrderedDict<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for OrderedDict<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K, V> PartialEq for OrderedDict<K, V>
where
    K: Ord + PartialEq,
    V: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl<K, V> Eq for OrderedDict<K, V>
where
    K: Ord + Eq,
    V: Eq,
{
}

impl<K, V> IntoIterator for OrderedDict<K, V> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            inner: self.items.into_iter(),
        }
    }
}

impl<'a, K, V> IntoIterator for &'a OrderedDict<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K, V> IntoIterator for &'a mut OrderedDict<K, V> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<K: Ord, V> Extend<(K, V)> for OrderedDict<K, V> {
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, iter: T) {
        // 把已有条目放在前面，新迭代器放在后面；from_vec 保留最后一次出现的值，
        // 所以已有键会被新值覆盖，重复的新键也以最后一条为准。
        let mut items = mem::take(&mut self.items);
        items.extend(iter);
        *self = Self::from_vec(items);
    }
}

impl<K: Ord, V> FromIterator<(K, V)> for OrderedDict<K, V> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
        // 先收集再一次排序去重，整体 O(n log n)，避免逐个 Vec::insert 的 O(n²)。
        Self::from_vec(iter.into_iter().collect())
    }
}

impl<K: Ord, V, const N: usize> From<[(K, V); N]> for OrderedDict<K, V> {
    fn from(array: [(K, V); N]) -> Self {
        array.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iteration_is_sorted_by_key() {
        let dict: OrderedDict<i32, i32> = [(5, 5), (1, 1), (3, 3)].into_iter().collect();
        let keys: Vec<i32> = dict.keys().copied().collect();
        assert_eq!(keys, vec![1, 3, 5]);
    }

    #[test]
    fn insert_overwrites_and_keeps_order() {
        let mut dict = OrderedDict::new();
        assert_eq!(dict.insert(2, "b"), None);
        assert_eq!(dict.insert(1, "a"), None);
        assert_eq!(dict.insert(2, "B"), Some("b"));
        assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn remove_keeps_remaining_sorted() {
        let mut dict: OrderedDict<i32, i32> = (0..5).map(|i| (i, i)).collect();
        assert_eq!(dict.remove(&2), Some(2));
        assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![0, 1, 3, 4]);
        assert_eq!(dict.remove(&99), None);
    }

    #[test]
    fn take_and_replace_report_errors() {
        let mut dict = OrderedDict::from([(1, 10)]);
        assert_eq!(dict.take(&1).unwrap(), 10);
        assert!(matches!(dict.take(&1), Err(DictError::KeyNotFound { .. })));

        assert_eq!(dict.replace(&1, 5), Err(DictError::key_not_found(&1, 0)));
        dict.insert(1, 1);
        assert_eq!(dict.replace(&1, 5).unwrap(), 1);
        assert_eq!(dict.get(&1), Some(&5));
    }

    #[test]
    fn min_max_on_empty_dict() {
        let mut dict: OrderedDict<i32, i32> = OrderedDict::new();
        assert!(matches!(dict.min(), Err(DictError::EmptyDict { .. })));
        assert!(matches!(dict.max(), Err(DictError::EmptyDict { .. })));
        assert_eq!(dict.pop_first(), None);
        assert_eq!(dict.pop_last(), None);
    }

    #[test]
    fn floor_and_ceil() {
        let dict = OrderedDict::from([(1, 1), (3, 3), (5, 5)]);
        assert_eq!(dict.floor_key_value(&0), None);
        assert_eq!(dict.floor_key_value(&4), Some((&3, &3)));
        assert_eq!(dict.ceil_key_value(&0), Some((&1, &1)));
        assert_eq!(dict.ceil_key_value(&6), None);
    }

    #[test]
    fn rank_and_index_access() {
        let dict = OrderedDict::from([("a", 1), ("b", 2), ("c", 3)]);
        assert_eq!(dict.rank("b"), Some(1));
        assert_eq!(dict.get_index(0).unwrap(), (&"a", &1));
        assert!(matches!(
            dict.get_index(3),
            Err(DictError::IndexOutOfBounds { index: 3, len: 3 })
        ));
    }

    #[test]
    fn range_queries() {
        let dict: OrderedDict<i32, i32> = (0..10).map(|i| (i, i * i)).collect();
        assert_eq!(dict.range(2..5).len(), 3);
        assert_eq!(dict.range(..3).len(), 3);
        assert_eq!(dict.range(7..).len(), 3);
        assert_eq!(dict.range(2..=2).len(), 1);
        // 空区间（用变量构造以避开编译期常量检查）与越界区间都不应 panic
        let (lo, hi) = (9, 2);
        assert_eq!(dict.range(lo..hi).len(), 0);
        assert_eq!(dict.range(100..200).len(), 0);
    }

    #[test]
    fn retain_and_append() {
        let mut dict: OrderedDict<i32, i32> = (0..6).map(|i| (i, i)).collect();
        dict.retain(|k, _| k % 2 == 0);
        assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![0, 2, 4]);

        let other: OrderedDict<i32, i32> = [(1, 100), (2, 200)].into_iter().collect();
        dict.append(other);
        assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![0, 1, 2, 4]);
        assert_eq!(dict.get(&2), Some(&200));
    }

    #[test]
    fn pop_first_and_last() {
        let mut dict = OrderedDict::from([(1, "a"), (2, "b"), (3, "c")]);
        assert_eq!(dict.pop_first(), Some((1, "a")));
        assert_eq!(dict.pop_last(), Some((3, "c")));
        assert_eq!(dict.len(), 1);
    }

    #[test]
    fn equality_and_debug() {
        let a = OrderedDict::from([(1, 1), (2, 2)]);
        let b = OrderedDict::from([(2, 2), (1, 1)]);
        assert_eq!(a, b);
        assert!(format!("{a:?}").contains('1'));
    }

    #[test]
    fn string_keys_queryable_by_str() {
        let mut dict: OrderedDict<String, i32> = OrderedDict::new();
        dict.insert("hello".to_string(), 1);
        assert_eq!(dict.get("hello"), Some(&1));
        assert!(dict.contains_key("hello"));
    }

    #[test]
    fn from_vec_keeps_the_last_value_for_duplicate_keys() {
        let dict = OrderedDict::from_vec(vec![
            (2, "first-2"),
            (1, "first-1"),
            (2, "second-2"),
            (3, "only-3"),
            (1, "last-1"),
            (2, "last-2"),
        ]);

        assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(dict.get(&1), Some(&"last-1"));
        assert_eq!(dict.get(&2), Some(&"last-2"));
        assert_eq!(dict.get(&3), Some(&"only-3"));
    }

    #[test]
    fn batch_constructors_and_insert_agree_on_duplicate_keys() {
        let pairs = vec![(3, "a"), (1, "x"), (3, "b"), (2, "y"), (1, "z")];

        let mut inserted = OrderedDict::new();
        for &(key, value) in &pairs {
            inserted.insert(key, value);
        }

        let from_vec = OrderedDict::from_vec(pairs.clone());
        let collected: OrderedDict<i32, &str> = pairs.clone().into_iter().collect();
        let from_array = OrderedDict::from([(3, "a"), (1, "x"), (3, "b"), (2, "y"), (1, "z")]);

        for dict in [&inserted, &from_vec, &collected, &from_array] {
            assert_eq!(dict.len(), 3);
            assert_eq!(dict.get(&1), Some(&"z"));
            assert_eq!(dict.get(&2), Some(&"y"));
            assert_eq!(dict.get(&3), Some(&"b"));
            assert_eq!(dict, &inserted);
        }
    }

    #[test]
    fn extend_and_append_keep_last_value_semantics() {
        let mut dict = OrderedDict::from([(2, 0), (1, 0)]);
        dict.extend([(2, 2), (3, 3), (3, 33), (1, 11)]);
        assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(dict.get(&1), Some(&11));
        assert_eq!(dict.get(&2), Some(&2));
        assert_eq!(dict.get(&3), Some(&33));

        let mut left = OrderedDict::from([(1, 1), (2, 2), (4, 4)]);
        let right = OrderedDict::from([(2, 20), (3, 30), (4, 40)]);
        left.append(right);
        assert_eq!(left.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
        assert_eq!(left.get(&1), Some(&1));
        assert_eq!(left.get(&2), Some(&20));
        assert_eq!(left.get(&3), Some(&30));
        assert_eq!(left.get(&4), Some(&40));
    }

    #[test]
    fn large_batch_builds_and_extends_keep_sorted_unique_keys() {
        const N: i32 = 20_000;
        let n = usize::try_from(N).unwrap();
        // 逆序输入是逐条 Vec::insert 的最坏情形；批量排序去重应当快速完成。
        let dict: OrderedDict<i32, i32> = (0..N).rev().map(|i| (i, i)).collect();
        assert_eq!(dict.len(), n);
        assert_eq!(dict.first_key_value(), Some((&0, &0)));
        assert_eq!(dict.last_key_value(), Some((&(N - 1), &(N - 1))));

        let mut extended = OrderedDict::from([(N, -1)]);
        extended.extend((0..N).rev().map(|i| (i, i * 2)));
        assert_eq!(extended.len(), n + 1);
        assert_eq!(extended.get(&0), Some(&0));
        assert_eq!(extended.get(&(N - 1)), Some(&((N - 1) * 2)));
        assert_eq!(extended.get(&N), Some(&-1));
    }
}
