/** Collins Trends 数据的基准年份：`data-frequencydata` 的键是“2008 - 年数”。 */
export const COLLINS_TREND_MAX_YEAR = 2008;

/**
 * 解析 `data-frequencydata="300:358|299:437|..."`。
 * 键 300 表示 1708 年、键 0 表示 2008 年；返回按年份升序的实际年份数据。
 * 年份范围与词典原 JS 一致：显示 `[maxYear - years, maxYear]`（含首尾）。
 */
export function parseTrendData(raw, years = 50, maxYear = COLLINS_TREND_MAX_YEAR) {
  const points = [];
  for (const seg of String(raw || '').trim().split('|')) {
    const [age, count] = seg.split(':');
    const yearsAgo = Number(age), value = Number(count);
    if (!Number.isFinite(yearsAgo) || !Number.isFinite(value)) continue;
    const year = maxYear - yearsAgo;
    if (!Number.isFinite(year)) continue;
    points.push({ y: year, c: value });
  }
  if (!points.length) return [];
  const requested = Number.isFinite(Number(years)) ? Math.trunc(Number(years)) : 50;
  const span = requested === -1 ? Math.max(...points.map((p) => maxYear - p.y)) : Math.max(1, requested);
  const floor = maxYear - span;
  return points
    .filter((p) => p.y >= floor && p.y <= maxYear)
    .sort((a, b) => a.y - b.y);
}

/** 在 `.trendChart` 里渲染趋势折线图（复刻词典被剔除的 JS 行为）。
 *  select 决定显示最近多少年（10/50/100/300，默认 50）。 */
export function renderTrendChart(chart) {
  const raw = (chart.getAttribute('data-frequencydata') || '').trim();
  if (!raw) return;
  const mod = chart.closest('.collins_en_cn.trend');
  let range = 50;
  if (mod) {
    const sel = mod.querySelector('.select.selected');
    const m = sel ? sel.className.match(/(?:^|\s)(\d+)(?:\s|$)/) : null;
    if (m) range = Number(m[1]);
  }
  const data = parseTrendData(raw, range, COLLINS_TREND_MAX_YEAR);
  if (data.length < 2) return;
  const W = Math.max(240, chart.clientWidth || 600);
  const H = 170;
  const padL = 38, padR = 12, padT = 22, padB = 24;
  const cw = W - padL - padR, ch = H - padT - padB;
  let min = Infinity, max = -Infinity;
  for (const p of data) { if (p.c < min) min = p.c; if (p.c > max) max = p.c; }
  if (max === min) max = min + 1;
  const x = (i) => padL + (data.length === 1 ? cw / 2 : (i * cw) / (data.length - 1));
  const y = (c) => padT + ch - ((c - min) / (max - min)) * ch;
  const path = data
    .map((p, i) => `${i === 0 ? 'M' : 'L'}${x(i).toFixed(1)},${y(p.c).toFixed(1)}`)
    .join(' ');
  const lastX = x(data.length - 1);
  const base = padT + ch;
  const area = `${path} L${lastX.toFixed(1)},${base} L${x(0).toFixed(1)},${base} Z`;

  // 使用实际年份刻度，而不只画首尾两个数字；约 5 个等距年份标签。
  const ticks = [];
  const tickCount = 4;
  const startYear = data[0].y, endYear = data[data.length - 1].y;
  for (let i = 0; i <= tickCount; i++) {
    const year = Math.round(startYear + ((endYear - startYear) * i) / tickCount);
    const ratio = endYear === startYear ? 0 : (year - startYear) / (endYear - startYear);
    ticks.push({ year, x: padL + cw * ratio });
  }
  const tickMarkup = ticks.map(({ year, x: tx }) =>
    `<line x1="${tx.toFixed(1)}" y1="${base}" x2="${tx.toFixed(1)}" y2="${base + 4}" stroke="#b8c2b8"/>` +
    `<text x="${tx.toFixed(1)}" y="${base + 16}" text-anchor="${tx <= padL + 1 ? 'start' : tx >= padL + cw - 1 ? 'end' : 'middle'}" fill="#666">${year}</text>`
  ).join('');
  const title = range === -1 ? 'Trends · All recorded years' : `Trends · Last ${range} years`;

  chart.innerHTML =
    `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" font-family="Segoe UI,Arial,sans-serif" font-size="10" role="img" aria-label="${title}: ${startYear} to ${endYear}">` +
    `<rect x="0" y="0" width="${W}" height="${H}" fill="#fbfdfb"/>` +
    `<path d="${area}" fill="rgba(44,154,111,0.15)" stroke="none"/>` +
    `<path d="${path}" fill="none" stroke="#2C9A6F" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>` +
    `<line x1="${padL}" y1="${base}" x2="${padL + cw}" y2="${base}" stroke="#b8c2b8"/>` +
    `<text x="${padL + cw / 2}" y="13" text-anchor="middle" fill="#777">${title}</text>` +
    tickMarkup +
    `</svg>`;
}
