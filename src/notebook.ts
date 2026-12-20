import { createHash, randomUUID } from "node:crypto"
import type { Context, PublicAPI } from "@wox-launcher/wox-plugin"
import { isIndexProvider, type LanguageCode } from "./translate"
import type { TranslationSource, Settings } from "./catalog"

export interface ReadingLine {
  id: string
  text: string
  removed?: boolean
}
export interface Term {
  lane?: string
  source: string
  target: string
  note?: string
  book: string
}
export interface Unit {
  rev?: string
  slots?: string[]
  parents?: string[]
  continues?: boolean
  noContext?: boolean
  usage?: { keys: string[]; text?: string }
  before: string
  source: string
  text: string
  fixed?: boolean
  pending?: boolean
  scope?: Pick<Edition, "owner" | "providerName" | "origin" | "from" | "to" | "references" | "terms" | "task" | "tone" | "link" | "missingBasis" | "contextKind">
}
export interface Edition {
  owner: string
  providerName: string
  origin: string
  from: LanguageCode
  to: LanguageCode
  units: Unit[]
  references: string[]
  link?: { session: string; lines: ReadingLine[] }
  missingBasis?: boolean
  isolated?: boolean
  terms: Term[]
  task: "translate" | "write"
  tone?: string
  title: string
  error?: string
  fragment?: string
  range?: number
  appliedSection?: number
  paused?: boolean
  continuous?: boolean
  contextKind?: "reading" | "context"
  alternative?: string
  previousTarget?: string
  ambiguous?: boolean
  unchanged?: boolean
  separate?: boolean
  avoid?: { x: number; y: number; width: number; height: number }
}
export interface Entry {
  id: string
  time: number
  order: number
  editions: Edition[]
  active: number
  prior: number[]
}
export interface Reading {
  session: string
  limit: number
  owner: string
  origin: string
  label: string
  pid: number
  at: number
  from: LanguageCode
  to: LanguageCode
  lines: ReadingLine[]
  terms: Term[]
}
export function uid() {
  return randomUUID().replace(/-/g, "").slice(0, 12)
}
export const sourceOf = (e: Edition) => e.units.map(u => u.before + u.source).join("")
export const targetOf = (e: Edition) => e.units.map(u => u.before + u.text).join("")
export const complete = (e: Edition) => !e.error && !e.units.some(u => u.pending)
export function scopeOf(e: Edition, i?: number): Edition {
  const scope = i === undefined ? undefined : e.units[i]?.scope
  if (scope) return { ...e, ...scope }
  if (i !== undefined && e.units[i]?.noContext) return { ...e, references: [], link: undefined, contextKind: undefined }
  return e
}
export function selected(e: Edition, i?: number) {
  return i === undefined ? { source: sourceOf(e), text: targetOf(e) } : e.units[i]
}
export function site(source: TranslationSource) {
  if (!source.row) return source.name
  try {
    return source.name + " · " + new URL(source.row.baseUrl || "").host
  } catch {
    return source.name
  }
}
// 同站免配置的两档模型可以共用文字授权。自配目标更换地址后要重新选择。
export function originFor(source: TranslationSource) {
  const key = isIndexProvider(source.provider) ? "bilibili-text-v3" : JSON.stringify([source.id, source.provider, source.row?.baseUrl, source.row?.model])
  return createHash("sha256").update(key).digest("hex")
}

export interface Attachment {
  entry: Entry
  edition: Edition
  section?: number
  expires: number
  token: string
}

export class Notebook {
  attachment?: Attachment
  private expiry?: ReturnType<typeof setTimeout>
  capture(entry: Entry, edition: Edition, section?: number) {
    this.cancelCapture()
    this.attachment = { entry, edition, section, token: randomUUID().replace(/-/g, ""), expires: Date.now() + 90000 }
    this.expiry = setTimeout(() => this.cancelCapture(), 90000)
    this.expiry.unref()
    return this.attachment.token
  }
  cancelCapture() {
    clearTimeout(this.expiry)
    this.attachment = undefined
  }
  current?: Entry
  recent: Entry[] = []
  archive: Entry[] = []
  books: Term[] = []
  book = ""
  reading?: Reading
  private allowed = new Set<string>()
  private writes: Promise<void> = Promise.resolve()
  private serial = 0
  constructor(private api: PublicAPI) {}

