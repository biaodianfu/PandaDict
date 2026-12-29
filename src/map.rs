//! 基于哈希表实现的泛型字典 [`Dict`]。
//!
//! # 实现要点
//!
//! * **泛型**：键 `K`、值 `V`、哈希器 `S` 三者均可替换，值类型没有任何约束。
//! * **链地址法**：桶数组（`Vec<u32>`）存储链表头下标，节点数组（`Vec<Node<K, V>>`）
//!   连续存放真实数据，缓存友好；`swap_remove` 时会同步修正链表指针。
//! * **装载因子 7/8**：达到阈值即扩容为 2 倍桶数，均摊 O(1) 的插入/查找/删除。
//! * **全安全代码**：crate 根开启了 `#![forbid(unsafe_code)]`，不依赖任何 unsafe。
//!
//! # 复杂度
//!
//! | 操作 | 平均 | 最坏 |
//! |---|---|---|
//! | `insert` / `remove` | O(1) | O(n)（全部哈希冲突） |
//! | `get` / `contains_key` | O(1) | O(n) |
//! | `iter` | O(n) | O(n) |
//!
//! ```
//! use panda_dict::Dict;
//!
//! let mut dict: Dict<&str, Vec<i32>> = Dict::new();
//! dict.insert("odd", vec![1, 3, 5]);
//! dict.entry("even").or_insert_with(Vec::new).push(2);
//!
//! assert_eq!(dict["odd"], vec![1, 3, 5]);
//! assert_eq!(dict.len(), 2);
//! ```

use std::borrow::Borrow;
use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hash};
use std::mem;
use std::ops::Index;

use crate::entry::{Entry, OccupiedEntry, VacantEntry};
use crate::error::{DictError, DictResult, MAX_CAPACITY};
use crate::iter::{Drain, IntoIter, Iter, IterMut, Keys, Values, ValuesMut};
use crate::traits::Dictionary;

/// 链地址法中的空指针哨兵，表示「链表结束 / 桶为空」。
pub(crate) const EMPTY: u32 = u32::MAX;

/// 装载因子的分子：条目数 / 桶数 达到 `7 / 8` 时触发扩容。
const LOAD_NUM: usize = 7;
/// 装载因子的分母。
const LOAD_DEN: usize = 8;
/// 首次分配时的桶数量，必须是 2 的幂。
const MIN_BUCKETS: usize = 8;
/// 桶数量的硬性上限（必须是 2 的幂）。
///
/// 对应可容纳条目数 [`MAX_CAPACITY`]；限制桶数量可以避免 `next_power_of_two`
/// 与 `usize` 下标运算在 32 位平台上溢出。
const MAX_BUCKETS: usize = 1 << 31;

// 校验公开的条目容量上限与内部桶上限采用同一套装载因子换算。
const _: () = assert!(MAX_BUCKETS / LOAD_DEN * LOAD_NUM == MAX_CAPACITY);

/// 用给定的哈希器计算键的哈希值。
///
/// 之所以对 `Q` 而不是 `K` 求哈希，是为了支持 `String` 键用 `&str` 查询
/// （`K: Borrow<Q>`，而 `Hash for String` 与 `Hash for str` 结果一致）。
#[inline]
fn make_hash<S, Q>(hasher: &S, key: &Q) -> u64
where
    S: BuildHasher,
    Q: Hash + ?Sized,
{
    hasher.hash_one(key)
}

/// 把「节点在数组中的下标」压缩成链表指针所用的 `u32`。
///
/// `u32::MAX` 被 [`EMPTY`] 用作链尾哨兵，因此下标必须严格小于它。
/// 这里在**所有构建模式**（包括 release）下都检查边界：一旦越界立即停止，
/// 绝不通过截断回绕成一个看似合法的下标去破坏链表。
#[inline]
pub(crate) fn as_index(index: usize) -> u32 {
    assert!(
        index < EMPTY as usize,
        "节点下标 {index} 超过 u32 链地址法可寻址上限（{}），拒绝回绕",
        EMPTY - 1
    );
    // 上面的断言保证值小于 u32::MAX，转换不会截断。
    #[allow(clippy::cast_possible_truncation)]
    {
        index as u32
    }
}

/// 哈希表中的一个节点：哈希值 + 键值对 + 链表后继下标。
///
/// 缓存哈希值可以避免扩容时重新计算哈希，也让比较时先做廉价的整数比较。
#[derive(Clone)]
pub(crate) struct Node<K, V> {
    pub(crate) hash: u64,
    pub(crate) key: K,
    pub(crate) value: V,
    pub(crate) next: u32,
}

/// 一个通用的泛型字典（哈希表）。
///
/// # 泛型参数
///
/// * `K` —— 键类型，要求 `Eq + Hash`（查找时还要求 `K: Borrow<Q>`）。
/// * `V` —— 值类型，**无任何约束**。
/// * `S` —— 哈希器构造器，默认 [`RandomState`]；可替换为 `ahash`、`fxhash` 等。
///
/// # 示例
///
/// ```
/// use panda_dict::Dict;
///
/// // 键是 String，值是 Vec<i32>：值类型不受任何约束
/// let mut dict: Dict<String, Vec<i32>> = Dict::new();
/// dict.insert("a".to_string(), vec![1, 2, 3]);
/// // 用 &str 查询 String 键（Borrow 模式）
/// assert_eq!(dict.get("a").map(Vec::len), Some(3));
/// ```
#[derive(Clone)]
pub struct Dict<K, V, S = RandomState> {
    // 以下字段标记为 `pub(crate)`，便于 `entry` / `iter` 模块复用内部逻辑。
    pub(crate) buckets: Vec<u32>,
    pub(crate) nodes: Vec<Node<K, V>>,
    pub(crate) hasher: S,
}

// ---------------------------------------------------------------------------
// 构造
// ---------------------------------------------------------------------------

impl<K, V> Dict<K, V, RandomState> {
    /// 创建一个使用默认哈希器的空字典，不分配任何堆内存（惰性分配）。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict: Dict<String, i32> = Dict::new();
    /// assert!(dict.is_empty());
    /// assert_eq!(dict.capacity(), 0);
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::with_hasher(RandomState::new())
    }

    /// 创建一个至少能容纳 `capacity` 个条目而无需扩容的字典。
    ///
    /// # Panics
    ///
    /// `capacity` 超过 [`MAX_CAPACITY`] 时 panic，且不会尝试分配超限的桶数组。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict: Dict<u32, u32> = Dict::with_capacity(100);
    /// assert!(dict.capacity() >= 100);
    /// ```
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_and_hasher(capacity, RandomState::new())
    }
}

impl<K, V, S> Dict<K, V, S> {
    /// 使用指定的哈希器创建一个空字典。
    ///
    /// ```
    /// use std::collections::hash_map::RandomState;
    /// use panda_dict::Dict;
    ///
    /// let dict: Dict<i32, i32, RandomState> = Dict::with_hasher(RandomState::new());
    /// assert!(dict.is_empty());
    /// ```
    #[must_use]
    pub const fn with_hasher(hasher: S) -> Self {
        Self {
            buckets: Vec::new(),
            nodes: Vec::new(),
            hasher,
        }
    }

