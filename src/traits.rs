//! 对「字典」这一抽象行为的泛型刻画。
//!
//! 定义 [`Dictionary`] trait 的好处：业务函数只依赖行为，不依赖具体实现，
//! 从而可以在 [`Dict`](crate::Dict)（哈希字典）与
//! [`OrderedDict`](crate::OrderedDict)（有序字典）之间自由切换。
//!
//! ```
//! use panda_dict::{Dict, Dictionary};
//!
//! /// 统计任意字典实现里的偶数条目的键数量（只依赖 trait，不依赖具体类型）。
//! fn count_even_values<K, D>(dict: &D) -> usize
//! where
//!     K: std::hash::Hash + Eq,
//!     D: Dictionary<K, i32>,
//! {
//!     dict.iter().filter(|(_, v)| *v % 2 == 0).count()
//! }
//!
//! let mut dict = Dict::new();
//! dict.insert("a", 1);
//! dict.insert("b", 2);
//! assert_eq!(count_even_values(&dict), 1);
//! ```

use std::fmt::Debug;

/// 字典（键值对容器）的核心行为契约。
///
/// # 泛型参数
///
/// * `K` —— 键类型；不同实现对键的约束不同（哈希字典要求 `Hash + Eq`，有序字典要求 `Ord`）。
/// * `V` —— 值类型，无任何约束，因此可以是任意数据结构。
///
/// # 为什么用关联类型而不是 `Box<dyn Iterator>`
///
/// 关联类型 `Iter<'a>` 是一个 GAT（泛型关联类型），它让迭代器保持**零开销的静态分发**：
/// 编译器能内联整个遍历过程，且不会为每次迭代付出堆分配代价。
///
/// # 实现者须知
///
/// * `len` 必须等于 `iter().count()`；
/// * `get` / `contains_key` 必须保持一致：前者有值当且仅当后者为 `true`；
/// * `insert` 返回被覆盖的旧值（没有旧值时返回 `None`）。
pub trait Dictionary<K, V> {
    /// 不可变迭代器的具体类型。
    type Iter<'a>: Iterator<Item = (&'a K, &'a V)>
    where
        Self: 'a,
        K: 'a,
        V: 'a;

    /// 返回字典中的条目数量。
    fn len(&self) -> usize;

    /// 判断字典是否为空。
    ///
    /// 默认实现基于 [`Dictionary::len`]，实现者一般无需重写。
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 判断是否包含指定键。
    fn contains_key(&self, key: &K) -> bool;

    /// 获取键对应的值的不可变引用。
    fn get(&self, key: &K) -> Option<&V>;

    /// 获取键对应的值的可变引用。
    fn get_mut(&mut self, key: &K) -> Option<&mut V>;

    /// 插入或覆盖一个键值对，返回被覆盖的旧值。
    fn insert(&mut self, key: K, value: V) -> Option<V>;

    /// 删除一个键值对，返回被删除的值。
    fn remove(&mut self, key: &K) -> Option<V>;

    /// 清空字典，但保留已分配的容量。
    fn clear(&mut self);

    /// 返回一个不可变迭代器，遍历顺序由具体实现决定（哈希字典不保证顺序）。
    fn iter(&self) -> Self::Iter<'_>;
}

/// 便于在调试输出里统一打印任意字典实现。
///
/// ```
/// use panda_dict::{Dict, debug_summary};
///
/// let mut dict = Dict::new();
/// dict.insert("b", 2);
/// dict.insert("a", 1);
/// // 顺序不确定，因此只断言内容片段。
/// let text = debug_summary(&dict);
/// assert!(text.contains("len = 2"));
/// ```
pub fn debug_summary<K, V, D>(dict: &D) -> String
where
    K: Debug,
    V: Debug,
    D: Dictionary<K, V>,
{
    let mut pairs: Vec<String> = dict
        .iter()
        .map(|(k, v)| format!("{k:?} => {v:?}"))
        .collect();
    pairs.sort();
    format!(
        "Dict {{ len = {}, items = [{}] }}",
        dict.len(),
        pairs.join(", ")
    )
}
