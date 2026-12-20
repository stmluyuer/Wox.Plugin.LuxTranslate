import type { Context, Result } from "@wox-launcher/wox-plugin"
import { version as pluginVersion } from "../package.json"
import type { Settings, Catalog } from "./catalog"
import { translationSources } from "./catalog"
import { UI, brief, choice, row, textField } from "./ui"
import { type RequestInput } from "./commands"
import { Notebook, sourceOf, targetOf, site, complete, uid } from "./notebook"
import { Desk, directionLabel } from "./desk"
import { glossaryPage } from "./glossary"
import { contextWindow } from "./continuity"
import { waitingOnQualifier } from "./qualifiers"

export async function pages(c: Context, ui: UI, catalog: Catalog, b: Notebook, s: Settings, desk: Desk, input: RequestInput, cancel?: () => void) {
  const { say: t, trigger } = ui
  const { page, text } = input
  const card = (...args: Parameters<typeof row>) => ui.card("lux-" + uid(), row(...args))
  const go = (title: string, route: string, sub = trigger + " " + route, detail = "", action = t("打开", "Open")) => card(title, sub, detail, [ui.link(action, route, true)])
  const home = () => go(t("返回翻译", "Back to translation"), "", trigger, "", t("返回", "Back"))
  const fresh = (ctx: Context) => ui.api.RefreshQuery(ctx, { PreserveSelectedIndex: true })
  const entries = b.recent.filter(d => d.editions[d.active])
  const last = entries[0] || b.archive[0]
  const recentState = s.rememberRecent ? t("仅在内存保留最近两次", "Keep two recent translations in memory") : t("未保留最近两次", "Recent translations off")
  const historyState = s.historyLimit > 0 ? t("历史上限：", "History limit: ") + Math.min(500, s.historyLimit) : t("不新增历史记录", "New history is off")
  const missing = () => [
    card(t("没有可用的结果", "No result available"), recentState + " · " + historyState, t("可在插件设置里调整保留方式。", "Change retention in the plugin settings."), [
      ui.link(t("返回翻译", "Back to translation"), "", true)
    ])
  ]

  if (page === "literal") {
    return [go(t("未识别指令 · 未发送", "Unknown command · Not sent"), "/text " + text, brief(text), text, t("按原文翻译", "Translate literally")), go(t("查看可用指令", "Show commands"), "/help")]
  }
  if (page === "hide") {
    const actions = cancel || last ? [ui.link(t("回看译文", "View translation"), "/last", true)] : [ui.link(t("返回翻译", "Back to translation"), "", true)]
    if (cancel) actions.push(ui.link(t("管理本次任务", "Manage request"), "/cancel"))
    return [card(t("已收起译文", "Translation hidden"), cancel ? t("截图翻译仍在继续", "Screenshot translation is still running") : "", "", actions)]
  }
  if (page === "cancel") {
    if (!cancel) return [card(t("没有正在翻译的截图", "No screenshot translation in progress")), home()]
    const title = t("取消本次截图翻译", "Cancel screenshot translation")
    return [
      card(
        title,
        t("回车确认 · 不再交付或保存本次结果", "Enter to discard this request"),
        t("已经发送的文字无法撤回。只想收起窗口时请按 Esc。", "Text already sent cannot be recalled. Press Esc to hide Wox instead."),
        [
          ui.action(
            t("确认取消", "Confirm cancellation"),
            async ctx => {
              cancel()
              await fresh(ctx)
            },
            true
          ),
          ui.link(t("继续查看", "Keep watching"), "/last")
        ]
      )
    ]
  }
  if (page === "expired" || (input.attachmentKey && b.attachment?.token !== input.attachmentKey)) {
    return [
      card(t("这次补框已过期或取消 · 未发送", "Reference expired or cancelled · Not sent"), t("仍可复制识别文字", "Recognized text can still be copied"), text, [
        ui.copy(text, t("复制参考", "Copy reference"), true)
      ]),
      home()
    ]
  }
  if (page === "attach") return desk.attachment(text)
  if (page === "terms") return glossaryPage(ui, b, text)
  if (page === "entry" || page === "sections" || page === "last") {
    const [id, offset] = text.split(/\s+/)
    const doc = page === "last" ? last : b.find(id)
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
        list.push(u.fixed ? card(u.source, t("原样保留", "Kept as written"), u.source, [ui.copy(u.source, t("复制", "Copy"), true)], 10000 - j) : desk.result(doc, active, i, 10000 - j))
      })
      const jump = (title: string, offset: number) =>
        go(title, "/sections " + doc.id + " " + offset, (offset + 1) + "–" + Math.min(offset + pageSize, indices.length) + " / " + indices.length)
      if (start + pageSize < indices.length) list.push(jump(t("下一页", "Next page"), start + pageSize))
      if (start > 0) list.push(jump(t("上一页", "Previous page"), Math.max(0, start - pageSize)))
      const full = go(t("返回全文", "Full text"), "/entry " + doc.id, "")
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
    const recent = page === "recent"
    const filter = text.toLowerCase()
    const list: Result[] = []
    const docs = recent ? entries : b.archive
    const state = recent ? recentState : historyState
    const route = recent ? "/recent" : "/history"
    for (const d of docs) {
      const e = d.editions[d.active]
      const raw = sourceOf(e)
      const value = waitingOnQualifier(e.units) ? t("限制条件未译完 · 续译后查看", "Pending conditions · Resume to read") : targetOf(e)
      if (![raw, value, e.providerName].join("\n").toLowerCase().includes(filter)) continue
      const done = complete(e)
      const meta = [new Date(d.time).toLocaleString(), e.providerName, directionLabel(e)].join(" · ")
      const title = done ? value : t("未完成 · ", "Incomplete · ") + raw
      const body = [value, (!done || s.showPreviewDetails) && t("原文", "Source") + "\n" + raw].filter(Boolean).join("\n\n")
      const actions = [ui.link(t("打开译本", "Open translation"), "/entry " + d.id, true), ...(done ? [ui.copy(value)] : []), ui.copy(raw, t("复制原文", "Copy source"))]
      list.push(
        ui.card("lux-" + uid(), row(title, meta + " · " + brief(raw), body, actions, 2000 - list.length), {
          title: done ? t("译文", "Translation") : t("未完成", "Incomplete"),
          subtitle: meta + (d.editions.length > 1 ? " · " + t("版本数：", "Versions: ") + d.editions.length : ""),
          actions: []
        })
      )
    }
    if (filter) {
      list.push(go(list.length ? t("清除筛选", "Clear filter") : t("没有匹配的译文", "No matching translations"), route, text, state, t("显示全部", "Show all")))
    } else if (!list.length) {
      const title = recent ? t("暂无最近译文", "No recent translations") : t("暂无历史记录", "No history yet")
      list.push(card(title, state, t("可在插件设置里调整保留方式。", "Change retention in the plugin settings."), [ui.link(t("返回翻译", "Back to translation"), "", true)]))
      if (recent && b.archive.length) list.push(go(t("查看历史记录", "View history"), "/history"))
      if (!recent && entries.length) list.push(go(t("查看最近两次", "View recent translations"), "/recent"))
    }
    if (!recent && !filter && (docs.length || entries.length || cancel || b.attachment)) {
      const summary = t(
        "清除本版全部历史和最近两次，取消待补框及进行中的截图翻译。不影响旧版记录、词表或连读前文。",
        "Clear all current history and recent results, cancel pending references and screenshot translation. Earlier records, glossaries and reading context stay intact."
      )
      const clear = ui.form(
        t("清除记录…", "Clear records…"),
        [
          choice("confirm", summary, [
            ["keep", t("保留记录", "Keep records")],
            ["clear", t("确认清除", "Clear all")]
          ])
        ],
        async (ctx, _id, values) => {
          if (values.confirm !== "clear") return
          cancel?.()
          await b.clear(ctx)
          await ui.go(ctx, "")
        },
        true
      )
      list.push(
        card(t("管理本版历史", "Manage current history"), state + " · " + t("回车查看清除选项", "Enter for clearing options"), summary, [clear, ui.link(t("返回翻译", "Back to translation"), "")], 1)
      )
    }
    return list
  }
  const sources = translationSources(s)
  const nameOf = (id: string) => {
    const source = sources.find(src => src.id === id)
    return source ? site(source) : t("来源不可用", "Unavailable provider")
  }
  const targets = (s.visibleProviders.length ? s.visibleProviders : [s.defaultSourceId]).map(nameOf)
  if (page === "access") {
    const granted = sources.filter(src => b.ok(src)).map(site)
    const summary = [
      granted.join("\n") || t("当前来源中暂无授权", "None of the current providers are authorized"),
      t("同站 9B 和 35B 共用文字授权。截图联动只发识别文字；直接翻译原图要逐张确认。", "9B and 35B share text permission. OCR sends only recognized text. Full images need individual confirmation."),
      t("撤回会结束连读、取消待补框和进行中的截图翻译。已经发出的内容无法撤回。", "Revoking ends reading and cancels pending references and screenshot translation. Sent content cannot be recalled.")
    ].join("\n\n")
    return [
      card(
        t("文字发送授权", "Text sharing"),
        t("回车撤回全部授权 · 已授权来源：", "Enter to revoke all · Authorized providers: ") + granted.length,
        summary,
        [
          ui.action(
            t("撤回全部文字授权", "Revoke text permissions"),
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
      card(
        t("恢复单一默认来源", "Reset provider filter"),
        nameOf(s.defaultSourceId),
        t("仅清空筛选，不改模型配置或授权。\n当前选择：\n", "Clears filters only. Models and permissions are unchanged.\nCurrent selection:\n") + targets.join("\n"),
        [
          ui.action(
            t("恢复默认", "Reset"),
            async ctx => {
              await catalog.useDefault(ctx)
              await ui.go(ctx, "")
            },
            true
          )
        ],
        200
      ),
      go(
        t("选择来源", "Select providers"),
        "",
        t("返回翻译后按 Ctrl+F", "Return to translation and press Ctrl+F"),
        t("多选会把文字交给所选的每一家，选择会保留。", "Selecting multiple providers sends the text to each. The selection is remembered."),
        t("返回翻译", "Back to translation")
      )
    ]
  }
  if (page === "read" || page === "stop" || page === "start") {
    const lane = b.reading
    if (!lane) {
      if (page === "stop") return [card(t("当前没有连读", "Reading is off")), home()]
      const begin = t("输入连读的第一句", "Enter the first sentence")
      const first = card(
        begin,
        trigger + " /read …",
        t(
          "回车输入原文，确认范围后开始。之后只向同一来源附上最近两条末尾的完整句，共至多 360 字符。",
          "Press Enter to type and review sharing before starting. Up to 360 characters of complete sentences from the previous two texts go to the same provider."
        ),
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
      return last ? [first, go(t("从上次结果开始", "Start from last translation"), "/last", t("打开译文，在操作菜单中开始连读", "Open the translation and start reading in Actions"))] : [first, home()]
    }
    const session = lane.session
    const changed = () => b.reading !== lane || lane.session !== session
    const end = ui.action(
      t("结束连读", "End reading"),
      async ctx => {
        if (changed()) return fresh(ctx)
        b.reading = undefined
        await ui.go(ctx, "")
      },
      true
    )
    const reset = ui.action(t("另起一段", "New passage"), async ctx => {
      if (changed()) return fresh(ctx)
      for (const line of lane.lines) line.removed = true
      lane.session = uid()
      lane.lines = []
      lane.at = Date.now()
      lane.pid = 0
      await fresh(ctx)
    })
    const info = [
      t("只附在第一组 · 最多 360 字符 · 最近原文条数上限：", "First group only · Up to 360 characters · Source limit: ") + lane.limit,
      t("结束会清除前文和临时词条；另起一段只清前文。", "Ending clears context and temporary terms. A new passage keeps the terms."),
      t("可用前文（与下次原文重合的开头可能省略）", "Available context (overlap with the next text may be omitted)"),
      contextWindow(lane.lines, "").references.join("\n\n") || t("暂无完整句", "No complete sentences")
    ].join("\n\n")
    return [
      card(t("连读中 · 回车结束", "Reading · Enter to end"), lane.label + " · " + lane.from + " → " + lane.to, info, [end, reset], 300),
      ...lane.lines.map((line, i) =>
        ui.card(
          "lux-" + uid(),
          row(
            line.text,
            t("移出前文，不删除译文", "Remove from context only"),
            line.text,
            [
              ui.action(
                t("移出前文", "Remove from context"),
                async ctx => {
                  if (changed() || !lane.lines.includes(line)) return fresh(ctx)
                  line.removed = true
                  lane.lines = lane.lines.filter(l => l.id !== line.id)
                  await fresh(ctx)
                },
                true
              ),
              ui.copy(line.text, t("复制原文", "Copy source"))
            ],
            200 + i
          ),
          { title: t("前文 ", "Context ") + (i + 1) }
        )
      ),
      go(t("仅翻正文 · 不用词表或前文", "Just this text · No glossary or context"), "/once "),
      go(t("仅沿用作品词表 · 不带前文", "Work glossary only · No reading context"), "/book "),
      go(t("管理词表", "Glossary"), "/terms", t("本段临时词条：", "Temporary terms: ") + lane.terms.length)
    ]
  }
  const rows: Result[] = []
  const shortcuts = t(
    "回车复制译文 · 点结果旁的预览开关展开\nCtrl+G 补说明 · Ctrl+J 精译 · Ctrl+Shift+G 带说明精译",
    "Enter to copy · Expand using Wox's preview toggle\nCtrl+G for context · Ctrl+J to refine · Ctrl+Shift+G for both"
  )
  const scope = t("只发文字。首次使用新来源时先确认。", "Text only. Review each new destination before sending.")
  const commands = t("更多功能与快捷键", "More features & shortcuts")
  if (page === "help") {
    const mode = [
      input.provider && nameOf(input.provider),
      input.target && (input.source || "auto") + " → " + input.target,
      input.mode === "single" && t("仅发正文", "Text only"),
      input.mode === "book" && t("只带作品词表", "Work glossary only"),
      input.mode === "write" && t("对外表达", "Writing"),
      input.display === "bar" && t("展开预览", "Expanded preview"),
      input.display === "panel" && t("自适应预览", "Adaptive preview"),
      input.display === "copy" && t("自动复制", "Automatic copy"),
      input.origin === "ocr" && t("识别文字", "OCR text")
    ].filter(Boolean)
    rows.push(
      card(mode.length ? t("继续输入原文", "Continue typing") : "LuxTranslate " + pluginVersion + " · " + commands, mode.join(" · ") || trigger + " /pro /ja:zh 手紙", shortcuts + "\n\n" + scope, [
        ui.link(t("返回翻译", "Back to translation"), "", true),
        ui.link(t("发送范围", "Sharing"), "/access")
      ]),
      go(
        t("选来源或语言", "Provider or language"),
        "/pro ",
        "/9 · /pro · /ja:zh",
        t("/9 用 9B，/pro 用 35B。/ja:zh 指定日译中。可以组合，不改变默认设置。", "/9 uses 9B, /pro uses 35B. /ja:zh translates Japanese to Chinese. Combine without changing defaults.") +
          "\n\n" +
          trigger +
          " /pro /ja:zh 手紙",
        t("用 35B 输入", "Type with 35B")
      ),
      go(
        t("连读与词表", "Reading & glossary"),
        "/read",
        "/read · /once · /book · /terms",
        t(
          "/read 管理前文，后接原文开始连读。/once 只发正文；/book 只带命中的作品词条。/terms 管理词表。",
          "/read manages context; add text to start reading. /once excludes context and terms. /book keeps only matching work terms. /terms manages glossaries."
        )
      ),
      go(
        t("表达与显示", "Writing & display"),
        "/write ",
        "/write · /panel · /bar · /copy",
        t(
          "/write 保留语气和承诺。/panel 自动适应内容，/bar 在 Wox 中展开，/copy 翻译后复制。",
          "/write preserves tone and commitments. /panel adapts to content, /bar expands in Wox, /copy copies after translation."
        ),
        t("开始表达", "Start writing")
      ),
      go(
        t("选词与截图", "Selection & screenshots"),
        "/access",
        "/text · /ocr",
        t("快捷查询示例", "Quick query example") +
          "\n" +
          trigger +
          " /bar /text {wox:selected_text}\n\n" +
          t("Screenshot OCR 交接前缀", "Screenshot OCR prefix") +
          "\n" +
          trigger +
          " /bar /ocr\n\n" +
          t("两个前缀之后都是原文，不解析为命令。直接选图片则需另行确认整张上传。", "Both prefixes take literal text. File selections require separate consent to send the full image."),
        t("发送范围", "Sharing")
      ),
      go(
        t("回看与取消", "Review & cancel"),
        "/recent",
        "/last · /recent · /history · /hide · /cancel",
        t(
          "/last 回看或跟进进度。/recent 看最近两次。/history 后可按原文、译文或来源筛选。Esc 或 /hide 收起窗口；/cancel 确认取消本次截图翻译。",
          "/last reopens a result or shows progress. /recent lists the last two. Filter /history by source text, translation or provider. Esc or /hide hides Wox. /cancel asks before stopping a screenshot translation."
        ),
        t("最近两次", "Recent translations")
      )
    )
    rows.push(
      go(t("展开译文", "Expanded translation"), "/bar ", t("在 Wox 内展开预览", "Expand the preview in Wox")),
      go(t("最近两次", "Recent translations"), "/recent", recentState),
      go(t("翻译历史", "Translation history"), "/history", historyState, t("在 /history 后输入原文、译文或来源名筛选。", "Filter after /history by source text, translation or provider.")),
      go(t("作品词表", "Glossaries"), "/terms", b.book || t("未启用", "Off")),
      go(t("来源与发送范围", "Providers & sharing"), "/access", scope)
    )
  } else {
    if (cancel) rows.push(go(t("查看正在翻译的截图", "View ongoing translation"), "/last"))
    // 首页只呈现当前任务和最近结果。无论预览是否展开，都让多源发送范围可见。
    const multi = targets.length > 1
    const prompt = b.reading
      ? t("连读中 · ", "Reading · ") + b.reading.label
      : multi
        ? t("原文将分别发送给 ", "Text goes to ") + targets.length + t(" 个来源 · Ctrl+F 调整", " providers · Ctrl+F to change")
        : targets[0]
    const tools = [
      ui.link(t("仅翻正文", "Text only"), "/once ", true),
      ...(multi ? [ui.link(t("单次 9B · 不带前文或词表", "9B once · no context or glossary"), "/9 /once /text ")] : []),
      ui.link(t("精译 · 哔哩哔哩 35B", "Refine · Bilibili 35B"), "/pro "),
      ui.link(t("开始连读", "Start reading"), "/read"),
      ui.link(t("对外表达", "Writing"), "/write "),
      ui.link(t("展开译文", "Expanded translation"), "/bar "),
      ui.link(t("发送范围", "Sharing"), "/access"),
      ui.link(commands, "/help")
    ]
    const description = [
      multi ? targets.join("\n") : "",
      b.reading && multi ? t("退出连读后，文字会分别发给以上来源。", "Outside reading, each provider above receives the text.") : "",
      scope,
      t("Ctrl+F 选择来源", "Ctrl+F to choose providers")
    ]
      .filter(Boolean)
      .join("\n\n")
    rows.push(ui.card("lux-" + uid(), row(t("输入文字，立即翻译", "Type to translate"), prompt, description, tools), { actions: [], compact: !multi && !b.reading }))
    if (b.attachment) rows.push(go(t("待补上下文 · 查看或取消", "Pending reference · Review or cancel"), "/attach"))
    if (!cancel && last) rows.push(go(t("上一次翻译", "Last translation"), "/last", brief(sourceOf(last.editions[last.active]))))
    if (cancel) rows.push(go(t("取消本次截图翻译", "Cancel screenshot translation"), "/cancel"))
    if (b.reading) rows.push(go(t("连读中 · 管理前文与结束", "Reading · Context & stop"), "/read", b.reading.label))
    if (b.book) rows.push(go(t("作品词表", "Glossary"), "/terms", b.book))
    rows.push(go(commands, "/help", trigger + " /help", shortcuts))
  }
  return rows.map((item, i) => ({ ...item, Score: 1000 - i }))
}
