import type { Context, Result, ResultAction } from "@wox-launcher/wox-plugin"
import type { Notebook, Term } from "./notebook"
import { uid } from "./notebook"
import { matchTerms } from "./text"
import { choice, row, textField, type UI } from "./ui"

function works(b: Notebook): string[] {
  return Array.from(new Set([b.book, ...b.books.map(term => term.book)].filter(Boolean)))
}

function fields(ui: UI, term?: Partial<Term>) {
  const t = ui.say
  return [
    textField("source", t("原词、短语或称谓", "Word, phrase or form of address"), term?.source),
    textField("target", t("希望的译法", "Preferred translation"), term?.target),
    textField("note", t("适用条件（可选，如说话人、义项）", "When to use it (optional: speaker, sense…)"), term?.note, 2)
  ]
}

function termFrom(v: Record<string, string>, book: string): Term {
  return { book, source: v.source?.trim() || "", target: v.target?.trim() || "", note: v.note?.trim() || undefined }
}

function duplicate(items: Term[], term: Term, old?: Term) {
  return items.some(item => item !== old && item.book === term.book && item.source === term.source && item.target === term.target && (item.note || "") === (term.note || ""))
}

async function save(ui: UI, b: Notebook, c: Context, term: Term, active: string, old?: Term) {
  const t = ui.say
  if (!term.book || !term.source || !term.target) {
    await ui.notice(c, t("请填写作品、原词和译法。", "Enter the work, original and translation."))
    return false
  }
  if (old && !b.books.includes(old)) {
    await ui.notice(c, t("词条已变更，请重新打开。", "This entry changed. Open it again."))
    return false
  }
  if (duplicate(b.books, term, old)) {
    await ui.notice(c, t("该义项已保存。", "This entry is already saved."))
    return false
  }
  const items = old ? b.books.map(item => (item === old ? term : item)) : [...b.books, term]
  await b.glossary(c, active, items)
  await ui.notice(
    c,
    active === term.book
      ? t("已保存。后续命中的词条和条件会随原文发送。", "Saved. Future matches and their conditions will accompany the source.")
      : t("已保存，未切换作品。可在 /terms 启用。", "Saved without switching works. Enable it in /terms.")
  )
  return true
}

export function glossaryPage(ui: UI, b: Notebook, filter: string): Result[] {
  const t = ui.say
  const reading = b.reading
  const label = t("本段连读", "Current reading")
  const sharing = t("只向支持词表的模型发送命中的词条和条件，不发送整本。/once 可仅翻正文。", "Only matching terms and conditions go to supported models. Use /once for text alone.")
  const card = (...args: Parameters<typeof row>) => ui.card("lux-" + uid(), row(...args))
  const keywords = filter.toLowerCase().split(/\s+/).filter(Boolean)
  function matches(...parts: string[]) {
    const value = parts.join(" ").toLowerCase()
    return keywords.every(word => value.includes(word))
  }
  const refresh = (c: Context) => ui.api.RefreshQuery(c, { PreserveSelectedIndex: true })
  function enable(book: string, primary = false) {
    return ui.action(
      book ? t("启用此作品 · 命中词条随原文发送", "Enable · send matches with source") : t("停用作品词表", "Disable work glossary"),
      async c => {
        await b.glossary(c, book)
        await ui.notice(c, book ? sharing : t("已停用作品词表，连读临时词条不变。", "Work glossary off. Reading terms are unchanged."))
        await refresh(c)
      },
      primary
    )
  }
  function edit(book: string, old?: Term) {
    const form = fields(ui, old)
    if (!book) {
      // 作品由它的词条组成。以首条词创建，切换作品后也能再选回来。
      form.unshift(textField("book", t("作品名称", "Work name")))
      form.push(
        choice("activate", t("保存后", "After saving"), [
          ["keep", t("保留当前选择", "Keep current selection")],
          ["enable", t("启用该作品 · 命中词条随原文发送", "Enable this work · send matches with source")]
        ])
      )
    }
    const title = old ? t("编辑词条", "Edit term") : book ? t("添加词条", "Add term") : t("新建作品词表并添加首条", "Create glossary with its first term")
    return ui.form(
      title,
      form,
      async (c, _id, v) => {
        const term = termFrom(v, book || v.book?.trim() || "")
        if (await save(ui, b, c, term, !book && v.activate === "enable" ? term.book : b.book, old)) await refresh(c)
      },
      true
    )
  }

  const hint = t("在 /terms 后输入作品名、原词、译法或条件筛选。", "Filter after /terms by work, term, translation or condition.")
  const results = [
    card(
      b.book ? t("启用中 · ", "Active · ") + b.book : t("作品词表已停用", "Work glossary off"),
      b.book ? t("回车添加词条", "Enter to add a term") : t("回车新建作品词表", "Enter to create a work glossary"),
      [sharing, hint, reading?.terms.length ? t("连读时，同名的临时词条优先。", "Reading terms override work terms with the same name.") : ""].filter(Boolean).join("\n\n"),
      b.book ? [edit(b.book), enable("")] : [edit("")],
      1000
    )
  ]
  if (b.book) results.push(card(t("新建作品词表", "New work glossary"), t("回车填写作品和首条词", "Enter to name the work and add its first term"), sharing, [edit("")], 990))
  for (const book of works(b)) {
    if (book === b.book || !matches(book)) continue
    results.push(
      card(t("启用 · ", "Enable · ") + book, t("切换作品 · 下次命中时发送", "Switch work · Send matches next time"), sharing, [enable(book, true), { ...edit(book), IsDefault: false }], 950)
    )
  }

  let found = 0
  function addTerm(term: Term, temporary: boolean) {
    const owner = temporary ? label : term.book
    if (!matches(owner, term.source, term.target, term.note || "")) return
    const title = term.source + " → " + term.target
    const detail = [owner, term.note].filter(Boolean).join(" · ")
    const actions = temporary ? [ui.copy(term.target, t("复制译法", "Copy term"), true)] : [edit(owner, term)]
    if (temporary) {
      actions.push(
        ui.action(t("移除临时词条", "Remove reading term"), async c => {
          if (reading && reading === b.reading) reading.terms = reading.terms.filter(item => item !== term)
          await refresh(c)
        })
      )
    } else {
      actions.push(ui.copy(term.target, t("复制译法", "Copy translation")))
      if (owner !== b.book) actions.push(enable(owner))
      actions.push(
        ui.form(
          t("删除词条", "Delete term"),
          [
            choice("confirm", title, [
              ["keep", t("保留", "Keep")],
              ["delete", t("从此作品删除", "Delete from this work")]
            ])
          ],
          async (c, _id, v) => {
            if (v.confirm !== "delete") return
            await b.glossary(
              c,
              b.book,
              b.books.filter(item => item !== term)
            )
            await refresh(c)
          }
        )
      )
    }
    const status = temporary
      ? t("仅在本段连读中随命中发送，结束连读时清除。", "Sent on matches only in this reading. Cleared when reading ends.")
      : owner === b.book
        ? sharing
        : t("此作品未启用，词条不会随原文发送。", "This work is off. Its terms are not sent.")
    const body = [title, term.note, status].filter(Boolean).join("\n\n")
    results.push(
      ui.card("lux-" + uid(), row(title, detail, body, actions, temporary ? 910 : owner === b.book ? 900 : 800), {
        title: owner,
        subtitle: temporary ? t("临时词条", "Temporary term") : t("回车编辑 · 可在操作菜单中删除", "Enter to edit · Delete in Actions")
      })
    )
    found++
  }
  for (const term of reading?.terms || []) addTerm(term, true)
  for (const term of b.books) addTerm(term, false)
  if (filter)
    results.push(card(found ? t("清除筛选", "Clear filter") : t("没有匹配的词条", "No matching terms"), filter, hint, [ui.link(t("显示全部", "Show all"), "/terms", true)], found ? 700 : 1100))
  return results
}

