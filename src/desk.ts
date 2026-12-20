import type { Context, Result, ResultAction } from "@wox-launcher/wox-plugin"
import { version as buildVersion } from "../package.json"
import { translationSources, settingsForSource, type Settings, type TranslationSource } from "./catalog"
import { Notebook, sourceOf, targetOf, complete, selected, scopeOf, originFor, site, uid, type Entry, type Edition, type Term, type Unit } from "./notebook"
import { fixedDirection, prepare, execute, describeFailure, partsText } from "./pipeline"
import { UI, row, brief, textField, choice } from "./ui"
import { speakText } from "./speech"
import { nativeResult, loading } from "./native"
import { LANGUAGE_CODES, LANGUAGE_LABEL, isValidLanguageCode, isLanguageModelProvider, supportsAnalysis, translateText, getMissingConfiguration, type LanguageCode } from "./translate"
import { qualityNotes, matchTerms, wordOccurrences, selectOccurrence, copyableLocations } from "./text"
import { alternatives, identityNotice, itemParts } from "./meaning"
import { termActions } from "./glossary"
import { addVersion, anchors, placement, priorSection, revision, sameIds } from "./revisions"
import { contextWindow, readingView } from "./continuity"
import { basis } from "./basis"
import { qualifierEnd, waitingOnQualifier } from "./qualifiers"

type Edit = {
  provider?: string
  text?: string
  from?: LanguageCode
  to?: LanguageCode
  references?: string[]
  resume?: boolean
  stripExtras?: boolean
  tone?: string
  term?: Term
  retry?: boolean
  useNewScope?: boolean
  mergeNext?: boolean
}
export function languages(ui: UI, auto = false): Array<[string, string]> {
  const zh: Record<string, string> = { auto: "自动", zh: "中文", en: "英语", ja: "日语", de: "德语", fr: "法语", ko: "韩语", ru: "俄语", ar: "阿拉伯语" }
  return LANGUAGE_CODES.filter(v => auto || v !== "auto").map(v => [v, ui.zh ? zh[v] || v : LANGUAGE_LABEL[v] || "Auto"])
}
const trimEdge = (old: string, next: string) => old.slice(0, old.length - old.trimStart().length) + next.trim() + old.slice(old.trimEnd().length)
const hint = (label: string, value: string) => (value ? label + "\n" + value : "")
export function directionLabel(e: Edition) {
  return (e.fromOcr ? "OCR · " : "") + e.from + " → " + e.to
}
export function info(e: Edition) {
  return [e.providerName, directionLabel(e)].join("   ·   ")
}

// 内部按句拆译不等于需要目录。先排除原样保留的代码和短字段，再看阅读量。
export function needsNavigation(e: Edition) {
  const prose = e.units
    .filter(u => !u.fixed && u.source.trim())
    .map(u => (u.text || u.source).trim())
    .join("\n")
    .split(/\r?\n/)
    .filter(line => !/^\s*[^:：\n]{1,24}[:：].{0,60}$/.test(line))
  const size = prose.reduce((sum, line) => sum + line.trim().length, 0)
  return size >= 480 || (size >= 240 && prose.filter(line => line.length >= 16).length >= 7)
}

export class Desk {
  private revisions = new Map<string, number>()
  private hidden = new Set<string>()
  // 只有初次并列请求的结果才是并排阅读，后续修订仍须明确对照、采用。
  private readonly parallel = new WeakSet<Edition>()
  compare(sources: Edition[]) {
    if (sources.length > 1) for (const e of sources) this.parallel.add(e)
  }
  private positions = new Map<string, { offset: number }>()
  private revising = new Set<string>()
  private group?: { doc: Entry; active: Edition; length: number; resumed?: boolean; root: string; rows: Map<string, number>; candidates: Set<string> }
  private sources: TranslationSource[]
  private say: UI["say"]
  constructor(
    private ui: UI,
    private book: Notebook,
    private settings: Settings,
    private signal: AbortSignal,
    private pid: number,
    private sectionPage: boolean,
    private versionsPage = false
  ) {
    this.sources = translationSources(settings)
    this.say = ui.say
  }
  private async save(c: Context, d: Entry) {
    await this.book.remember(c, d, this.settings).catch(() => this.ui.notice(c, this.say("历史未保存，当前结果仍可用。", "Could not save history.")))
  }
  private revision(id: string) {
    const token = (this.revisions.get(id) ?? 0) + 1
    this.revisions.set(id, token)
    return () => !this.signal.aborted && this.revisions.get(id) === token
  }
  private pending(title: string, text: string, status: string, id: string) {
    return { ...row(title, status, text, []), Preview: loading(id, status, text) }
  }

  // 在一次查询里建好标题和可用的段落行。翻译和选择分离，采用不会重新发出原查询。
  panel(d: Entry, e: Edition, id: string, compact: boolean, split: boolean) {
    if (compact) this.hidden.add(id)
    let partRows: Result[] = []
    if (split) {
      const rows = new Map<string, number>()
      for (let i = 0; i < e.units.length && rows.size < 12; i++) {
        const u = e.units[i]
        if (!u.fixed && u.source.trim()) rows.set(id + "-p" + i, i)
      }
      if (rows.size > 1) {
        this.group = { doc: d, active: e, length: e.units.length, root: id, rows, candidates: new Set() }
        partRows = Array.from(rows, ([rid, i], n) => this.result(d, e, i, 990 - n, rid))
      }
    }
    return [this.result(d, e, undefined, 1000, id), ...partRows]
  }
  private async repaint(c: Context, id: string, d: Entry, e: Edition, r?: number) {
    const g = this.group
    this.hidden.delete(id)
    if (!g || g.doc !== d || !(g.root === id || g.rows.has(id))) return this.ui.update(c, id, this.result(d, e, r, 100, id))
    const active = d.editions[d.active]
    if (e !== active && !e.unchanged) g.candidates.add(id)
    else g.candidates.delete(id)
    if (g.active !== active || g.resumed) {
      const changed = g.length !== active.units.length
      g.active = active
      g.length = active.units.length
      g.resumed = false
      // 合并或重新分句后，用已有任务重建列表；不能刷新原来的 tr 原文，否则会额外请求。
      if (changed && this.book.find(d.id)) return this.ui.go(c, "/sections " + d.id)
      if (changed) g.candidates.clear()
      for (const rid of [g.root, ...g.rows.keys()]) {
        if (rid === id || g.candidates.has(rid) || this.revising.has(rid) || this.signal.aborted) continue
        await this.ui.update(c, rid, this.result(d, active, g.rows.get(rid), 100, rid))
      }
    }
    const focus = g.rows.get(id)
    return this.ui.update(c, id, this.result(d, e, focus === undefined ? r : focus, 100, id))
  }

