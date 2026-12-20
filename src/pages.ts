import type { Context, Result } from "@wox-launcher/wox-plugin"
import type { Settings, Catalog } from "./catalog"
import { translationSources } from "./catalog"
import { UI, brief, row, textField } from "./ui"
import { type RequestInput } from "./commands"
import { Notebook, sourceOf, targetOf, site, complete, uid } from "./notebook"
import { Desk } from "./desk"
import { glossaryPage } from "./glossary"

export async function pages(c: Context, ui: UI, catalog: Catalog, b: Notebook, s: Settings, desk: Desk, input: RequestInput, cancel?: () => void) {
  const { say: t } = ui
  const { page, text } = input
  const go = (title: string, route: string, sub = ui.trigger + " " + route, preview = "") => row(title, sub, preview, [ui.link(title, route, true)])
  const home = () => go(t("返回翻译", "Back to translation"), "")
  const fresh = async (ctx: Context) => ui.api.RefreshQuery(ctx, { PreserveSelectedIndex: true })
  const entries = b.recent.filter(d => d.editions[d.active])
  const missing = () => [row(t("没有可用的结果", "No result available"), t("可在设置中保留最近两次，或启用历史", "Enable recent translations or history in settings")), home()]
  if (page === "literal") {
    return [go(t("按原文翻译，不当作命令", "Translate literally, not as a command"), "/text " + text, brief(text), text), go(t("查看可用指令", "Show commands"), "/help")]
  }
  if (page === "hide") {
    const actions = s.rememberRecent ? [ui.link(t("上次译文", "Last translation"), "/last", true)] : []
    return [row(t("轻译条已关闭", "Strip closed"), cancel ? t("仍在翻译 · tr /cancel 可取消", "Still translating · tr /cancel to cancel") : "", "", actions)]
  }
  if (page === "cancel") {
    if (!cancel) return [row(t("没有正在翻译的截图", "No screenshot translation in progress")), home()]
    const title = t("取消本次截图翻译", "Cancel screenshot translation")
    return [
      row(title, t("回车确认 · 不再交付或保存本次结果", "Press Enter · Discard this request"), "", [
        ui.action(
          title,
          async ctx => {
            cancel()
            await fresh(ctx)
          },
          true
        )
      ])
    ]
  }
  if (page === "expired" || (input.attachmentKey && b.attachment?.token !== input.attachmentKey)) {
    return [
      row(t("这次补框已过期或取消 · 未发送", "Reference expired or cancelled · not sent"), t("仍可复制识别文字", "Recognized text can still be copied"), text, [
        ui.copy(text, t("复制参考", "Copy reference"), true)
      ]),
      home()
    ]
  }
  if (page === "attach") return desk.attachment(text)
  if (page === "terms") return glossaryPage(ui, b, text)
  if (page === "entry" || page === "sections" || page === "last") {
    const [id, offset] = text.split(/\s+/)
    const doc = page === "last" ? entries[0] || b.archive[0] : b.find(id)
    if (!doc || !doc.editions[doc.active]) return missing()
    const active = doc.editions[doc.active]
    if (page === "sections" && complete(active)) {
      const list: Result[] = []
      // Wox 每一行都包含自己的操作表单；长文只构造当前一页，避免重复序列化大量原文。
      const pageSize = 20
      const indices = active.units.map((u, i) => (u.source.trim() ? i : -1)).filter(i => i >= 0)
      const start = Math.min(Math.floor((indices.length - 1) / pageSize) * pageSize, Math.max(0, Math.floor(Number(offset) || 0)))
      indices.slice(start, start + pageSize).forEach((i, j) => {
        const u = active.units[i]
        list.push(u.fixed ? row(u.source, t("原样保留", "Kept as written"), u.source, [ui.copy(u.source, t("复制", "Copy"), true)], 10000 - j) : desk.result(doc, active, i, 10000 - j))
      })
      if (start + pageSize < indices.length) list.push(go(t("下一页", "Next page"), "/sections " + doc.id + " " + (start + pageSize)))
      if (start > 0) list.push(go(t("上一页", "Previous page"), "/sections " + doc.id + " " + Math.max(0, start - pageSize)))
      const full = go(t("返回全文", "Full text"), "/entry " + doc.id)
      return [...list, { ...full, Score: 1 }]
    }
    return [
      desk.result(doc, active, undefined, 1000),
      ...doc.editions
        .filter(e => e !== active)
        .reverse()
        .map((e, i) => desk.result(doc, e, undefined, 980 - i))
    ]
  }
  if (page === "history" || page === "recent") {
    const filter = text.toLowerCase()
    const list: Result[] = []
    const docs = page === "recent" ? entries : b.archive
    for (const d of docs) {
      const e = d.editions[d.active]
      const raw = sourceOf(e)
      const value = targetOf(e)
      if (![raw, value, e.providerName].join("\n").toLowerCase().includes(filter)) continue
      const route = "/entry " + d.id
      list.push(
        row(
          complete(e) ? value : t("未完成 · ", "Incomplete · ") + raw,
          new Date(d.time).toLocaleString() + " · " + brief(raw),
          value + "\n\n" + raw,
          [ui.link(t("打开版本和操作", "Open translation"), route, true), ...(complete(e) ? [ui.copy(value)] : []), ui.copy(raw, t("复制原文", "Copy source"))],
          2000 - list.length
        )
      )
    }
    if (!list.length) return missing()
    const clear = ui.action(t("清除本版历史和最近两次", "Clear current history and recent results"), async ctx => {
      cancel?.()
      await b.clear(ctx)
      await ui.go(ctx, "")
    })
    if (page === "history") list.push(row(t("管理本版历史", "Manage current history"), t("不影响旧版记录", "Earlier versions are unaffected"), "", [ui.link(t("返回", "Back"), "", true), clear], 1))
    return list
  }
  if (page === "access") {
    const sources = translationSources(s)
    const summary = sources
      .filter(src => b.ok(src))
      .map(site)
      .join("\n")
    return [
      row(
        t("文字发送授权", "Text sharing"),
        t("只列授权过的服务；原图每次单独确认", "Images require a separate confirmation"),
        summary || t("暂无", "None"),
        [
          ui.action(
            t("撤回所有文字授权并结束连读", "Revoke text sharing and end reading"),
            async ctx => {
              cancel?.()
              await b.revoke(ctx)
              await ui.notice(ctx, t("已撤回 · 下次发送前会询问", "Revoked. The next request will ask again."))
              await fresh(ctx)
            },
            true
          )
        ],
        300
      ),
      row(t("恢复单一默认来源", "Reset provider filter"), t("清空并列来源，不改模型配置", "Clear comparison sources, keep model settings"), "", [
        ui.action(
          t("恢复默认", "Reset"),
          async ctx => {
            await catalog.useDefault(ctx)
            await ui.go(ctx, "")
          },
          true
        )
      ])
    ]
  }
  if (page === "read" || page === "stop" || page === "start") {
    const lane = b.reading
    if (!lane) {
      const next = t("选择一次翻译，Alt+J → 从这里连读", "Open a translation · Alt+J → Start continuous reading")
      const begin = t("输入连读的第一句", "Enter the first sentence")
      const first = row(
        begin,
        "tr /read …",
        next,
        [
          ui.form(
            begin,
            [textField("line", t("第一句", "First sentence"), "", 3)],
            async (ctx, _id, v) => {
              if (v.line?.trim()) await ui.go(ctx, "/read /text " + v.line)
            },
            true
          )
        ],
        300
      )
      return entries.length || b.archive.length ? [first, go(t("从上次结果开始", "Start from last translation"), "/last", next)] : [first, home()]
    }
    const end = ui.action(
      t("结束连读，清除临时前文", "End reading and clear context"),
      async ctx => {
        b.reading = undefined
        await ui.go(ctx, "")
      },
      true
    )
    const reset = ui.action(t("另起一段 · 保留本段词条", "New passage · keep temporary terms"), async ctx => {
      for (const line of lane.lines) line.removed = true
      lane.session = uid()
      lane.lines = []
      lane.at = Date.now()
      lane.pid = 0
      await fresh(ctx)
    })
    return [
      row(
        t("结束连读", "End reading"),
        lane.label + " · " + lane.from + " → " + lane.to,
        t("只附开头一组 · 最多 360 字符，原文条数上限：", "First group only · up to 360 characters from this many sources: ") + lane.limit + "\n\n" + lane.lines.map(l => l.text).join("\n\n"),
        [end, reset],
        300
      ),
      ...lane.lines.map((line, i) =>
        row(
          line.text,
          t("移出前文，不删除译文", "Remove from context only"),
          line.text,
          [
            ui.action(
              t("移除这条", "Remove this"),
              async ctx => {
                line.removed = true
                lane.lines = lane.lines.filter(l => l.id !== line.id)
                await fresh(ctx)
              },
              true
            )
          ],
          200 + i
        )
      ),
      go(t("仅翻正文 · 不用词表或前文", "Just this text · No glossary or context"), "/once "),
      go(t("仅沿用作品词表 · 不带前文", "Work glossary only · No reading context"), "/book "),
      go(t("管理词表", "Glossary"), "/terms")
    ]
  }
  const rows: Result[] = []
  const help = t("回车复制 · Ctrl+G 补说明 · Ctrl+J 精译 · Ctrl+Shift+G 带说明精译 · Alt+J 更多", "Enter to copy · Ctrl+G context · Ctrl+J refine · Ctrl+Shift+G refine with context · Alt+J more")
  const guide =
    t("读外语", "Read") +
    "    /read · /once · /book · /bar · /hide · /cancel · /ocr\n" +
    t("精译", "Refine") +
    "    /pro · /9 · /ja:zh\n" +
    t("表达", "Write") +
    "    /write · /copy · /panel\n" +
    t("保留字面内容", "Literal input") +
    "    /text\n\n" +
    t(
      "例如：tr /pro /ja:zh 手紙\n常用快捷查询：tr /bar {wox:selected_text}\nOCR 交接前缀：tr /bar /ocr\n/read 管理前文，/once 只发正文，/book 只沿用作品词表。\n截图翻译中或轻译条显示时：/last 看全文，/hide 收起，/cancel 回车取消。",
      "Try tr /pro /ja:zh 手紙\nQuick query: tr /bar {wox:selected_text}\nOCR prefix: tr /bar /ocr\n/read manages reading; /once sends text only; /book includes only matching glossary terms.\nDuring translation or while the strip is visible: /last opens the full result; /hide hides the strip; /cancel + Enter stops translation."
    )
  rows.push(
    row(t("输入文字，立即翻译", "Type to translate"), help, guide, [
      ui.link(t("只翻正文 · 不用词表或前文", "Text only · No glossary or context"), "/once ", true),
      ui.link(t("管理发送范围", "Manage sharing"), "/access")
    ])
  )
  if (s.visibleProviders.length > 1)
    rows.unshift(
      row(
        t("当前多源筛选：" + s.visibleProviders.length + " 项", "Current filter: " + s.visibleProviders.length + " providers"),
        t("本次只用 9B · 不改筛选", "9B for one query · keep your filter"),
        translationSources(s)
          .filter(p => s.visibleProviders.includes(p.id))
          .map(site)
          .join("\n"),
        [ui.link(t("单次 9B", "9B once"), "/9 /text ", true), ui.link(t("管理来源", "Providers"), "/access")]
      )
    )
  if (b.attachment) rows.push(go(t("待补上下文 · 查看或取消", "Pending reference · Review or cancel"), "/attach"))
  if (b.reading) rows.push(go(t("连读中 · 管理前文与结束", "Reading · Context & stop"), "/read", b.reading.label))
  if (cancel) rows.unshift(go(t("查看正在翻译的截图", "View ongoing translation"), "/last"))
  if (cancel) rows.push(go(t("取消本次截图翻译", "Cancel screenshot translation"), "/cancel"))
  if (!cancel && (entries.length || b.archive.length))
    rows.push(go(t("上一次翻译", "Last translation"), "/last", brief(sourceOf((entries[0] || b.archive[0]).editions[(entries[0] || b.archive[0]).active]))))
  rows.push(
    go(t("精译 · 直接使用 35B", "Refine · 35B only"), "/pro "),
    go(t("对外表达 · 保留承诺和语气", "Write · Preserve tone and commitments"), "/write "),
    go(t("轻译条 · 看完即走", "Translation strip"), "/bar "),
    go(t("最近两次 · 补上下文", "Recent · Add context"), "/recent"),
    go(t("翻译历史", "Translation history"), "/history"),
    go(t("作品词表", "Glossaries"), "/terms", b.book || t("未启用", "Off")),
    go(t("来源与发送范围", "Providers & sharing"), "/access", t("Ctrl+F 选择来源 · 原图单独确认", "Ctrl+F to choose providers · Images stay separate"))
  )
  return rows.map((item, i) => ({ ...item, Score: 1000 - i }))
}