export function termActions(ui: UI, b: Notebook, source: string, target: string, apply: (c: Context, id: string, term: Term) => Promise<unknown>): ResultAction[] {
  const t = ui.say
  const reading = b.reading
  const names = works(b)
  const scopes: Array<[string, string]> = [["once", t("只改本次 · 发送选段和词条重译", "Once · send selection and term to retranslate")]]
  if (reading) scopes.push(["reading", t("本段连读 · 下次命中时随原文发送", "Current reading · send on future matches")])
  names.forEach((name, i) => scopes.push([String(i), (name === b.book ? t("已启用 · ", "Active · ") : t("仅保存 · ", "Save only · ")) + name]))
  scopes.push(["new", t("存入新作品 · 不启用", "Save in a new work · leave off")])

  const short = source.length <= 32 && target.length <= 48 && !/[\r\n。！？!?]/.test(source)
  return [
    ui.form(
      t("指定译名或称谓", "Set a term or form of address"),
      [
        ...fields(ui, short ? { source: source.trim(), target: target.trim() } : undefined),
        choice("scope", t("保存不重译；启用时命中词条随原文发送", "Saving does not retranslate. Enabled matches accompany the source."), scopes),
        textField("book", t("作品名（仅新建时填）", "Work name (new only)"))
      ],
      async (c, id, v) => {
        if (!scopes.some(([key]) => key === v.scope)) return ui.notice(c, t("请选择作用范围。", "Choose a scope."))
        const term = termFrom(v, v.scope === "new" ? v.book?.trim() || "" : names[Number(v.scope)] || "")
        if (!term.source || !term.target) return ui.notice(c, t("请填写原词和译法。", "Enter the original and translation."))
        if (v.scope === "once") {
          if (!matchTerms(source, [term]).length) return ui.notice(c, t("所选原文中未找到此词。", "Term not found in this selection."))
          return apply(c, id, term)
        }
        if (v.scope === "reading") {
          if (!reading || reading !== b.reading) return ui.notice(c, t("连读已变更，未添加词条。", "Reading changed. No term added."))
          if (!duplicate(reading.terms, term)) reading.terms.push(term)
          return ui.notice(c, t("仅本段连读有效，后续命中时随原文发送。", "Saved for this reading only. Future matches accompany the source."))
        }
        if (v.scope === "new" && works(b).includes(term.book)) return ui.notice(c, t("作品已存在，请直接选择。", "This work already exists. Select it instead."))
        return save(ui, b, c, term, b.book)
      }
    )
  ]
}
