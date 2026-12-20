import type { Context, Result, ResultAction, PublicAPI, PluginSettingDefinitionItem, WoxPreview, Query } from "@wox-launcher/wox-plugin"
import { card, literal, type CardOptions } from "./view"
import { documentRoute } from "./commands"
import type { Settings } from "./catalog"

export type Input = Query & { ContextData?: Record<string, string>; Refinements?: Record<string, string>; SessionId?: string }
export type Labels = (cn: string, en: string) => string
export type Field = PluginSettingDefinitionItem
export const icon = { ImageType: "relative", ImageData: "images/app.svg" } as const
export function brief(value: string, max = 100) {
  const s = value.replace(/\s+/g, " ").trim()
  return s.length > max ? s.slice(0, max - 1) + "…" : s
}
export function plain(text: string): WoxPreview {
  // 原文和外部译文都按纯文本展示，不能把链接、尖括号或代码当菜单标记。
  return { PreviewType: "text", PreviewData: text, PreviewProperties: {} }
}
export function row(title: string, subtitle = "", preview = "", actions: ResultAction[] = [], score = 100): Result {
  return { Title: literal(brief(title, 170)), SubTitle: literal(brief(subtitle, 190)), Icon: icon, Score: score, Actions: actions, ...(preview ? { Preview: plain(preview) } : {}) }
}
export function textField(Key: string, Label: string, DefaultValue = "", MaxLines = 1): Field {
  return { Type: "textbox", Value: { Key, Label, DefaultValue, MaxLines, Tooltip: "", Suffix: "", Validators: [], Style: { Width: 520 } }, DisabledInPlatforms: [], IsPlatformSpecific: false }
}
export function choice(Key: string, Label: string, items: Array<[string, string]>, value?: string): Field {
  return {
    Type: "select",
    Value: { Key, Label, DefaultValue: value ?? items[0]?.[0] ?? "", Options: items.map(([Value, Label]) => ({ Value, Label })), Style: { Width: 520 } },
    DisabledInPlatforms: [],
    IsPlatformSpecific: false
  }
}

export class UI {
  trigger = "tr"
  zh = false
  // 同一查询中，快源的操作可能在慢源结束前就更新了结果。最终答复要沿用那一行的最新内容和操作。
  private readonly liveRows = new Map<string, Result>()
  track(id: string, result: Result) {
    this.liveRows.set(id, result)
  }
  release(id: string) {
    this.liveRows.delete(id)
  }
  constructor(readonly api: PublicAPI) {}
  say: Labels = (cn, en) => (this.zh ? cn : en)
  private lifetime?: AbortSignal
  private hasQueryContext = false
  bind(signal: AbortSignal, hasQueryContext: boolean) {
    this.lifetime = signal
    this.hasQueryContext = hasQueryContext
  }
  card(id: string, result: Result, options?: CardOptions) {
    const active = this.lifetime
    return card(id, result, options, () => !active?.aborted)
  }
  async go(c: Context, route: string, context?: Record<string, string>) {
    // 全文与分段是同一次阅读，切页不应把译本 ID 放进可编辑的输入框。
    const doc = this.hasQueryContext && documentRoute(route)
    const data = doc ? { luxDocument: doc } : context
    const query = { QueryType: "input" as const, QueryText: this.trigger + " " + (doc ? "" : route), ...(data && { ContextData: data }) }
    await this.api.ChangeQuery(c, query)
  }
  async notice(c: Context, msg: string) {
    const api = this.api as PublicAPI & { ShowToastMsg: (c: Context, o: { Message: string }) => Promise<{ Success: boolean }> }
    try {
      if ((await api.ShowToastMsg(c, { Message: msg }))?.Success) return
    } catch {
      /* 宿主无法显示浮层时仍可发出普通通知。 */
    }
    await api.Notify(c, msg).catch(() => undefined)
  }
  async update(c: Context, id: string, patch: Partial<Result>) {
    if (!id) return false
    try {
      if (patch.Preview?.PreviewType === "text" && patch.Title && patch.Actions) {
        patch = this.card(id, patch as Result)
      }
      const live = this.liveRows.get(id)
      if (live && live !== patch) {
        const { Title, SubTitle, Preview, Tails, Actions, Icon } = patch
        for (const [key, value] of Object.entries({ Title, SubTitle, Preview, Tails, Actions, Icon })) if (value !== undefined) Object.assign(live, { [key]: value })
      }
      return !!(await this.api.UpdateResult(c, { Id: id, Title: patch.Title, SubTitle: patch.SubTitle, Preview: patch.Preview, Tails: patch.Tails, Actions: patch.Actions, Icon: patch.Icon }))
    } catch {
      return false
    }
  }
  // 同一行只保留在途帧和最新帧。终稿写在在途帧之后，避免慢回执把旧预览盖回去。
  progress(c: Context, id: string, current: () => boolean) {
    let pending: Partial<Result> | undefined
    let writing: Promise<void> | undefined
    let stopped = false
    const drain = async () => {
      while (pending && !stopped && current()) {
        const patch = pending
        pending = undefined
        if (!(await this.update(c, id, patch))) stopped = true
      }
      writing = undefined
    }
    return {
      publish(patch: Partial<Result>) {
        if (stopped || !current()) return
        pending = patch
        writing ??= drain()
      },
      async flush() {
        stopped = true
        pending = undefined
        await writing
      }
    }
  }
  async guard(c: Context, run: () => Promise<unknown>) {
    try {
      await run()
    } catch {
      await this.notice(c, this.say("操作未完成，原文仍可在当前结果中查看。", "Action failed. The source is still available."))
    }
  }
  action(name: string, run: (c: Context, id: string) => Promise<unknown>, primary = false, stay = true, hotkey?: string): ResultAction {
    return { Type: "execute", Name: name, IsDefault: primary, PreventHideAfterAction: stay, ...(hotkey ? { Hotkey: hotkey } : {}), Action: async (c, a) => this.guard(c, () => run(c, a.ResultId)) }
  }
  link(name: string, route: string, primary = false) {
    return this.action(name, c => this.go(c, route), primary)
  }
  form(name: string, fields: Field[], submit: (c: Context, id: string, v: Record<string, string>) => Promise<unknown>, primary = false, hotkey?: string): ResultAction {
    return {
      Type: "form",
      Name: name,
      Form: fields,
      PreventHideAfterAction: true,
      IsDefault: primary,
      ...(hotkey ? { Hotkey: hotkey } : {}),
      OnSubmit: async (c, a) => this.guard(c, () => submit(c, a.ResultId, a.Values))
    }
  }
  copy(text: string, name = this.say("复制译文", "Copy translation"), primary = false) {
    return this.action(name, c => this.api.Copy(c, { type: "text", text }), primary, false)
  }
}
export type Display = Settings["display"]