    /// 同时指定初始容量与哈希器。
    ///
    /// # Panics
    ///
    /// `capacity` 超过 [`MAX_CAPACITY`] 时 panic，且不会尝试分配超限的桶数组。
    ///
    /// ```
    /// use std::collections::hash_map::RandomState;
    /// use panda_dict::Dict;
    ///
    /// let dict: Dict<i32, i32, RandomState> =
    ///     Dict::with_capacity_and_hasher(64, RandomState::new());
    /// assert!(dict.capacity() >= 64);
    /// ```
    #[must_use]
    pub fn with_capacity_and_hasher(capacity: usize, hasher: S) -> Self {
        let mut dict = Self::with_hasher(hasher);
        dict.grow_for(capacity);
        dict
    }

    /// 返回当前使用的哈希器构造器的引用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict: Dict<i32, i32> = Dict::new();
    /// let _hasher = dict.hasher();
    /// ```
    #[must_use]
    pub fn hasher(&self) -> &S {
        &self.hasher
    }
}

impl<K, V, S: Default> Default for Dict<K, V, S> {
    fn default() -> Self {
        Self::with_hasher(S::default())
    }
}

// ---------------------------------------------------------------------------
// 内部实现
// ---------------------------------------------------------------------------

impl<K, V, S> Dict<K, V, S> {
    /// 由哈希值计算桶下标：桶数量恒为 2 的幂，因此可用位运算取代取模。
    #[inline]
    pub(crate) fn bucket_index(&self, hash: u64) -> usize {
        debug_assert!(
            !self.buckets.is_empty(),
            "bucket_index 只能在桶数组非空时调用"
        );
        // 桶数量恒为 2 的幂；在 32 位平台上只会用到哈希的低 32 位，这是可接受的设计。
        #[allow(clippy::cast_possible_truncation)]
        {
            (hash as usize) & (self.buckets.len() - 1)
        }
    }

    /// 在链表中查找与 `key` 相等的节点，返回其在 `nodes` 中的下标。
    fn find_node<Q>(&self, key: &Q, hash: u64) -> Option<usize>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
    {
        if self.buckets.is_empty() {
            return None;
        }
        let mut cursor = self.buckets[self.bucket_index(hash)];
        while cursor != EMPTY {
            let index = cursor as usize;
            let node = &self.nodes[index];
            if node.hash == hash && node.key.borrow() == key {
                return Some(index);
            }
            cursor = node.next;
        }
        None
    }

    /// 计算容纳 `len` 个条目所需的桶数量（2 的幂，且不小于 [`MIN_BUCKETS`]）。
    fn buckets_for(len: usize) -> usize {
        let want = len.saturating_mul(LOAD_DEN).div_ceil(LOAD_NUM);
        want.clamp(MIN_BUCKETS, MAX_BUCKETS).next_power_of_two()
    }

    /// 重新分配桶数组并重建所有链表。
    fn resize(&mut self, new_buckets: usize) {
        let new_buckets = new_buckets
            .clamp(MIN_BUCKETS, MAX_BUCKETS)
            .next_power_of_two();
        self.buckets = vec![EMPTY; new_buckets];
        self.relink_all();
    }

    /// 依据节点中缓存的哈希值重建全部链表（扩容时无需重新计算哈希）。
    fn relink_all(&mut self) {
        self.relink_prefix(self.nodes.len());
    }

    /// 只依据 `nodes[..len]` 重建桶链，`len` 之后的节点不接入任何桶。
    ///
    /// `retain` 在真正丢弃尾部节点之前，先用它把保留前缀的链表准备好，
    /// 这样即使随后析构被删除的条目时 panic，也不会留下指向已释放下标的桶链。
    fn relink_prefix(&mut self, len: usize) {
        // 桶数组为空说明整个字典尚未分配，自然无需重建。
        // 注意：即使 `nodes` 已经为空，也必须先把桶全部清空，
        // 否则会残留指向已删除节点的失效指针，后续查找会越界 panic。
        if self.buckets.is_empty() {
            return;
        }
        debug_assert!(len <= self.nodes.len());
        self.buckets.fill(EMPTY);
        for index in 0..len {
            let bucket = self.bucket_index(self.nodes[index].hash);
            self.nodes[index].next = self.buckets[bucket];
            self.buckets[bucket] = as_index(index);
        }
    }

    /// 确保至少还能再插入 `additional` 个条目。
    ///
    /// # Panics
    ///
    /// 所需条目数超过 [`MAX_CAPACITY`] 时直接停止，而不是尝试分配超限的桶数组。
    fn grow_for(&mut self, additional: usize) {
        let needed = self.nodes.len().saturating_add(additional);
        if needed <= self.capacity() {
            return;
        }
        assert!(
            needed <= MAX_CAPACITY,
            "请求容量 {needed} 超过字典上限 {MAX_CAPACITY}"
        );
        let target = Self::buckets_for(needed);
        if target > self.buckets.len() {
            self.resize(target);
        }
    }

    /// 确保至少还有一个空位，必要时扩容为当前桶数的 2 倍。
    pub(crate) fn ensure_one_slot(&mut self) {
        if self.nodes.len() < self.capacity() {
            return;
        }
        // 硬性上限：达到最大条目数后拒绝继续插入。这样既不会让 `u32`
        // 节点下标回绕，也不会在桶数已到上限时反复做无意义的整表重建。
        assert!(
            self.nodes.len() < MAX_CAPACITY,
            "字典条目数量已达上限 {MAX_CAPACITY}，无法继续插入"
        );
        let new_buckets = if self.buckets.is_empty() {
            MIN_BUCKETS
        } else {
            self.buckets
                .len()
                .checked_mul(2)
                .expect("桶数量增长超过可寻址上限")
        };
        self.resize(new_buckets);
        debug_assert!(self.nodes.len() < self.capacity());
    }

    /// 把 `nodes[index]` 从链表中摘除并返回。
    ///
    /// 这里采用 `swap_remove`：把最后一个节点搬到被删除的位置，
    /// 因此需要把「指向被搬动节点」的那条链接修正为新的下标。
    fn unlink(&mut self, bucket: usize, index: usize) -> Node<K, V> {
        let next = self.nodes[index].next;

        // 1. 让前驱（或桶头）跳过待删除节点
        if self.buckets[bucket] == as_index(index) {
            self.buckets[bucket] = next;
        } else {
            let mut cursor = self.buckets[bucket];
            while cursor != EMPTY {
                let cursor_index = cursor as usize;
                if self.nodes[cursor_index].next == as_index(index) {
                    self.nodes[cursor_index].next = next;
                    break;
                }
                cursor = self.nodes[cursor_index].next;
            }
        }

        // 2. swap_remove：末位节点被搬到 index 处
        let removed = self.nodes.swap_remove(index);
        let moved_from = self.nodes.len(); // 原末位节点的下标
        if moved_from != index {
            // 3. 修正指向「原末位节点」的链接
            let moved_hash = self.nodes[index].hash;
            let moved_bucket = self.bucket_index(moved_hash);
            if self.buckets[moved_bucket] == as_index(moved_from) {
                self.buckets[moved_bucket] = as_index(index);
            } else {
                let mut cursor = self.buckets[moved_bucket];
                while cursor != EMPTY {
                    let cursor_index = cursor as usize;
                    if self.nodes[cursor_index].next == as_index(moved_from) {
                        self.nodes[cursor_index].next = as_index(index);
                        break;
                    }
                    cursor = self.nodes[cursor_index].next;
                }
            }
        }
        removed
    }