  // 目标、参考和替换范围分开。只有已用于首译的同站用途说明可以跟随物品名。
  async revise(c: Context, id: string, d: Entry, base: Edition, r: number | undefined, edit: Edit = {}): Promise<unknown> {
    if (this.signal.aborted || this.revising.has(id)) return
    this.revising.add(id)
    try {
      return await this.createRevision(c, id, d, base, r, edit)
    } finally {
      this.revising.delete(id)
    }
  }
  private async createRevision(c: Context, id: string, d: Entry, base: Edition, r: number | undefined, edit: Edit): Promise<unknown> {
    const { ui, book, say } = this
    const previous = scopeOf(base, r)
    const provider = this.sources.find(p => p.id === (edit.provider || previous.owner))
    if (!provider) return ui.notice(c, say("原翻译源已移除，请换源。", "Provider removed. Choose another."))
    const same = originFor(provider) === previous.origin
    const selectedPart = selected(base, r)
    if (!selectedPart || this.signal.aborted) return
    const next = r !== undefined && edit.mergeNext ? base.units[r + 1] : undefined
    const raw = edit.text ?? selectedPart.source + (next ? next.before + next.source : "")
    if (!raw.trim()) return ui.notice(c, say("原文不能为空", "Source cannot be empty"))
    const supports = isLanguageModelProvider(provider.provider)
    // 切到其它站点后，必须从空参考开始，不复用之前给别家的临时约定。
    const allowed = basis(book, d, base, r)
    const inherit = same && supports && !edit.stripExtras
    const saved = inherit ? allowed.terms : []
    const terms = edit.term ? [edit.term, ...saved.filter(t => t.source !== edit.term?.source)] : saved
    const carry = inherit && !edit.references
    const detail = carry && !next ? allowed.detail : undefined
    const refs = !supports ? [] : edit.references ?? (carry ? [...allowed.references, ...(detail ? [detail] : [])] : [])
    const mark = r === undefined && !edit.text ? base.units.findIndex(u => u.continues) : -1
    const at = mark > 0 ? base.units.slice(0, mark).reduce((n, u) => n + u.before.length + u.source.length, 0) + base.units[mark].before.length : undefined
    const name = (r === undefined ? "" : "§" + (r + 1) + " · ") + provider.name
    const proposal: Edition = {
      ...base,
      title: name,
      owner: provider.id,
      providerName: provider.name,
      origin: originFor(provider),
      from: edit.from || previous.from,
      to: edit.to || previous.to,
      tone: supports ? edit.tone ?? (same ? previous.tone : undefined) : undefined,
      task: edit.tone ? "write" : previous.task,
      paused: edit.resume ? false : base.paused,
      continuous: !!edit.resume || base.continuous,
      terms: supports ? matchTerms(raw, terms) : [],
      references: refs,
      link: carry ? allowed.link : undefined,
      missingBasis: false,
      units: edit.retry ? base.units.map(part => ({ ...part })) : prepare(r === undefined ? raw : raw.trim(), at, provider.id === "index9" || provider.id === "index35"),
      range: r,
      appliedSection: undefined,
      previousTarget: undefined,
      error: undefined,
      fragment: undefined,
      contextKind: edit.references !== undefined || detail ? "context" : carry ? previous.contextKind : undefined,
      separate: edit.retry ? base.separate : undefined,
      ambiguous: undefined,
      alternative: undefined,
      unchanged: false
    }
    if (!supports && (edit.references?.length || edit.term || edit.tone)) {
      return ui.notice(c, say("请选择支持上下文的模型翻译。", "Choose a model with context support."))
    }
    if (!book.ok(provider) || (!same && !edit.provider)) {
      const scope = [site(provider), hint(say("原文", "Source"), raw), ...refs, hint(say("词条", "Terms"), proposal.terms.map(t => t.source + " → " + t.target + " " + (t.note || "")).join("\n"))]
        .filter(Boolean)
        .join("\n\n")
      const yes = ui.action(
        say("同意使用此在线来源并翻译", "Allow this online provider and translate"),
        async ctx => {
          if (this.signal.aborted) return
          await book.allow(ctx, [provider])
          await this.revise(ctx, id, d, base, r, { ...edit, provider: provider.id, references: refs })
        },
        true
      )
      this.revision(id)
      return ui.update(c, id, row(say("确认文字发送范围", "Confirm text sharing"), site(provider), scope, [yes, ui.action(say("返回", "Back"), ctx => this.repaint(ctx, id, d, base, r))]))
    }
    const current = this.revision(id)
    const status = say("正在重译 · 保留原版本", "Revising · Original kept")
    if (!(await ui.update(c, id, this.pending(status, raw, status + " · " + name, id))) || !current()) return
    const preview = ui.progress(c, id, current)
    await execute(
      proposal,
      this.settings,
      provider,
      this.signal,
      (partial, phase) => {
        if (phase === "checked") preview.publish({ Title: brief(partial), Preview: loading(id, status, raw, partial), SubTitle: status })
      },
      say
    )
    await preview.flush()
    if (!current()) return
    if (!complete(proposal)) {
      if (edit.retry) {
        this.resume(d, base, proposal)
        await this.save(c, d)
        return this.repaint(c, id, d, base, r)
      }
      return ui.update(
        c,
        id,
        row(proposal.error || say("未完成", "Incomplete"), say("未改动原译", "Original retained"), [partsText(proposal), proposal.fragment, raw].filter(Boolean).join("\n\n"), [
          ui.action(say("回到原译", "Back to original"), ctx => this.repaint(ctx, id, d, base, r), true),
          ui.action(say("重试", "Retry"), ctx => this.revise(ctx, id, d, base, r, edit)),
          ui.copy(raw, say("复制原文", "Copy source"))
        ])
      )
    }
    if (r !== undefined) {
      // 局部修改只替换对应范围，保留前后的分隔符，所有其它片段原样复用。
      const { owner, providerName, origin, from, to, terms, task, tone, link, contextKind } = proposal
      const references = detail ? refs.slice(0, -1) : refs
      const scope = { owner, providerName, origin, from, to, references, terms, task, tone, link, contextKind, missingBasis: false }
      const original = base.units[r]
      const replaced = next ? [original, next] : [original]
      const unit: Unit = {
        rev: uid(),
        slots: replaced.flatMap(anchors),
        // 未采用的候选上继续精译，不是和自己冲突。仍以它开始修订时的版本为准。
        parents: replaced.flatMap((u, i) => (base.range === r + i && u.parents ? u.parents : [revision(u)])),
        scope,
        before: original.before,
        continues: original.continues,
        usage: detail && original.usage ? { keys: original.usage.keys, text: detail } : undefined,
        source: trimEdge(next ? raw : selectedPart.source, raw),
        text: trimEdge(next ? next.text : selectedPart.text, targetOf(proposal))
      }
      // 编辑第二处时不能让第一处携带的参考变成整篇默认值。
      Object.assign(proposal, base, {
        link: base.link,
        missingBasis: base.missingBasis,
        contextKind: base.contextKind,
        title: name,
        range: r,
        appliedSection: undefined,
        units: [...base.units.slice(0, r), unit, ...base.units.slice(r + replaced.length)]
      })
    }
    if (
      !edit.retry &&
      !edit.resume &&
      !edit.useNewScope &&
      !edit.references &&
      !edit.term &&
      !edit.stripExtras &&
      !edit.mergeNext &&
      edit.tone === undefined &&
      !allowed.changed &&
      !allowed.unavailable &&
      !proposal.ambiguous &&
      complete(base) &&
      sourceOf(base) === sourceOf(proposal) &&
      targetOf(base) === targetOf(proposal) &&
      proposal.from === base.from &&
      proposal.to === base.to
    ) {
      // 相同译文保留当前参考供继续精译，但不新增一条内容相同的历史候选。
      proposal.unchanged = true
      return this.repaint(c, id, d, proposal, r)
    }
    if (!edit.retry) addVersion(d, proposal, base)
    if (edit.resume && book.reading && same) book.append(d, proposal, this.pid)
    if (edit.retry || edit.useNewScope) {
      if (edit.retry) this.resume(d, base, proposal)
      if (edit.useNewScope && book.reading) {
        book.reading.from = edit.from ?? previous.from
        book.reading.to = edit.to ?? previous.to
      }
    }
    await this.save(c, d)
    if (current()) return this.repaint(c, id, d, edit.retry ? base : proposal, r)
    return undefined
  }

