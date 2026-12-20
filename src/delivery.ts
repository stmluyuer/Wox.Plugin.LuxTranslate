import type { Context } from "@wox-launcher/wox-plugin"
import type { Settings } from "./catalog"
import { info, type Desk } from "./desk"
import { type Entry, type Edition, type Unit, uid } from "./notebook"
import type { TranslationOverlay } from "./overlay"
import { brief, row, UI } from "./ui"
import { readingView } from "./continuity"
import { qualifierEnd } from "./qualifiers"

// 只筛选提前显示的前缀，不删标题，不改变请求，也不拦截单词查询的最终结果。
function hasBody(units: Unit[]) {
  for (const u of units) {
    if (u.pending) break
    const source = u.source.trim()
    if (u.fixed || !source || !u.text.trim() || /(?:^|\n)[ \t]*#{1,6}\s+$/.test(u.before)) continue
    if (/^(?:[■◆●【]|chapter\s+\d)/iu.test(source) && !/[\n。！？!?]/u.test(source)) continue
    if (/[:：]$/.test(source) || !/\p{L}/u.test(u.text)) continue
    if (/[。！？!?」』]|[.]["”']?(?:\s|$)/u.test(source) || (/[。！？!?」』]/u.test(u.text) && source.length >= 12)) return true
    if (source.length >= 48 && !/[,，、;；…—-]$/.test(source)) return true
  }
  return false
}

// 时间戳均相对翻译入口；窗口回执不等于人眼可见。只记序号、耗时、计数和状态。
export class DeliveryTrace {
  private times: Record<string, number> = {}
  private requests = 0
  constructor(
    private ui: UI,
    private ctx: Context,
    private id: number,
    private start: number,
    confirmedAt?: number
  ) {
    if (confirmedAt !== undefined) {
      this.times.beforeConfirmation = Math.round(confirmedAt - start)
      this.start = confirmedAt
    }
  }

  mark = (stage: string) => {
    if (stage === "request") {
      this.requests++
      if (this.requests === 2) stage = "next"
    }
    this.times[stage] ??= Math.round(performance.now() - this.start)
  }

  report(state: string) {
    this.mark(state)
    const data = JSON.stringify({ task: this.id, requests: this.requests, state, ...this.times })
    void this.ui.api.Log(this.ctx, "Debug", "LuxTranslate timing " + data).catch(() => undefined)
  }
}

// 条幅的全文归窗口所有。主动关闭或过期时释放，不依赖最近记录。
class Strip {
  private window: ReturnType<TranslationOverlay["stream"]>
  private failed = false
  private fallback = ""
  private hidden = false

  constructor(overlay: TranslationOverlay, options: Parameters<TranslationOverlay["stream"]>[0], trace: DeliveryTrace, notice: (message: string) => void) {
    this.window = overlay.stream(options, event => {
      if (event === "error") {
        this.failed = true
        if (this.fallback && !this.hidden) notice(this.fallback)
      } else if (event === "closed") this.hidden = true
      else trace.mark("ack")
      if (event !== "progress") {
        this.fallback = ""
        trace.report("window_" + event)
      }
    })
  }
  update(text: string, state: "progress" | "done" | "failed", caption?: string, fallback = "", entry?: Entry) {
    // 主动关闭表示不再提示，不应触发“窗口失败”的通知兜底。
    if (this.hidden) return true
    if (this.failed) return false
    this.fallback = fallback
    this.window.update(text, state, caption, entry)
    return true
  }
  hide() {
    this.hidden = true
    this.fallback = ""
    this.window.close()
  }
}

// 查询可以随时消失；只有已经确认的单源截图拥有独立寿命。预读从不暴露续译、采用和全文复制操作。
export class Capture {
  readonly control = new AbortController()
  private strip?: Strip
  private preview = ""
  private view?: { progress: (text: string) => void; finish: (entry: Entry) => Promise<void> }
  private hidden = false
  private sentPreview = false

  constructor(
    private ui: UI,
    private ctx: Context,
    overlay: TranslationOverlay,
    private edition: Edition,
    readonly remember: boolean,
    settings: Settings,
    show: boolean,
    readonly trace: DeliveryTrace
  ) {
    if (show) {
      const options = { position: settings.position, durationMs: settings.durationMs, caption: info(edition), avoid: edition.avoid, recall: remember }
      this.strip = new Strip(overlay, options, trace, message => {
        void ui.notice(ctx, message)
      })
    }
  }
  get suppressed() {
    return this.hidden
  }
  hide() {
    this.hidden = true
    this.strip?.hide()
  }
  cancel() {
    this.control.abort()
    this.hide()
    this.view = undefined
    this.trace.report("cancelled")
  }
  checked(text: string) {
    const next = this.edition.units.findIndex(u => u.pending)
    const ready = this.edition.units.slice(0, next < 0 ? undefined : next)
    const t = this.ui.say
    const reading = readingView(ready, t)
    if (this.edition.units.some(u => u.continues) && !reading) return
    if (!this.preview && !hasBody(reading ? ready.slice(reading.start) : this.edition.units)) return
    this.preview = reading?.preview ?? text
    this.view?.progress(this.preview)
    this.trace.mark("readable")
    if (!this.strip || this.hidden) return
    this.sentPreview = true
    this.trace.mark("display")
    const caption = [qualifierEnd(ready) >= 0 ? t("含限制条件，请读完整", "Conditions apply · read in full") : "", reading?.stripLabel, info(this.edition)].filter(Boolean).join(" · ")
    this.strip.update(reading?.fresh ?? text, "progress", caption)
  }
  // 回看页有自己的结果 ID 和查询寿命。重输 /last 只换订阅者，不重跑网络。
  watch(c: Context, desk: Desk, signal: AbortSignal, take: (d: Entry) => void) {
    const { ui, edition } = this
    const t = ui.say
    const id = "lux-watch-" + uid()
    const title = t("正在翻译…", "Translating…")
    const subtitle = t("翻译中 · 仅显示已完成部分", "Translating · Completed parts only") + " · " + info(edition)
    const current = () => !signal.aborted && !this.control.signal.aborted
    const updates = ui.progress(c, id, current)
    const partial = (text: string) =>
      row(text || title, subtitle, text, [
        ui.action(t("收起面板 · 继续翻译", "Hide panel · Keep translating"), async ctx => ui.api.HideApp(ctx), true),
        ui.link(t("取消这次翻译…", "Cancel translation…"), "/cancel")
      ])
    this.view = {
      progress: text => updates.publish(partial(text)),
      finish: async entry => {
        if (current()) take(entry)
        await updates.flush()
        if (!current()) return
        const result = desk.result(entry, entry.editions[entry.active], undefined, 1000)
        if (!(await ui.update(c, id, result)) && current()) {
          // 终帧可能恰好早于宿主登记此行，此时只刷新回看页，不再次发送正文。
          await ui.api.RefreshQuery(c, { PreserveSelectedIndex: true }).catch(() => undefined)
        }
      }
    }
    return { ...partial(this.preview), Id: id }
  }
  finish(entry: Entry) {
    if (this.view) void this.view.finish(entry).catch(() => undefined)
    this.view = undefined
  }
  deliver(entry: Entry, text: string, caption: string, error?: string) {
    if (this.hidden || this.control.signal.aborted) return
    const fallback = error || brief(text, 230)
    if (this.strip && (!error || this.sentPreview || !this.remember)) {
      this.trace.mark("display")
      if (this.strip.update(error ? this.preview || error : text, error ? "failed" : "done", caption, fallback, entry)) return
    } else this.strip?.hide()
    void this.ui.notice(this.ctx, fallback)
  }
}
