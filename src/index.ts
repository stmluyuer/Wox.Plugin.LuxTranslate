import type { Context, PluginInitParams, Result, ResultAction } from "@wox-launcher/wox-plugin"
import { Catalog, translationSources, type ProviderRefinement, type Settings, type TranslationSource } from "./catalog"
import { inputOf, type RequestInput } from "./commands"
import { Desk, info } from "./desk"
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
    await api.Log(c, "Info", "LuxTranslate 1.0.0 ready · Index 9B / 35B · " + (this.ui.zh ? "zh" : "en")).catch(() => undefined)
  }
  dispose() {
    this.dead = true
    this.active?.abort()
    this.overlay.dispose()
    this.book.cancelCapture()
  }

  private async send(c: Context, job: Job, existing?: string) {
    const { ui, book } = this
    const { say: t } = ui
    const { query, input, sources, drafts, signal, desk, display, settings: s, refinements } = job
    if (signal.aborted) return reply()
    let detached = job.detached
    const busy = t("正在翻译…", "Translating…")
    const placeholders = drafts.map((e, i) => ({
      ...row(busy, info(e), input.text, [], 1000 - i),
      Id: i === 0 && existing ? existing : "lux-" + uid()
    }))
    if (!detached) {
      if (existing) {
        if (!(await ui.update(c, existing, placeholders[0]))) return reply()
      } else if (!(await ui.api.PushResults(c, query, placeholders).catch(() => false))) {
        // 静默执行没有可推送的查询行，不能把它误认为可见窗口。
        return reply([row(t("查询已改变，未发送", "Query changed · not sent"), "", input.text, [ui.copy(input.text, t("复制原文", "Copy source"), true)])], refinements)
      }
      if (signal.aborted) return reply()
      if (display !== "panel" && input.origin === "ocr") {
        // OCR 的显式 /ocr 入口已完成交接，收起窗口后仍允许这次轻译任务完成。
        job.detached = true
        await ui.api.HideApp(c)
        detached = true
      }
    }
    if (signal.aborted) return reply()
    const prior = job.lane?.lines[job.lane.lines.length - 1]
    const previous = prior ? book.find(prior.id) : undefined
    const d = book.open(s.rememberRecent)
    d.editions = drafts
    if (job.start) book.start(d, drafts[0], job.pid)
    else if (job.lane) book.append(d, drafts[0], job.pid)
    let visible = true
    const done = await Promise.all(
      sources.map(async (source, i) => {
        const e = drafts[i]
        const id = placeholders[i].Id
        let show = visible
        await execute(
          e,
          s,
          source,
          signal,
          async partial => {
            if (detached || signal.aborted || !show || (existing && i !== 0)) return
            // 未完成时没有默认复制动作；每个来源只更新最初注册的那一行。
            show = await ui.update(c, id, { Title: brief(partial, 150), SubTitle: busy + " · " + info(e), Preview: plain(partial) })
          },
          t
        )
        if (signal.aborted) return undefined
        if (e.ambiguous && previous && prior) {
          const active = previous.editions[previous.active]
          if (active && complete(active) && sourceOf(active) === prior.text) e.previousTarget = targetOf(active)
        }
        const result = { ...desk.result(d, e, undefined, 1000 - i), Id: id }
        if (!detached && (!existing || i === 0)) {
          if (sources.length > 1) ui.track(id, result)
          const updated = show && (await ui.update(c, id, result))
          if (!updated && i === 0) visible = false
        }
        return result
      })
    )
      .then(async results => {
        if (!signal.aborted) await book.remember(c, d, s).catch(() => ui.notice(c, t("历史未保存，当前译文仍可用。", "Could not save history.")))
        return results
      })
      .finally(() => {
        for (const item of placeholders) ui.release(item.Id)
      })
    if (signal.aborted) return reply()
    const first = drafts[0]
    if (detached || (display !== "panel" && visible)) {
      if (!complete(first)) {
        await ui.notice(c, (first.error || t("未完成", "Incomplete")) + (s.rememberRecent ? " · tr /last" : ""))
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
          if (!signal.aborted) await ui.notice(c, notes[0] || t("已复制译文", "Translation copied"))
        } else {
          const caption = [
            info(first),
            first.paused ? t("连读暂停", "Reading paused") : first.continuous ? t("连读", "Reading") : "",
            first.references.length ? t("参考 ", "Context ") + first.references.length : "",
            notes[0]
          ]
            .filter(Boolean)
            .join(" · ")
          const shown = await this.overlay.show(displayText, { caption, position: s.position, durationMs: s.durationMs, avoid: input.avoid, recall: s.rememberRecent })
          if (!shown && !signal.aborted) await ui.notice(c, brief(displayText, 230))
        }
      }
    }
    if (signal.aborted || detached) return reply()
    return reply(
      done.filter((r): r is NonNullable<typeof r> => !!r),
      refinements
    )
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
    const control = new AbortController()
    this.active?.abort()
    this.active = control
    const signal = control.signal
    const input = inputOf(q)
    const silent = (q.SessionId || c.Values?.SessionId || "").startsWith("core-")
    const pid = q.Env?.ActiveWindowPid || 0
    this.leave = undefined
    if (!input.page || input.page === "home" || input.page === "last" || input.page === "hide") this.overlay.hide()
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
    if (input.page) return reply(await pages(c, ui, catalog, book, s, desk, input), filters)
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
    const display = input.display ?? (silent && s.display === "panel" ? "bar" : sources.length > 1 ? "panel" : input.origin === "ocr" ? ocrDefault : s.display)
    const job: Job = { query: q, input, settings: s, sources, drafts, start, lane: reading, pid, desk, signal, refinements: filters, display, detached: silent }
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
