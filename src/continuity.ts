import type { ReadingLine, Unit } from "./notebook"
import type { Labels } from "./ui"

// 只匹配上一屏的尾部和本屏的开头。保留原文偏移；不做模糊比对、翻译缓存或文本去重。
const breaker = new Intl.Segmenter("und", { granularity: "sentence" })
function spans(text: string) {
  return Array.from(breaker.segment(text), part => ({ text: part.segment.trim(), start: part.index })).filter(p => p.text)
}
export function overlap(previous: string, current: string) {
  if (!previous || !current || previous.trim() === current.trim()) return
  // 只看边缘。避免从长句中间、代码块或表格内部推断阅读位置。
  const a = spans(previous.slice(-4096)).slice(-32)
  const b = spans(current.slice(0, 4096)).slice(0, 33)
  if (previous.length > 4096 && a[0]?.start === 0 && a.length < 32) a.shift()
  for (let n = Math.min(a.length, b.length - 1); n > 0; n--) {
    const suffix = a.slice(-n)
    if (!suffix.every((part, i) => part.text === b[i].text)) continue
    if (new Set(suffix.map(part => part.text)).size < 2 && (n > 1 || suffix[0].text.length < 24)) continue
    const at = b[n].start
    if (!at || /[`|\t]|~~~/.test(current.slice(0, at)) || b[n].text === b[n - 1].text) continue
    return { at, end: Math.max(0, previous.length - 4096) + suffix[0].start }
  }
  return undefined
}

// 条数是授权上限，不是请求预算。优先取最近的完整句；单句过长时不截掉句首的否定词。
export function contextWindow(lines: ReadingLine[], current: string) {
  let budget = 360
  const references: string[] = []
  const latest = lines[lines.length - 1]
  const seam = latest && !latest.removed ? overlap(latest.text, current) : undefined
  const used: ReadingLine[] = []
  for (let i = lines.length - 1; i >= 0 && budget > 0; i--) {
    const line = lines[i]
    if (line.removed) continue
    const raw = line === latest && seam ? line.text.slice(0, seam.end) : line.text
    const source = raw.trim()
    if (!source) continue
    let text = source
    if (text.length > budget) {
      const tail = source.slice(-1024)
      const start = spans(tail).find(p => (p.start || source.length <= 1024) && tail.length - p.start <= budget)
      if (!start) break
      text = tail.slice(start.start)
    }
    used.unshift(line)
    references.unshift(text)
    budget -= text.length
    if (text.length < source.length) break
  }
  return { references, used, at: seam?.at }
}

// 书签只用于显示。面板保留前面重叠的译文，轻译条优先让新内容落在首行。
export function readingView(units: Unit[], say: Labels) {
  const start = units.findIndex(u => u.continues)
  if (start <= 0) return
  const render = (parts: Unit[]) => parts.map(u => u.before + u.text).join("")
  const fresh = render(units.slice(start)).trimStart()
  const label = say("从这里接读", "Continue here")
  const preview = render(units.slice(0, start)).trimEnd() + "\n\n── " + label + " ──\n" + fresh
  const stripLabel = say("接读 · tr /last 看全文", "Continued · tr /last for full text")
  return { fresh, label, stripLabel, preview, start }
}
