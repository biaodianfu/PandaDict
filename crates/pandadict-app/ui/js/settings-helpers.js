/* ============================================================
 * 熊猫词典 PandaDict - 设置页纯函数（可由 Node 直接导入测试）
 * ============================================================ */

/** 词典状态徽标的展示文案；未知状态原样显示。 */
export function badgeLabel(s) {
  return ({
    ready: '就绪',
    passcode: '需注册码',
    unsupported: '暂不支持',
    failed: '失败',
  })[s] || s;
}

/** 词典图标只接受白名单 MIME 的 base64 data URL（其余一律回退到内置图标）。 */
const SAFE_ICON_DATA_URL = /^data:image\/(?:png|jpeg|gif|webp|x-icon|svg\+xml);base64,[A-Za-z0-9+/=]+$/;

export function isSafeIconDataUrl(icon) {
  return typeof icon === 'string' && SAFE_ICON_DATA_URL.test(icon);
}
