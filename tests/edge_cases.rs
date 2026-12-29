//! 边界与压力测试：把「容易出错的角落」逐一钉死。
//!
//! 覆盖：空字典、单条目、重复插入、容量极值、全哈希冲突、
//! 大数据量、特殊键类型（String / 元组 / 嵌套容器）、以及迭代器语义。

use std::hash::{BuildHasherDefault, Hasher};

use panda_dict::{Dict, DictError, OrderedDict};

/// 让所有键都落到同一个桶里，用于压测冲突链表。
#[derive(Default)]
struct ConstantHasher;

impl Hasher for ConstantHasher {
    fn finish(&self) -> u64 {
        0
    }
    fn write(&mut self, _bytes: &[u8]) {}
}

type CollapseDict<K, V> = Dict<K, V, BuildHasherDefault<ConstantHasher>>;

// ---------------------------------------------------------------------------
// 空字典
// ---------------------------------------------------------------------------

#[test]
fn empty_dict_operations_are_all_safe() {
    let mut dict: Dict<i32, i32> = Dict::new();

    assert_eq!(dict.len(), 0);
    assert!(dict.is_empty());
    assert_eq!(dict.capacity(), 0);
    assert_eq!(dict.get(&1), None);
    assert_eq!(dict.get_mut(&1), None);
    assert!(!dict.contains_key(&1));
    assert_eq!(dict.remove(&1), None);
    assert_eq!(dict.remove_entry(&1), None);
    assert_eq!(dict.iter().next(), None);
    assert_eq!(dict.keys().count(), 0);
    assert_eq!(dict.values().count(), 0);
    assert_eq!(dict.iter().rev().count(), 0);

    // 错误分支
    assert!(matches!(
        dict.try_get(&1),
        Err(DictError::KeyNotFound { len: 0, .. })
    ));
    assert!(matches!(dict.take(&1), Err(DictError::KeyNotFound { .. })));
    assert!(matches!(
        dict.update(&1, |v| *v += 1),
        Err(DictError::KeyNotFound { .. })
    ));

    // clear 对空字典无害
    dict.clear();
    assert!(dict.is_empty());

    // drain 空字典
    assert_eq!(dict.drain().count(), 0);
}

#[test]
fn empty_ordered_dict_operations_are_all_safe() {
    let mut dict: OrderedDict<i32, i32> = OrderedDict::new();
    assert!(matches!(dict.min(), Err(DictError::EmptyDict { .. })));
    assert!(matches!(dict.max(), Err(DictError::EmptyDict { .. })));
    assert_eq!(dict.first_key_value(), None);
    assert_eq!(dict.last_key_value(), None);
    assert_eq!(dict.pop_first(), None);
    assert_eq!(dict.pop_last(), None);
    assert_eq!(dict.range(..).len(), 0);
    assert_eq!(dict.remove(&1), None);
}

// ---------------------------------------------------------------------------
// 单条目
// ---------------------------------------------------------------------------

#[test]
fn single_entry_lifecycle() {
    let mut dict: Dict<&str, i32> = Dict::new();
    dict.insert("only", 1);
    assert_eq!(dict.len(), 1);
    assert!(!dict.is_empty());

    assert_eq!(dict.remove("only"), Some(1));
    assert!(dict.is_empty());

    // 删空之后仍可继续插入
    dict.insert("again", 2);
    assert_eq!(dict["again"], 2);
}

#[test]
fn single_entry_ordered_dict() {
    let mut dict = OrderedDict::from([(1, "a")]);
    assert_eq!(dict.min().unwrap(), (&1, &"a"));
    assert_eq!(dict.max().unwrap(), (&1, &"a"));
    assert_eq!(dict.pop_first(), Some((1, "a")));
    assert!(dict.is_empty());
}

// ---------------------------------------------------------------------------
// 重复插入与删除
// ---------------------------------------------------------------------------

#[test]
fn repeated_insert_and_remove_cycles() {
    let mut dict: Dict<i32, i32> = Dict::new();
    for round in 0..50 {
        for i in 0..20 {
            dict.insert(i, i * round);
        }
        for i in 0..20 {
            assert_eq!(dict.remove(&i), Some(i * round));
        }
        assert!(dict.is_empty());
    }
    assert_eq!(dict.len(), 0);
}

#[test]
fn removing_twice_returns_none_the_second_time() {
    let mut dict = Dict::from([("a", 1), ("b", 2)]);
    assert_eq!(dict.remove("a"), Some(1));
    assert_eq!(dict.remove("a"), None);
    assert_eq!(dict.len(), 1);
}