    /// 直接删除指定下标的节点，返回其键值对（供 Entry API 使用）。
    pub(crate) fn remove_node_at(&mut self, index: usize, hash: u64) -> (K, V) {
        let bucket = self.bucket_index(hash);
        let node = self.unlink(bucket, index);
        (node.key, node.value)
    }
}

// ---------------------------------------------------------------------------
// 容量
// ---------------------------------------------------------------------------

impl<K, V, S> Dict<K, V, S> {
    /// 返回字典中的条目数量。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::new();
    /// dict.insert("a", 1);
    /// assert_eq!(dict.len(), 1);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// 判断字典是否为空。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict: Dict<i32, i32> = Dict::new();
    /// assert!(dict.is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// 返回无需扩容即可容纳的条目数量。
    ///
    /// 注意这是「条目数上限」，不是已分配的内存槽位数。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict: Dict<i32, i32> = Dict::with_capacity(100);
    /// assert!(dict.capacity() >= 100);
    /// ```
    #[must_use]
    pub fn capacity(&self) -> usize {
        // 桶数量恒为 2 的幂（空字典为 0），所以可先除后乘，避免 32 位平台上的乘法溢出。
        self.buckets.len() / LOAD_DEN * LOAD_NUM
    }

    /// 预留容量，使字典至少能再容纳 `additional` 个条目而不触发扩容。
    ///
    /// # 错误
    ///
    /// * [`DictError::CapacityOverflow`] —— 所需条目数发生整数溢出或超过
    ///   [`MAX_CAPACITY`]；错误中的 `requested` / `max` 均以条目数量为单位。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<i32, i32> = Dict::new();
    /// dict.reserve(100).expect("容量合法");
    /// assert!(dict.capacity() >= 100);
    /// assert!(dict.reserve(usize::MAX).is_err());
    /// ```
    pub fn reserve(&mut self, additional: usize) -> DictResult<()> {
        let needed = self
            .nodes
            .len()
            .checked_add(additional)
            .ok_or_else(|| DictError::capacity_overflow(usize::MAX))?;
        if needed <= self.capacity() {
            return Ok(());
        }
        // `needed` 与错误里的 `requested` / `max` 一样，均以「条目数量」为单位。
        if needed > MAX_CAPACITY {
            return Err(DictError::capacity_overflow(needed));
        }
        self.resize(Self::buckets_for(needed));
        Ok(())
    }

    /// 收缩容量到刚好容纳当前条目，释放多余内存。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<i32, i32> = Dict::with_capacity(1024);
    /// dict.insert(1, 1);
    /// dict.shrink_to_fit();
    /// assert!(dict.capacity() < 1024);
    /// ```
    pub fn shrink_to_fit(&mut self) {
        if self.nodes.is_empty() {
            self.buckets = Vec::new();
            self.nodes.shrink_to_fit();
            return;
        }
        let target = Self::buckets_for(self.nodes.len());
        if target != self.buckets.len() {
            self.resize(target);
        }
        // 桶数组和节点数组都要收紧：前者决定 `capacity()`，后者才是键值对的实际内存。
        self.nodes.shrink_to_fit();
    }

    /// 清空所有条目，但保留已分配的桶数组以便复用。
    ///
    /// # Panics
    ///
    /// 条目的析构函数 panic 时会把该 panic 继续向上传播；此时字典已经是一致
    /// 的空状态（所有桶为空、`nodes` 为空），之后仍可安全复用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1), ("b", 2)]);
    /// let before = dict.capacity();
    /// dict.clear();
    /// assert!(dict.is_empty());
    /// assert_eq!(dict.capacity(), before);
    /// ```
    pub fn clear(&mut self) {
        // 先拆掉所有桶链，再把节点缓冲区整体摘下并在字典之外释放。
        // 这样即使某个 K/V 的析构函数 panic，字典也已经处于一致的空状态：
        // 桶全部为 EMPTY、nodes 为空，后续查找/插入都不会碰到残余的失效下标。
        self.buckets.fill(EMPTY);
        let nodes = mem::take(&mut self.nodes);
        drop(nodes);
    }
}

// ---------------------------------------------------------------------------
// 增删改查
// ---------------------------------------------------------------------------

