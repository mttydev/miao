/**
 * CJK-aware text merging and spoken Chinese punctuation matching iOS & Android `DictationText`.
 */
export function mergeDictation(base: string, words: string): string {
  if (!words) return base
  if (!base) return words
  if (base.endsWith(" ") || base.endsWith("\n") || base.endsWith("\t")) {
    return base + words
  }
  const cp = base.codePointAt(base.length - 1) ?? 0
  const unspaced =
    (cp >= 0x3000 && cp <= 0x303f) ||
    (cp >= 0x3040 && cp <= 0x30ff) ||
    (cp >= 0x31f0 && cp <= 0x31ff) ||
    (cp >= 0x3400 && cp <= 0x4dbf) ||
    (cp >= 0x4e00 && cp <= 0x9fff) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xff00 && cp <= 0xffef) ||
    (cp >= 0xac00 && cp <= 0xd7af)
  const lastChar = base[base.length - 1]
  if (unspaced || "，。！？；：、,.!?;:".includes(lastChar)) {
    return base + words
  }
  return `${base} ${words}`
}

export function punctuateDictation(words: string, chinese: boolean): string {
  if (!chinese) return words
  const rules: [string, string][] = [
    ["逗号", "，"],
    ["句号", "。"],
    ["问号", "？"],
    ["感叹号", "！"],
    ["顿号", "、"],
    ["冒号", "："],
    ["分号", "；"],
    ["换行", "\n"],
  ]
  return rules.reduce((acc, [from, to]) => acc.split(from).join(to), words)
}
