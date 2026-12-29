//! 集成测试：从「使用者」视角验证公开 API 的完整流程。
//!
//! 这里只使用 `panda_dict` 的公开接口，模拟真实业务场景。

use panda_dict::{
    assert_same, count_where, invert, invert_unique, keys_of, merge, Dict, DictError, DictResult,
    Dictionary, OrderedDict,
};

/// 场景一：配置中心的键值读写。
#[test]
fn config_store_workflow() {
    let mut config: Dict<String, String> = Dict::new();

    // 写入
    assert_eq!(config.insert("host".into(), "127.0.0.1".into()), None);
    assert_eq!(config.insert("port".into(), "8080".into()), None);

    // 覆盖写：返回旧值
    let old = config.insert("port".into(), "9090".into());
    assert_eq!(old, Some("8080".into()));

    // 用 &str 查询 String 键（Borrow 模式）
    assert_eq!(config.get("host").map(String::as_str), Some("127.0.0.1"));
    assert_eq!(config.len(), 2);
}

/// 场景二：库存扣减——必须存在的键才允许更新。
#[test]
fn inventory_deduction_rejects_missing_key() {
    let mut stock: Dict<&str, u32> = Dict::from([("apple", 10), ("banana", 3)]);

    fn deduct(stock: &mut Dict<&str, u32>, item: &str, count: u32) -> DictResult<()> {
        stock.update(item, |v| *v -= count)
    }

    assert!(deduct(&mut stock, "apple", 4).is_ok());
    assert_eq!(stock["apple"], 6);

    // 不存在的商品必须报错，而不是被隐式创建
    let err = deduct(&mut stock, "orange", 1).unwrap_err();
    assert!(matches!(err, DictError::KeyNotFound { .. }));
    assert!(!stock.contains_key("orange"));
}

/// 场景三：完整的错误处理链路（Result 传播）。
#[test]
fn error_can_be_propagated_with_question_mark() {
    fn pipeline(dict: &mut Dict<&str, i32>) -> DictResult<i32> {
        dict.insert("a", 1);
        let value = dict.try_get("a")?.to_owned();
        dict.update("a", |v| *v += value)?;
        dict.take("a")
    }

    let mut dict = Dict::new();
    assert_eq!(pipeline(&mut dict).unwrap(), 2);
    assert!(dict.is_empty());

    // 中间步骤失败时整体返回错误
    fn broken(dict: &mut Dict<&str, i32>) -> DictResult<i32> {
        dict.update("missing", |v| *v += 1)?;
        Ok(0)
    }
    let mut dict = Dict::new();
    assert!(broken(&mut dict).is_err());
}

/// 场景四：遍历与聚合。
#[test]
fn iteration_and_aggregation() {
    let mut dict: Dict<&str, i32> = Dict::new();
    for (i, key) in ["a", "b", "c", "d"].into_iter().enumerate() {
        dict.insert(key, i as i32);
    }

    // 值求和（&i32 也可以直接 sum）
    let total: i32 = dict.values().sum();
    assert_eq!(total, 6); // 0 + 1 + 2 + 3

    // 原地变换
    for (_, v) in dict.iter_mut() {
        *v *= 10;
    }
    assert_eq!(dict.values().copied().sum::<i32>(), 60);

    // 过滤后收集（值为 0/10/20/30，其中 >= 20 的有 2 个）
    let big: Vec<&str> = dict
        .iter()
        .filter(|(_, v)| **v >= 20)
        .map(|(k, _)| *k)
        .collect();
    assert_eq!(big.len(), 2);

    // 消费型遍历
    let owned: Vec<(&str, i32)> = dict.into_iter().collect();
    assert_eq!(owned.len(), 4);
}

/// 场景五：Entry API 做分组聚合。
#[test]
fn entry_api_grouping() {
    let records = [
        ("beijing", 100),
        ("shanghai", 200),
        ("beijing", 50),
        ("shanghai", 300),
    ];

    let mut by_city: Dict<&str, Vec<i32>> = Dict::new();
    for (city, amount) in records {
        by_city.entry(city).or_default().push(amount);
    }

    assert_eq!(by_city.len(), 2);
    assert_eq!(by_city["beijing"], vec![100, 50]);
    assert_eq!(by_city["shanghai"], vec![200, 300]);

    // and_modify 只影响已存在的键
    by_city
        .entry("shenzhen")
        .and_modify(|v| v.push(1))
        .or_default();
    assert_eq!(by_city["shenzhen"], Vec::<i32>::new());
}

