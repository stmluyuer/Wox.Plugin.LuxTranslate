import { createHash, randomUUID } from "node:crypto"
import type { Context, PublicAPI } from "@wox-launcher/wox-plugin"
import { isIndexProvider, parseHistoryEntries, type LanguageCode } from "./translate"
import type { TranslationSource, Settings } from "./catalog"

export interface Term {
  source: string
  target: string
  note?: string
  book: string
}
export interface Unit {
  before: string
  source: string
  text: string
  fixed?: boolean
  pending?: boolean
  scope?: Pick<Edition, "owner" | "providerName" | "origin" | "from" | "to" | "references" | "terms" | "task" | "tone">
}
export interface Edition {
  owner: string
  providerName: string
  origin: string
  from: LanguageCode
  to: LanguageCode
  units: Unit[]
  references: string[]
  terms: Term[]
  task: "translate" | "write"
  tone?: string
  title: string
  error?: string
  fragment?: string
  range?: number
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
  limit: number
  owner: string
  origin: string
  label: string
  pid: number
  at: number
  from: LanguageCode
  to: LanguageCode
  lines: Array<{ id: string; text: string }>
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
  return scope ? { ...e, ...scope } : e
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
  const key = isIndexProvider(source.provider) ? "bilibili-text-v1" : JSON.stringify([source.id, source.provider, source.row?.baseUrl, source.row?.model])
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
      this.read<string[]>(c, "lux_text_access", []),
      this.read(c, "lux_terms", { name: "", items: [] as Term[] }),
      this.read<Entry[]>(c, "lux_history", [])
    ])
    if (Array.isArray(allowed)) this.allowed = new Set(allowed)
    if (Array.isArray(glossary?.items)) {
      this.book = glossary.name
      this.books = glossary.items.filter(t => t && typeof t.source === "string" && typeof t.target === "string")
    }
    if (Array.isArray(history)) this.archive = history.filter(d => d && Array.isArray(d.editions) && d.editions[d.active]?.units?.length)
  }
  async legacy(c: Context) {
    return parseHistoryEntries(await this.api.GetSetting(c, "translation_history"))
  }
  ok(source: TranslationSource) {
    return this.allowed.has(originFor(source))
  }
  async allow(c: Context, sources: TranslationSource[]) {
    for (const s of sources) this.allowed.add(originFor(s))
    await this.save(c, "lux_text_access", Array.from(this.allowed))
  }
  async revoke(c: Context) {
    this.allowed.clear()
    this.cancelCapture()
    this.reading = undefined
    await this.save(c, "lux_text_access", [])
  }
  async glossary(c: Context, name: string, items = this.books) {
    await this.save(c, "lux_terms", { name, items })
    this.book = name
    this.books = items
  }
  terms(includeReading: boolean) {
    const local = includeReading ? this.reading?.terms ?? [] : []
    const saved = this.book ? this.books.filter(t => t.book === this.book) : []
    return [...local, ...saved.filter(t => !local.some(x => x.source === t.source))]
  }
  start(entry: Entry, e: Edition, pid: number) {
    this.reading = { limit: 2, owner: e.owner, origin: e.origin, label: e.providerName, pid, from: e.from, to: e.to, at: Date.now(), lines: [{ id: entry.id, text: sourceOf(e) }], terms: [] }
  }
  // 按输入时刻记原文；先到的慢响应既不能追加前文，也不能篡改最近一次。
  append(d: Entry, e: Edition, pid: number) {
    if (!this.reading) this.start(d, e, pid)
    else {
      this.reading.pid = pid || this.reading.pid
      this.reading.at = Date.now()
      this.reading.lines = [...this.reading.lines.filter(l => l.id !== d.id), { id: d.id, text: sourceOf(e) }].slice(-this.reading.limit)
    }
  }
  find(id: string) {
    return this.current?.id === id ? this.current : this.recent.find(x => x.id === id) || this.archive.find(x => x.id === id)
  }
  open(remember: boolean): Entry {
    const d: Entry = { id: uid(), time: Date.now(), order: ++this.serial, active: 0, editions: [], prior: [] }
    this.current = d
    this.recent = remember ? [d, ...this.recent].slice(0, 2) : []
    return d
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
    if (line && from !== to) line.text = to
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
          references: [],
          terms: [],
          fragment: undefined,
          alternative: undefined,
          previousTarget: undefined,
          ambiguous: undefined,
          avoid: undefined,
          units: e.units.map(u => (u.scope ? { ...u, scope: { ...u.scope, references: [], terms: [] } } : u))
        }))
      }
      const size = JSON.stringify(entry).length
      if (size > budget) continue
      budget -= size
      saved.push(entry)
      this.archive.push(entry)
    }
    await this.save(c, "lux_history", saved)
  }
  async clear(c: Context) {
    await this.save(c, "lux_history", [])
    this.archive = []
    this.cancelCapture()
    this.current = undefined
    this.recent = []
  }
}