  // 续译只补同一中断任务的尾巴。此前做出的选段修订及其撤回快照也要补齐，
  // 否则用户在全文已完成后撤回一段会突然回到“未完成”，再交一次后半篇。
  private resume(d: Entry, base: Edition, next: Edition) {
    const cut = base.units.findIndex(u => u.pending)
    if (cut >= 0) {
      const tail = base.units.slice(cut)
      const added = next.units.slice(cut)
      for (const version of d.editions) {
        if (version === base || version.origin !== base.origin || version.owner !== base.owner) continue
        const at = version.units.findIndex(u => u.pending)
        if (at < 0 || version.units.length - at !== tail.length || !tail.every((u, i) => version.units[at + i] === u)) continue
        version.units = [...version.units.slice(0, at), ...added]
        version.error = next.error
        version.fragment = next.fragment
      }
    }
    Object.assign(base, next)
    if (this.group?.doc === d) this.group.resumed = true
  }

  private async capture(c: Context, d: Entry, e: Edition, r?: number) {
    const api = this.ui.api as UI["api"] & {
      GetPluginInfo: (c: Context, args: { PluginId: string }) => Promise<{ Installed: boolean; Enabled: boolean; Ready?: boolean; Version?: string; TriggerKeywords?: string[] }>
    }
    const info = await api.GetPluginInfo(c, { PluginId: "76d3be7c-7f4d-4a9d-9f8a-1e8d4c6b5a2f" }).catch(() => undefined)
    const keyword = info?.TriggerKeywords?.find(k => k.toLowerCase() === "ocr") || info?.TriggerKeywords?.[0]
    if (!info?.Installed || !info.Enabled || info.Ready === false || !keyword || keyword === "*") {
      return this.ui.notice(c, this.say("Screenshot OCR 不可用，可按 Ctrl+G 粘贴参考。", "Screenshot OCR unavailable. Paste context via Ctrl+G."))
    }
    if (this.signal.aborted) return
    // 内部 OCR 2.6.1–2.8 只向 2.1+ 联调版回传；不能仅凭对端版本让正式 1.x 发送票据。
    const version = /^v?(\d+)\.(\d+)\.(\d+)(?:\+[\w.-]+)?$/.exec(info.Version || "")
    const internalPair = version && +version[1] === 2 && (+version[2] >= 7 || (+version[2] === 6 && +version[3] >= 1)) && /^2\.[1-9]\d*\./.test(buildVersion)
    const enhanced = version && (internalPair || (+version[1] === 1 && +version[2] >= 1) || (+version[1] === 2 && +version[2] > 8) || +version[1] > 2)
    const token = this.book.capture(d, e, r)
    try {
      // 旧 OCR 无法区分参考与普通正文，仍可框选查看，显式 /attach 粘贴，绝不截获下次 tr。
      if (!enhanced) await this.ui.notice(c, this.say("当前组合需手动补充：复制参考后输入 tr /attach 粘贴。", "Manual handoff: copy the reference, then paste it in tr /attach."))
      await api.ChangeQuery(c, { QueryType: "input", QueryText: keyword + (enhanced ? " tr --lux-ref=" + token + " --run" : " capture --run") })
    } catch (error) {
      this.book.cancelCapture()
      throw error
    }
  }

  attachment(text: string): Result[] {
    const { ui, book, say } = this
    const item = book.attachment
    if (!item || item.expires <= Date.now())
      return [
        row(say("没有等待接收的原文", "No pending reference"), say("从译文的更多操作中发起框选", "Capture a reference from a translation"), "", [
          ui.link(say("上一次翻译", "Last translation"), "/last", true)
        ])
      ]
    const { entry, edition, section } = item
    const raw = selected(edition, section).source
    const model = this.sources.find(p => p.id === scopeOf(edition, section).owner && isLanguageModelProvider(p.provider)) || this.sources.find(p => p.id === "index9")!
    const confirm = (provider: string, ref: string) => async (c: Context, id: string) => {
      if (book.attachment !== item || Date.now() >= item.expires || !ref.trim()) return ui.notice(c, say("已取消、过期或参考为空。", "Cancelled, expired or empty reference."))
      book.cancelCapture()
      await this.revise(c, id, entry, edition, section, { provider, references: [ref.trim()] })
    }
    const fill = ui.form(
      say("编辑参考 / 选择模型", "Edit reference / select model"),
      [
        textField("reference", say("只作参考，不翻进正文", "Reference only"), text, 4),
        choice(
          "source",
          say("仅发送原文和参考给", "Send source and reference to"),
          this.sources.filter(p => isLanguageModelProvider(p.provider)).map(p => [p.id, site(p)]),
          model.id
        )
      ],
      (ctx, id, v) => confirm(v.source, v.reference || "")(ctx, id),
      !text
    )
    const title = say("补给原文：", "Reference for: ") + brief(raw, 62)
    const preview = [hint(say("原文", "Original"), raw), hint(say("仅作参考", "Reference only"), text), site(model)].filter(Boolean).join("\n\n")
    const cancel = ui.action(say("取消，回到原译", "Cancel · back to original"), async ctx => {
      book.cancelCapture()
      await ui.go(ctx, "/entry " + entry.id)
    })
    const options: ResultAction[] = text
      ? [
          ui.action(say("以此为参考重译", "Revise with this reference"), confirm(model.id, text), true),
          ...(model.id !== "index35" ? [ui.action(say("仅发原文及参考给哔哩哔哩 35B 精译", "Refine with reference via Bilibili 35B"), confirm("index35", text), false, true, "ctrl+j")] : []),
          fill,
          cancel
        ]
      : [fill, cancel]
    const result: Result[] = [ui.card("lux-" + uid(), row(title, site(model) + " · " + say("确认后才发送", "Confirm to send"), preview, options, 1000))]
    if (text)
      result.push(
        row(
          say("单独翻译新文字，不补上下文", "Translate new text separately"),
          brief(text),
          text,
          [
            ui.action(
              say("只翻译这条", "Translate just this"),
              async ctx => {
                book.cancelCapture()
                await ui.go(ctx, "/once /text " + text)
              },
              true
            )
          ],
          900
        )
      )
    return result
  }

