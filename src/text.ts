/// <reference lib="es2022.intl" />

export interface Segment {
  text: string
  before: string
  literal?: boolean
}

const blockLimit = 1200
const sentenceBreaker = new Intl.Segmenter("und", { granularity: "sentence" })
const hasLetter = new RegExp("\\p{L}", "u")
const placeholder =
  /\{\{[^\r\n{}]+\}\}|\$?\{[^\s{}\r\n][^{}\r\n]{0,100}\}|%(?:\d+\$)?[-+0#]*\d*(?:\.\d+)?[diuoxXfFeEgGcsap](?![a-zA-Z])|%[A-Za-z_]\w*%|\[(?:[A-Z0-9]|F\d{1,2}|(?:Ctrl|Shift|Alt|Cmd)(?:\+\w+)*)\](?!\()/g
const inlineCode = /``[^`\r\n]+``|`[^`\r\n]+`|<\/?[a-zA-Z][\w:-]*(?:[ \t]+[^<>\r\n]*)?\/?>/
const location =
  /\]\((?:[^()\r\n]|\([^()\r\n]*\))+\)|(?:https?|ftp):\/\/[^\s<>"'`，。；！？]*[^\s<>"'`，。；！？.,;:!?)\]]|(?:[a-zA-Z]:[\\/]|\\\\|(?:^|\s)(?:[.~]?\.?\/))[^<>:"|?*\s`]+|[\w.+-]{1,64}@[\w.-]+\.[a-zA-Z]{2,}/
export function copyableLocations(source: string): string[] {
  const found = source.match(new RegExp(location.source, "g")) || []
  return Array.from(new Set(found.map(x => (x.startsWith("](") ? x.slice(2, -1) : x.trim())))).filter(Boolean)
}
const layout = /\\\|| {0,32}[|\t][ \t|]*|\*\*|~~/
const protectedParts = new RegExp([inlineCode, location, placeholder, layout].map(part => part.source).join("|"), "g")

/** 只替换不可译片段。每个标记只可取回一次，表格和格式边界还要检查顺序。 */
export function protectText(source: string): { text: string; restore: (result: string) => string } {
  let prefix = "LX"
  while (source.includes("[[" + prefix)) prefix += "X"
  const parts: string[] = []
  const row = /[|\t]/.test(source)
  const text = source.replace(row ? tableTokens : protectedParts, part => "[[" + prefix + parts.push(part) + "]]")
  const markers = new RegExp("\\[\\[" + prefix + "(\\d+)\\]\\]", "g")
  const restore = (result: string): string => {
    if (!parts.length) return result
    const seen = new Set<number>()
    let lastBoundary = -1
    const error = new Error("Translation changed protected markers")
    const restored = result.replace(markers, (_, id: string) => {
      const index = Number(id) - 1
      const original = parts[index]
      if (!original || seen.has(index)) throw error
      seen.add(index)
      if (row || /^[ \t|<*~]/.test(original)) {
        if (index < lastBoundary) throw error
        lastBoundary = index
      }
      return original
    })
    if (seen.size !== parts.length || restored.includes("[[" + prefix)) throw error
    return restored
  }
  return { text, restore }
}

// 在句末优先换块；长句退到分句、空格，最后才硬分。不可拆的标记跨界时整体移到下一块。
function chunks(text: string): string[] {
  if (text.length <= blockLimit) return [text]
  const spans = Array.from(text.matchAll(protectedParts), m => ({ start: m.index!, end: m.index! + m[0].length }))
  const result: string[] = []
  let start = 0
  let span = 0
  while (start + blockLimit < text.length) {
    const window = text.slice(start, start + blockLimit + 1)
    const sentences = Array.from(sentenceBreaker.segment(window), part => part.index)
    let cut = sentences[sentences.length - 1]
    if (!cut) {
      const breaks = window.slice(0, blockLimit).match(/[\s,;:，；、：][^\s,;:，；、：]*$/)
      cut = breaks ? breaks.index! + 1 : blockLimit
    }
    if (/[\uD800-\uDBFF]/.test(window[cut - 1])) cut--
    let end = start + cut
    while (span < spans.length && spans[span].end <= end) span++
    if (span < spans.length && spans[span].start < end) {
      end = spans[span].start > start ? spans[span].start : spans[span].end
    }
    result.push(text.slice(start, end))
    start = end
  }
  if (start < text.length) result.push(text.slice(start))
  return result
}

function literalText(text: string): boolean {
  return (
    !hasLetter.test(text.replace(/[|\t]/.test(text) ? tableTokens : protectedParts, "")) ||
    /^(?:[a-zA-Z]:\\|\\\\)[^<>:"|?*]+$/.test(text) ||
    /^(?:0x[\da-f]+|[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}|[a-z]\w*_\w+|[\w.]+::\w+|[\w.]+\(\))$/i.test(text)
  )
}

function tableShape(line: string): string {
  const plain = line.trim().replace(/`[^`]*`|\\\|/g, "")
  const tabs = plain.split("\t").length - 1
  if (tabs) return "tab" + tabs
  const pipes = plain.replace(/^\||\|$/g, "").split("|").length - 1
  return pipes ? "pipe" + pipes : ""
}

export function splitText(text: string): Segment[] {
  const segments: Segment[] = []
  let before = ""
  function add(raw: string, literal = false) {
    const body = raw.trim()
    if (!body) {
      before += raw
      return
    }
    const offset = raw.length - raw.trimStart().length
    before += raw.slice(0, offset)
    segments.push(literal || literalText(body) ? { before, text: body, literal: true } : { before, text: body })
    before = raw.slice(offset + body.length)
  }

  const lines = text.match(/[^\r\n]*(?:\r\n?|\n|$)/g) || []
  const shapes = lines.map(tableShape)
  let paragraph = ""
  function flush() {
    if (paragraph) chunks(paragraph).forEach(chunk => add(chunk))
    paragraph = ""
  }
  for (let i = 0; i < lines.length; i++) {
    const prefix = lines[i].match(/^\s*(?:#{1,6}|>|[-*+]|\d+[.)])[ \t]+/)
    const line = lines[i]
    const fence = /^\s*(`{3,}|~{3,})/.exec(line)
    if (fence) {
      flush()
      const close = new RegExp("^\\s*" + fence[1][0] + "{" + fence[1].length + ",}\\s*$")
      const start = i
      // 未闭合时余下内容也属于代码。
      while (i + 1 < lines.length) {
        i++
        if (close.test(lines[i])) break
      }
      add(lines.slice(start, i + 1).join(""), true)
    } else if (!line.trim()) {
      flush()
      before += line
    } else if (/^(?: {4}|\t)\S/.test(line) && /(?:[;{}]\s*$|^\s*(?:#|\/\/|def |class |function |import |return |const |let |var )|^\s*\w+\s*(?:=|\())/.test(line)) {
      flush()
      const start = i
      while (i + 1 < lines.length && /^(?: {4}|\t)/.test(lines[i + 1])) i++
      add(lines.slice(start, i + 1).join(""), true)
    } else if (shapes[i] && (shapes[i] === shapes[i - 1] || shapes[i] === shapes[i + 1])) {
      // 表格按行请求，分隔符由 protectText 保护；单独出现的管道符不切断普通对话。
      flush()
      chunks(line).forEach(chunk => add(chunk))
    } else if (prefix) {
      flush()
      before += prefix[0]
      chunks(line.slice(prefix[0].length)).forEach(chunk => add(chunk))
    } else {
      paragraph += line
    }
  }
  flush()
  if (before) segments.push({ before: "", text: before, literal: true })
  return segments
}

function sentences(text: string): string[] {
  const parts: string[] = []
  for (const part of Array.from(sentenceBreaker.segment(text))) {
    if (parts.length && !part.segment.trim()) parts[parts.length - 1] += part.segment
    else parts.push(part.segment)
  }
  return parts
}

export function alignText(source: string, translation: string): Array<{ source: string; translation: string }> {
  if (/[|\t]/.test(source)) return [{ source, translation }]
  const original = sentences(source)
  const translated = sentences(translation)
  // 译者可能合句、拆句或重排；不要把多出来的句子随意塞给某一句。
  if (original.length < 2 || original.length !== translated.length || original.some((item, i) => !item.trim() || !translated[i].trim())) {
    return [{ source, translation }]
  }
  return original.map((item, i) => ({ source: item, translation: translated[i] }))
}

const unitGroups = [
  ["%", "percent", "per cent", "パーセント"],
  ["‰"],
  ["ms", "msec", "milliseconds", "millisecond", "毫秒", "ミリ秒"],
  ["s", "sec", "secs", "seconds", "second", "秒钟", "秒"],
  ["min", "mins", "minutes", "minute", "分钟", "分鐘"],
  ["h", "hr", "hrs", "hours", "hour", "小时", "小時", "時間"],
  ["kg", "kilograms", "kilogram", "千克", "公斤"],
  ["g", "grams", "gram", "克"],
  ["mg", "毫克"],
  ["km", "kilometers", "kilometer", "公里", "千米"],
  ["m", "meters", "meter", "米"],
  ["cm", "厘米"],
  ["mm", "毫米"],
  ["km/h", "公里/小时", "千米/小时"],
  ["m/s", "米/秒"],
  ["°C", "摄氏度"],
  ["°F", "华氏度"],
  ["Hz", "赫兹"],
  ["kHz", "千赫兹"],
  ["MHz", "兆赫兹"],
  ["GHz", "吉赫兹"],
  ["B", "bytes", "byte", "字节"],
  ["KB"],
  ["MB"],
  ["GB"],
  ["TB"],
  ["KiB"],
  ["MiB"],
  ["GiB"],
  ["JPY", "円", "日元", "日圓", "日币", "yen"],
  ["USD", "美元", "美金", "dollars", "dollar", "$"],
  ["EUR", "欧元", "€"]
]

const units = new Map<string, string>()
for (const group of unitGroups) {
  for (const alias of group) units.set(alias.toLowerCase(), group[0])
}
const unitPattern = Array.from(units.keys())
  .sort((a, b) => b.length - a.length)
  .map(unit => (unit === "$" ? "\\$" : unit))
  .join("|")
const quantity = new RegExp("(百分之|千分之|[$€])?([-+]?\\d+\\s*[:/]\\s*\\d+|[-+]?\\d{1,3}(?:,\\d{3})+(?:\\.\\d+)?|[-+]?\\d+(?:\\.\\d+)?)(?:[ \\t]*(" + unitPattern + ")(?![a-zA-Z]))?", "gi")

const tableTokens = new RegExp(protectedParts.source + "|" + quantity.source, "gi")

interface Signal {
  label: string
  key: string
}

function quantities(text: string): Signal[] {
  const plain = text.replace(protectedParts, " ").normalize("NFKC").replace(/−/g, "-")
  return Array.from(plain.matchAll(quantity), match => {
    const [, prefix, value, suffix] = match
    const unit = prefix === "百分之" ? "%" : prefix === "千分之" ? "‰" : units.get((prefix || suffix || "").toLowerCase()) || ""
    return { label: match[0], key: value.replace(/[,\s]/g, "") + unit }
  })
}

// 比较多重集而非出现顺序：允许语序调整，但重复参数漏掉一个也要提醒。
function unmatched(left: Signal[], right: Signal[]): string {
  const counts = new Map<string, number>()
  for (const { key } of right) counts.set(key, (counts.get(key) || 0) + 1)
  const labels: string[] = []
  for (const { label, key } of left) {
    const remaining = counts.get(key) || 0
    if (remaining) counts.set(key, remaining - 1)
    else if (labels.length < 3) labels.push(label)
    else return labels.join(", ") + "…"
  }
  return labels.join(", ")
}

function incomplete(text: string): boolean {
  const tail = text.trimEnd().slice(-160)
  return (
    /(?:\[(?:truncated|cut off|已截断|已截斷)\]|【(?:已截断|已截斷)】)$/i.test(tail) ||
    /\S+\s+\S+\s+(?:in order to|as soon as|because of|unless|although|the|an|and|or|but|whether|if|without|must not|do not)(?:\.{3}|…)?$/i.test(tail) ||
    /[^\s，、]{4,}(?:，|、)$/.test(tail)
  )
}

export function qualityNotes(source: string, translation: string, zh: boolean): string[] {
  const notes: string[] = []
  if (incomplete(source)) notes.push(zh ? "原文末尾可能未截全" : "The source may be cut off")
  function compare(name: string, left: Signal[], right: Signal[]) {
    const missing = unmatched(left, right)
    const extra = unmatched(right, left)
    if (missing || extra) notes.push((zh ? "请核对" + name + "：" : "Check " + name + ": ") + (missing || "—") + " → " + (extra || "—"))
  }
  const placeholders = (s: string) => (s.match(placeholder) || []).map(key => ({ key, label: key }))
  compare(zh ? "占位符" : "placeholders", placeholders(source), placeholders(translation))
  compare(zh ? "数字和单位" : "numbers and units", quantities(source), quantities(translation))
  return notes
}

const wordChar = new RegExp("[\\p{L}\\p{M}\\p{N}_]", "u")
function bounded(char: string): boolean {
  return !!char && wordChar.test(char) && !/[\u3040-\u30ff\u3400-\u9fff\uac00-\ud7af]/.test(char)
}

export function matchTerms<T extends { source: string; target: string; note?: string }>(source: string, terms: T[]): T[] {
  const plain = source.replace(protectedParts, " ").normalize("NFKC").toLowerCase()
  const hits: T[] = []
  for (const term of terms) {
    const needle = term.source.trim().normalize("NFKC").toLowerCase()
    if (!needle || !term.target.trim()) continue
    for (let i = plain.indexOf(needle); i !== -1; i = plain.indexOf(needle, i + 1)) {
      if (bounded(needle[0]) && bounded(plain[i - 1])) continue
      if (bounded(needle[needle.length - 1]) && bounded(plain[i + needle.length])) continue
      hits.push(term)
      break
    }
    if (hits.length === 6) break
  }
  return hits
}

export function wordChoices(source: string): string[] {
  const plain = source.replace(protectedParts, " ")
  const locale = /[\u3040-\u30ff]/.test(plain) ? "ja" : /[\u3400-\u9fff]/.test(plain) ? "zh" : "und"
  const words = new Intl.Segmenter(locale, { granularity: "word" })
  const choices = new Map<string, string>()
  for (const { isWordLike, segment } of Array.from(words.segment(plain))) {
    if (!isWordLike || !hasLetter.test(segment)) continue
    const key = segment.toLowerCase()
    if (!choices.has(key)) choices.set(key, segment)
  }
  return Array.from(choices.values())
}