#[test]
fn try_insert_is_strict_about_duplicates() {
    let mut dict = Dict::new();
    assert!(dict.try_insert("a", 1).is_ok());
    let err = dict.try_insert("a", 2).unwrap_err();
    assert!(matches!(err, DictError::KeyAlreadyExists { .. }));
    // 被拒绝后原值保持不变
    assert_eq!(dict["a"], 1);
}

// ---------------------------------------------------------------------------
// 容量与内存
// ---------------------------------------------------------------------------

#[test]
fn capacity_never_drops_below_len() {
    let mut dict: Dict<i32, i32> = Dict::new();
    for i in 0..500 {
        dict.insert(i, i);
        assert!(dict.capacity() >= dict.len());
    }
    while !dict.is_empty() {
        dict.remove(&(dict.len() as i32 - 1));
        assert!(dict.capacity() >= dict.len());
    }
}

#[test]
fn shrink_to_fit_releases_memory() {
    let mut dict: Dict<i32, i32> = Dict::with_capacity(1000);
    for i in 0..1000 {
        dict.insert(i, i);
    }
    let big = dict.capacity();
    dict.retain(|k, _| *k < 5);
    dict.shrink_to_fit();
    assert!(dict.capacity() < big);
    assert_eq!(dict.len(), 5);
}

#[test]
fn reserve_with_huge_number_reports_overflow() {
    let mut dict: Dict<i32, i32> = Dict::new();
    assert!(matches!(
        dict.reserve(usize::MAX),
        Err(DictError::CapacityOverflow { .. })
    ));
    // 出错后字典依然可用
    dict.insert(1, 1);
    assert_eq!(dict[&1], 1);
}

#[test]
fn with_capacity_zero_is_allowed() {
    let mut dict: Dict<i32, i32> = Dict::with_capacity(0);
    assert_eq!(dict.capacity(), 0);
    dict.insert(1, 1);
    assert_eq!(dict.len(), 1);
}

// ---------------------------------------------------------------------------
// 哈希冲突
// ---------------------------------------------------------------------------

#[test]
fn full_collision_stress() {
    let mut dict: CollapseDict<i32, i32> = CollapseDict::default();
    for i in 0..200 {
        assert_eq!(dict.insert(i, i * 3), None);
    }
    assert_eq!(dict.len(), 200);
    for i in 0..200 {
        assert_eq!(dict.get(&i), Some(&(i * 3)));
    }
    // 逆序删除：不断触发 swap_remove 的指针修正
    for i in (0..200).rev() {
        assert_eq!(dict.remove(&i), Some(i * 3));
    }
    assert!(dict.is_empty());
}

#[test]
fn partial_collision_removal_keeps_all_nodes_reachable() {
    let mut dict: CollapseDict<i32, i32> = CollapseDict::default();
    for i in 0..100 {
        dict.insert(i, i);
    }
    // 随机（这里用固定步长模拟）删除一半
    for i in (0..100).step_by(3) {
        assert_eq!(dict.remove(&i), Some(i));
    }
    let remaining = 100 - (0..100).step_by(3).count();
    assert_eq!(dict.len(), remaining);
    for i in 0..100 {
        if i % 3 == 0 {
            assert_eq!(dict.get(&i), None);
        } else {
            assert_eq!(dict.get(&i), Some(&i));
        }
    }
    // 全部重新插入后应完全恢复
    for i in 0..100 {
        dict.insert(i, i);
    }
    assert_eq!(dict.len(), 100);
    for i in 0..100 {
        assert_eq!(dict.get(&i), Some(&i));
    }
}

// ---------------------------------------------------------------------------
// 键与值的多样性
// ---------------------------------------------------------------------------

#[test]
fn supports_composite_keys() {
    // 元组键
    let mut grid: Dict<(i32, i32), &str> = Dict::new();
    grid.insert((0, 0), "origin");
    grid.insert((1, 2), "cell");
    assert_eq!(grid.get(&(1, 2)), Some(&"cell"));
    assert_eq!(grid.get(&(2, 1)), None);

    // 字符与 Unicode 键
    let mut emoji: Dict<String, i32> = Dict::new();
    emoji.insert("🐼".to_string(), 1);
    emoji.insert("中文键".to_string(), 2);
    assert_eq!(emoji.get("🐼"), Some(&1));
    assert_eq!(emoji.get("中文键"), Some(&2));
}