  private async analyze(c: Context, id: string, d: Entry, e: Edition, r: number | undefined, service: string, task: "word" | "review" | "explain", word: string, reference: string, start?: number) {
    const { ui, say } = this
    const p = this.sources.find(item => item.id === service)
    if (!p || this.signal.aborted) return
    const pair = selected(e, r)
    const reading = scopeOf(e, r)
    const fallback = task === "word" && !supportsAnalysis(p.provider)
    const target = task === "word" ? word.trim() : pair.source
    const occurrence = task === "word" ? selectOccurrence(pair.source, start ?? -1, target) : undefined
    if (!target || (task === "word" && (!occurrence || occurrence.sentence.length > 4096)))
      return ui.notice(c, say("请选择该处原词或同一句内的短语，不含代码和占位符", "Choose the occurrence or a phrase within one sentence, without code or markers"))
    const current = this.revision(id)
    const back = ui.action(say("返回译文", "Back to translation"), ctx => this.repaint(ctx, id, d, e, r))
    const title = say("结合所选内容查询…", "Looking up the selected text…")
    if (!(await ui.update(c, id, this.pending(title, target, site(p), id))) || !current()) return
    const refs = occurrence ? [occurrence.sentence] : reference.trim() ? [reference] : []
    try {
      const out = await translateText(p.provider, {
        text: target,
        direction: fixedDirection(reading.from, reading.to),
        settings: settingsForSource(this.settings, p),
        options: {
          signal: this.signal,
          task: fallback ? "translate" : task,
          purpose: occurrence ? "word" : undefined,
          wordOffset: occurrence?.offset,
          references: refs,
          candidate: task === "review" ? pair.text : undefined
        }
      })
      if (!current()) return
      const answer = out.translatedText
      const actions = [ui.copy(answer, say("复制查询结果", "Copy answer"), true), back]
      if (task === "word" && process.platform === "win32") actions.push(ui.action(say("朗读原词", "Read word aloud"), () => speakText(target, reading.from)))
      await ui.update(c, id, row(answer, site(p) + " · " + (fallback ? say("句中译法", "In context") : say("按需解读", "Analysis")), answer + "\n\n" + (occurrence?.sentence || target), actions))
    } catch (error) {
      if (current()) await ui.update(c, id, row(describeFailure(error, say), p.name, target, [back]))
    }
  }

  private studyActions(d: Entry, e: Edition, r?: number): ResultAction[] {
    const { ui, say } = this
    const p = selected(e, r)
    const models = this.sources.filter(item => supportsAnalysis(item.provider) && !getMissingConfiguration(item.provider, settingsForSource(this.settings, item)))
    const actions: ResultAction[] = []
    const words = wordOccurrences(p.source)
    const labels = words.slice(0, 160).map((hit): [string, string] => {
      const { word, start, sentence, offset } = hit
      const before = sentence.slice(Math.max(0, offset - 20), offset)
      const after = sentence.slice(offset + word.length, offset + word.length + 24)
      return ["at:" + start, word + " · " + before + "【" + word + "】" + after]
    })
    if (words.length) {
      const wordSources = [...this.sources.filter(item => item.id === "index9" || item.id === "index35"), ...models]
      actions.push(
        ui.form(
          say("查词 · 只发送所选词和本句", "Look up · Send word & sentence"),
          [
            choice("word", say("选择原词所在位置", "Select an occurrence"), labels),
            textField("phrase", say("或选原文短语", "Or type a phrase from the source")),
            choice(
              "provider",
              say("句中义 · 自配模型可另给词形、读音和例句", "Model · Custom models add examples"),
              wordSources.map(s => [s.id, site(s)])
            )
          ],
          (c, id, v) => {
            const hit = words.find(w => "at:" + w.start === v.word)
            const phrase = v.phrase?.trim()
            if (!phrase && hit) return this.analyze(c, id, d, e, r, v.provider, "word", hit.word, "", hit.start)
            if (!phrase) return ui.notice(c, say("请选择原词", "Choose a word"))
            let at = p.source.indexOf(phrase)
            if (at >= 0 && at !== p.source.lastIndexOf(phrase)) {
              const near = hit ? p.source.lastIndexOf(phrase, hit.start) : -1
              if (!hit || near < 0 || near + phrase.length <= hit.start) return ui.notice(c, say("短语出现多次，请先选中该处的一个词", "Select a word within the intended occurrence"))
              at = near
            }
            return this.analyze(c, id, d, e, r, v.provider, "word", phrase, "", at)
          }
        )
      )
    }
    if (models.length) {
      actions.push(
        ui.form(
          say("语义核对 / 解读 · 选择发送内容", "Review / explain · Choose what to send"),
          [
            choice(
              "provider",
              say("在线解读服务", "Analysis service"),
              models.map(s => [s.id, site(s)])
            ),
            choice("task", say("发送范围", "Send"), [
              ["review", say("核对：所选原文 + 候选译文", "Review: selected source + translation")],
              ["explain", say("解读：只发所选原文", "Explain: selected source")]
            ]),
            textField("ref", say("另附参考文字（可留空）", "Optional additional context"), "", 3)
          ],
          (c, id, v) => this.analyze(c, id, d, e, r, v.provider, v.task === "review" ? "review" : "explain", "", v.ref)
        )
      )
    } else {
      actions.push(
        ui.action(say("核对 / 解读 · 需配置通用语言模型", "Review / explain · General LLM needed"), c =>
          ui.notice(c, say("在 LuxTranslate 设置的大模型表格中添加通用语言模型。精译不等于独立核对。", "Add a general LLM under LuxTranslate settings. A second translation is not a review."))
        )
      )
    }
    return actions
  }
  private async showActive(c: Context, id: string, d: Entry, r?: number) {
    if (this.sectionPage || this.versionsPage) return this.ui.api.RefreshQuery(c, { PreserveSelectedIndex: this.sectionPage })
    return this.repaint(c, id, d, d.editions[d.active], r)
  }

