import type { Context, PluginInitParams, Result, ResultAction } from "@wox-launcher/wox-plugin"
import { version as pluginVersion } from "../package.json"
import { Catalog, translationSources, type ProviderRefinement, type Settings, type TranslationSource } from "./catalog"
import { inputOf, type RequestInput } from "./commands"
import { Desk, info, needsNavigation } from "./desk"
import { Capture, DeliveryTrace } from "./delivery"
import { imageResults } from "./images"
import { Notebook, originFor, site, complete, sourceOf, targetOf, uid, type Edition, type Reading } from "./notebook"
import { loading } from "./native"
import { pages } from "./pages"
import { execute, plan } from "./pipeline"
import { isLanguageModelProvider } from "./translate"
import { brief, choice, row, UI, type Input, type Display } from "./ui"
import { qualityNotes } from "./text"
import { waitingOnQualifier } from "./qualifiers"
import { identityNotice } from "./meaning"
import { beginCopy } from "./clipboard"

interface Reply {
  Results: Result[]
  Layout?: { ResultPreviewWidthRatio: number }
  Refinements: ProviderRefinement[]
}
const reply = (Results: Result[] = [], Refinements: ProviderRefinement[] = []): Reply => ({ Results, Refinements })
interface Job {
  startedAt: number
  confirmedAt?: number
  query: Input
  input: RequestInput
  settings: Settings
  sources: TranslationSource[]
  drafts: Edition[]
  lane?: Reading
  start: boolean
  pid: number
  desk: Desk
  signal: AbortSignal
  refinements: ProviderRefinement[]
  display: Display
  detached: boolean
}
class LuxTranslate {
  private ui: UI
  private catalog: Catalog
  private book: Notebook
  private active?: AbortController
  private shot?: Capture
  private serial = 0
  private typingOcr = false
  private screen?: { key: string; input: RequestInput; pid: number; session: string; trigger: string; entry?: string; parallel?: Edition[] }
  private leave?: () => void
  private dead = false

  constructor(private params: PluginInitParams) {
    this.ui = new UI(params.API)
    this.catalog = new Catalog(params.API)
    this.book = new Notebook(params.API)
  }
  async init(c: Context) {
    const { api } = this.ui
    await Promise.all([this.catalog.init(c), this.book.init(c)])
    this.ui.zh = this.catalog.zh
    await api.OnUnload(c, async () => this.dispose())
    await api.OnLeavePluginQuery(c, () => {
      this.screen = undefined
      this.typingOcr = false
      this.leave?.()
    })
    await api.Log(c, "Info", "LuxTranslate " + pluginVersion + " WoxView ready · Index 9B / 35B · " + (this.ui.zh ? "zh" : "en")).catch(() => undefined)
  }
  dispose() {
    this.dead = true
    this.screen = undefined
    this.active?.abort()
    this.cancelShot()
    this.book.cancelCapture()
  }

  surface(item: Result) {
    return this.ui.card(item.Id || "lux-" + uid(), item)
  }
  private cancelShot(shot = this.shot) {
    if (!shot || this.shot !== shot) return
    this.shot = undefined
    shot.cancel()
  }

