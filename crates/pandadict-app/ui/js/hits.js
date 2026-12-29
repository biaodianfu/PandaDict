/**
 * 把后端的逐记录命中归并成“每部词典一张卡片”。
 *
 * 同一部 MDX 的一个词头允许保存多条记录（例如反查词典用同一个英文词
 * 命中多个中文义项，或同形异义词有多个词头记录）。后端为保持顺序和输出
 * 预算仍逐条返回；界面应按 dict_index 归组，保留全部记录，只显示一次
 * 词典标题，并统计“命中 N 条”。
 *
 * 返回的每项：{ dict_index, dict_name, hits: [{ flatIndex, hit }] }。
 * flatIndex 是原始数组下标，用于把渲染后的 Shadow DOM 绑定回原记录。
 */
export function groupLookupHitsByDictionary(hits) {
  if (!Array.isArray(hits)) return [];
  const groups = [];
  const byIndex = new Map();
  hits.forEach((hit, flatIndex) => {
    if (!hit || typeof hit !== 'object' || !Number.isInteger(hit.dict_index)) return;
    let group = byIndex.get(hit.dict_index);
    if (!group) {
      group = { dict_index: hit.dict_index, dict_name: hit.dict_name, hits: [] };
      byIndex.set(hit.dict_index, group);
      groups.push(group);
    }
    group.hits.push({ flatIndex, hit });
  });
  return groups;
}