#[test]
fn supports_nested_and_unsized_values() {
    let mut nested: Dict<&str, Dict<&str, i32>> = Dict::new();
    let mut inner = Dict::new();
    inner.insert("x", 1);
    nested.insert("outer", inner);
    assert_eq!(nested["outer"]["x"], 1);

    let mut boxed: Dict<&str, Box<dyn std::fmt::Debug>> = Dict::new();
    boxed.insert("boxed", Box::new(42));
    assert!(format!("{:?}", boxed["boxed"]).contains("42"));
}

#[test]
fn ordered_dict_composite_keys() {
    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
    struct Key {
        tenant: String,
        rank: u8,
    }

    let mut dict = OrderedDict::new();
    dict.insert(
        Key {
            tenant: "b".into(),
            rank: 1,
        },
        10,
    );
    dict.insert(
        Key {
            tenant: "a".into(),
            rank: 2,
        },
        20,
    );
    dict.insert(
        Key {
            tenant: "a".into(),
            rank: 1,
        },
        30,
    );

    let tenants: Vec<&str> = dict.keys().map(|k| k.tenant.as_str()).collect();
    assert_eq!(tenants, vec!["a", "a", "b"]);
    assert_eq!(dict.min().unwrap().1, &30);
}

// ---------------------------------------------------------------------------
// 迭代器语义
// ---------------------------------------------------------------------------

#[test]
fn retain_edge_cases() {
    let mut dict: Dict<i32, i32> = Dict::from([(1, 1), (2, 2), (3, 3)]);

    // 全部保留
    dict.retain(|_, _| true);
    assert_eq!(dict.len(), 3);

    // 全部删除
    dict.retain(|_, _| false);
    assert_eq!(dict.len(), 0);
    assert!(dict.is_empty());

    // 空字典上 retain 不应 panic
    dict.retain(|_, _| true);
    assert_eq!(dict.len(), 0);

    // 删除后仍可插入并正确查找
    dict.insert(9, 9);
    assert_eq!(dict.get(&9), Some(&9));
}

#[test]
fn double_ended_iteration_visits_every_item_once() {
    let dict: Dict<i32, i32> = (0..50).map(|i| (i, i)).collect();
    let forward: usize = dict.iter().map(|(k, _)| *k as usize).sum();
    let backward: usize = dict.iter().rev().map(|(k, _)| *k as usize).sum();
    assert_eq!(forward, backward);
    assert_eq!(forward, (0..50).sum::<usize>());
}

#[test]
fn drain_then_reuse() {
    let mut dict: Dict<i32, i32> = (0..10).map(|i| (i, i)).collect();
    assert_eq!(dict.drain().count(), 10);
    assert!(dict.is_empty());
    for i in 0..5 {
        dict.insert(i, i * 2);
    }
    assert_eq!(dict.len(), 5);
    assert_eq!(dict.get(&3), Some(&6));
}

#[test]
fn collect_back_and_forth() {
    let source: Dict<i32, i32> = (0..20).map(|i| (i, i)).collect();
    let vec: Vec<(i32, i32)> = source.iter().map(|(k, v)| (*k, *v)).collect();
    let rebuilt: Dict<i32, i32> = vec.into_iter().collect();
    assert_eq!(rebuilt.len(), source.len());
    for (k, v) in &source {
        assert_eq!(rebuilt.get(k), Some(v));
    }
}

// ---------------------------------------------------------------------------
// 大规模数据
// ---------------------------------------------------------------------------

#[test]
fn large_scale_insert_lookup_remove() {
    let n: i32 = 10_000;
    let mut dict: Dict<i32, i32> = Dict::with_capacity(n as usize);
    for i in 0..n {
        dict.insert(i, i * 2);
    }
    assert_eq!(dict.len(), n as usize);
    for i in 0..n {
        assert_eq!(dict.get(&i), Some(&(i * 2)));
    }
    for i in 0..n {
        assert_eq!(dict.remove(&i), Some(i * 2));
    }
    assert!(dict.is_empty());
}

#[test]
fn large_scale_ordered_dict_stays_sorted() {
    let n = 2_000;
    // 逆序插入，验证内部会正确维持升序
    let dict: OrderedDict<i32, i32> = (0..n).rev().map(|i| (i, i)).collect();
    assert_eq!(dict.len(), n as usize);
    let keys: Vec<i32> = dict.keys().copied().collect();
    let mut expected: Vec<i32> = (0..n).collect();
    expected.sort_unstable();
    assert_eq!(keys, expected);
}