  private async read<T>(c: Context, key: string, fallback: T): Promise<T> {
    const value = await this.api.GetSetting(c, key)
    if (!value) return fallback
    try {
      return JSON.parse(value)
    } catch {
      return fallback
    }
  }
  private save(c: Context, key: string, value: unknown) {
    const data = JSON.stringify(value)
    const pending = this.writes.then(() => this.api.SaveSetting(c, key, data, false))
    this.writes = pending.catch(() => undefined)
    return pending
  }
  async init(c: Context) {
    const [allowed, glossary, history] = await Promise.all([
      this.read<string[]>(c, "lux3_text_access", []),
      this.read(c, "lux3_terms", { name: "", items: [] as Term[] }),
      this.read<Entry[]>(c, "lux3_history", [])
    ])
    if (Array.isArray(allowed)) this.allowed = new Set(allowed)
    if (Array.isArray(glossary?.items)) {
      this.book = glossary.name
      this.books = glossary.items.filter(t => t && typeof t.source === "string" && typeof t.target === "string")
    }
    if (Array.isArray(history)) this.archive = history.filter(d => d && Array.isArray(d.editions) && d.editions[d.active]?.units?.length)
  }
  ok(source: TranslationSource) {
    return this.allowed.has(originFor(source))
  }
  async allow(c: Context, sources: TranslationSource[]) {
    for (const s of sources) this.allowed.add(originFor(s))
    await this.save(c, "lux3_text_access", Array.from(this.allowed))
  }
  async revoke(c: Context) {
    this.allowed.clear()
    this.cancelCapture()
    this.reading = undefined
    await this.save(c, "lux3_text_access", [])
  }
  async glossary(c: Context, name: string, items = this.books) {
    await this.save(c, "lux3_terms", { name, items })
    this.book = name
    this.books = items
  }
  terms(includeReading: boolean) {
    const local = includeReading ? this.reading?.terms ?? [] : []
    const saved = this.book ? this.books.filter(t => t.book === this.book) : []
    return [...local.map(t => ({ ...t, lane: this.reading?.session })), ...saved.filter(t => !local.some(x => x.source === t.source))]
  }
  start(entry: Entry, e: Edition, pid: number) {
    this.reading = {
      session: uid(),
      limit: 2,
      owner: e.owner,
      origin: e.origin,
      label: e.providerName,
      pid,
      from: e.from,
      to: e.to,
      at: Date.now(),
      lines: [{ id: entry.id, text: sourceOf(e) }],
      terms: []
    }
  }
  // 按输入时刻记原文；先到的慢响应既不能追加前文，也不能篡改最近一次。
  append(d: Entry, e: Edition, pid: number) {
    if (!this.reading) this.start(d, e, pid)
    else {
      this.reading.pid = pid || this.reading.pid
      this.reading.at = Date.now()
      const line = this.reading.lines.find(l => l.id === d.id) ?? { id: d.id, text: "" }
      line.text = sourceOf(e)
      this.reading.lines = [...this.reading.lines.filter(l => l.id !== d.id), line].slice(-this.reading.limit)
    }
  }
  find(id: string) {
    return this.current?.id === id ? this.current : this.recent.find(x => x.id === id) || this.archive.find(x => x.id === id)
  }
  draft(editions: Edition[]): Entry {
    return { id: uid(), time: Date.now(), order: ++this.serial, active: 0, editions, prior: [] }
  }
  publish(d: Entry, remember: boolean, detached: boolean) {
    this.current = !remember && detached ? undefined : d
    this.recent = remember ? [d, ...this.recent].slice(0, 2) : []
  }
  choose(d: Entry, index: number) {
    if (index >= 0 && index < d.editions.length && index !== d.active) {
      d.prior = [...d.prior.slice(-7), d.active]
      this.activate(d, index)
    }
  }
  undo(d: Entry) {
    const previous = d.prior.pop()
    if (previous !== undefined) this.activate(d, previous)
  }
  private activate(d: Entry, index: number) {
    const from = sourceOf(d.editions[d.active])
    const to = sourceOf(d.editions[index])
    d.active = index
    // 只修正还在当前会话内的那一条，不能重新添加已移除的前文，也不能重新排序。
    const line = this.reading?.lines.find(item => item.id === d.id)
    if (from === to || !this.reading) return
    if (line) line.text = to
    // 条数滚动淘汰与主动移除不同。还在查看的译本可能引用上一屏，但不能复活已移除的资料。
    for (const item of new Set([this.current, ...this.recent, this.attachment?.entry])) {
      for (const edition of item?.editions ?? []) {
        const update = (link: Edition["link"]) => {
          if (!link || link.session !== this.reading?.session) return
          const prior = link.lines.find(l => !l.removed && l.id === d.id)
          if (prior) prior.text = to
        }
        update(edition.link)
        for (const u of edition.units) update(u.scope?.link)
      }
    }
  }
  async remember(c: Context, d: Entry, s: Settings) {
    const limit = Math.min(500, s.historyLimit)
    if (limit <= 0 || !d.editions.length) return
    // 历史只保留原译和必要修订，不把临时参考、敏感配置或整本词表复制进记录。
    let budget = 1500000
    const items = [d, ...this.archive.filter(x => x.id !== d.id)].sort((a, b) => b.time - a.time || b.order - a.order).slice(0, limit)
    const saved: Entry[] = []
    this.archive = []
    for (const doc of items) {
      const entry = {
        ...doc,
        editions: doc.editions.map(e => ({
          ...e,
          missingBasis: !!(e.missingBasis || e.references.length || e.terms.length || e.tone),
          link: undefined,
          references: [],
          terms: [],
          tone: undefined,
          fragment: undefined,
          alternative: undefined,
          previousTarget: undefined,
          ambiguous: undefined,
          avoid: undefined,
          units: e.units.map(u => ({
            ...u,
            usage: u.usage && { keys: u.usage.keys },
            scope: u.scope && {
              ...u.scope,
              link: undefined,
              references: [],
              terms: [],
              tone: undefined,
              missingBasis: !!(u.scope.missingBasis || u.scope.references.length || u.scope.terms.length || u.scope.tone)
            }
          }))
        }))
      }
      const size = JSON.stringify(entry).length
      if (size > budget) continue
      budget -= size
      saved.push(entry)
      this.archive.push(entry)
    }
    await this.save(c, "lux3_history", saved)
  }
  async clear(c: Context) {
    await this.save(c, "lux3_history", [])
    this.archive = []
    this.cancelCapture()
    this.current = undefined
    this.recent = []
  }
}
