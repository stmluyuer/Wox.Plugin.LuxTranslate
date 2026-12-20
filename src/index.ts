import type { Context, PluginInitParams, Result, ResultAction } from "@wox-launcher/wox-plugin"
import { Catalog, translationSources, type ProviderRefinement, type Settings, type TranslationSource } from "./catalog"
import { inputOf, type RequestInput } from "./commands"
import { Desk, info } from "./desk"
import { Capture, DeliveryTrace } from "./delivery"
import { imageResults } from "./images"
import { Notebook, originFor, site, complete, sourceOf, targetOf, uid, type Edition, type Reading } from "./notebook"
import { TranslationOverlay } from "./overlay"
import { pages } from "./pages"
import { execute, plan } from "./pipeline"
import { isLanguageModelProvider } from "./translate"
import { brief, choice, plain, row, UI, type Input, type Display } from "./ui"
import { qualityNotes } from "./text"
import { alternatives, identityNotice } from "./meaning"

interface Reply {
  Results: Result[]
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
  private overlay: TranslationOverlay
  private active?: AbortController
  private shot?: Capture
  private serial = 0
  private leave?: () => void
  private dead = false

  constructor(private params: PluginInitParams) {
    this.ui = new UI(params.API)
    this.catalog = new Catalog(params.API)
    this.book = new Notebook(params.API)
    this.overlay = new TranslationOverlay(params.PluginDirectory)
  }
  async init(c: Context) {
    const { api } = this.ui
    await Promise.all([this.catalog.init(c), this.book.init(c)])
    this.ui.zh = this.catalog.zh
    this.overlay = new TranslationOverlay(this.params.PluginDirectory, this.ui.zh)
    await api.OnUnload(c, async () => this.dispose())
    await api.OnLeavePluginQuery(c, () => this.leave?.())
    await api.Log(c, "Info", "LuxTranslate 1.0.1 ready · Index 9B / 35B · " + (this.ui.zh ? "zh" : "en")).catch(() => undefined)
  }
  dispose() {
    this.dead = true
    this.active?.abort()
    this.cancelShot()
    this.overlay.dispose()
    this.book.cancelCapture()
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
    const busy = t("正在翻译…", "Translating…")
    const placeholders = drafts.map((e, i) => ({
      ...row(busy, info(e), input.text, [], 1000 - i),
      Id: i === 0 && existing ? existing : "lux-" + uid()
    }))
    if (!job.detached) {
      if (existing) {
        if (!(await ui.update(c, existing, placeholders[0]))) return reply()
      } else if (!(await ui.api.PushResults(c, query, placeholders).catch(() => false))) {
        return reply([row(t("查询已改变，未发送", "Query changed · not sent"), "", input.text, [ui.copy(input.text, t("复制原文", "Copy source"), true)])], refinements)
      }
    }
    if (view.aborted) return reply()
    // 只有经确认、已经交接的截图才与查询解绑。普通键入、防抖与多源并列继续受原查询约束。
    this.cancelShot()
    this.overlay.hide()
    const first = drafts[0]
    const single = input.origin === "ocr" && sources.length === 1
    const hideForCapture = !job.detached && single && display !== "panel"
    if (hideForCapture) job.detached = true
    const shot = single ? new Capture(ui, c, this.overlay, first, s.rememberRecent, s, display === "bar", new DeliveryTrace(ui, c, ++this.serial, job.startedAt, job.confirmedAt)) : undefined
    this.shot = shot
    const signal = shot ? shot.control.signal : view
    const detached = job.detached
    const d = book.draft(drafts)
    const remember = () => {
      book.publish(d, s.rememberRecent, detached)
      if (job.start) book.start(d, first, job.pid)
      else if (job.lane && book.reading === job.lane) book.append(d, first, job.pid)
    }
    const prior = job.lane?.lines[job.lane.lines.length - 1]
    const previous = prior ? book.find(prior.id) : undefined
    try {
      if (hideForCapture) await ui.api.HideApp(c)
      if (signal.aborted) return reply()
      if (!shot) remember()
      let visible = true
      const done = await Promise.all(
        sources.map(async (source, i) => {
          const e = drafts[i]
          const id = placeholders[i].Id
          const inPanel = !detached && (!existing || i === 0)
          const preview = inPanel ? ui.progress(c, id, () => !view.aborted && !signal.aborted) : undefined
          await execute(
            e,
            s,
            source,
            signal,
            (partial, state) => {
              if (signal.aborted) return
              if (state === "checked") shot?.checked(partial)
              preview?.publish({ Title: brief(partial, 150), SubTitle: busy + " · " + info(e), Preview: plain(partial) })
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
          const result = { ...desk.result(d, e, undefined, 1000 - i), Id: id }
          if (sources.length > 1) ui.track(id, result)
          const updated = await ui.update(c, id, result)
          if (!updated && i === 0) visible = false
          return result
        })
      )
      if (signal.aborted) return reply()
      if (shot) {
        // 截图预读只在任务内可见，不为未完成或已取消的译文确认前文。
        const latest = await this.catalog.load(c)
        if (signal.aborted) return reply()
        s.rememberRecent &&= latest.rememberRecent
        s.historyLimit = Math.min(s.historyLimit, latest.historyLimit)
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
      if (detached || (display !== "panel" && visible)) {
        if (!complete(first)) {
          const error = (first.error || t("未完成", "Incomplete")) + (s.rememberRecent ? " · tr /last" : "")
          if (shot) shot.deliver("", error, error)
          else await ui.notice(c, error)
        } else {
          const translation = targetOf(first)
          const notes = qualityNotes(sourceOf(first), translation, ui.zh)
          const identity = identityNotice(sourceOf(first), translation, first.from, first.to, t)
          if (identity) notes.push(identity)
          const displayText = alternatives(first, translation, t) || translation
          if (!detached) {
            if (!(await ui.api.IsVisible(c)) || !(await ui.update(c, placeholders[0].Id, {})) || signal.aborted) return reply()
            job.detached = true
            await ui.api.HideApp(c)
          }
          if (signal.aborted) return reply()
          if (display === "copy") {
            await ui.api.Copy(c, { type: "text", text: translation })
            if (!signal.aborted && !view.aborted) await ui.notice(c, notes[0] || t("已复制译文", "Translation copied"))
          } else {
            const caption = [
              info(first),
              first.paused ? t("连读暂停", "Reading paused") : first.continuous ? t("连读", "Reading") : "",
              first.references.length ? t("参考 ", "Context ") + first.references.length : "",
              notes[0]
            ]
              .filter(Boolean)
              .join(" · ")
            if (shot) shot.deliver(displayText, caption)
            else {
              const shown = await this.overlay.show(displayText, { caption, position: s.position, durationMs: s.durationMs, avoid: input.avoid, recall: s.rememberRecent })
              if (!shown && !signal.aborted) await ui.notice(c, brief(displayText, 230))
            }
          }
        }
      }
      shot?.trace.report("settled")
      await save
      if (view.aborted || detached) return reply()
      return reply(
        done.filter((r): r is NonNullable<typeof r> => !!r),
        refinements
      )
    } finally {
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
        ? t("开始连读 · 后续附带最近两条原文", "Start reading · Include two previous texts")
        : job.display === "bar"
          ? t("显示轻译条", "Show translation strip")
          : job.display === "copy"
            ? t("翻译并复制", "Translate and copy")
            : t("翻译选中文字", "Translate selection")
    const details = [
      multi ? sources.map((src, i) => i + 1 + ". " + site(src)).join("\n") : targets,
      t("发送文字，不发送截图。", "Text only. No screenshot.") + (needsGrant ? t("同一服务后续文字请求不再询问。", " Future text requests to this service won't ask again.") : ""),
      ...(needsReading
        ? [t("将开始连读，后续向同一来源附带最近两条原文。tr /once 单次翻译，tr /read 管理或结束。", "Starts reading with two previous sources. /once to bypass; /read to manage.")]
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
    return reply([main], input.origin === "selection" ? [] : job.refinements)
  }
  async query(c: Context, q: Input): Promise<Reply> {
    if (this.dead) return reply()
    const { ui, catalog, book } = this
    const t = ui.say
    const startedAt = performance.now()
    const input = inputOf(q)
    const control = new AbortController()
    this.active?.abort()
    this.active = control
    const signal = control.signal
    const silent = (q.SessionId || c.Values?.SessionId || "").startsWith("core-")
    const pid = q.Env?.ActiveWindowPid || 0
    this.leave = undefined
    if (input.origin === "ocr" && !input.page && input.text.trim()) this.cancelShot()
    if (input.page === "hide" || (!input.page && !this.shot)) {
      this.shot?.hide()
      this.overlay.hide()
    }
    const s = await catalog.load(c)
    if (signal.aborted) return reply()
    if (!s.rememberRecent) {
      book.recent = []
      if (input.page !== "entry" && input.page !== "sections" && !book.attachment) book.current = undefined
    }
    if (q.TriggerKeyword && q.TriggerKeyword !== "*") ui.trigger = q.TriggerKeyword
    if (q.Type === "selection" && q.Selection.Type === "file") {
      return reply(await imageResults(c, ui, s, q.Selection.FilePaths || [], signal))
    }
    const desk = new Desk(ui, book, this.overlay, s, signal, pid, input.page === "sections")
    if (book.attachment && book.attachment.expires <= Date.now()) book.cancelCapture()
    // 只有 /ref:票据 或明确的 /attach 能进入补充页，普通 tr、选词、OCR 永不被等待状态拦截。
    const pick = !input.provider && !silent && q.Type !== "selection" && (!input.page || input.page === "home")
    const originalFilter = s.visibleProviders.join(",")
    const filters = pick ? await catalog.refinements(c, s, q.Refinements) : []
    if (signal.aborted) return reply()
    if (silent && input.page === "literal") {
      const message = t("未识别指令，未发送。请在 Wox 中查看 tr /help。", "Unknown command. Nothing sent. See tr /help in Wox.")
      return reply([row(message, "", "", [ui.action(message, ctx => ui.notice(ctx, message), true)])])
    }
    if (input.page) {
      const shot = this.shot
      if (input.page === "last") {
        if (shot && (!s.rememberRecent || !shot.remember)) {
          return reply([row(t("本次未开启最近结果", "Recent results disabled"), t("不保留预读内容 · tr /cancel 可取消翻译", "No preview retained · tr /cancel to cancel"))])
        }
        shot?.hide()
        this.overlay.hide()
        if (shot) {
          this.leave = () => control.abort()
          return reply([shot.watch(c, desk, signal)])
        }
      }
      return reply(await pages(c, ui, catalog, book, s, desk, input, shot ? () => this.cancelShot(shot) : undefined), filters)
    }
    if (!input.text.trim() || /\{wox:(?:selected_text|clipboard_text)\}/i.test(input.text)) return reply()
    const available = translationSources(s)
    const lane = book.reading
    const wantsReading = input.mode === "read"
    const filterChanged = originalFilter !== s.visibleProviders.join(",")
    const follow = !!lane && !filterChanged && input.mode !== "single" && input.mode !== "write" && input.origin !== "selection" && (!input.provider || wantsReading) && !input.source && !input.target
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
    const drafts = sources.map(p => plan(input, s, p, book.terms(!!reading), reading))
    if (paused)
      for (const e of drafts) {
        e.paused = true
        e.continuous = false
      }
    // 显式多源对比仍留在面板。隐式截图阅读有独立显示方式，不更改普通手输。
    const ocrDefault = s.ocrDisplay === "auto" ? (process.platform === "win32" && s.display === "panel" ? "bar" : s.display) : s.ocrDisplay
    const display = sources.length > 1 ? "panel" : input.display ?? (silent && s.display === "panel" ? "bar" : input.origin === "ocr" ? ocrDefault : s.display)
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
          if (sources.length > 1) {
            // 静默查询只能交付一个结果。明选多源则直接进入可见面板，不先发送再取首项。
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
    if (!authorized || start || input.origin === "selection" || (display !== "panel" && input.origin !== "ocr")) return this.prompt(job)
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
      return instance ? await instance.query(c, q) : reply()
    } catch {
      return reply([row("LuxTranslate · 暂时无法处理 / Request unavailable", "请检查来源设置或重试 · Check settings or try again")])
    }
  }
}
