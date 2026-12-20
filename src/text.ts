/// <reference lib="es2022.intl" />

export interface Segment {
  text: string
  before: string
  literal?: boolean
}

export const blockLimit = 1200
const sentenceBreaker = new Intl.Segmenter("und", { granularity: "sentence" })
const hasLetter = new RegExp("\\p{L}", "u")
const placeholder =
  /\{\{[^\r\n{}]+\}\}|\$?\{[^\s{}\r\n][^{}\r\n]{0,100}\}|%(?:\d+\$)?[-+0#]*\d*(?:\.\d+)?[diuoxXfFeEgGcsap](?![a-zA-Z])|%[A-Za-z_]\w*%|\[(?:[A-Z0-9]|F\d{1,2}|(?:Ctrl|Shift|Alt|Cmd|Esc|Enter|Tab|Space|Backspace|Delete|Home|End|PageUp|PageDown|Up|Down|Left|Right)(?:\+\w+)*)\](?!\()/g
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

// 句数相同也可能只是碰巧。数字和不可译标记必须落在对应句；保留了原拼写的
// 名字只在两边都有而且位置相冲突时当反证，译名被音译不据此推断句子归属。
function compatibleAnchors(original: string[], translated: string[]): boolean {
  const positions = (parts: string[]) => {
    const names = new Map<string, number>()
    parts.forEach((part, i) => {
      const tokens = part.replace(protectedParts, " ").match(/[A-Za-z][A-Za-z0-9_-]*|[\u3400-\u9fff]{2,}/g) || []
      for (const token of tokens) {
        if (!/[A-Z\u3400-\u9fff]/.test(token) && !/^(?:shift|ctrl|alt|esc|enter|tab|space)$/i.test(token)) continue
        const key = token.toLowerCase()
        names.set(key, names.has(key) && names.get(key) !== i ? -1 : i)
      }
    })
    return names
  }
  function anchors(sentence: string) {
    const fixed = sentence.match(protectedParts) || []
    return [...fixed, ...quantities(sentence).map(q => q.key)].sort().join("\0")
  }
  if (original.some((part, i) => anchors(part) !== anchors(translated[i]))) return false
  const left = positions(original)
  const right = positions(translated)
  return !Array.from(left).some(([name, i]) => {
    const j = right.get(name)
    return i >= 0 && j !== undefined && j >= 0 && i !== j
  })
}

export function alignText(source: string, translation: string): Array<{ source: string; translation: string }> {
  if (/[|\t]/.test(source)) return [{ source, translation }]
  const original = sentences(source)
  const translated = sentences(translation)
  // 译者可能合句、拆句或重排；不要把多出来的句子随意塞给某一句。
  if (original.length < 2 || original.length !== translated.length || original.some((item, i) => !item.trim() || !translated[i].trim()) || !compatibleAnchors(original, translated)) {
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

interface Measure extends Signal {
  bound?: string
  change?: string
  direction?: string
}

function quantities(text: string): Measure[] {
  const plain = text.replace(protectedParts, " ").normalize("NFKC").replace(/−/g, "-")
  return Array.from(plain.matchAll(quantity), match => {
    const [, prefix, value, suffix] = match
    const unit = prefix === "百分之" ? "%" : prefix === "千分之" ? "‰" : units.get((prefix || suffix || "").toLowerCase()) || ""
    const start = match.index!
    const before = plain.slice(Math.max(0, start - 60), start).toLowerCase()
    const after = plain.slice(start + match[0].length, start + match[0].length + 8)
    return { label: match[0], key: value.replace(/[,\s]/g, "") + unit, ...numericContext(before, after) }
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

// 限定词只在两个版本都有可对照的证据时提示；不凭某个词消失就断言译错。
function numericContext(before: string, after: string): { bound?: string; change?: string; direction?: string } {
  const left = before.trimEnd()
  const right = after.trimStart()
  let bound: string | undefined
  if (/(?:<=|≤|at most|no more than|not more than|up to|不超过|不高于|至多|最多)$/.test(left) || /^以下/.test(right)) bound = "≤"
  else if (/(?:>=|≥|at least|no less than|not less than|不少于|不低于|至少)$/.test(left) || /^以上/.test(right)) bound = "≥"
  else if (/(?:<|less than|fewer than|under|below|不满|不足|低于|小于|少于)$/.test(left) || /^(?:未満|未满)/.test(right)) bound = "<"
  else if (/(?:>|more than|greater than|over|above|超过|高于|大于|多于)$/.test(left) || /^を超え/.test(right)) bound = ">"
  const action = left.match(/\b(increas\w*|rais\w*|boost\w*|rose|ris\w*|grew|grow\w*|decreas\w*|reduc\w*|lower\w*|drop\w*|cut|fall\w*|fell)\b[^.,;!?]{0,36}\b(to|by)$/)
  if (action) return { bound, change: action[2], direction: /^(?:inc|rai|boo|ro|ris|gr)/.test(action[1]) ? "↑" : "↓" }
  const verb = left.match(/(增加|提升|提高|增大|上涨|上升|升|增|涨|降低|下降|减少|减小|削减|下跌|降|减|跌)(至|到|了)?$/)
  if (verb) return { bound, change: verb[2] === "至" || verb[2] === "到" ? "to" : "by", direction: /^[增提上升涨]/.test(verb[1]) ? "↑" : "↓" }
  return { bound }
}

function riskNotes(source: string, translation: string, left: Measure[], right: Measure[], zh: boolean): string[] {
  const notes: string[] = []
  // 同一数值多次出现时无法靠数值判断对应关系，宁可不提示。
  const unique = (values: Measure[]) => {
    const map = new Map<string, Measure | undefined>()
    for (const value of values) map.set(value.key, map.has(value.key) ? undefined : value)
    return map
  }
  const original = unique(left)
  const translated = unique(right)
  for (const value of left) {
    const other = translated.get(value.key)
    if (!original.get(value.key) || !other) continue
    if (value.bound && other.bound && value.bound !== other.bound) {
      notes.push((zh ? "请核对条件边界：" : "Check threshold: ") + value.bound + " " + value.label + " → " + other.bound + " " + other.label)
      break
    }
    if (value.direction && other.direction && value.direction !== other.direction) {
      notes.push((zh ? "请核对增减方向：" : "Check direction: ") + value.direction + " " + value.label + " → " + other.direction + " " + other.label)
      break
    }
    if (value.change && other.change && value.change !== other.change) {
      const describe = (n: Measure) => (n.change === "to" ? (zh ? "变至 " : "to ") : zh ? "变动幅度 " : "by ") + n.label
      notes.push((zh ? "请核对变化量：" : "Check amount of change: ") + describe(value) + " → " + describe(other))
      break
    }
  }
  const plain = (s: string) => s.replace(protectedParts, " ").normalize("NFKC").toLowerCase().replace(/’/g, "'")
  const a = plain(source)
  const b = plain(translation)
  function contrast(first: RegExp, second: RegExp, message: string) {
    const x = a.match(first)
    const y = a.match(second)
    const u = b.match(first)
    const v = b.match(second)
    if (x && !y && v && !u) notes.push(message + x[0] + " → " + v[0])
    if (y && !x && u && !v) notes.push(message + y[0] + " → " + u[0])
  }
  const day = "(?:本|下|上|这|来)?(?:周[一二三四五六日天]|星期[一二三四五六日天]|明天|今日|明日|[一二三四五六七八九十百\\d]+[日号月]|[月火水木金土日]曜日)"
  const date = "(?:(?:next|this) )?(?:(?:mon|tues|wednes|thurs|fri|satur|sun)day|tomorrow|noon|midnight|week|month|\\d{1,2}(?::\\d{2})?(?: ?[ap]m)?)\\b"
  contrast(
    new RegExp("\\bbefore " + date + "|" + day + "(?:之前|以前|より前|前)"),
    new RegExp("\\b(?:by|no later than) " + date + "|(?:不晚于|截至|最迟到)" + day + "|" + day + "までに"),
    zh ? "请核对期限是否包含当天或截止时点：" : "Check whether the deadline is inclusive: "
  )
  contrast(
    /\b(?:do(?:es)? not have to|don't have to|doesn't have to|need not|needn't|not required to)\b|(?:不必|无需|不用|不需要|必要はない)/,
    /\b(?:must not|mustn't|forbidden to|prohibited from)\b|(?:禁止|严禁|不得|不允许|してはいけない)/,
    zh ? "请核对「不必」与「禁止」：" : "Check optional versus prohibited: "
  )
  contrast(
    /\b(?:provide|share|deliver|send|submit)(?: [\w'-]+){0,5} (?:plan|proposal|estimate)\b|(?:提供|提交|给出|给到|交付|公布)[^。，；\n]{0,8}(?:方案|计划|预估)/,
    /\b(?:will|'ll) (?:have (?:this|it|the \w+) (?:fixed|resolved|completed)|fix|resolve|complete|finish|repair)\b|(?:将|会|保证|承诺)[^。，；\n]{0,12}(?:修好|完成修复|解决问题|修复完毕)/,
    zh ? "请核对承诺的是方案还是完成工作：" : "Check proposed plan versus completed work: "
  )
  if (source.match(placeholder)?.some(key => key.startsWith("[") && translation.includes(key))) {
    contrast(
      /\b(?:hold down|press and hold|hold)\b|(?:按住|长按|長押し)/,
      /\b(?:tap|press once|click once)\b|(?:轻按|点按|按一下|按一次|单击)/,
      zh ? "请核对按住还是点按：" : "Check hold versus tap: "
    )
  }
  return notes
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
  const left = quantities(source)
  const right = quantities(translation)
  compare(zh ? "数字和单位" : "numbers and units", left, right)
  return notes.concat(riskNotes(source, translation, left, right, zh))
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

interface Occurrence {
  word: string
  start: number
  sentence: string
  offset: number
}

// 查词用的上下文也会发往服务。用等长空格隐去代码、路径和参数，保留 UTF-16 索引；
// 不在脱敏后的字符串上重新查找同名词，否则会跳回第一次出现的位置。
function lookupText(source: string): string {
  const hide = (part: string) => part.replace(/[^\r\n]/g, " ")
  const codeLine = /^[ \t]*(?:(?:const|let|var)\s+[\w$]+\s*[:=]|(?:def|function)\s+\w+\s*\(|(?:import|class)\s+\w+|(?:[\w$]+\.)+[\w$]+\s*\()[^\r\n]*/gm
  return splitText(source)
    .map(part => {
      const body = part.literal ? hide(part.text) : part.text.replace(codeLine, hide).replace(protectedParts, hide)
      return part.before + body
    })
    .join("")
}

export function wordOccurrences(source: string): Occurrence[] {
  const plain = lookupText(source)
  const locale = /[\u3040-\u30ff]/.test(plain) ? "ja" : /[\u3400-\u9fff]/.test(plain) ? "zh" : "und"
  const words = new Intl.Segmenter(locale, { granularity: "word" })
  const result: Occurrence[] = []
  for (const part of Array.from(sentenceBreaker.segment(plain))) {
    const sentence = part.segment.trim()
    const base = part.index + part.segment.length - part.segment.trimStart().length
    for (const { isWordLike, segment, index } of Array.from(words.segment(sentence))) {
      if (isWordLike && hasLetter.test(segment)) result.push({ word: segment, start: base + index, sentence, offset: index })
    }
  }
  return result
}

export function selectOccurrence(source: string, start: number, word: string): Occurrence | undefined {
  if (!Number.isInteger(start) || start < 0 || !hasLetter.test(word) || word !== word.trim() || !source.startsWith(word, start)) return undefined
  const plain = lookupText(source)
  if (!plain.startsWith(word, start)) return undefined
  const part = sentenceBreaker.segment(plain).containing(start)
  if (!part || start + word.length > part.index + part.segment.length) return undefined
  const offset = start - part.index - (part.segment.length - part.segment.trimStart().length)
  return { word, start, sentence: part.segment.trim(), offset }
}

export function wordChoices(source: string): string[] {
  const choices = new Map<string, string>()
  for (const { word } of wordOccurrences(source)) {
    const key = word.toLowerCase()
    if (!choices.has(key)) choices.set(key, word)
  }
  return Array.from(choices.values())
}