/// 场景六：有序字典做排行榜与区间统计。
#[test]
fn ordered_dict_ranking_and_range() {
    let mut ranking: OrderedDict<i32, &str> = OrderedDict::new();
    ranking.insert(300, "alice");
    ranking.insert(100, "bob");
    ranking.insert(200, "carol");

    // 按分数升序
    assert_eq!(
        ranking.keys().copied().collect::<Vec<_>>(),
        vec![100, 200, 300]
    );
    assert_eq!(ranking.max().unwrap(), (&300, &"alice"));
    assert_eq!(ranking.floor_key_value(&250), Some((&200, &"carol")));
    assert_eq!(ranking.range(150..=300).len(), 2);

    // Top-1
    assert_eq!(ranking.pop_last(), Some((300, "alice")));
    assert_eq!(ranking.len(), 2);
}

/// 场景七：同一份业务代码同时服务两种实现（trait 抽象）。
#[test]
fn generic_code_serves_both_implementations() {
    /// 计算总金额：不关心底层是哈希字典还是有序字典
    fn total<K, D: Dictionary<K, i32>>(dict: &D) -> i32 {
        dict.iter().map(|(_, v)| *v).sum()
    }

    /// 归一化：把所有值缩放到 0~1
    fn normalize<K: Clone + Eq + std::hash::Hash, D: Dictionary<K, i32>>(dict: &mut D) {
        let sum = total(dict);
        if sum == 0 {
            return;
        }
        let keys: Vec<K> = dict.iter().map(|(k, _)| k.clone()).collect();
        for key in keys {
            if let Some(v) = dict.get_mut(&key) {
                *v = (*v * 100) / sum;
            }
        }
    }

    let mut hash: Dict<&str, i32> = Dict::from([("a", 1), ("b", 3)]);
    normalize(&mut hash);
    assert_eq!(total(&hash), 100);

    let mut ordered: OrderedDict<&str, i32> = OrderedDict::from([("a", 1), ("b", 3)]);
    normalize(&mut ordered);
    assert_eq!(total(&ordered), 100);
}

/// 场景八：算法工具函数。
#[test]
fn algorithm_helpers() {
    let mut left: Dict<&str, i32> = Dict::from([("a", 1), ("b", 2)]);
    let right: Dict<&str, i32> = Dict::from([("b", 20), ("c", 30)]);
    merge(&mut left, &right, |_k, old, new| old + new);
    assert_eq!(left.len(), 3);
    assert_eq!(left["b"], 22);

    let flipped: Dict<i32, &str> = invert(&Dict::from([("a", 1), ("b", 2)]));
    assert_eq!(flipped.get(&2), Some(&"b"));

    assert!(invert_unique(&Dict::from([("a", 1)])).is_ok());
    assert!(invert_unique(&Dict::from([("a", 1), ("b", 1)])).is_err());

    assert_eq!(count_where(&left, |_, v| *v > 10), 2);
    assert_eq!(keys_of(&left).len(), 3);
    assert!(assert_same(&left, &left).is_ok());
}

/// 场景九：克隆、相等性与 Debug。
#[test]
fn clone_eq_and_debug() {
    let original = Dict::from([("a", vec![1, 2]), ("b", vec![3])]);
    let cloned = original.clone();
    assert_eq!(original, cloned);

    let mut modified = cloned;
    modified.insert("c", vec![4]);
    assert_ne!(original, modified);

    let text = format!("{original:?}");
    assert!(text.contains('a'));
}

/// 场景十：下标语法在键缺失时 panic（可失败访问请用 `get` / `try_get`）。
#[test]
#[should_panic(expected = "不存在")]
fn indexing_a_missing_key_panics() {
    let dict = Dict::from([("a", 1)]);
    let _ = dict["missing"];
}