  private async send(c: Context, job: Job, existing?: string) {
    const { ui, book } = this
    const { say: t } = ui
    const { query, input, sources, drafts, signal: view, desk, display, settings: s, refinements } = job
    if (view.aborted || !sources.every(p => book.ok(p))) return reply()
    // 在发请求前记录剪贴板序号。只为自动复制付出这次开销，手动复制仍直接交给 Wox。
    const copyMark = display === "copy" ? beginCopy(this.params.PluginDirectory) : undefined
    const busy = t("正在翻译…", "Translating…")
    const compact = sources.length === 1 && input.origin !== "ocr" && display !== "bar" && !existing && input.text.length <= 30 && !/[\r\n]/.test(input.text)
    let nativeRows: Result[] | undefined
    const screenshot = input.origin === "ocr" && sources.length === 1 && display !== "copy"
    let working = true
    const current = () => working && !view.aborted
    const progressActions = screenshot
      ? [
          ui.action(
            t("收起 · 后台继续", "Hide and continue"),
            async ctx => {
              if (current()) await ui.api.HideApp(ctx)
            },
            true
          ),
          ui.action(t("取消翻译…", "Cancel…"), async ctx => {
            if (current()) await ui.go(ctx, "/cancel")
          })
        ]
      : []
    const placeholders = drafts.map((e, i) => {
      const id = i === 0 && existing ? existing : "lux-" + uid()
      return {
        ...row(busy, info(e), "", progressActions, 1000 - i),
        Id: id,
        Preview: loading(id, busy + " · " + info(e), input.origin === "ocr" ? "" : input.text, "", compact, progressActions, current)
      }
    })
    if (!job.detached) {
      if (existing) {
        if (!(await ui.update(c, existing, placeholders[0]))) return reply()
        if (placeholders.length > 1 && !(await ui.api.PushResults(c, query, placeholders.slice(1)).catch(() => false))) {
          await ui.notice(c, t("并列结果无法显示，未发送", "Could not show all providers. Nothing sent."))
          return reply()
        }
      } else if (!(await ui.api.PushResults(c, query, placeholders).catch(() => false))) {
        return reply([row(t("查询已改变，未发送", "Query changed · not sent"), "", input.text, [ui.copy(input.text, t("复制原文", "Copy source"), true)])], refinements)
      }
    }
    if (view.aborted) return reply()
    // 只有经确认、已经交接的截图才与查询解绑。普通键入、防抖与多源并列继续受原查询约束。
    this.cancelShot()
    const first = drafts[0]
    const single = input.origin === "ocr" && sources.length === 1
    const shot = single ? new Capture(ui, first, new DeliveryTrace(ui, c, ++this.serial, job.startedAt, job.confirmedAt)) : undefined
    this.shot = shot
    const signal = shot ? shot.control.signal : view
    const detached = job.detached
    const d = book.draft(drafts)
    desk.compare(drafts)
    if (this.screen && this.screen.key === query.ContextData?.luxCapture && !query.Search) {
      this.screen.entry = d.id
      this.screen.parallel = drafts.length > 1 ? [...drafts] : undefined
    }
    const remember = () => {
      book.publish(d, s.rememberRecent, detached)
      if (job.start) book.start(d, first, job.pid)
      else if (job.lane && book.reading === job.lane) book.append(d, first, job.pid)
    }
    const prior = job.lane?.lines[job.lane.lines.length - 1]
    const previous = prior ? book.find(prior.id) : undefined
    try {
      const copy = await copyMark
      if (signal.aborted) return reply()
      if (!shot) remember()
      let visible = true
      const done = await Promise.all(
        sources.map(async (source, i) => {
          const e = drafts[i]
          const id = placeholders[i].Id
          const inPanel = !detached
          const preview = inPanel ? ui.progress(c, id, () => !view.aborted && !signal.aborted) : undefined
          await execute(
            e,
            s,
            source,
            signal,
            (partial, state) => {
              if (signal.aborted) return
              if (state === "fragment") {
                // 手输的临时流片段仅供阅读；OCR 必须等整组校验，任何限制条件都不能抢跑。
                if (input.origin === "ocr" || waitingOnQualifier(e.units) || partial.includes("[[LX")) return
                const status = t("翻译中 · 草稿", "Translating · draft") + " · " + info(e)
                preview?.publish({ Title: brief(partial, 150), SubTitle: status, Preview: loading(id, status, input.text, partial, compact) })
                return
              }
              const safe = shot ? shot.checked(partial) : partial
              if (!safe || waitingOnQualifier(e.units)) return
              const count = e.units.filter(u => !u.pending && !u.fixed).length
              const label = t("已译 " + count + " 段 · 继续中", "Translated " + count + " · working") + " · " + info(e)
              preview?.publish({ Title: brief(safe, 150), SubTitle: label, Preview: loading(id, label, input.text, safe, compact, progressActions, current) })
            },
            t,
            shot?.trace.mark
          )
          if (signal.aborted) return
          if (e.ambiguous && previous && prior) {
            const active = previous.editions[previous.active]
            if (active && complete(active) && sourceOf(active) === prior.text) e.previousTarget = targetOf(active)
          }
          if (shot) {
            if (complete(e)) shot.trace.mark("readable")
            shot.trace.mark(complete(e) ? "full" : "interrupted")
          }
          if (!inPanel || view.aborted) return
          await preview?.flush()
          if (signal.aborted || view.aborted) return
          const whole = sources.length === 1
          if (whole) {
            const split = !existing && !waitingOnQualifier(e.units) && !e.ambiguous && !e.units.some(u => u.continues) && needsNavigation(e)
            nativeRows = desk.panel(d, e, id, compact, split)
          }
          const result = whole && nativeRows ? nativeRows[0] : desk.result(d, e, undefined, 1000 - i, id)
          ui.track(id, result)
          const updated = await ui.update(c, id, result)
          if (!updated && i === 0) visible = false
          return result
        })
      )
      if (signal.aborted) return reply()
      let copied: "copied" | "changed" | "unavailable" | undefined
      if (shot) {
        // 截图预读只在任务内可见，不为未完成或已取消的译文确认前文。
        const latest = await this.catalog.load(c)
        if (signal.aborted) return reply()
        s.rememberRecent &&= latest.rememberRecent
        s.historyLimit = Math.min(s.historyLimit, latest.historyLimit)
        if (copy && complete(first)) copied = await copy(targetOf(first), signal)
        if (signal.aborted) return reply()
        if (complete(first)) remember()
        else book.publish(d, s.rememberRecent, detached)
        shot.finish(d)
        this.shot = undefined
      }
      // 保存排队顺序仍由 Notebook 维护。只有用户启用历史时才会有一次持久化。
      const save =
        s.historyLimit > 0
          ? book.remember(c, d, s).then(
              () => shot?.trace.report("saved"),
              () => ui.notice(c, t("历史未保存，当前译文仍可用。", "Could not save history."))
            )
          : undefined
      if (detached || (display === "copy" && visible)) {
        if (!complete(first)) {
          const error = (first.error || t("未完成", "Incomplete")) + (s.rememberRecent ? " · tr /last" : "")
          await ui.notice(c, error)
        } else {
          const translation = targetOf(first)
          const notes = qualityNotes(sourceOf(first), translation, ui.zh)
          const identity = identityNotice(sourceOf(first), translation, first.from, first.to, t)
          if (identity) notes.push(identity)
          if (!detached && !shot && (!(await ui.api.IsVisible(c)) || !(await ui.update(c, placeholders[0].Id, {})) || signal.aborted)) return reply()
          if (signal.aborted) return reply()
          if (copy && !copied) copied = await copy(translation, signal)
          if (signal.aborted) return reply()
          if (copied === "copied") {
            // 只有复制确实成功才离开当前预览，且不收起用户后打开的另一条查询。
            if (!detached && !view.aborted && this.active?.signal === view) {
              job.detached = true
              if (!s.rememberRecent && book.current === d) book.current = undefined
              await ui.api.HideApp(c)
            }
            if (!view.aborted) await ui.notice(c, notes[0] || t("已复制译文", "Translation copied"))
          } else {
            const skipped =
              copied === "changed" ? t("剪贴板有新内容，未覆盖", "Clipboard changed · Not overwritten") : copied === "unavailable" ? t("无法安全复制，未自动写入", "Automatic copy unavailable") : ""
            if (!shot?.suppressed) await ui.notice(c, skipped + (s.rememberRecent && detached ? " · tr /last" : ""))
          }
        }
      }
      if (detached && copied !== "copied" && !view.aborted && this.active?.signal === view && !shot?.suppressed) {
        // 静默复制被拒绝时只打开已生成的任务；不重新翻译，也不要求开启历史。
        book.current = d
        await ui.api.ShowApp(c)
        if (this.active?.signal === view) await ui.go(c, "/entry " + d.id)
      }
      shot?.trace.report("settled")
      await save
      if (view.aborted || detached) return reply()
      const finalRows = nativeRows as Result[] | undefined
      if (finalRows) {
        const ratio = finalRows.length > 1 ? 0.34 : compact ? 0.38 : 0
        return { Results: finalRows, Refinements: refinements, Layout: { ResultPreviewWidthRatio: ratio } }
      }
      return { Results: done.filter((r): r is NonNullable<typeof r> => !!r), Refinements: refinements, Layout: { ResultPreviewWidthRatio: 0.32 } }
    } finally {
      working = false
      for (const item of placeholders) ui.release(item.Id)
      if (shot && this.shot === shot) this.cancelShot(shot)
      if (detached && view === this.active?.signal) this.leave = undefined
    }
  }

