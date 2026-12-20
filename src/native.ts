import type { Context, Result, ResultAction } from "@wox-launcher/wox-plugin"
import { UI, brief } from "./ui"
import { wordOccurrences } from "./text"
import { uid } from "./notebook"
import { accent, warning, soft, ink, h, node, literal, txt, label, row, btn, box, paper, tree, runAction, type ViewEvent, type Node, type Part } from "./view"

// 只有真正的单行短句才略微放大。终端、对白和表格不能仅凭字符少就当作标题。
function readingSize(value: string) {
  return value.length <= 32 && !/[\r\n]/.test(value) ? 17 : 16
}

export function loading(id: string, status: string, source: string, partial = "", hidden = false, actions: ResultAction[] = [], current: () => boolean = () => true) {
  return tree(
    "progress-" + id,
    paper("progress", [
      row("head", node("loading", "wait", { style: { width: 15, color: accent } }), label("status", status, accent)),
      partial && txt("draft", partial, readingSize(partial)),
      !partial && source && txt("source", brief(source, 140), 14, soft),
      actions.length > 1 && row("task", ...actions.slice(1).map((a, i) => btn("progress-" + (i + 1), a.Name, "text")))
    ]),
    hidden,
    actions.length
      ? async (c, e) => {
          if (e.Type || !current()) return
          await runAction(
            c,
            id,
            actions.find((_, i) => e.Handler === "progress-" + i)
          )
        }
      : undefined
  )
}
type Hit = ReturnType<typeof wordOccurrences>[number]
interface Panel {
  ui: UI
  id: string
  original: Result
  raw: string
  text: string
  detail: string
  old: string
  candidates: boolean
  refine?: ResultAction
  adopted?: ResultAction
  back?: ResultAction
  undo?: ResultAction
  retry?: ResultAction
  withoutContext?: ResultAction
  continued?: string
  doneText?: string
  revisedFrom?: string
  outline?: { items: { index: number; label: string }[]; select: (c: Context, index: number) => Promise<unknown> }
  position?: { offset: number }
  context: string
  notes: string[]
  extras: string
  showSource: boolean
  hidden: boolean
  section?: number
  reading?: { fresh: string; start: number; previous: string }
  interrupted?: string
  withheld?: boolean
  copyText: string
  editTarget: string
  live: () => boolean
  lookup?: (hit: Hit, signal: AbortSignal) => Promise<{ text: string; error?: string }>
  edit: (c: Context, input: string, correct: boolean) => Promise<unknown>
  referenceTarget: string
  onCapture?: (c: Context) => Promise<unknown>
  returnFull?: (c: Context) => Promise<unknown>
}
function chunks(text: string) {
  const out: string[] = []
  for (let i = 0; i < text.length; ) {
    let end = Math.min(text.length, i + 10000)
    if (end < text.length) {
      const line = text.lastIndexOf("\n", end - 1)
      if (line > i + 5600) end = line + 1
      if (/[\uD800-\uDBFF]/.test(text[end - 1])) end--
    }
    out.push(text.slice(i, end))
    i = end
  }
  return out.length ? out : [""]
}
export function nativeResult(model: Panel): Result {
  const m = model,
    { ui, id, original, raw, live } = m,
    t = ui.say
  const doc = "view-" + uid()
  const actions = new Map<string, ResultAction | undefined>([
    ["without", m.withoutContext],
    ["refine", m.refine],
    ["adopt", m.adopted],
    ["back", m.back],
    ["undo", m.undo],
    ["retry", m.retry]
  ])

  const pages = chunks(m.text)
  const sources = chunks(raw)
  const words =
    m.lookup && raw.length <= 3500
      ? wordOccurrences(raw)
          .filter(w => raw.slice(w.start, w.start + w.word.length) === w.word && w.sentence.length <= 4096)
          .slice(0, 280)
      : []
  const counts = new Map<string, number>()
  // 数量关系就地说明，不为核对 to/by 重发整句。只接受明确带变化动词的百分数。
  const measures = Array.from(raw.matchAll(/\b(?:reduc\w*|decreas\w*|increas\w*|lower\w*|rais\w*|drop\w*|fell|cut|rose)\b[^.,;!?\n]{0,36}?\b((by|to)\s+\d+(?:\.\d+)?\s*%)/gi), match => ({
    start: match.index! + match[0].length - match[1].length,
    word: match[1],
    by: match[2].toLowerCase() === "by"
  }))
  const lookups = new Map<number, string>()
  let selectedMeasure: (typeof measures)[number] | undefined
  for (const w of words) counts.set(w.word, (counts.get(w.word) || 0) + 1)
  const repeated = (word: string) => word.length >= 3 && (counts.get(word) ?? 0) > 1
  let sourceVisible = m.showSource,
    details = false,
    page = 0,
    sourcePage = 0,
    editing: "source" | "context" | undefined
  let showAll = false,
    active: Hit | undefined,
    lookupText = "",
    lookupError = "",
    lookupBusy = false,
    controller: AbortController | undefined
  let offset = m.position?.offset ?? 0,
    version = 0,
    draft = "",
    busy = false,
    rendering = false,
    queue = false
  const parts = m.outline?.items ?? []
  let navigator = false,
    outlinePage = 0
  const copy = (c: Context, text: string) => ui.api.Copy(c, { type: "text", text })
  function source() {
    if (!words.length && (!measures.length || sources.length > 1)) return txt("source", sources[sourcePage], 14, soft)
    const spans: Node[] = []
    let cursor = 0
    for (const w of [...measures, ...words].sort((a, b) => a.start - b.start)) {
      const pos = w.start
      if (pos < cursor) continue
      if (pos > cursor) spans.push(node("span", "gap-" + pos, { text: literal(raw.slice(cursor, pos)) }))
      if ("by" in w) {
        spans.push(
          node("span", "measure-" + pos, {
            text: literal(w.word),
            onPress: h("measure"),
            tooltip: t("查看变化量 · 本地说明", "Change in quantity · local note"),
            style: { color: accent, underline: true, fontWeight: selectedMeasure === w ? "semibold" : "regular" }
          })
        )
        cursor = pos + w.word.length
        continue
      }
      const marked = active?.start === pos,
        strong = repeated(w.word) || marked
      spans.push(
        node("span", "word-" + pos, {
          text: literal(w.word),
          onPress: h("word"),
          tooltip: t("查本句中的词义 · 哔哩哔哩 9B", "Meaning in context · Bilibili 9B"),
          style: { color: strong ? accent : soft, underline: strong, fontWeight: marked ? "semibold" : "regular" }
        })
      )
      cursor = pos + w.word.length
    }
    if (cursor < raw.length) spans.push(node("span", "tail", { text: literal(raw.slice(cursor)) }))
    return node("text", "source", { text: "", selectable: true, style: { fontSize: 14, color: soft } }, spans)
  }
  function translated() {
    const value = m.reading && !showAll ? m.reading.fresh : pages[page]
    const size = readingSize(value)
    // 查词是独立请求。只有该释义在现有译文中唯一出现时才标出，绝不改写正文。
    const at = active && lookupText ? value.indexOf(lookupText) : -1
    if (at < 0 || value.lastIndexOf(lookupText) !== at) return txt("target", value, size)
    const end = at + lookupText.length
    return node("text", "target", { text: "", selectable: true, style: { fontSize: size, color: ink } }, [
      at > 0 && node("span", "prefix", { text: literal(value.slice(0, at)) }),
      node("span", "match", { text: literal(lookupText), style: { color: accent, fontWeight: "semibold", underline: true } }),
      end < value.length && node("span", "suffix", { text: literal(value.slice(end)) })
    ])
  }
  function build() {
    const blocked = !!m.retry
    const changeSource = editing === "source"
    const notes = m.notes.filter(Boolean)
    // 预览里只常驻需要当场作出的选择；普通复制交给 Wox 默认动作。
    const decision: Part[] = blocked
      ? [btn("retry", m.doneText ? t("继续翻译", "Resume") : t("重试", "Retry"), "primary"), !!m.doneText && btn("completed", t("复制已译部分", "Copy finished text"))]
      : m.candidates
        ? [
            m.adopted && btn("adopt", m.section === undefined ? t("采用此版", "Use this version") : t("采用本段", "Use section"), "primary"),
            m.back && btn("back", t("保留原译", "Keep current"), "text")
          ]
        : [
            m.continued && btn("continued", t("复制接读译法", "Copy continuation")),
            m.reading && btn("expand", showAll ? t("只看新句", "Show new") : t("查看整屏", "Show full screen"), "text"),
            m.reading && btn("all", t("复制整屏", "Copy all"), "text"),
            m.undo && btn("undo", m.section === undefined ? t("撤回采用", "Undo adoption") : t("撤回本段", "Undo section"), "text")
          ]
    const editor = editing
      ? node("form", "edit-" + editing, { style: { gap: 9, alignItems: "stretch" }, onSubmit: h("submit") }, [
          label(
            "destination",
            (changeSource ? t("纠正原文 · ", "Edit source · ") : t("发送原文和本次参考 · ", "Send source and context · ")) + (changeSource ? m.editTarget : m.referenceTarget),
            accent
          ),
          node("text-field", "field", {
            name: "body",
            maxLines: 4,
            autofocus: true,
            value: draft,
            placeholder: changeSource ? t("更正后的原文", "Corrected source") : t("补充用途、说话人或上下文", "Usage, speaker or context"),
            onChange: h("draft"),
            style: { borderRadius: 6 }
          }),
          row(
            "confirm",
            node("submit", "send", { label: changeSource ? t("重译", "Revise") : t("带参考重译", "Use context"), variant: "primary", style: { height: 31, borderRadius: 7 } }),
            !changeSource && m.onCapture && btn("capture", t("另框参考", "Capture reference")),
            btn("cancel", t("取消", "Cancel"), "text")
          )
        ])
      : undefined
    const hit = active
    const scope = hit ? words.filter(w => w.word === hit.word) : []
    const wordCard = selectedMeasure
      ? box(
          "quantity",
          label("where", selectedMeasure.word + " · " + t("原文提示 · 本地", "Source hint · local"), accent),
          txt(
            "amount",
            selectedMeasure.by ? t("by 表示变化了多少，不是变化后的数值。", "by indicates the size of the change.") : t("to 表示变化后的数值，不是变化了多少。", "to indicates the resulting value.")
          ),
          btn("close", t("收起", "Close"), "text")
        )
      : hit
        ? box(
            "meaning",
            label("where", hit.word + (scope.length > 1 ? "   ·   " + (scope.indexOf(hit) + 1) + " / " + scope.length : "") + "   ·   " + t("句中义", "In context"), accent),
            txt("lookup", lookupBusy ? t("正在查词…", "Looking up…") : lookupError || lookupText, 16, lookupError ? warning : ink),
            row("wordops", !lookupBusy && !!lookupText && btn("copyWord", t("复制释义", "Copy meaning")), btn("close", t("收起", "Close"), "text"))
          )
        : undefined
    const pageItems = parts.slice(outlinePage * 8, outlinePage * 8 + 8)
    const jump =
      !editing &&
      navigator &&
      box(
        "navigator",
        ...pageItems.map(p => btn("goto" + p.index, "§" + (p.index + 1) + "    " + brief(p.label, 39), "text")),
        parts.length > 8 &&
          row(
            "range",
            outlinePage > 0 && btn("up", t("上一组", "Previous")),
            label("range-id", outlinePage + 1 + " / " + Math.ceil(parts.length / 8)),
            parts.length > (outlinePage + 1) * 8 && btn("down", t("下一组", "Next"))
          )
      )
    const hasDecision = !editing && decision.some(Boolean)
    const canReview = !editing && !blocked && !m.candidates
    const view = paper(
      "sheet-" + version,
      [
        label("meta", (m.candidates ? t("候选 · ", "Candidate · ") : "") + m.detail, blocked ? warning : soft),
        !editing &&
          (m.returnFull || parts.length > 0) &&
          row("nav", m.returnFull && btn("full", t("回到全文", "Whole text"), "text"), parts.length > 0 && btn("outline", navigator ? t("收起目录", "Hide contents") : t("目录", "Contents"), "text")),
        jump,
        editor,
        blocked && hasDecision && row("retry", ...decision),
        m.reading && !showAll && label("overlap", t("上屏已读：", "Seen: ") + brief(m.reading.previous, 70)),
        !m.withheld && !!m.text && translated(),
        m.withheld && label("wait", t("限制条件尚未译完，暂不显示片段。", "Waiting for complete conditions."), warning),
        pages.length > 1 &&
          (!m.reading || showAll) &&
          row("pager", page > 0 && btn("prev", t("上一页", "Previous")), label("number", page + 1 + " / " + pages.length), page + 1 < pages.length && btn("next", t("下一页", "Next"))),
        m.old && box("before", label("caption", t("当前采用", "Current version"), accent), txt("old", m.old, 15), m.revisedFrom && txt("before-source", m.revisedFrom, 14, soft)),
        notes.length > 0 && label("notes", notes.join(" · "), warning),
        !blocked && hasDecision && row("decision", ...decision),
        !editing &&
          row(
            "reading",
            btn("source", sourceVisible ? t("收起原文", "Hide source") : t("查看原文", "View source"), "text"),
            !!m.extras && btn("details", details ? t("收起依据", "Hide context") : t("翻译依据", "Context used"), "text")
          ),
        !editing && details && m.extras && box("basis", txt("context", m.extras, 14), m.withoutContext && btn("without", t("不带前文重译本屏", "Translate without prior context"), "outline")),
        !editing && sourceVisible && wordCard,
        !editing && sourceVisible && words.length > 0 && label("help", t("点原词查义 · 仅将该词和所在句交给哔哩哔哩 9B", "Click a word · sends word and sentence to Bilibili 9B")),
        !editing && sourceVisible && source(),
        !editing &&
          sourceVisible &&
          sources.length > 1 &&
          row(
            "rawpager",
            sourcePage > 0 && btn("prevRaw", t("上页原文", "Previous source")),
            label("num", sourcePage + 1 + " / " + sources.length),
            sourcePage + 1 < sources.length && btn("nextRaw", t("下页原文", "Next source"))
          ),
        m.interrupted && !m.withheld && box("interrupted", label("draft", t("中断片段 · 未采纳", "Incomplete · not adopted"), warning), txt("incomplete", m.interrupted, 14)),
        !editing &&
          sourceVisible &&
          row(
            "other",
            btn("raw", t("复制原文", "Copy source"), "text"),
            canReview && btn("correct", t("纠正原文", "Edit source"), "text"),
            canReview && btn("context", t("补充参考", "Context"), "text"),
            canReview && m.refine && btn("refine", m.section === undefined ? t("精译 · 35B", "Refine · 35B") : t("精译本段 · 35B", "Refine section · 35B"), "text")
          )
      ],
      offset
    )
    return tree(doc, view, m.hidden && !sourceVisible && !editing, event)
  }
  async function redraw(c: Context) {
    queue = true
    if (rendering) return
    rendering = true
    try {
      while (queue && live()) {
        queue = false
        if (!(await ui.update(c, id, { Preview: build() }))) break
      }
    } finally {
      rendering = false
    }
  }
  async function event(c: Context, ev: ViewEvent) {
    if (ev.Type || !live()) return
    const cmd = ev.Handler,
      value = ev.Args?.[0]
    if (cmd === "offset") {
      if (typeof value === "number" && value >= 0 && ev.Key === "sheet-" + version) {
        offset = value
        if (m.position && !editing && !navigator && !active) m.position.offset = value
      }
      return
    }
    if (cmd === "draft") {
      if (typeof value === "string") draft = value
      return
    }
    if (busy) return
    await ui.guard(c, async () => {
      if (cmd === "measure" && sourceVisible) {
        selectedMeasure = measures.find(n => ev.Key === "measure-" + n.start)
        controller?.abort()
        active = undefined
        lookupBusy = false
        return redraw(c)
      }
      if (cmd === "word" && m.lookup && !editing && sourceVisible) {
        const hit = words.find(w => ev.Key === "word-" + w.start)
        if (!hit || (active === hit && !lookupError)) return
        controller?.abort()
        const req = (controller = new AbortController())
        selectedMeasure = undefined
        active = hit
        lookupText = lookups.get(hit.start) ?? ""
        lookupError = ""
        lookupBusy = !lookupText
        if (!lookupBusy) return redraw(c)
        await redraw(c)
        if (!live() || req.signal.aborted) return
        // 不占着宿主的串行事件队列等待模型，换词、切换版本时丢弃迟到的结果。
        void m
          .lookup(hit, req.signal)
          .catch(() => ({ text: "", error: t("查询未完成", "Lookup unavailable") }))
          .then(async result => {
            if (req.signal.aborted || !live() || active !== hit) return
            lookupText = result.text
            lookupError = result.error || ""
            lookupBusy = false
            if (result.text && !result.error) lookups.set(hit.start, result.text)
            await redraw(c)
          })
          .catch(() => undefined)
        return
      }
      if (cmd === "close") {
        controller?.abort()
        selectedMeasure = undefined
        active = undefined
        lookupText = ""
        lookupError = ""
        lookupBusy = false
      } else if (cmd === "context" || cmd === "correct") {
        controller?.abort()
        selectedMeasure = undefined
        active = undefined
        navigator = false
        offset = 0
        version++
        editing = cmd === "context" ? "context" : "source"
        draft = editing === "source" ? raw : m.context
      } else if (cmd === "cancel") editing = undefined
      else if (cmd === "source") {
        sourceVisible = !sourceVisible
        if (!sourceVisible) {
          controller?.abort()
          active = undefined
          selectedMeasure = undefined
          lookupBusy = false
        }
      } else if (cmd === "outline") navigator = !navigator
      else if (cmd === "up" || cmd === "down") outlinePage = Math.max(0, Math.min(Math.ceil(parts.length / 8) - 1, outlinePage + (cmd === "up" ? -1 : 1)))
      else if (cmd === "details") details = !details
      else if (cmd === "expand") showAll = !showAll
      else if (cmd === "prev" || cmd === "next") {
        page = Math.min(pages.length - 1, Math.max(0, page + (cmd === "next" ? 1 : -1)))
        offset = 0
        version++
      } else if (cmd === "prevRaw" || cmd === "nextRaw") sourcePage = Math.min(sources.length - 1, Math.max(0, sourcePage + (cmd === "nextRaw" ? 1 : -1)))
      else if (cmd === "copy" || cmd === "all" || cmd === "raw" || cmd === "copyWord" || cmd === "completed" || cmd === "continued") {
        const value =
          cmd === "completed"
            ? m.doneText
            : cmd === "continued"
              ? m.continued
              : cmd === "copyWord"
                ? lookupText
                : cmd === "raw"
                  ? raw
                  : cmd === "copy" && m.reading
                    ? m.reading.fresh
                    : m.retry
                      ? ""
                      : m.copyText
        if (value) await copy(c, value)
        else return
        await ui.notice(c, t("已复制", "Copied"))
        return
      } else {
        busy = true
        controller?.abort()
        try {
          if (cmd === "submit" && editing) {
            const input = (value as { body?: string })?.body
            if (typeof input === "string") await m.edit(c, input, editing === "source")
          } else if (cmd === "capture") await m.onCapture?.(c)
          else if (cmd === "full") await m.returnFull?.(c)
          else if (cmd?.startsWith("goto") && navigator) {
            const target = parts.find(p => "goto" + p.index === cmd)
            if (target) await m.outline?.select(c, target.index)
          } else if (cmd) await runAction(c, id, actions.get(cmd))
        } finally {
          busy = false
        }
        return
      }
      await redraw(c)
    })
  }
  // 鼠标与操作菜单共用同一预览，不通过改写查询重复发送原文。
  const menu = [...(original.Actions || [])]
  if (!m.retry && !m.candidates) {
    const at = m.refine ? menu.indexOf(m.refine) + 1 : 1
    menu.splice(
      Math.max(1, at),
      0,
      ui.action(t("查看 / 收起原文", "Toggle source"), c => event(c, { Handler: "source" }))
    )
  }
  return { ...original, Actions: menu, Id: id, Preview: build() }
}