impl<K, V, S> Dict<K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
{
    /// 插入一个键值对；若键已存在则覆盖旧值并返回它。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::new();
    /// assert_eq!(dict.insert("a", 1), None);
    /// assert_eq!(dict.insert("a", 2), Some(1));
    /// assert_eq!(dict["a"], 2);
    /// ```
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let hash = make_hash(&self.hasher, &key);
        if let Some(index) = self.find_node(&key, hash) {
            return Some(mem::replace(&mut self.nodes[index].value, value));
        }
        self.ensure_one_slot();
        let bucket = self.bucket_index(hash);
        let index = as_index(self.nodes.len());
        self.nodes.push(Node {
            hash,
            key,
            value,
            next: self.buckets[bucket],
        });
        self.buckets[bucket] = index;
        None
    }

    /// 仅当键**不存在**时插入，返回新值的可变引用。
    ///
    /// # 错误
    ///
    /// * [`DictError::KeyAlreadyExists`] —— 键已存在（本次插入被拒绝）。
    ///
    /// ```
    /// use panda_dict::{Dict, DictError};
    ///
    /// let mut dict = Dict::new();
    /// assert_eq!(dict.try_insert("a", 1).map(|v| *v), Ok(1));
    /// assert!(matches!(dict.try_insert("a", 2), Err(DictError::KeyAlreadyExists { .. })));
    /// assert_eq!(dict["a"], 1);
    /// ```
    pub fn try_insert(&mut self, key: K, value: V) -> DictResult<&mut V>
    where
        K: fmt::Debug,
    {
        let hash = make_hash(&self.hasher, &key);
        if let Some(index) = self.find_node(&key, hash) {
            return Err(DictError::key_already_exists(&self.nodes[index].key));
        }
        self.ensure_one_slot();
        let bucket = self.bucket_index(hash);
        let index = as_index(self.nodes.len());
        self.nodes.push(Node {
            hash,
            key,
            value,
            next: self.buckets[bucket],
        });
        self.buckets[bucket] = index;
        let last = self.nodes.len() - 1;
        Ok(&mut self.nodes[last].value)
    }

    /// 删除并返回键对应的值；键不存在时返回 `None`。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.remove("a"), Some(1));
    /// assert_eq!(dict.remove("a"), None);
    /// ```
    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let hash = make_hash(&self.hasher, key);
        let index = self.find_node(key, hash)?;
        let bucket = self.bucket_index(hash);
        Some(self.unlink(bucket, index).value)
    }

    /// 删除并返回完整的键值对；键不存在时返回 `None`。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.remove_entry("a"), Some(("a", 1)));
    /// assert_eq!(dict.remove_entry("a"), None);
    /// ```
    pub fn remove_entry<Q>(&mut self, key: &Q) -> Option<(K, V)>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let hash = make_hash(&self.hasher, key);
        let index = self.find_node(key, hash)?;
        Some(self.remove_node_at(index, hash))
    }

    /// 删除键并返回其值；键不存在时返回明确的错误。
    ///
    /// [`Dict::remove`] 的「必须成功」版本。
    ///
    /// ```
    /// use panda_dict::{Dict, DictError};
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.take("a").unwrap(), 1);
    /// assert!(matches!(dict.take("a"), Err(DictError::KeyNotFound { .. })));
    /// ```
    pub fn take<Q>(&mut self, key: &Q) -> DictResult<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + fmt::Debug + ?Sized,
    {
        self.remove(key)
            .ok_or_else(|| DictError::key_not_found(key, self.len()))
    }

    /// 就地把已有键的值替换为 `value`，返回旧值。
    ///
    /// # 错误
    ///
    /// * [`DictError::KeyNotFound`] —— 键不存在，拒绝隐式插入。
    ///
    /// ```
    /// use panda_dict::{Dict, DictError};
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.replace("a", 2).unwrap(), 1);
    /// assert!(matches!(dict.replace("b", 9), Err(DictError::KeyNotFound { .. })));
    /// ```
    pub fn replace<Q>(&mut self, key: &Q, value: V) -> DictResult<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + fmt::Debug + ?Sized,
    {
        let hash = make_hash(&self.hasher, key);
        match self.find_node(key, hash) {
            Some(index) => Ok(mem::replace(&mut self.nodes[index].value, value)),
            None => Err(DictError::key_not_found(key, self.len())),
        }
    }

    /// 用闭包就地更新已有键的值。
    ///
    /// # 错误
    ///
    /// * [`DictError::KeyNotFound`] —— 键不存在。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("hits", 1)]);
    /// dict.update("hits", |v| *v += 1).unwrap();
    /// assert_eq!(dict["hits"], 2);
    /// assert!(dict.update("miss", |v| *v += 1).is_err());
    /// ```
    pub fn update<Q, F>(&mut self, key: &Q, f: F) -> DictResult<()>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + fmt::Debug + ?Sized,
        F: FnOnce(&mut V),
    {
        let hash = make_hash(&self.hasher, key);
        match self.find_node(key, hash) {
            Some(index) => {
                f(&mut self.nodes[index].value);
                Ok(())
            }
            None => Err(DictError::key_not_found(key, self.len())),
        }
    }

    /// 保留满足谓词的条目，删除其余条目。
    ///
    /// # Panics
    ///
    /// * 谓词 panic 时，结构不做任何删除或重排（此前对值的修改会保留），
    ///   所有条目仍然完整可查；
    /// * 被删除条目的析构函数 panic 时，被删除节点已经摘下、保留前缀的桶链
    ///   已经重建，因此留下的条目仍然完整可查，字典之后仍可安全复用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
    /// dict.retain(|_, v| *v % 2 == 1);
    /// assert_eq!(dict.len(), 2);
    /// assert!(dict.contains_key("a") && dict.contains_key("c"));
    /// ```
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&K, &mut V) -> bool,
    {
        // 第一趟只做判断，不移动节点也不改桶链。谓词可以修改值；若它 panic，
        // 已修改的值会保留，但所有条目仍然存在且链表完全有效。
        let mut decisions = Vec::with_capacity(self.nodes.len());
        for node in &mut self.nodes {
            decisions.push(f(&node.key, &mut node.value));
        }
        debug_assert_eq!(decisions.len(), self.nodes.len());

        // 第二趟只做不调用用户代码的原地压缩。
        let mut write = 0usize;
        for (read, keep) in decisions.into_iter().enumerate() {
            if keep {
                if write != read {
                    self.nodes.swap(write, read);
                }
                write += 1;
            }
        }

        // 先为保留前缀重建桶链，再把被删除的节点整体摘下。
        // 之后释放被删除节点的析构函数即使 panic，self.nodes 与桶链也已一致。
        self.relink_prefix(write);
        let removed = self.nodes.split_off(write);
        drop(removed);
    }

    /// 获取用于原地修改的 [`Entry`] 视图，避免重复的哈希查找。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict: Dict<&str, i32> = Dict::new();
    /// dict.entry("a").or_insert(1);
    /// *dict.entry("a").or_insert(0) += 10;
    /// assert_eq!(dict["a"], 11);
    /// ```
    #[inline]
    pub fn entry(&mut self, key: K) -> Entry<'_, K, V, S> {
        let hash = make_hash(&self.hasher, &key);
        match self.find_node(&key, hash) {
            Some(index) => Entry::Occupied(OccupiedEntry {
                dict: self,
                index,
                hash,
            }),
            None => Entry::Vacant(VacantEntry {
                dict: self,
                key,
                hash,
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// 查询（不要求 K: Hash，只需要 K: Borrow<Q>）
// ---------------------------------------------------------------------------

impl<K, V, S> Dict<K, V, S>
where
    S: BuildHasher,
{
    /// 获取键对应的值的不可变引用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.get("a"), Some(&1));
    /// assert_eq!(dict.get("b"), None);
    /// ```
    #[must_use]
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let hash = make_hash(&self.hasher, key);
        let index = self.find_node(key, hash)?;
        Some(&self.nodes[index].value)
    }

    /// 获取键对应的值的可变引用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// if let Some(v) = dict.get_mut("a") {
    ///     *v += 1;
    /// }
    /// assert_eq!(dict["a"], 2);
    /// ```
    #[must_use]
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let hash = make_hash(&self.hasher, key);
        let index = self.find_node(key, hash)?;
        Some(&mut self.nodes[index].value)
    }

    /// 获取键与值的不可变引用对。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.get_key_value("a"), Some((&"a", &1)));
    /// ```
    #[must_use]
    pub fn get_key_value<Q>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let hash = make_hash(&self.hasher, key);
        let index = self.find_node(key, hash)?;
        let node = &self.nodes[index];
        Some((&node.key, &node.value))
    }

    /// 判断是否包含指定键。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1)]);
    /// assert!(dict.contains_key("a"));
    /// assert!(!dict.contains_key("b"));
    /// ```
    #[must_use]
    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.get(key).is_some()
    }

    /// 可失败版本的 [`Dict::get`]：键不存在时返回带上下文的错误。
    ///
    /// ```
    /// use panda_dict::{Dict, DictError};
    ///
    /// let dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict.try_get("a").unwrap(), &1);
    /// let err = dict.try_get("b").unwrap_err();
    /// assert!(matches!(err, DictError::KeyNotFound { .. }));
    /// ```
    pub fn try_get<Q>(&self, key: &Q) -> DictResult<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + fmt::Debug + ?Sized,
    {
        self.get(key)
            .ok_or_else(|| DictError::key_not_found(key, self.len()))
    }

    /// 可失败版本的 [`Dict::get_mut`]。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1)]);
    /// *dict.try_get_mut("a").unwrap() += 1;
    /// assert_eq!(dict["a"], 2);
    /// assert!(dict.try_get_mut("b").is_err());
    /// ```
    pub fn try_get_mut<Q>(&mut self, key: &Q) -> DictResult<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + fmt::Debug + ?Sized,
    {
        let len = self.len();
        self.get_mut(key)
            .ok_or_else(|| DictError::key_not_found(key, len))
    }
}