  private async prompt(job: Job) {
    const { book, ui } = this
    const { say: t } = ui
    const { input, signal, settings: s, sources, drafts } = job
    const needsGrant = sources.some(p => !book.ok(p))
    const needsReading = job.start
    const targets = sources.map(site).join(" + ")
    const multi = sources.length > 1
    const title = needsGrant
      ? multi
        ? t("已选 " + sources.length + " 个在线来源 · 确认发送范围", "Confirm " + sources.length + " selected providers")
        : t("是否将本次文字交给在线翻译？", "Translate this text online?")
      : needsReading
        ? t("开始连读 · 最多引用最近两条的末尾", "Start reading · Use up to two preceding excerpts")
        : job.display === "bar"
          ? t("在 Wox 中展开译文", "Expand translation in Wox")
          : job.display === "copy"
            ? t("翻译并复制", "Translate and copy")
            : t("翻译选中文字", "Translate selection")
    const details = [
      multi ? sources.map((src, i) => i + 1 + ". " + site(src)).join("\n") : targets,
      t("发送文字，不发送截图。", "Text only. No screenshot.") + (needsGrant ? t("同一服务后续文字请求不再询问。", " Future text requests to this service won't ask again.") : ""),
      ...(needsReading
        ? [
            t(
              "将开始连读，后续只向同一来源的首组附上最近两条末尾的完整句，共至多 360 字符。tr /once 只翻正文，tr /read 管理或结束。",
              "Include up to 360 characters from the last two sources in the first group only. /once sends just the text; /read to manage."
            )
          ]
        : []),
      drafts[0].references.length ? t("另附前文：", "References: ") + drafts[0].references.join("\n") : "",
      drafts[0].terms.length ? drafts[0].terms.map(x => x.source + " → " + x.target + " " + (x.note || "")).join("\n") : "",
      input.text
    ]
      .filter(Boolean)
      .join("\n\n")
    const id = "lux-" + uid()
    let taken = false
    const confirm = async (ctx: Context, rid: string, preferred?: string) => {
      if (signal.aborted || taken) return
      taken = true
      job.confirmedAt = performance.now()
      const select = preferred ? translationSources(s).find(p => p.id === preferred) : undefined
      if (preferred && !select) return
      if (select) {
        job.lane = undefined
        job.start = false
        job.input = { ...input, mode: "single" }
        job.sources = [select]
        job.drafts = [plan(job.input, s, select, [])]
        job.refinements = []
      }
      if (needsGrant || select) await book.allow(ctx, job.sources)
      if (signal.aborted) return
      if (job.sources.length > 1 && job.display === "panel" && input.origin !== "selection") {
        // 多选授权完成后让宿主重新创建一行对应一个来源，避免推送重复快照。
        await ui.api.RefreshQuery(ctx, { PreserveSelectedIndex: true })
        return
      }
      await this.send(ctx, job, rid)
    }
    const choices: ResultAction[] = [
      ui.action(
        needsGrant ? (multi ? t("确认按筛选并列翻译 · 记住这些来源", "Use selected providers and remember") : t("继续并记住此文字来源", "Continue and remember provider")) : title,
        confirm,
        true
      ),
      ...(multi ? [ui.action(t("本次仅发原文给哔哩哔哩 9B · 不改筛选", "Only send this text to Bilibili 9B"), (ctx, rid) => confirm(ctx, rid, "index9"), false, true, "ctrl+9")] : []),
      ui.form(
        t("换一家 · 仅发送此原文", "Choose another · Current text only"),
        [
          choice(
            "source",
            t("改发给（不附带前文和词表）", "Use instead · No context or glossary"),
            translationSources(s).map(item => [item.id, site(item)])
          )
        ],
        (ctx, rid, v) => confirm(ctx, rid, v.source)
      ),
      ui.copy(input.text, t("只复制原文", "Copy original instead")),
      ui.action(t("取消 · 不发送", "Cancel · Don't send"), async ctx => {
        taken = true
        await ui.go(ctx, "")
      })
    ]
    const main = { ...row(title, (multi ? t("Ctrl+9 仅用 9B · ", "Ctrl+9 for 9B only · ") : "") + targets + " · " + t("只发文字", "Text only"), details, choices, 1000), Id: id }
    const visibleChoices = [choices[0], ...(multi ? [choices[1]] : []), choices[choices.length - 1]]
    return { Results: [ui.card(id, main, { actions: visibleChoices })], Layout: { ResultPreviewWidthRatio: multi ? 0.38 : 0 }, Refinements: input.origin === "selection" ? [] : job.refinements }
  }
  async query(c: Context, q: Input): Promise<Reply> {
    if (this.dead) return reply()
    const { ui, catalog, book } = this
    const t = ui.say
    const startedAt = performance.now()
    const session = q.SessionId || c.Values?.SessionId || ""
    // 只有空输入框能接收本次交接。用户在 tr 后打字时，即使宿主沿用了上下文，也按新原文解析。
    const key = q.Type === "input" && !q.Search && !q.Command ? q.ContextData?.luxCapture : undefined
    const screen = this.screen && key === this.screen.key && session === this.screen.session && q.TriggerKeyword === this.screen.trigger ? this.screen : undefined
    // 连截时，较早的空查询可能晚到。不要取消正在处理的那一张，也不要消费它的原文。
    if (key && !screen && this.screen) return reply()
    const input = screen?.input ?? inputOf(q)
    if (!screen) {
      this.screen = undefined
      // 逐字输入 tr /ocr 后还要继续写正文；不能在第一个字出现时把手输内容收走。
      this.typingOcr = input.origin === "ocr" && !input.attachmentKey && (input.page === "help" || this.typingOcr)
    }
    const control = new AbortController()
    this.active?.abort()
    this.active = control
    const signal = control.signal
    ui.bind(signal, !!q.ContextData)
    const silent = session.startsWith("core-")
    const pid = screen?.pid ?? (q.Env?.ActiveWindowPid || 0)
    this.leave = undefined
    if (!screen && input.origin === "ocr" && !input.page && input.text.trim()) this.cancelShot()
    if (input.page === "hide") this.shot?.hide()
    if (q.TriggerKeyword && q.TriggerKeyword !== "*") ui.trigger = q.TriggerKeyword
    // 快捷键交接只在内存保存原文，Wox 拿到的是空白的输入位和一个临时标识。
    // 在授权提示、翻译和补框确认之前切换；刷新只回看，切换失败则沿用完整的原查询。
    if (!screen && !silent && !this.typingOcr && input.origin === "ocr" && input.text.trim() && q.ContextData && q.Id && q.TriggerKeyword && q.TriggerKeyword !== "*") {
      const handoff = { key: uid(), input, pid, session, trigger: q.TriggerKeyword }
      this.screen = handoff
      try {
        await ui.go(c, "", { luxCapture: handoff.key })
        return reply()
      } catch {
        if (signal.aborted || this.screen !== handoff) return reply()
        this.screen = undefined
      }
    }
    const s = await catalog.load(c)
    if (signal.aborted) return reply()
    if (!s.rememberRecent) {
      book.recent = []
      if (!screen && input.page !== "entry" && input.page !== "sections" && !book.attachment) book.current = undefined
      this.leave = () => {
        control.abort()
        if (!book.attachment && this.active === control) book.current = undefined
      }
    }
    if (q.Type === "selection" && q.Selection.Type === "file") {
      return reply(await imageResults(c, ui, s, q.Selection.FilePaths || [], signal))
    }
    const desk = new Desk(ui, book, s, signal, pid, input.page === "sections", input.page === "entry" || input.page === "last")
    if (book.attachment && book.attachment.expires <= Date.now()) book.cancelCapture()
    // 只有 /ref:票据 或明确的 /attach 能进入补充页，普通 tr、选词、OCR 永不被等待状态拦截。
    const pick = !input.provider && !silent && q.Type !== "selection" && (!input.page || input.page === "home")
    const originalFilter = s.visibleProviders.join(",")
    const filters = pick ? await catalog.refinements(c, s, q.Refinements) : []
    if (signal.aborted) return reply()
    // 同一截图的预览刷新只回看；主动变更筛选时才按新的来源处理。
    if (screen?.entry && originalFilter === s.visibleProviders.join(",")) {
      const current = book.current
      if (this.shot) {
        const item = this.shot.watch(c, desk, signal, entry => {
          book.current = entry
        })
        return { Results: [item], Refinements: filters, Layout: { ResultPreviewWidthRatio: 0 } }
      }
      if (current?.id === screen.entry) {
        if (screen.parallel) desk.compare(screen.parallel)
        const results = await pages(c, ui, catalog, book, s, desk, { ...input, page: "entry", text: current.id })
        return { Results: results, Refinements: filters, Layout: { ResultPreviewWidthRatio: results.length > 1 ? 0.32 : 0 } }
      }
      return reply([row(t("本次截图已结束", "This capture has ended"), "", input.text, [ui.copy(input.text, t("复制原文", "Copy source"), true)])], filters)
    }
    if (silent && input.page === "literal") {
      const message = t("未识别指令，未发送。请在 Wox 中查看 tr /help。", "Unknown command. Nothing sent. See tr /help in Wox.")
      return reply([row(message, "", "", [ui.action(message, ctx => ui.notice(ctx, message), true)])])
    }
    if (input.page) {
      const shot = this.shot
      if (input.page === "last") {
        shot?.hide()
        if (shot) {
          this.leave = () => {
            control.abort()
            if (!s.rememberRecent && !book.attachment && this.active === control) book.current = undefined
          }
          return {
            Results: [
              shot.watch(c, desk, signal, entry => {
                book.current = entry
              })
            ],
            Refinements: [],
            Layout: { ResultPreviewWidthRatio: 0 }
          }
        }
      }
      if (input.page === "hide" && !silent && !signal.aborted) {
        await ui.api.HideApp(c)
        return reply()
      }
      const results = await pages(c, ui, catalog, book, s, desk, input, shot ? () => this.cancelShot(shot) : undefined)
      if (input.page === "sections" && results.length > 1) return { Results: results, Refinements: filters, Layout: { ResultPreviewWidthRatio: 0.33 } }
      if ((input.page === "last" || input.page === "entry") && results.length === 1 && String(results[0]?.Preview?.PreviewType) === "woxview")
        return { Results: results, Refinements: filters, Layout: { ResultPreviewWidthRatio: 0 } }
      return { Results: results, Refinements: filters, Layout: { ResultPreviewWidthRatio: results.length > 1 ? 0.39 : 0.36 } }
    }
    if (!input.text.trim() || /\{wox:(?:selected_text|clipboard_text)\}/i.test(input.text)) return reply()
    const available = translationSources(s)
    const lane = book.reading
    const wantsReading = input.mode === "read"
    const filterChanged = originalFilter !== s.visibleProviders.join(",")
    const follow =
      !!lane &&
      !filterChanged &&
      input.mode !== "single" &&
      input.mode !== "book" &&
      input.mode !== "write" &&
      input.origin !== "selection" &&
      (!input.provider || wantsReading) &&
      !input.source &&
      !input.target
    const ids = input.provider ? [input.provider] : follow && lane ? [lane.owner] : s.visibleProviders.length ? s.visibleProviders : [s.defaultSourceId]
    const sources = ids.map(id => available.find(p => p.id === id)).filter((p): p is TranslationSource => !!p)
    if (sources.length !== ids.length) {
      return reply(
        [
          row(t("翻译源不可用或已移除", "Provider unavailable"), t("未发送 · 在设置或 Ctrl+F 中重新选择", "Not sent · Select a provider in settings or Ctrl+F"), input.text, [
            ui.link(t("来源与发送范围", "Providers and sharing"), "/access", true),
            ui.copy(input.text, t("复制原文", "Copy source"))
          ])
        ],
        filters
      )
    }
    if (wantsReading && (sources.length !== 1 || !isLanguageModelProvider(sources[0].provider))) {
      return reply(
        [
          row(t("连读需要单一来源 · 用 9B 开始", "Reading needs one provider · Start with 9B"), t("不修改多源筛选 · 确认范围后再发", "No filter change · Review before sending"), input.text, [
            ui.link(t("使用 9B 连读", "Read with 9B"), "/9 /read " + (input.origin === "ocr" ? "/ocr " : "/text ") + input.text, true),
            ui.copy(input.text, t("复制原文", "Copy source"))
          ])
        ],
        filters
      )
    }
    // 只比较 PID，不保留标题/网址。来源变化和长时间搁置先不带前文，不能用窗口代替授权。
    const paused = !!(follow && lane && (Date.now() - lane.at > 5 * 60 * 1000 || !!(pid && lane.pid && lane.pid !== pid) || lane.origin !== originFor(sources[0])))
    const reading = follow && !paused ? lane : undefined
    const start = wantsReading && !reading && !paused
    const drafts = sources.map(p => plan(input, s, p, input.mode === "single" ? [] : book.terms(!!reading), reading))
    if (paused)
      for (const e of drafts) {
        e.paused = true
        e.continuous = false
      }
    // 截图自动模式始终阅读，不因手输默认设置为复制而覆盖用户剪贴板。
    const ocrDefault = s.ocrDisplay === "auto" ? "panel" : s.ocrDisplay
    const display = sources.length > 1 ? "panel" : input.display ?? (input.origin === "ocr" ? ocrDefault : s.display)
    const job: Job = { startedAt, query: q, input, settings: s, sources, drafts, start, lane: reading, pid, desk, signal, refinements: filters, display, detached: silent }
    this.leave = () => {
      if (!job.detached) control.abort()
      if (!s.rememberRecent && !book.attachment && !job.detached) book.current = undefined
    }
    const authorized = sources.every(p => book.ok(p))
    if (silent) {
      const canRun = authorized && !start
      const name = canRun ? t("翻译", "Translate") : t("请先在 Wox 中确认文字发送范围", "Confirm text sharing in Wox first")
      const action = ui.action(
        name,
        async ctx => {
          if (signal.aborted) return
          if (sources.length > 1 || display !== "copy") {
            // 静默动作只唤起并转交查询，翻译由可见查询运行一次，避免“先翻再翻”。
            await ui.api.ShowApp(ctx)
            if (!signal.aborted) await ui.go(ctx, q.Type === "selection" ? "/text " + input.text : q.Search)
            return
          }
          if (!canRun) {
            await ui.notice(ctx, t("先在 Wox 输入 tr 和一段文字确认在线来源；连读需先在面板开启。", "Open tr in Wox to approve text sharing or start reading."))
            return
          }
          await this.send(ctx, job)
        },
        true
      )
      return reply([row(name, sources.map(site).join(", "), "", [action])])
    }
    if (!authorized || start || input.origin === "selection" || (display === "copy" && input.origin !== "ocr")) {
      if (screen) screen.entry = undefined
      return this.prompt(job)
    }
    if (input.origin === "input") {
      // 原生选区和显式截图不必等待；对普通输入只提交暂时稳定的版本。
      await new Promise<void>(resolve => setTimeout(resolve, 270))
      if (signal.aborted) return reply()
    }
    return this.send(c, job)
  }
}

let instance: LuxTranslate | undefined
export const plugin = {
  async init(c: Context, params: PluginInitParams) {
    instance?.dispose()
    const next = new LuxTranslate(params)
    await next.init(c)
    instance = next
  },
  async query(c: Context, q: Input): Promise<Reply> {
    try {
      const host = instance
      if (!host) return reply()
      const response = await host.query(c, q)
      // 不包装原图预览。没有进入翻译流程的说明 / 错误也使用和主结果相同的动作协议。
      response.Results = response.Results.map(item => (item.Preview?.PreviewType === "text" ? host.surface(item) : item))
      return response
    } catch {
      return reply([row("LuxTranslate · 暂时无法处理 / Request unavailable", "请检查来源设置或重试 · Check settings or try again")])
    }
  }
}