  private async adopt(c: Context, id: string, d: Entry, stored: Edition, confirmed?: string[]): Promise<unknown> {
    const { ui, say, book } = this
    let index = d.editions.indexOf(stored)
    let updateSection: number | undefined
    if (this.signal.aborted || index === d.active) return
    const active = d.editions[d.active]
    if (index < 0) return ui.notice(c, say("候选已过期，请回到当前版本。", "Candidate expired. Return to the current version."))
    const range = stored.range ?? stored.appliedSection
    if (range !== undefined) {
      const at = placement(active, stored)
      const back = ui.action(say("保留当前版本", "Keep current version"), ctx => this.showActive(ctx, id, d), true)
      const next = stored.units[range]
      if (!at) {
        return ui.update(
          c,
          id,
          row(
            say("分段已改变，无法只替换原范围", "Sections changed · cannot replace just that range"),
            say("未改动当前译文 · 可复制候选", "Current text unchanged · copy the candidate instead"),
            next.text,
            [back, ui.copy(next.text)]
          )
        )
      }
      if (at.applied) return this.showActive(c, id, d)
      if (at.conflict && (!confirmed || !sameIds(at.ids, confirmed))) {
        const current = at.span
          .map(u => u.before + u.text)
          .join("")
          .trim()
        const original = at.span
          .map(u => u.before + u.source)
          .join("")
          .trim()
        const compare = [hint(say("当前", "Current"), original + "\n" + current), hint(say("候选", "Candidate"), next.source + "\n" + next.text)].join("\n\n")
        return ui.update(
          c,
          id,
          row(
            say("这部分已经改过，是否替换？", "This part has changed. Replace it?"),
            say("回车保留当前 · Ctrl+Enter 只替换这里", "Enter keeps current · Ctrl+Enter replaces just this part"),
            compare,
            [back, ui.action(say("仍采用此处", "Replace this part"), ctx => this.adopt(ctx, id, d, stored, at.ids), false, true, "ctrl+enter"), ui.copy(next.text)]
          )
        )
      }
      // 重新采用撤回过的部分时，不得改写撤回链里的原快照。
      if (stored.appliedSection !== undefined) index = addVersion(d, at.apply(), stored)
      else d.editions[index] = at.apply()
      // 单段原位更新，不刷新整页冲掉用户正在对照的另一条候选。
      if (!this.sectionPage || (at.span.length === 1 && at.start === range && at.span[0].source === next.source)) updateSection = at.start
    }
    book.choose(d, index)
    await this.save(c, d)
    if (!this.versionsPage && updateSection !== undefined && !this.signal.aborted) return this.repaint(c, id, d, d.editions[d.active], updateSection)
    return this.showActive(c, id, d)
  }

