import type { Context, Result, ResultAction } from "@wox-launcher/wox-plugin"
import { translationSources, settingsForSource, type Settings, type TranslationSource } from "./catalog"
import { Notebook, sourceOf, targetOf, complete, selected, scopeOf, originFor, site, type Entry, type Edition, type Term } from "./notebook"
import { fixedDirection, prepare, execute, describeFailure, partsText } from "./pipeline"
import { UI, row, brief, plain, textField, choice } from "./ui"
import { speakText } from "./speech"
import { TranslationOverlay } from "./overlay"
import { LANGUAGE_CODES, LANGUAGE_LABEL, isValidLanguageCode, isLanguageModelProvider, supportsAnalysis, translateText, getMissingConfiguration, type LanguageCode } from "./translate"
import { qualityNotes, matchTerms, wordOccurrences, selectOccurrence, copyableLocations } from "./text"
import { alternatives, identityNotice, itemParts } from "./meaning"
import { termActions } from "./glossary"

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
export function info(e: Edition) {
  return [e.providerName, e.from + " → " + e.to].join("   ·   ")
}

export class Desk {
  private revisions = new Map<string, number>()
  private sources: TranslationSource[]
  private say: UI["say"]
  constructor(
    private ui: UI,
    private book: Notebook,
    private overlay: TranslationOverlay,
    private settings: Settings,
    private signal: AbortSignal,
    private pid: number,
    private sectionPage: boolean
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
  private pending(title: string, text: string, status: string) {
    return row(title, status, text, [])
  }
  private async repaint(c: Context, id: string, d: Entry, e: Edition, r?: number) {
    return this.ui.update(c, id, this.result(d, e, r))
  }

  // 只重译选中的原文。切换服务不继承前文许可；同一服务的精译也不会重发相邻段落。
  async revise(c: Context, id: string, d: Entry, base: Edition, r: number | undefined, edit: Edit = {}): Promise<unknown> {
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
    const inLane = !!edit.resume || book.reading?.lines.some(l => l.id === d.id) === true
    const saved = same ? book.terms(inLane) : []
    const once = same ? previous.terms.filter(t => !t.book && !saved.some(v => v.source === t.source)) : []
    const terms = edit.stripExtras ? [] : edit.term ? [edit.term, ...saved.filter(t => t.source !== edit.term?.source)] : [...once, ...saved]
    const refs = supports ? edit.references ?? (same ? previous.references : []) : []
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
      units: edit.retry ? base.units.map(part => ({ ...part })) : prepare(r === undefined ? raw : raw.trim()),
      range: r,
      error: undefined,
      fragment: undefined,
      contextKind: edit.references !== undefined ? "context" : base.contextKind,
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
      return ui.update(c, id, row(say("确认文字发送范围", "Confirm text sharing"), site(provider), scope, [yes, ui.action(say("返回", "Back"), ctx => this.repaint(ctx, id, d, base, r))]))
    }
    const current = this.revision(id)
    const status = say("正在重译 · 保留原版本", "Revising · Original kept")
    if (!(await ui.update(c, id, this.pending(status, raw, name))) || !current()) return
    await execute(
      proposal,
      this.settings,
      provider,
      this.signal,
      async partial => {
        if (current()) await ui.update(c, id, { Title: brief(partial), Preview: plain(partial), SubTitle: status })
      },
      say
    )
    if (!current()) return
    if (!complete(proposal)) {
      if (edit.retry) {
        Object.assign(base, proposal)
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
      const { owner, providerName, origin, from, to, references, terms, task, tone } = proposal
      const scope = { owner, providerName, origin, from, to, references, terms, task, tone }
      const unit = { scope, before: base.units[r].before, source: trimEdge(next ? raw : selectedPart.source, raw), text: trimEdge(next ? next.text : selectedPart.text, targetOf(proposal)) }
      // 局部用过的参考或服务只属于这个范围，不得成为整篇或相邻句的默认值。
      Object.assign(proposal, base, { title: name, range: r, units: [...base.units.slice(0, r), unit, ...base.units.slice(r + (next ? 2 : 1))] })
    }
    if (
      !edit.retry &&
      !edit.resume &&
      !edit.useNewScope &&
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
    if (!edit.retry) {
      // 保留首译、当前采用和撤回链；连续微调不无限复制整篇正文。
      if (d.editions.length >= 24) {
        const keep = new Set([0, d.active, ...d.prior])
        const evict = d.editions.findIndex((item, i) => !keep.has(i) && item !== base && item.range !== undefined)
        const drop = evict < 0 ? d.editions.findIndex((item, i) => !keep.has(i) && item !== base) : evict
        if (drop >= 0) {
          d.editions.splice(drop, 1)
          if (d.active > drop) d.active--
          d.prior = d.prior.map(index => (index > drop ? index - 1 : index))
        }
      }
      d.editions.push(proposal)
    }
    if (edit.resume && book.reading && same) book.append(d, proposal, this.pid)
    if (edit.retry || edit.useNewScope) {
      if (edit.retry) Object.assign(base, proposal)
      if (edit.useNewScope && book.reading) {
        book.reading.from = edit.from ?? previous.from
        book.reading.to = edit.to ?? previous.to
      }
    }
    await this.save(c, d)
    if (current()) return this.repaint(c, id, d, edit.retry ? base : proposal, r)
    return undefined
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
    const version = /^(\d+)\.(\d+)\.(\d+)$/.exec(info.Version || "")
    const enhanced = version && (+version[1] > 2 || (+version[1] === 2 && (+version[2] > 6 || (+version[2] === 6 && +version[3] >= 1))))
    const token = this.book.capture(d, e, r)
    try {
      // 旧 OCR 无法区分参考与普通正文，仍可框选查看，显式 /attach 粘贴，绝不截获下次 tr。
      if (!enhanced) await this.ui.notice(c, this.say("旧版 OCR：复制参考后输入 tr /attach 粘贴。", "Legacy OCR: copy the reference, then paste it in tr /attach."))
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
    const result = [row(title, site(model) + " · " + say("回车后才发送", "Press Enter to send"), preview, options, 1000)]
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
    if (!(await ui.update(c, id, this.pending(title, target, site(p)))) || !current()) return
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

  private async openReader(c: Context, e: Edition, r: number | undefined, meta: string) {
    const { ui, say, settings } = this
    const pair = selected(e, r)
    const service = this.sources.find(p => p.id === "index9")
    const segments =
      r === undefined ? e.units.map(u => ({ source: u.before + u.source, translation: u.before + u.text, fixed: u.fixed })) : [{ source: pair.source, translation: pair.text, fixed: e.units[r].fixed }]
    // 阅读窗可独立于当前查询继续使用。点击只是本地定位，按带接收方的按钮才发送该词和该句。
    const ok = await this.overlay.read(pair.source, pair.text, meta, {
      segments,
      provider: service ? site(service) : undefined,
      lookup: service
        ? async (word, sentence, signal, start, segmentIndex) => {
            const scope = scopeOf(e, r ?? segmentIndex)
            if (signal.aborted || sentence.slice(start, start + word.length) !== word) throw new Error("Invalid selection")
            try {
              const response = await translateText(service.provider, {
                text: word,
                direction: fixedDirection(scope.from, scope.to),
                settings: settingsForSource(settings, service),
                options: { task: "translate", purpose: "word", wordOffset: start, references: [sentence], signal }
              })
              return response.translatedText
            } catch (error) {
              if (signal.aborted) throw error
              return describeFailure(error, say)
            }
          }
        : undefined
    })
    if (!ok) await ui.notice(c, say("无法打开对照窗", "Could not open the reader"))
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
  result(d: Entry, e: Edition, r?: number, score = 100): Result {
    const { ui, say, book, settings } = this
    const pair = selected(e, r)
    if (!pair) return row(say("选段已变更", "Selection changed"))
    const isDone = complete(e)
    const active = d.editions[d.active]
    const stored = e.unchanged ? d.editions.find(item => sourceOf(item) === sourceOf(e) && targetOf(item) === targetOf(e)) : e
    const candidate = !!active && !!stored && stored !== active
    const text = pair.text
    const raw = pair.source
    const focus = scopeOf(e, r)
    const meta = info(focus) + (r === undefined && e.range !== undefined ? " · " + e.title : "")
    const notes = isDone ? qualityNotes(raw, text, ui.zh) : []
    const identity = isDone ? identityNotice(raw, text, focus.from, focus.to, say) : ""
    if (e.unchanged) notes.unshift(say("译文未变化 · 已保留当前参考", "Same translation · Reference retained here"))
    else if (identity) notes.unshift(identity)
    else if (isDone && !focus.references.length && !focus.terms.length && itemParts(raw) && /[/／]/.test(text)) notes.unshift(say("用途待定 · Ctrl+G 补说明", "Context missing · Ctrl+G to clarify"))
    const interpretations = r === undefined ? alternatives(e, text, say) : ""
    const detail = [
      e.error,
      e.error && e.units.some(u => u.pending) ? say("从此处继续：", "Resume at: ") + brief(e.units.find(u => u.pending)!.source, 34) : "",
      e.paused ? say("连读暂停 · 本条未带前文", "Reading paused · no context") : e.continuous ? say("连读", "Reading") : "",
      e.units.every(u => u.fixed) ? say("原样保留 · 无须翻译", "Preserved · no translation needed") : "",
      notes.join("\n"),
      focus.references.length ? say("参考 ", "Context ") + focus.references.length : "",
      focus.terms.length ? say("词条 ", "Terms ") + focus.terms.length : "",
      meta
    ]
      .filter(Boolean)
      .join("   ·   ")
    const originalLabel = say("原文", "Source")
    const old = candidate ? (r === undefined ? targetOf(active) : active?.units[r]?.text) : ""
    const preview = [
      e.error ? hint(say("仅已完成部分", "Completed part only"), partsText(e)) : interpretations || text,
      e.fragment ? hint(say("中断片段 · 未采纳", "Incomplete · not applied"), e.fragment) : "",
      hint(say("当前采用", "Current translation"), old || ""),
      notes.join("\n"),
      settings.showPreviewDetails || r !== undefined || !isDone ? hint(originalLabel, raw) : "",
      focus.references.length ? hint(say("已附参考", "References"), focus.references.join("\n\n")) : "",
      focus.terms.length
        ? hint(say("已提供的词条 · 仍需按义项核对", "Provided terms · check senses"), focus.terms.map(t => t.source + " → " + t.target + (t.note ? " · " + t.note : "")).join("\n"))
        : "",
      settings.showPreviewDetails ? meta : ""
    ]
      .filter(Boolean)
      .join("\n\n")
    const actions: ResultAction[] = []
    const back = ui.action(say("回到采用的版本", "Back to active version"), (c, id) => this.repaint(c, id, d, d.editions[d.active], r))
    const change = (edit: Edit) => (c: Context, id: string) => this.revise(c, id, d, e, r, edit)
    const links = (name: string, page: string) => ui.link(name, "/" + page + " " + d.id)
    const lane = book.reading
    if (e.paused && r === undefined && lane && lane.origin === e.origin) {
      actions.push(
        ui.form(
          say("接回上段 · 带前文重译本条", "Resume reading with prior context"),
          [
            textField("lines", say("引用这些原文，恢复连读", "Resume with these references"), lane.lines.map(l => l.text).join("\n"), 4),
            choice("service", say("发送给", "Send to"), [[lane.owner, lane.label]])
          ],
          (c, id, v) => this.revise(c, id, d, e, r, { resume: true, provider: lane.owner, from: lane.from, to: lane.to, references: v.lines?.trim() ? [v.lines.trim()] : [] })
        )
      )
    }
    const refLabel = say("补给「" + brief(raw, 28) + "」· 留空移除", "Reference for “" + brief(raw, 28) + "” · clear to remove")
    if (!isDone) {
      actions.push(ui.action(say("继续 · 只翻未完成的部分", "Resume unfinished parts"), change({ retry: true }), true))
      if (partsText(e).trim()) actions.push(ui.copy(partsText(e), say("仅复制已完成部分", "Copy completed parts only")))
    } else {
      actions.push(ui.copy(text, interpretations ? say("复制独立句译文", "Copy standalone reading") : r === undefined ? say("复制译文", "Copy translation") : say("复制此段", "Copy section"), true))
      if (interpretations && e.alternative) actions.push(ui.copy(e.alternative, say("复制接上句的完整译法", "Copy the continued reading")))
      if (e.unchanged && !candidate) actions.push(back)
      if (candidate) {
        actions.push(
          ui.action(
            say("采用此版", "Use this version"),
            async (c, id) => {
              if (this.signal.aborted) return
              if (!stored) return
              book.choose(d, d.editions.indexOf(stored))
              await this.save(c, d)
              if (this.sectionPage && r !== undefined) await ui.api.RefreshQuery(c, { PreserveSelectedIndex: true })
              else await this.repaint(c, id, d, stored, r)
            },
            false,
            true,
            "ctrl+enter"
          ),
          back
        )
      }
      if (!candidate && !e.unchanged && d.prior.length) {
        actions.push(
          ui.action(say("撤回上次采用", "Undo adoption"), async (c, id) => {
            if (this.signal.aborted || d.active !== d.editions.indexOf(e)) return
            book.undo(d)
            await this.save(c, d)
            if (this.sectionPage && r !== undefined) await ui.api.RefreshQuery(c, { PreserveSelectedIndex: true })
            else await this.repaint(c, id, d, d.editions[d.active], r)
          })
        )
      }
      actions.push(
        ui.action(
          focus.references.length ? say("带参考精译 · 哔哩哔哩 35B", "Refine with context · Bilibili 35B") : say("精译此处 · 哔哩哔哩 35B", "Refine · Bilibili 35B"),
          change({ provider: "index35" }),
          false,
          true,
          "ctrl+j"
        )
      )
      if (r === undefined && e.units.filter(u => u.source.trim()).length > 1) {
        actions.push(links(say("逐句对照 / 局部精译", "Compare & refine sections"), "sections"))
      }
    }
    const baseProvider = this.sources.find(p => p.id === focus.owner)
    const primary = baseProvider && isLanguageModelProvider(baseProvider.provider) ? baseProvider.id : "index9"
    const refModels = this.sources.filter(p => isLanguageModelProvider(p.provider))
    actions.push(
      ui.form(
        say("补上下文 · 只重译此处", "Add context · Revise this selection"),
        [
          textField("reference", refLabel, focus.references.join("\n"), 4),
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
          [textField("reference", refLabel, focus.references.join("\n"), 4)],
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
        actions.push(
          ui.action(say("固定阅读 · 原译对照", "Pin comparison window"), async c => {
            await this.openReader(c, e, r, meta)
          })
        )
        actions.push(
          ui.action(
            say("显示轻译条", "Show translation strip"),
            async c => {
              if (!(await this.overlay.show(interpretations || text, { position: settings.position, durationMs: settings.durationMs, caption: meta, avoid: e.avoid, recall: settings.rememberRecent })))
                await ui.notice(c, say("无法显示轻译条", "Could not show strip"))
            },
            false,
            false
          )
        )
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
                ["2", say("前 2 条原文", "Last two sources")],
                ["1", say("前 1 条原文", "Previous source")]
              ]),
              choice("service", say("仅发送到", "Only send to"), [[focus.owner, site(baseProvider)]]),
              choice("direction", say("连读目标语言", "Reading language"), languages(ui), focus.to)
            ],
            async (c, _id, v) => {
              if (this.signal.aborted || !isValidLanguageCode(v.direction) || v.direction === "auto") return
              book.start(d, { ...e, to: v.direction }, this.pid)
              if (book.reading) book.reading.limit = v.scope === "1" ? 1 : 2
              await ui.notice(c, say("已开启连读 · tr /read 管理，tr /once 单独翻译", "Reading on · tr /read to manage, /once to bypass"))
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
    const caption = [candidate ? say("候选", "Alternative") : "", r !== undefined ? "§" + (r + 1) : "", isDone ? interpretations || text : e.error || say("未完成", "Incomplete")]
      .filter(Boolean)
      .join(" · ")
    return row(caption, detail, preview, actions, score)
  }
}
