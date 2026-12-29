//! 核心库审查回归测试：只通过公开 API 验证可观察的语义与 panic 安全。

use std::panic::{catch_unwind, AssertUnwindSafe};

use panda_dict::{merge, Dict, DictError, OrderedDict, MAX_CAPACITY};

#[test]
fn ordered_batch_builders_keep_the_last_duplicate_value() {
    let pairs = vec![(2, "old"), (1, "a"), (2, "new"), (2, "newest")];

    let from_vec = OrderedDict::from_vec(pairs.clone());
    let collected: OrderedDict<i32, &str> = pairs.into_iter().collect();

    for dict in [&from_vec, &collected] {
        assert_eq!(dict.keys().copied().collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(dict.get(&1), Some(&"a"));
        assert_eq!(dict.get(&2), Some(&"newest"));
    }
}

#[test]
fn ordered_extend_and_append_override_with_newer_values() {
    let mut dict = OrderedDict::from([(1, 10), (2, 20)]);
    dict.extend([(2, 200), (3, 300), (3, 333)]);
    assert_eq!(dict.get(&1), Some(&10));
    assert_eq!(dict.get(&2), Some(&200));
    assert_eq!(dict.get(&3), Some(&333));

    let other = OrderedDict::from([(1, 100), (4, 400)]);
    dict.append(other);
    assert_eq!(dict.get(&1), Some(&100));
    assert_eq!(dict.get(&2), Some(&200));
    assert_eq!(dict.get(&3), Some(&333));
    assert_eq!(dict.get(&4), Some(&400));
}

#[test]
fn capacity_overflow_requested_and_max_are_both_entry_counts() {
    let mut dict: Dict<i32, i32> = Dict::with_capacity(10);
    let requested = MAX_CAPACITY + 1;
    assert_eq!(
        dict.reserve(requested),
        Err(DictError::CapacityOverflow {
            requested,
            max: MAX_CAPACITY,
        })
    );
    assert_eq!(
        dict.reserve(usize::MAX),
        Err(DictError::CapacityOverflow {
            requested: usize::MAX,
            max: MAX_CAPACITY,
        })
    );
    assert!(dict.capacity() <= MAX_CAPACITY);

    // 拒绝超限请求后字典仍可正常使用。
    dict.insert(1, 1);
    assert_eq!(dict.get(&1), Some(&1));
}

#[test]
fn zero_capacity_is_valid_and_does_not_report_invalid_capacity() {
    let mut dict: Dict<i32, i32> = Dict::with_capacity(0);
    assert_eq!(dict.capacity(), 0);
    assert_eq!(dict.reserve(0), Ok(()));
    dict.insert(1, 1);
    assert_eq!(dict.get(&1), Some(&1));
}

#[test]
fn dict_drain_clears_entries_but_preserves_allocated_capacity() {
    let mut dict: Dict<i32, i32> = (0..500).map(|i| (i, i * 2)).collect();
    let capacity_before = dict.capacity();
    assert!(capacity_before >= 500);

    let first: Vec<(i32, i32)> = dict.drain().take(3).collect();
    assert_eq!(first.len(), 3);
    assert!(dict.is_empty());
    assert_eq!(dict.len(), 0);
    assert_eq!(
        dict.capacity(),
        capacity_before,
        "与 std HashMap::drain 一致：容量应保留"
    );

    // 旧桶链必须已清空；保留的缓冲区可以立即复用。
    for i in 0..500 {
        assert_eq!(dict.get(&i), None);
    }
    for i in 0..100 {
        dict.insert(i, i);
    }
    assert_eq!(dict.len(), 100);
    assert_eq!(dict.get(&42), Some(&42));
}

#[test]
fn merge_combine_panic_does_not_lose_the_existing_entry() {
    let mut target: Dict<&str, i32> = Dict::from([("keep", 1), ("merge", 2)]);
    let other: Dict<&str, i32> = Dict::from([("merge", 20)]);

    let result = catch_unwind(AssertUnwindSafe(|| {
        merge(&mut target, &other, |_key, _old, _new| {
            panic!("combine failed");
        });
    }));

    assert!(result.is_err());
    assert_eq!(target.get("merge"), Some(&2));
    assert_eq!(target.get("keep"), Some(&1));
    assert_eq!(target.len(), 2);

    merge(&mut target, &other, |_key, old, new| old + new);
    assert_eq!(target.get("merge"), Some(&22));
}