// ---------------------------------------------------------------------------
// 迭代
// ---------------------------------------------------------------------------

impl<K, V, S> Dict<K, V, S> {
    /// 以任意顺序遍历所有 `(&K, &V)`。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1), ("b", 2)]);
    /// let sum: i32 = dict.iter().map(|(_, v)| *v).sum();
    /// assert_eq!(sum, 3);
    /// ```
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter {
            inner: self.nodes.iter(),
        }
    }

    /// 可变遍历所有 `(&K, &mut V)`。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1), ("b", 2)]);
    /// for (_, v) in dict.iter_mut() {
    ///     *v *= 10;
    /// }
    /// assert_eq!(dict.values().copied().sum::<i32>(), 30);
    /// ```
    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        IterMut {
            inner: self.nodes.iter_mut(),
        }
    }

    /// 遍历所有键。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1), ("b", 2)]);
    /// assert_eq!(dict.keys().count(), 2);
    /// ```
    pub fn keys(&self) -> Keys<'_, K, V> {
        Keys { inner: self.iter() }
    }

    /// 遍历所有值的不可变引用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1), ("b", 2)]);
    /// assert_eq!(dict.values().count(), 2);
    /// ```
    pub fn values(&self) -> Values<'_, K, V> {
        Values { inner: self.iter() }
    }

    /// 遍历所有值的可变引用。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1), ("b", 2)]);
    /// for v in dict.values_mut() {
    ///     *v += 1;
    /// }
    /// assert_eq!(dict.values().copied().sum::<i32>(), 5);
    /// ```
    pub fn values_mut(&mut self) -> ValuesMut<'_, K, V> {
        ValuesMut {
            inner: self.iter_mut(),
        }
    }

    /// 取出所有条目，遍历结束后字典为空。
    ///
    /// 与 [`std::collections::HashMap::drain`] 一致：调用后字典立刻逻辑上为空，
    /// 但底层桶数组与节点缓冲区已经分配的容量会保留下来供后续复用；
    /// 未消费完的条目会在迭代器被 drop 时丢弃，不会回到字典中。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let mut dict = Dict::from([("a", 1), ("b", 2)]);
    /// let before = dict.capacity();
    /// assert_eq!(dict.drain().count(), 2);
    /// assert!(dict.is_empty());
    /// assert_eq!(dict.capacity(), before);
    /// ```
    pub fn drain(&mut self) -> Drain<'_, K, V, S> {
        // 节点仍留在原来的 `Vec` 里由 `vec::Drain` 逐个搬出，因此节点缓冲区的
        // 容量得以保留；桶数组只清空槽位而不释放。二者容量都在 drain 后保留。
        self.buckets.fill(EMPTY);
        Drain {
            inner: self.nodes.drain(..),
            _marker: std::marker::PhantomData,
        }
    }
}

// ---------------------------------------------------------------------------
// trait 实现
// ---------------------------------------------------------------------------

impl<K, V, S> Dictionary<K, V> for Dict<K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
{
    type Iter<'a>
        = Iter<'a, K, V>
    where
        Self: 'a,
        K: 'a,
        V: 'a;

    fn len(&self) -> usize {
        self.nodes.len()
    }

    fn contains_key(&self, key: &K) -> bool {
        Dict::contains_key(self, key)
    }

    fn get(&self, key: &K) -> Option<&V> {
        Dict::get(self, key)
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        Dict::get_mut(self, key)
    }

    fn insert(&mut self, key: K, value: V) -> Option<V> {
        Dict::insert(self, key, value)
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        Dict::remove(self, key)
    }

    fn clear(&mut self) {
        Dict::clear(self);
    }

    fn iter(&self) -> Self::Iter<'_> {
        Dict::iter(self)
    }
}

impl<K: fmt::Debug, V: fmt::Debug, S> fmt::Debug for Dict<K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K, V, S> PartialEq for Dict<K, V, S>
where
    K: Eq + Hash,
    V: PartialEq,
    S: BuildHasher,
{
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        self.iter()
            .all(|(k, v)| other.get(k).is_some_and(|ov| v == ov))
    }
}

impl<K, V, S> Eq for Dict<K, V, S>
where
    K: Eq + Hash,
    V: Eq,
    S: BuildHasher,
{
}

impl<K, V, S> IntoIterator for Dict<K, V, S> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V, S>;

    fn into_iter(self) -> Self::IntoIter {
        IntoIter {
            inner: self.nodes.into_iter(),
            _marker: std::marker::PhantomData,
        }
    }
}

impl<'a, K, V, S> IntoIterator for &'a Dict<K, V, S> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K, V, S> IntoIterator for &'a mut Dict<K, V, S> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<K, V, S> Extend<(K, V)> for Dict<K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
{
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, iter: T) {
        let iter = iter.into_iter();
        // 只按可信的 `size_hint` 下界做一次性预留；若它超过剩余上限则跳过预留，
        // 由逐条插入在真正触顶时给出明确的 panic，避免因恶意/失真的 hint
        // 直接尝试分配上限规模的桶数组。
        let hint = iter.size_hint().0;
        if hint < MAX_CAPACITY.saturating_sub(self.nodes.len()) {
            self.grow_for(hint);
        }
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

impl<'a, K, V, S> Extend<(&'a K, &'a V)> for Dict<K, V, S>
where
    K: Hash + Eq + Copy,
    V: Copy,
    S: BuildHasher,
{
    fn extend<T: IntoIterator<Item = (&'a K, &'a V)>>(&mut self, iter: T) {
        self.extend(iter.into_iter().map(|(k, v)| (*k, *v)));
    }
}

/// 从迭代器收集成字典。
///
/// 同样只针对默认哈希器 [`RandomState`]，以便 `(0..n).map(..).collect()` 时能推断出类型。
impl<K, V> FromIterator<(K, V)> for Dict<K, V, RandomState>
where
    K: Hash + Eq,
{
    fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
        let mut dict = Self::default();
        dict.extend(iter);
        dict
    }
}

