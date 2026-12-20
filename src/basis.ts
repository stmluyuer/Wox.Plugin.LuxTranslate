import { scopeOf, sourceOf, type Edition, type Entry, type Notebook, type Term } from "./notebook"
import { contextWindow } from "./continuity"
import { locate } from "./revisions"
import { matchTerms } from "./text"

// 已用材料是快照。新请求只能跟随同一连读、同一份已选用途或仍启用的同义项；
// 切换词表、结束连读、打开历史都不是附加新材料的许可。
export function basis(book: Notebook, doc: Entry, edition: Edition, index?: number) {
  const previous = scopeOf(edition, index)
  const part = index === undefined ? undefined : edition.units[index]
  let references = previous.references
  let link = previous.link
  if (link) {
    const lines = link.session === book.reading?.session ? link.lines : []
    const current = contextWindow(lines, sourceOf(edition))
    references = current.references
    link = current.used.length ? { session: link.session, lines: current.used } : undefined
  }
  const originalTerms = matchTerms(part?.source ?? sourceOf(edition), previous.terms)
  const terms = originalTerms.filter(t => {
    const matches = (item: Term) => item.source === t.source && item.target === t.target && item.note === t.note
    if (t.lane) return book.reading?.session === t.lane && book.reading.terms.some(matches)
    if (!t.book) return true
    return t.book === book.book && book.books.some(item => item.book === t.book && matches(item))
  })
  const usage = part?.usage
  let detail: string | undefined
  if (usage && !edition.isolated) {
    // 只认首译明确作为物品用途送出的那一组，绝不顺取下一段。合并超出原范围时失效。
    const active = doc.editions[doc.active]
    const at = locate(active.units, usage.keys)
    if (at && at.span.every((_, i) => scopeOf(active, at.start + i).origin === previous.origin)) {
      detail = at.span
        .map(u => u.before + u.source)
        .join("")
        .trim()
    }
  }
  const unavailable = !!(previous.missingBasis || terms.length < originalTerms.length || references.length < previous.references.length || (usage && !detail))
  const changed = !unavailable && (references.some((x, i) => previous.references[i] !== x) || !!(usage?.text && detail !== usage.text))
  return { references, link, terms, detail, unavailable, changed }
}