  result(d: Entry, e: Edition, r?: number, score = 100, id = "lux-" + uid()): Result {
    const { ui, say, book, settings } = this
    const active = d.editions[d.active]
    if (r === undefined && e !== active) r = e.range ?? e.appliedSection
    const pair = selected(e, r)
    if (!pair) return row(say("选段已变更", "Selection changed"))
    if (r !== undefined && e.units[r]?.pending) {
      // 中断时保留行号。续译只在全文行运行，避免把一个分块当作整篇重复提交。
      const stillHere = this.revision(id)
      const pending = row(
        "§" + (r + 1) + " · " + say("待续译", "Pending"),
        brief(pair.source, 68),
        pair.source,
        [
          ui.action(
            say("回全文续译", "Resume from whole text"),
            async c => {
              if (stillHere()) await ui.go(c, "/entry " + d.id)
            },
            true
          ),
          ui.copy(pair.source, say("复制原文", "Copy source"))
        ],
        score
      )
      return ui.card(id, pending)
    }
    const waiting = !complete(e) && waitingOnQualifier(e.units)
    const isDone = complete(e) || (r !== undefined && !waiting && !e.units[r]?.pending)
    const stored = e.unchanged ? [active, ...d.editions].find(item => sourceOf(item) === sourceOf(e) && targetOf(item) === targetOf(e)) : e
    const candidate = !!active && !!stored && stored !== active
    const text = pair.text
    const raw = pair.source
    const focus = scopeOf(e, r)
    const nextBasis = basis(book, d, e, r)
    const nextRefs = [...nextBasis.references, ...(nextBasis.detail ? [nextBasis.detail] : [])]
    const section = r === undefined ? undefined : e.units[r]
    const used = [...focus.references, ...(section?.usage?.text ? [section.usage.text] : [])]
    const where = candidate && r !== undefined ? placement(active, stored) : undefined
    const reading = r === undefined && isDone ? readingView(e.units, say) : undefined
    const qualifier = qualifierEnd(e.units) >= 0
    const meta = info(focus) + (r === undefined && e.range !== undefined ? " · " + e.title : "")
    const notes = isDone ? qualityNotes(raw, text, ui.zh) : []
    const identity = isDone ? identityNotice(raw, text, focus.from, focus.to, say) : ""
    if (e.unchanged) notes.unshift(say("译文未变化 · 已保留当前参考", "Same translation · Reference retained here"))
    else if (identity) notes.unshift(identity)
    else if (isDone && !focus.references.length && !focus.terms.length && itemParts(raw) && /[/／]/.test(text)) notes.unshift(say("用途待定 · Ctrl+G 补说明", "Context missing · Ctrl+G to clarify"))
    if (nextBasis.unavailable) notes.unshift(say("部分参考或词条未保留或已失效 · Ctrl+G 补充", "Some context or terms unavailable · Ctrl+G to add context"))
    else if (nextBasis.changed) notes.unshift(say("参考已更正 · 下次重译用新原文", "Context corrected · revisions will use the new source"))
    if (where?.conflict) notes.unshift(say("同一处已有修改 · 采用前对照", "Overlapping changes · compare before replacing"))
    const interpretations = r === undefined ? alternatives(e, text, say) : ""
    const detail = [
      !isDone ? e.error : "",
      reading?.label,
      section?.continues ? say("从这里接读", "Continue here") : "",
      qualifier && r === undefined && e.units.length > 1 ? say("含限制条件，请看完整译文", "Conditions apply · read in full") : "",
      e.error && e.units.some(u => u.pending) ? say("从此处继续：", "Resume at: ") + brief(e.units.find(u => u.pending)!.source, 34) : "",
      e.paused ? say("连读暂停 · 本条未带前文", "Reading paused · no context") : e.continuous ? say("连读", "Reading") : "",
      e.units.every(u => u.fixed) ? say("原样保留 · 无须翻译", "Preserved · no translation needed") : "",
      notes.join("\n"),
      used.length ? say("参考 ", "Context ") + used.length : "",
      focus.terms.length ? say("词条 ", "Terms ") + focus.terms.length : "",
      meta
    ]
      .filter(Boolean)
      .join("   ·   ")
    const old = candidate
      ? r === undefined
        ? targetOf(active)
        : where?.span
            .map(u => u.before + u.text)
            .join("")
            .trim()
      : ""
    const actions: ResultAction[] = []
    let undo: ResultAction | undefined, withoutContext: ResultAction | undefined
    let refine: ResultAction | undefined, adopt: ResultAction | undefined, retry: ResultAction | undefined
    const back = ui.action(say("回到采用的版本", "Back to active version"), (c, id) => this.showActive(c, id, d, where?.start))
    const change = (edit: Edit) => (c: Context, id: string) => this.revise(c, id, d, e, r, edit)
    const links = (name: string, page: string) => ui.link(name, "/" + page + " " + d.id)
    const lane = book.reading
    if (e.paused && r === undefined && lane && lane.origin === e.origin) {
      actions.push(
        ui.form(
          say("接回上段 · 带前文重译本条", "Resume reading with prior context"),
          [
            textField("lines", say("引用这些原文，恢复连读", "Resume with these references"), contextWindow(lane.lines, raw).references.join("\n"), 4),
            choice("service", say("发送给", "Send to"), [[lane.owner, lane.label]])
          ],
          (c, id, v) => this.revise(c, id, d, e, r, { resume: true, provider: lane.owner, from: lane.from, to: lane.to, references: v.lines?.trim() ? [v.lines.trim()] : [] })
        )
      )
    }
    const refLabel = say("补给「" + brief(raw, 28) + "」· 留空移除", "Reference for “" + brief(raw, 28) + "” · clear to remove")
    if (!isDone) {
      actions.push((retry = ui.action(say("继续 · 只翻未完成的部分", "Resume unfinished parts"), change({ retry: true }), true)))
      if (!waiting && partsText(e).trim()) actions.push(ui.copy(partsText(e), say("仅复制已完成部分", "Copy completed parts only")))
    } else {
      actions.push(
        ui.copy(
          reading && !interpretations ? reading.fresh : text,
          interpretations
            ? say("复制独立句译文", "Copy standalone reading")
            : reading
              ? say("复制本屏新句", "Copy new text")
              : r === undefined
                ? say("复制译文", "Copy translation")
                : say("复制此段", "Copy section"),
          true
        )
      )
      if (reading && !interpretations) actions.push(ui.copy(text, say("复制整屏 · 包含上屏重复部分", "Copy full text including overlap")))
      if (!candidate && focus.contextKind === "reading" && focus.references.length && r === undefined) {
        withoutContext = ui.action(say("不带前文重译本屏 · 不退出连读", "Translate without context · keep reading"), change({ references: [] }))
        actions.push(withoutContext)
      }
      if (interpretations && e.alternative) actions.push(ui.copy(e.alternative, say("复制接上句的完整译法", "Copy the continued reading")))
      if (e.unchanged && !candidate) actions.push(back)
      if (candidate) {
        const label = r !== undefined ? say("采用此版 · 仅改选段", "Use this version · Only this section") : say("采用此版 · 整篇", "Use this version · Whole text")
        if (!where?.applied) actions.push((adopt = ui.action(label, (c, id) => this.adopt(c, id, d, stored), false, true, "ctrl+enter")))
        actions.push(back)
        if (stored.appliedSection !== undefined) {
          actions.push(
            ui.action(say("查看当时的整篇版本", "View whole snapshot"), (c, id) =>
              ui.update(
                c,
                id,
                row(say("整篇版本 · 采用将替换全文", "Snapshot · replaces the entire text"), info(stored), targetOf(stored), [
                  back,
                  ui.copy(targetOf(stored)),
                  ui.action(say("恢复当时整篇", "Restore whole snapshot"), async ctx => {
                    if (this.signal.aborted || !d.editions.includes(stored)) return
                    book.choose(d, d.editions.indexOf(stored))
                    await this.save(ctx, d)
                    await this.showActive(ctx, id, d)
                  })
                ])
              )
            )
          )
        }
      }
      if (!candidate && !e.unchanged && d.prior.length) {
        const restore = r !== undefined ? priorSection(d, r) : undefined
        if (r === undefined || restore) {
          actions.push(
            (undo = ui.action(restore ? say("撤回本段采用", "Undo this section") : say("撤回上次采用", "Undo adoption"), async (c, id) => {
              if (this.signal.aborted) return
              if (restore && r !== undefined) {
                // 另一行可能已原位采用；撤回必须基于最新全文，而不是渲染这个按钮时的快照。
                if (d.editions[d.active].units[r]?.rev !== section?.rev) return this.showActive(c, id, d)
                const latest = priorSection(d, r)
                if (!latest) return this.showActive(c, id, d)
                book.choose(d, addVersion(d, latest(say("撤回本段", "Section restored"))))
              } else if (e === d.editions[d.active]) book.undo(d)
              await this.save(c, d)
              await this.showActive(c, id, d, r)
            }))
          )
        }
      }
      actions.push(
        (refine = ui.action(
          nextBasis.detail
            ? say("附本条用途精译 · 哔哩哔哩 35B", "Refine with item description · Bilibili 35B")
            : nextRefs.length && focus.origin === originFor(this.sources.find(s => s.id === "index35")!)
              ? say("带参考精译 · 哔哩哔哩 35B", "Refine with context · Bilibili 35B")
              : nextBasis.unavailable
                ? say("缺少原参考 · 精译此处 · 哔哩哔哩 35B", "Missing context · Refine · Bilibili 35B")
                : say("精译此处 · 哔哩哔哩 35B", "Refine · Bilibili 35B"),
          change({ provider: "index35" }),
          false,
          true,
          "ctrl+j"
        ))
      )
      if (r === undefined && e.units.filter(u => u.source.trim()).length > 1) {
        actions.push(links(candidate ? say("对照已采用版本的各段", "Compare sections of the active version") : say("逐句对照 / 局部精译", "Compare & refine sections"), "sections"))
      }
    }
    const baseProvider = this.sources.find(p => p.id === focus.owner)
    const primary = baseProvider && isLanguageModelProvider(baseProvider.provider) ? baseProvider.id : "index9"
    const refModels = this.sources.filter(p => isLanguageModelProvider(p.provider))
    actions.push(
      ui.form(
        say("补上下文 · 只重译此处", "Add context · Revise this selection"),
        [
          textField("reference", refLabel, nextRefs.join("\n"), 4),
          choice(
            "destination",
            say("发送此原文及上方参考给", "Send source & reference to"),
            refModels.map(p => [p.id, site(p)]),
            primary
          )
        ],
        (c, id, v) => this.revise(c, id, d, e, r, { provider: v.destination, references: v.reference?.trim() ? [v.reference.trim()] : [] }),
        false,
        "ctrl+g"
      )
    )
    if (primary !== "index35")
      actions.push(
        ui.form(
          say("带说明精译 · 只请求哔哩哔哩 35B", "Refine with a note · Only Bilibili 35B"),
          [textField("reference", refLabel, nextRefs.join("\n"), 4)],
          (c, id, v) => this.revise(c, id, d, e, r, { provider: "index35", references: v.reference?.trim() ? [v.reference.trim()] : [] }),
          false,
          "ctrl+shift+g"
        )
      )
    actions.push(ui.action(say("再框一条作参考 · Screenshot OCR", "Capture a reference · Screenshot OCR"), ctx => this.capture(ctx, d, e, r)))
    const previous = book.recent.find(x => x.id !== d.id && x.editions[x.active])
    if (previous) {
      const other = previous.editions[previous.active]
      const ref = sourceOf(other)
      actions.push(
        ui.form(
          say("引用另一条 · 不改动它", "Use another result as context"),
          [
            choice("where", say("哪一条是待译原文？", "Which source should be translated?"), [
              ["this", say("本条：", "This: ") + brief(raw, 50)],
              ["other", say("另一条：", "Other: ") + brief(ref, 50)]
            ]),
            choice(
              "destination",
              say("仅发送这两处原文给", "Send only these two texts to"),
              refModels.map(p => [p.id, site(p)]),
              primary
            ),
            textField("reference", say("另一条原文 · 可删减", "Other source · edit as needed"), ref, 4)
          ],
          (c, id, v) =>
            v.where === "other"
              ? this.revise(c, id, previous, other, undefined, { text: v.reference, references: [raw], provider: v.destination })
              : this.revise(c, id, d, e, r, { provider: v.destination, references: [v.reference] })
        )
      )
    }
    actions.push(
      ui.form(
        say("纠正原文 / 调整语气", "Edit source / tone"),
        [
          textField("source", say("只改译本，不覆盖 OCR 记录", "Does not change the OCR record"), raw, 4),
          textField("tone", say("表达语气（可选）", "Tone (optional)"), focus.tone || ""),
          choice(
            "destination",
            say("在线来源", "Provider"),
            this.sources.map(p => [p.id, site(p)]),
            baseProvider?.id || primary
          )
        ],
        (c, id, v) => this.revise(c, id, d, e, r, { text: v.source, provider: v.destination, tone: v.tone?.trim() })
      )
    )
    if (r !== undefined && e.units[r + 1] && !e.units[r + 1].fixed && !e.units[r + 1].pending) {
      const next = e.units[r + 1]
      actions.push(
        ui.form(
          say("与下一句合译 · 查看范围", "Combine with the next sentence"),
          [
            textField("combined", say("仅合译这两句", "Both sentences"), raw + next.before + next.source, 5),
            choice(
              "destination",
              say("在线来源", "Provider"),
              refModels.map(p => [p.id, site(p)]),
              primary
            )
          ],
          (c, id, v) => this.revise(c, id, d, e, r, { provider: v.destination, text: v.combined, mergeNext: true })
        )
      )
    }
    actions.push(
      ui.form(
        say("调整翻译方向", "Change direction"),
        [
          choice("from", say("原文", "From"), languages(ui, true), focus.from),
          choice("to", say("译为", "To"), languages(ui), focus.to),
          ...(book.reading
            ? [
                choice("keep", say("作用范围", "Apply to"), [
                  ["this", say("仅这次", "Once")],
                  ["read", say("沿用到当前连读", "Current reading session")]
                ])
              ]
            : [])
        ],
        (c, id, v) =>
          isValidLanguageCode(v.from) && isValidLanguageCode(v.to) && v.to !== "auto"
            ? this.revise(c, id, d, e, r, { from: v.from, to: v.to, useNewScope: v.keep === "read" })
            : ui.notice(c, say("请选择语言", "Select a language"))
      )
    )
    actions.push(ui.copy(raw, say("复制原文", "Copy source")))
    const paths = copyableLocations(raw)
    if (paths.length)
      actions.push(
        ui.form(
          say("复制路径或链接", "Copy a path or link"),
          [
            choice(
              "path",
              say("选择原文中的路径或链接", "Path or link from the source"),
              paths.map(path => [path, path])
            )
          ],
          async (c, _id, v) => {
            if (paths.includes(v.path)) await ui.api.Copy(c, { type: "text", text: v.path })
          }
        )
      )
    if (isDone) {
      actions.push(ui.copy(raw + "\n\n" + text, say("复制双语对照", "Copy bilingual text")))
      if (process.platform === "win32") {
        if (settings.enableSpeechPlayback) actions.push(ui.action(say("朗读译文", "Read translation aloud"), () => speakText(text, focus.to)))
      }
      actions.push(...this.studyActions(d, e, r), ...termActions(ui, book, raw, text, (c, id, term) => this.revise(c, id, d, e, r, { term, provider: primary })))
      actions.push(ui.link(say("管理作品词表", "Manage glossary"), "/terms"))
      if (r === undefined && baseProvider && isLanguageModelProvider(baseProvider.provider)) {
        actions.push(
          ui.form(
            say("从这里连读", "Start continuous reading"),
            [
              choice("scope", say("此后同一入口自动附带", "Include with subsequent input"), [
                ["2", say("前 2 条末尾 · 共至多 360 字符", "Last two · up to 360 characters total")],
                ["1", say("前 1 条末尾 · 至多 360 字符", "Previous · up to 360 characters")]
              ]),
              choice("service", say("仅发送到", "Only send to"), [[focus.owner, site(baseProvider)]]),
              choice("direction", say("连读目标语言", "Reading language"), languages(ui), focus.to)
            ],
            async (c, _id, v) => {
              if (this.signal.aborted || !isValidLanguageCode(v.direction) || v.direction === "auto") return
              book.start(d, { ...e, to: v.direction }, this.pid)
              if (book.reading) book.reading.limit = v.scope === "1" ? 1 : 2
              await ui.notice(c, say("已开启连读 · tr /read 管理，tr /once 只翻正文", "Reading on · tr /read to manage, /once for text only"))
            }
          )
        )
      }
      if (book.reading) actions.push(ui.link(say("查看 / 移除前文 · 结束连读", "Manage / stop reading"), "/read"))
    }
    actions.push(
      ui.form(
        say("换在线来源 · 不带旧前文", "Switch providers · no prior context"),
        [
          choice(
            "provider",
            say("只发送本次原文给", "Send selected source only to"),
            this.sources.map(p => [p.id, site(p)])
          )
        ],
        (c, id, v) => this.revise(c, id, d, e, r, { provider: v.provider, references: [], tone: "", stripExtras: true })
      )
    )
    if (isDone) actions.push(ui.action(say("重新翻译", "Translate again"), change({})))
    if (d.editions.length > 1) actions.push(links(say("对照此任务的版本", "Compare versions"), "entry"))
    if (r !== undefined) actions.push(links(say("回到全文", "Full text"), "entry"))
    actions.push(ui.link(say("最近两次", "Recent translations"), "/recent"))
    // 未完成的来源不是可采用的候选。列表仅报状态，选中后再说明原因与恢复办法。
    const parallel = this.parallel.has(e) && r === undefined && !d.prior.length
    const caption = [
      candidate && isDone && !parallel
        ? where?.applied
          ? say("已采用此段", "Section in use")
          : r === undefined && active.units.some(u => u.parents)
            ? say("整篇版本", "Whole version")
            : say("候选", "Alternative")
        : "",
      r !== undefined ? "§" + ((where?.start ?? r) + 1) : "",
      isDone ? interpretations || reading?.fresh || text : d.editions.length > 1 ? say("翻译未完成", "Translation incomplete") : e.error || say("未完成", "Incomplete")
    ]
      .filter(Boolean)
      .join(" · ")
    const visible = this.revision(id)
    const service = this.sources.find(p => p.id === "index9")
    const canLookup = service && book.ok(service) && originFor(service) === focus.origin
    const lookup = canLookup
      ? async (hit: ReturnType<typeof wordOccurrences>[number], cancel: AbortSignal) => {
          if (!service || !visible() || !book.ok(service) || this.signal.aborted || cancel.aborted) return { text: "", error: say("当前无法查词", "Lookup unavailable") }
          const local = new AbortController()
          const stop = () => local.abort()
          this.signal.addEventListener("abort", stop, { once: true })
          cancel.addEventListener("abort", stop, { once: true })
          try {
            const result = await translateText(service.provider, {
              text: hit.word,
              direction: fixedDirection(focus.from, focus.to),
              settings: settingsForSource(settings, service),
              options: { task: "translate", purpose: "word", references: [hit.sentence], wordOffset: hit.offset, signal: local.signal }
            })
            return { text: result.translatedText }
          } catch (error) {
            return { text: "", error: describeFailure(error, say) }
          } finally {
            this.signal.removeEventListener("abort", stop)
            cancel.removeEventListener("abort", stop)
          }
        }
      : undefined
    const isRoot = this.group?.root === id && r === undefined
    const isSection = this.group?.rows.has(id)
    const label = isRoot ? say("全文", "Whole text") + (!isDone ? say(" · 待续译", " · Incomplete") : candidate ? say(" · 候选", " · Candidate") : "") : caption
    const subtitle = isSection && !candidate && isDone ? brief(raw, 60) : parallel || (!isDone && d.editions.length > 1) ? focus.providerName : detail
    const body = !isDone ? partsText(e) : interpretations || text
    const extra = [
      used.length ? hint(say("当时的参考", "Context used"), used.join("\n\n")) : "",
      nextBasis.changed || nextBasis.unavailable || nextBasis.detail ? hint(say("下次重译参考", "Context for revision"), nextRefs.join("\n\n")) : "",
      focus.terms.length ? hint(say("词条", "Terms"), focus.terms.map(v => v.source + " → " + v.target + (v.note ? " · " + v.note : "")).join("\n")) : ""
    ]
      .filter(Boolean)
      .join("\n\n")
    const noteProvider = focus.origin === originFor(this.sources.find(p => p.id === "index35")!) ? "index35" : primary
    const autoHide =
      notes.length === 0 &&
      this.hidden.has(id) &&
      isDone &&
      !candidate &&
      !reading &&
      !e.ambiguous &&
      !e.error &&
      !used.length &&
      !e.continuous &&
      qualifierEnd(e.units) < 0 &&
      text.length <= 36 &&
      !/[\r\n]/.test(text)
    const inlineReading =
      reading && !interpretations
        ? {
            ...reading,
            previous: e.units
              .slice(0, reading.start)
              .map(u => u.before + u.text)
              .join("")
          }
        : undefined
    const footer = subtitle
    const place = d.id + ":" + id + ":" + (r ?? "all")
    const position = this.positions.get(place) ?? { offset: 0 }
    this.positions.set(place, position)
    const items =
      r === undefined && !candidate && !waiting && !interpretations && !isSection && (!isRoot || e.units.length > 12) && needsNavigation(e)
        ? e.units.flatMap((u, index) => (!u.fixed && !u.pending && u.text.trim() ? [{ index, label: u.text.trim() }] : []))
        : []
    const outline = items.length > 1 ? { items, select: (c: Context, index: number) => this.repaint(c, id, d, e, index) } : undefined
    const returnFull = r !== undefined && !isSection ? (c: Context) => (this.sectionPage ? ui.go(c, "/entry " + d.id) : this.repaint(c, id, d, d.editions[d.active])) : undefined
    const beforeRaw = candidate
      ? r === undefined
        ? sourceOf(active)
        : where?.span
            .map(u => u.before + u.source)
            .join("")
            .trim()
      : undefined
    return nativeResult({
      ui,
      id,
      original: row(label, footer, "", actions, score),
      raw,
      text: body,
      copyText: text,
      outline,
      returnFull,
      position,
      withoutContext,
      revisedFrom: beforeRaw && beforeRaw !== raw ? beforeRaw : undefined,
      continued: interpretations ? e.alternative : undefined,
      doneText: !waiting && !isDone ? partsText(e) : undefined,
      detail: [
        r !== undefined ? "§" + (r + 1) : "",
        parallel ? directionLabel(focus) : meta,
        !isDone ? e.error || say("翻译未完成", "Incomplete") : "",
        reading?.label,
        !isDone && e.units.some(u => u.pending) ? say("待续：", "Next: ") + brief(e.units.find(u => u.pending)!.source, 40) : "",
        e.paused ? say("连读暂停", "Reading paused") : e.continuous ? say("连读", "Reading") : "",
        qualifier ? say("含限制条件，请读完整", "Conditions apply") : "",
        used.length ? say("附参考", "With context") : ""
      ]
        .filter(Boolean)
        .join("   ·   "),
      old: isDone && !parallel ? old || "" : "",
      candidates: candidate && isDone && !parallel,
      adopted: adopt,
      refine,
      back,
      undo,
      retry,
      context: nextRefs.join("\n"),
      notes,
      extras: extra,
      showSource: settings.showPreviewDetails || r !== undefined || !isDone,
      hidden: autoHide,
      section: r,
      reading: inlineReading,
      interrupted: isDone ? undefined : e.fragment,
      withheld: waiting,
      live: visible,
      lookup: isDone ? lookup : undefined,
      edit: (c, value, correct) => this.revise(c, id, d, e, r, correct ? { text: value } : { provider: noteProvider, references: value.trim() ? [value.trim()] : [] }),
      referenceTarget: this.sources.find(p => p.id === noteProvider)?.name || meta,
      editTarget: focus.providerName,
      onCapture: c => this.capture(c, d, e, r)
    })
  }
}