/// 由数组直接构造字典。
///
/// 与标准库保持一致：该实现只针对默认哈希器 [`RandomState`]，
/// 因此 `Dict::from([...])` 无需额外类型标注。
/// 需要自定义哈希器时请使用 [`FromIterator`] 之外的
/// [`Dict::with_hasher`] + [`Extend`] 组合。
impl<K, V, const N: usize> From<[(K, V); N]> for Dict<K, V, RandomState>
where
    K: Hash + Eq,
{
    fn from(array: [(K, V); N]) -> Self {
        array.into_iter().collect()
    }
}

impl<K, V, S, Q> Index<&Q> for Dict<K, V, S>
where
    K: Borrow<Q> + Hash + Eq,
    Q: Hash + Eq + ?Sized,
    S: BuildHasher,
{
    type Output = V;

    /// 按下标语法访问值。
    ///
    /// # Panics
    ///
    /// 当键不存在时 **panic**。需要可失败访问请使用
    /// [`get`](Dict::get) 或 [`try_get`](Dict::try_get)。
    ///
    /// ```
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1)]);
    /// assert_eq!(dict["a"], 1);
    /// ```
    ///
    /// ```should_panic
    /// use panda_dict::Dict;
    ///
    /// let dict = Dict::from([("a", 1)]);
    /// let _ = dict["missing"]; // 键不存在，panic
    /// ```
    fn index(&self, key: &Q) -> &V {
        match self.get(key) {
            Some(value) => value,
            None => panic!(
                "字典中不存在该键（当前共 {} 个条目）；\
                 请使用 `get` 或 `try_get` 进行可失败访问",
                self.len()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasherDefault, Hasher};
    use std::panic::{catch_unwind, AssertUnwindSafe};

    /// 把所有键都映射到同一个桶的哈希器，用于测试冲突链表与删除时的指针修正。
    #[derive(Default)]
    struct CollapseHasher;

    impl Hasher for CollapseHasher {
        fn finish(&self) -> u64 {
            0
        }
        fn write(&mut self, _bytes: &[u8]) {}
    }

    type CollapseDict<K, V> = Dict<K, V, BuildHasherDefault<CollapseHasher>>;

    /// 析构时会 panic 的值，用于验证 `clear` / `retain` 在析构 panic 后的结构一致性。
    struct DropBomb {
        armed: bool,
    }

    impl DropBomb {
        const fn inert() -> Self {
            Self { armed: false }
        }

        const fn armed() -> Self {
            Self { armed: true }
        }
    }

    impl Drop for DropBomb {
        fn drop(&mut self) {
            // 正在展开时不再 panic，避免二次 panic 直接中止进程；
            // 每个 armed 实例只会在正常 drop 时触发一次。
            assert!(!self.armed || std::thread::panicking(), "drop bomb");
        }
    }

    #[test]
    fn new_does_not_allocate() {
        let dict: Dict<i32, i32> = Dict::new();
        assert_eq!(dict.capacity(), 0);
        assert_eq!(dict.buckets.len(), 0);
    }

    #[test]
    fn insert_then_get() {
        let mut dict = Dict::new();
        assert_eq!(dict.insert(1, "one"), None);
        assert_eq!(dict.insert(1, "uno"), Some("one"));
        assert_eq!(dict.get(&1), Some(&"uno"));
        assert_eq!(dict.len(), 1);
    }

    #[test]
    fn lookup_on_empty_dict_is_safe() {
        let mut dict: Dict<i32, i32> = Dict::new();
        assert_eq!(dict.get(&1), None);
        assert!(!dict.contains_key(&1));
        assert_eq!(dict.remove(&1), None);
        assert_eq!(dict.iter().count(), 0);
    }

    #[test]
    fn remove_returns_old_value_and_shrinks_len() {
        let mut dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
        assert_eq!(dict.remove("b"), Some(2));
        assert_eq!(dict.len(), 2);
        assert_eq!(dict.remove("b"), None);
        assert_eq!(dict.len(), 2);
    }

    #[test]
    fn remove_entry_returns_owned_pair() {
        let mut dict = Dict::from([("a", 1)]);
        assert_eq!(dict.remove_entry("a"), Some(("a", 1)));
        assert_eq!(dict.remove_entry("a"), None);
    }

    #[test]
    fn take_reports_clear_error() {
        let mut dict = Dict::from([("a", 1)]);
        assert_eq!(dict.take("a").unwrap(), 1);
        let err = dict.take("a").unwrap_err();
        assert_eq!(err, DictError::key_not_found(&"a", 0));
    }

    #[test]
    fn replace_updates_only_existing_keys() {
        let mut dict = Dict::from([("a", 1)]);
        assert_eq!(dict.replace("a", 9).unwrap(), 1);
        assert_eq!(dict["a"], 9);
        assert!(dict.replace("zz", 0).is_err());
        assert_eq!(dict.len(), 1);
    }

    #[test]
    fn update_applies_closure_in_place() {
        let mut dict: Dict<&str, Vec<i32>> = Dict::new();
        dict.insert("log", Vec::new());
        dict.update("log", |v| v.push(1)).unwrap();
        dict.update("log", |v| v.push(2)).unwrap();
        assert_eq!(dict["log"], vec![1, 2]);
        assert!(dict.update("nope", |v| v.push(3)).is_err());
    }

    #[test]
    fn try_insert_rejects_duplicates() {
        let mut dict = Dict::new();
        assert_eq!(dict.try_insert("k", 1).map(|v| *v), Ok(1));
        let err = dict.try_insert("k", 2).err().unwrap();
        assert_eq!(err, DictError::key_already_exists(&"k"));
        assert_eq!(dict["k"], 1);
    }

    #[test]
    fn string_keys_can_be_queried_by_str() {
        let mut dict: Dict<String, i32> = Dict::new();
        dict.insert("alpha".to_string(), 1);
        assert_eq!(dict.get("alpha"), Some(&1));
        assert!(dict.contains_key("alpha"));
        assert_eq!(dict.remove("alpha"), Some(1));
    }

    #[test]
    fn handles_full_collision_chain() {
        let mut dict: CollapseDict<i32, i32> = Dict::default();
        for i in 0..64 {
            dict.insert(i, i * 2);
        }
        assert_eq!(dict.len(), 64);
        // 所有节点都挂在 0 号桶的同一条链上
        assert_eq!(dict.buckets.iter().filter(|&&b| b != EMPTY).count(), 1);
        for i in 0..64 {
            assert_eq!(dict.get(&i), Some(&(i * 2)));
        }
    }

    #[test]
    fn removal_from_middle_of_collision_chain_keeps_integrity() {
        let mut dict: CollapseDict<i32, i32> = Dict::default();
        for i in 0..32 {
            dict.insert(i, i);
        }
        // 删除一半（含首、尾、中间），随后校验剩余节点全部可达
        for i in (0..32).step_by(2) {
            assert_eq!(dict.remove(&i), Some(i));
        }
        assert_eq!(dict.len(), 16);
        for i in 0..32 {
            if i % 2 == 0 {
                assert_eq!(dict.get(&i), None);
            } else {
                assert_eq!(dict.get(&i), Some(&i));
            }
        }
        // 再次插入应全部成功，且数量正确
        for i in (0..32).step_by(2) {
            dict.insert(i, i);
        }
        assert_eq!(dict.len(), 32);
        for i in 0..32 {
            assert_eq!(dict.get(&i), Some(&i));
        }
    }

    #[test]
    fn capacity_grows_and_shrinks() {
        let mut dict: Dict<i32, i32> = Dict::new();
        for i in 0..1000 {
            dict.insert(i, i);
        }
        assert!(dict.capacity() >= 1000);
        assert_eq!(dict.len(), 1000);

        dict.retain(|k, _| *k < 10);
        dict.shrink_to_fit();
        assert_eq!(dict.len(), 10);
        assert!(dict.capacity() < 1000);
    }

    #[test]
    fn reserve_reports_overflow() {
        let mut dict: Dict<i32, i32> = Dict::new();
        assert!(dict.reserve(10).is_ok());
        assert!(matches!(
            dict.reserve(usize::MAX),
            Err(DictError::CapacityOverflow { .. })
        ));
    }

    #[test]
    fn clear_keeps_capacity_but_empties_content() {
        let mut dict = Dict::from([("a", 1), ("b", 2)]);
        let before = dict.capacity();
        dict.clear();
        assert!(dict.is_empty());
        assert_eq!(dict.capacity(), before);
        dict.insert("c", 3);
        assert_eq!(dict.len(), 1);
    }

    #[test]
    fn retain_filters_in_place() {
        let mut dict = Dict::from([("a", 1), ("b", 2), ("c", 3), ("d", 4)]);
        dict.retain(|k, v| *k != "a" && *v % 2 == 0);
        assert_eq!(dict.len(), 2);
        assert!(dict.contains_key("b") && dict.contains_key("d"));
    }

    #[test]
    fn retain_keeps_everything_when_predicate_is_true() {
        let mut dict = Dict::from([(1, 1), (2, 2), (3, 3)]);
        dict.retain(|_, _| true);
        assert_eq!(dict.len(), 3);
        for i in 1..=3 {
            assert_eq!(dict.get(&i), Some(&i));
        }
    }

    #[test]
    fn retain_removing_everything_clears_all_buckets() {
        // 回归测试：早期实现里 `retain` 清空全部条目后会残留桶指针，
        // 下一次查找会命中失效下标而 panic（随机哈希下偶现）。
        let mut dict: Dict<i32, i32> = (0..64).map(|i| (i, i)).collect();
        dict.retain(|_, _| false);
        assert!(dict.is_empty());

        // 覆盖到每一个桶：全部查询都必须安全返回 None
        for i in 0..64 {
            assert_eq!(dict.get(&i), None);
        }
        // 之后仍可正常插入与查询
        for i in 0..64 {
            dict.insert(i, i * 2);
        }
        assert_eq!(dict.len(), 64);
        for i in 0..64 {
            assert_eq!(dict.get(&i), Some(&(i * 2)));
        }
    }

    #[test]
    fn equality_ignores_insertion_order() {
        let a: Dict<i32, i32> = [(1, 10), (2, 20)].into_iter().collect();
        let b: Dict<i32, i32> = [(2, 20), (1, 10)].into_iter().collect();
        assert_eq!(a, b);

        let mut c = b.clone();
        c.insert(3, 30);
        assert_ne!(a, c);
    }

    #[test]
    fn debug_output_looks_like_a_map() {
        let dict = Dict::from([("a", 1)]);
        let text = format!("{dict:?}");
        assert!(text.contains('a'));
        assert!(text.contains('1'));
    }

    #[test]
    fn extend_and_from_iterator() {
        let mut dict = Dict::from([(1, 1)]);
        dict.extend([(2, 2), (3, 3)]);
        assert_eq!(dict.len(), 3);

        let collected: Dict<i32, i32> = (0..5).map(|i| (i, i * i)).collect();
        assert_eq!(collected.get(&4), Some(&16));
    }

    #[test]
    fn borrow_based_iteration_of_references() {
        let dict = Dict::from([("a", 1)]);
        let borrowed: Vec<_> = (&dict).into_iter().collect();
        assert_eq!(borrowed, vec![(&"a", &1)]);
    }

    #[test]
    fn custom_hasher_is_honored() {
        let dict: CollapseDict<i32, i32> =
            Dict::with_hasher(BuildHasherDefault::<CollapseHasher>::default());
        assert_eq!(dict.capacity(), 0);
        let _ = dict.hasher();
    }

    #[test]
    fn values_can_be_complex_types() {
        #[derive(Debug, PartialEq)]
        struct User {
            name: String,
            age: u8,
        }

        let mut dict: Dict<u64, User> = Dict::new();
        dict.insert(
            1,
            User {
                name: "panda".to_string(),
                age: 3,
            },
        );
        assert_eq!(dict[&1].name, "panda");
    }

    #[test]
    fn many_inserts_and_removals_stay_consistent() {
        let mut dict: Dict<i32, i32> = Dict::new();
        for round in 0..20 {
            for i in 0..100 {
                dict.insert(i, i + round);
            }
            for i in 0..50 {
                assert_eq!(dict.remove(&i), Some(i + round));
            }
            assert_eq!(dict.len(), 50);
            for i in 50..100 {
                assert_eq!(dict.get(&i), Some(&(i + round)));
            }
        }
    }

    #[test]
    fn shrink_to_fit_also_shrinks_nodes_and_keeps_chains_valid() {
        let mut dict: Dict<i32, i32> = Dict::with_capacity(1024);
        for i in 0..1000 {
            dict.insert(i, i);
        }
        dict.retain(|k, _| *k < 5);
        let buckets_before = dict.buckets.len();
        let nodes_capacity_before = dict.nodes.capacity();
        assert!(nodes_capacity_before > dict.nodes.len());

        dict.shrink_to_fit();

        assert_eq!(dict.len(), 5);
        assert!(dict.buckets.len() < buckets_before);
        assert_eq!(dict.capacity(), dict.buckets.len() / LOAD_DEN * LOAD_NUM);
        assert!(dict.capacity() >= dict.len());
        assert!(dict.nodes.capacity() < nodes_capacity_before);
        assert!(dict.nodes.capacity() >= dict.nodes.len());
        // 收缩会重建桶链，所有保留键必须仍然可达，删除的键必须查不到。
        for i in 0..1000 {
            let expected = (i < 5).then_some(&i);
            assert_eq!(dict.get(&i), expected);
        }
        // 收缩后仍能正常扩容、插入与删除。
        for i in 5..100 {
            dict.insert(i, i);
        }
        assert_eq!(dict.len(), 100);
        assert_eq!(dict.remove(&50), Some(50));
        assert_eq!(dict.get(&50), None);
    }

    #[test]
    fn shrink_to_fit_on_empty_dict_releases_both_buffers() {
        let mut dict: Dict<i32, i32> = Dict::with_capacity(256);
        for i in 0..200 {
            dict.insert(i, i);
        }
        dict.clear();
        dict.shrink_to_fit();
        assert!(dict.is_empty());
        assert_eq!(dict.capacity(), 0);
        assert_eq!(dict.buckets.len(), 0);
        assert_eq!(dict.nodes.capacity(), 0);
        dict.insert(1, 1);
        assert_eq!(dict.get(&1), Some(&1));
    }

    #[test]
    fn clear_survives_destructor_panic_and_stays_consistent() {
        let mut dict: CollapseDict<i32, DropBomb> = CollapseDict::default();
        for i in 0..20 {
            let value = if i == 7 {
                DropBomb::armed()
            } else {
                DropBomb::inert()
            };
            dict.insert(i, value);
        }
        let before = dict.capacity();

        let result = catch_unwind(AssertUnwindSafe(|| dict.clear()));

        assert!(result.is_err(), "析构 panic 应传播给调用方");
        assert!(dict.is_empty());
        assert_eq!(dict.len(), 0);
        assert_eq!(dict.capacity(), before, "clear 仍应保留桶数组容量");
        for i in 0..40 {
            assert!(dict.get(&i).is_none());
            assert!(!dict.contains_key(&i));
        }
        // 空字典仍可安全复用（包括触发扩容）。
        for i in 0..40 {
            let old = dict.insert(i, DropBomb::inert());
            assert!(old.is_none());
        }
        assert_eq!(dict.len(), 40);
        for i in 0..40 {
            assert!(dict.get(&i).is_some());
        }
    }

    #[test]
    fn retain_predicate_panic_leaves_all_entries_and_chains_intact() {
        let mut dict: CollapseDict<i32, i32> = CollapseDict::default();
        for i in 0..7 {
            dict.insert(i, i);
        }
        let before = dict.capacity();

        let result = catch_unwind(AssertUnwindSafe(|| {
            dict.retain(|k, v| {
                assert!(*k != 4, "predicate bomb");
                *v += 100;
                *k % 2 == 1
            });
        }));

        assert!(result.is_err(), "谓词 panic 应传播给调用方");
        assert_eq!(dict.len(), 7, "谓词 panic 时不得提前删除任何条目");
        assert_eq!(dict.capacity(), before);
        for k in 0..7 {
            // 0..4 已执行过谓词（值被改写）；k == 4 时谓词直接 panic；
            // k > 4 尚未访问。所有条目的结构都必须原样保留。
            let expected = if k < 4 { k + 100 } else { k };
            assert_eq!(dict.get(&k), Some(&expected), "键 {k} 必须仍然可达");
        }
        // 中断后再次调用 retain 应正常提交。
        dict.retain(|k, _| k % 2 == 1);
        assert_eq!(dict.len(), 3);
        for k in [1, 3, 5] {
            assert!(dict.contains_key(&k));
        }
        for k in [0, 2, 4, 6] {
            assert!(!dict.contains_key(&k));
        }
    }

    #[test]
    fn retain_destructor_panic_keeps_remaining_entries_reachable() {
        let mut dict: CollapseDict<i32, DropBomb> = CollapseDict::default();
        for i in 0..7 {
            let value = if i == 3 {
                DropBomb::armed()
            } else {
                DropBomb::inert()
            };
            dict.insert(i, value);
        }
        let before = dict.capacity();

        let result = catch_unwind(AssertUnwindSafe(|| dict.retain(|k, _| *k != 3)));

        assert!(result.is_err(), "被删除条目的析构 panic 应传播给调用方");
        assert_eq!(dict.len(), 6);
        assert_eq!(dict.capacity(), before);
        assert!(!dict.contains_key(&3));
        for k in [0, 1, 2, 4, 5, 6] {
            assert!(dict.get(&k).is_some(), "键 {k} 必须仍然可达");
        }
        // 剩余条目仍可增删改查。
        assert!(dict.insert(7, DropBomb::inert()).is_none());
        assert_eq!(dict.remove(&7).map(|v| v.armed), Some(false));
        assert_eq!(dict.len(), 6);
    }

    #[test]
    fn capacity_overflow_reports_entries_for_both_requested_and_max() {
        let mut dict: Dict<i32, i32> = Dict::with_capacity(10);
        let err = dict.reserve(usize::MAX).unwrap_err();
        assert_eq!(
            err,
            DictError::CapacityOverflow {
                requested: usize::MAX,
                max: MAX_CAPACITY,
            }
        );

        let requested = MAX_CAPACITY + 1;
        let err = dict.reserve(requested).unwrap_err();
        assert_eq!(
            err,
            DictError::CapacityOverflow {
                requested,
                max: MAX_CAPACITY,
            }
        );
        assert!(dict.capacity() <= MAX_CAPACITY);
        // 出错后字典仍可用。
        dict.insert(1, 1);
        assert_eq!(dict.get(&1), Some(&1));
    }

    #[test]
    fn maximum_capacity_is_in_entry_units_and_below_the_u32_limit() {
        assert_eq!(MAX_CAPACITY, 1_879_048_192);
        assert_eq!(MAX_CAPACITY, MAX_BUCKETS / LOAD_DEN * LOAD_NUM);
        assert!(MAX_CAPACITY < EMPTY as usize);
        assert!(MAX_CAPACITY < u32::MAX as usize);
        assert_eq!(
            Dict::<i32, i32>::buckets_for(MAX_CAPACITY),
            MAX_BUCKETS,
            "条目上限应恰好对应最大桶数量"
        );
        // 最大合法节点下标仍远小于 u32 哨兵。
        assert_eq!(
            as_index(MAX_CAPACITY - 1),
            u32::try_from(MAX_CAPACITY - 1).unwrap()
        );
    }

    #[test]
    fn as_index_accepts_largest_valid_index() {
        assert_eq!(as_index(EMPTY as usize - 1), EMPTY - 1);
    }

    #[test]
    #[should_panic(expected = "u32")]
    fn as_index_rejects_the_empty_sentinel_instead_of_wrapping() {
        // 使用 assert 而不是 debug_assert：release 测试也必须拒绝回绕。
        let _ = as_index(EMPTY as usize);
    }

    #[test]
    #[should_panic(expected = "超过字典上限")]
    fn with_capacity_above_the_limit_stops_before_allocating() {
        let _: Dict<i32, i32> = Dict::with_capacity(MAX_CAPACITY + 1);
    }

    #[test]
    fn extend_does_not_trust_an_absurd_size_hint_for_preallocation() {
        struct LyingHint {
            inner: std::vec::IntoIter<(i32, i32)>,
        }

        impl Iterator for LyingHint {
            type Item = (i32, i32);

            fn next(&mut self) -> Option<Self::Item> {
                self.inner.next()
            }

            fn size_hint(&self) -> (usize, Option<usize>) {
                (usize::MAX, None)
            }
        }

        let mut dict: Dict<i32, i32> = Dict::new();
        dict.extend(LyingHint {
            inner: vec![(1, 1), (2, 2)].into_iter(),
        });
        assert_eq!(dict.len(), 2);
        assert_eq!(dict.get(&2), Some(&2));
    }
}
