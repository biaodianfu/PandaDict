/**
 * 用 Web Speech API 合成朗读英文文本（词典未提供例句音频时的兜底，
 * 例如柯林斯例句的 `tts_button` 是空壳、没有任何音频引用）。
 */
export function speakText(text) {
  const t = (text || '').trim();
  if (!t) return false;
  if (!('speechSynthesis' in window)) return false;
  try {
    // 音量小提示：长句或标点换行处用句点确保自然停顿
    window.speechSynthesis.cancel();
    const u = new SpeechSynthesisUtterance(t);
    u.lang = 'en-US';
    u.rate = 0.95;
    window.speechSynthesis.speak(u);
    return true;
  } catch (_) {
    return false;
  }
}
