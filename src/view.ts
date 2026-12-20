import type { Context, Result, ResultAction, WoxPreview } from "@wox-launcher/wox-plugin"
import { randomUUID } from "node:crypto"

// Wox 2.5.2 的运行时支持交互预览。旧版 SDK 尚未声明，仅在序列化边界做适配。
export interface ViewEvent {
  Type?: string
  Handler?: string
  Key?: string
  Args?: unknown[]
}
export interface Node {
  type: string
  key: string
  props: Record<string, unknown>
  children?: Node[]
}
export type Part = Node | undefined | false | ""
export type Color = string | { light: string; dark: string }
export const accent = { light: "#007463", dark: "#79dfc4" }
export const tint = { light: "#e4f3ef", dark: "#203f3d" }
export const warning = { light: "#935000", dark: "#ffc27a" }
export const soft = "$textSecondary",
  ink = "$text"
export const h = (id: string) => ({ $handler: id })
export function node(type: string, key: string, props: Record<string, unknown>, items?: Part[]): Node {
  return { type, key, props, ...(items ? { children: items.filter((v): v is Node => !!v) } : {}) }
}
export function literal(text: string) {
  // Wox 对以 i18n: 开头的展示值有特殊解释，复制始终从未改写的任务数据取值。
  return text.startsWith("i18n:") ? "\u200b" + text : text
}
export const txt = (key: string, value: string, size = 15, color: Color = ink, selectable = true) => node("text", key, { text: literal(value), selectable, style: { color, fontSize: size } })
export const label = (key: string, value: string, color: Color = soft) => txt(key, value, 13, color, false)
export const row = (key: string, ...items: Part[]) => node("row", key, { wrap: true, style: { gap: 7 } }, items)
export const btn = (id: string, name: string, variant = "secondary") => node("button", "b-" + id, { label: name, variant, onPress: h(id), style: { height: 31, borderRadius: 7, fontSize: 13 } })
export const box = (key: string, ...items: Part[]) => node("column", key, { style: { gap: 7, padding: 12, alignItems: "stretch", borderRadius: 8, backgroundColor: tint } }, items)
export const paper = (key: string, items: Part[], offset?: number) =>
  node("scroll", key, { style: { alignItems: "stretch" }, ...(offset === undefined ? {} : { onOffsetChange: h("offset"), initialOffset: offset }) }, [
    node("column", "body", { style: { alignItems: "stretch", gap: 12, padding: { horizontal: 16, vertical: 14 } } }, items)
  ])
export const tree = (id: string, root: Node, hidden = false, event?: (c: Context, e: ViewEvent) => Promise<void>) =>
  ({
    PreviewType: "woxview",
    PreviewData: JSON.stringify({ version: 1, root }),
    PreviewProperties: {},
    DefaultHidden: hidden,
    WoxViewID: id,
    OnWoxViewEvent: event
  }) as unknown as WoxPreview

export async function runAction(c: Context, id: string, action?: ResultAction) {
  if (!action || action.Type === "form") return
  await action.Action(c, { ResultId: id, ContextData: {} } as Parameters<typeof action.Action>[1])
}
export type CardOptions = { title?: string; subtitle?: string; text?: string; actions?: ResultAction[]; compact?: boolean }

// 权限、恢复、历史等页面仍是可键盘操作的普通 Wox 结果；预览与键盘共享同一个动作。
export function card(id: string, result: Result, options: CardOptions = {}, current: () => boolean = () => true): Result {
  const title = options.title ?? result.Title
  const subtitle = options.subtitle ?? result.SubTitle
  const text = options.text ?? (result.Preview?.PreviewType === "text" ? String(result.Preview.PreviewData) : "")
  // 哪些操作露出由调用页决定；不能凭中英文标签推断动作，表单始终走原生确认。
  const actions = (options.actions ?? ((result.Actions?.length ?? 0) > 1 ? (result.Actions ?? []).filter(a => a.Type !== "form").slice(0, 2) : [])).filter(a => a.Type !== "form")
  const controls = actions.map((a, i) => btn("act" + i, literal(a.Name), a.IsDefault ? "primary" : "secondary"))
  let locked = false
  const preview = tree(
    "card-" + randomUUID(),
    paper("page", [
      title && txt("heading", title, 16, ink, false),
      subtitle && subtitle !== title && label("hint", subtitle),
      text && text !== title && text !== subtitle && txt("content", text, 15),
      controls.length > 0 && row("tools", ...controls)
    ]),
    options.compact,
    async (c, ev) => {
      if (locked || ev.Type || !current() || !ev.Handler?.startsWith("act")) return
      const action = actions.find((_, i) => ev.Handler === "act" + i)
      if (!action) return
      locked = true
      try {
        await runAction(c, id, action)
      } finally {
        locked = false
      }
    }
  )
  return { ...result, Id: id, Preview: preview }
}
