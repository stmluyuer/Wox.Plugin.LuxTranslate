import type { Context } from "@wox-launcher/wox-plugin"
import { info, type Desk } from "./desk"
import { type Entry, type Edition, type Unit, uid } from "./notebook"
import { loading } from "./native"
import { row, UI } from "./ui"
import { readingView } from "./continuity"
import { waitingOnQualifier } from "./qualifiers"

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

// 查询可以随时消失；只有已经确认的单源截图拥有独立寿命。预读从不暴露续译、采用和全文复制操作。
export class Capture {
  readonly control = new AbortController()
  private preview = ""
  private view?: { progress: (text: string) => void; finish: (entry: Entry) => Promise<void> }
  private hidden = false
  constructor(
    private ui: UI,
    private edition: Edition,
    readonly trace: DeliveryTrace
  ) {}
  get suppressed() {
    return this.hidden
  }
  hide() {
    this.hidden = true
  }
  cancel() {
    this.control.abort()
    this.hide()
    this.view = undefined
    this.trace.report("cancelled")
  }
  checked(text: string) {
    if (waitingOnQualifier(this.edition.units)) return
    const next = this.edition.units.findIndex(u => u.pending)
    const ready = this.edition.units.slice(0, next < 0 ? undefined : next)
    const t = this.ui.say
    const reading = readingView(ready, t)
    if (this.edition.units.some(u => u.continues) && !reading) return
    if (!this.preview && !hasBody(reading ? ready.slice(reading.start) : this.edition.units)) return
    this.preview = reading?.preview ?? text
    this.view?.progress(this.preview)
    this.trace.mark("readable")
    return this.preview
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
    const actions = [
      ui.action(
        t("收起 · 后台继续", "Hide and continue"),
        async ctx => {
          if (current()) await ui.api.HideApp(ctx)
        },
        true
      ),
      ui.link(t("取消翻译…", "Cancel…"), "/cancel")
    ]
    const partial = (text: string) => ({ ...row(text || title, subtitle, "", actions), Preview: loading(id, subtitle, "", text, false, actions, current) })
    this.view = {
      progress: text => updates.publish(partial(text)),
      finish: async entry => {
        if (current()) take(entry)
        await updates.flush()
        if (!current()) return
        const result = desk.result(entry, entry.editions[entry.active], undefined, 1000, id)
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
}
