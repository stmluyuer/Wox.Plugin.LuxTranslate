import { settingsForSource, type Settings, type TranslationSource } from "./catalog"
import { type RequestInput } from "./commands"
import { originFor, sourceOf, type Edition, type Unit, type Reading, type Term } from "./notebook"
import { alignText, matchTerms, protectText, splitText, blockLimit } from "./text"
import { isLanguageModelProvider, type LanguageCode, getMissingConfiguration, detectLanguage, resolveLanguageDirection, translateText, IncompleteTranslationError } from "./translate"
import type { Labels } from "./ui"
import { itemParts, continuation, strictWeekday } from "./meaning"
import { isIndexProvider } from "./translate"
import { contextWindow } from "./continuity"
import { revision } from "./revisions"
import { qualifierEnd, waitingOnQualifier } from "./qualifiers"

export function fixedDirection(from: LanguageCode, to: LanguageCode) {
  return resolveLanguageDirection("", from, to, to)
}
export function plan(input: RequestInput, s: Settings, provider: TranslationSource, terms: Term[], reading?: Reading): Edition {
  const lang = s.woxLanguage || "en"
  let from = input.source ?? reading?.from ?? s.defaultSourceLanguage
  // 连读中的汉字短语不单独把日语语境翻成英文；没有假名证据时仍允许服务自行辨别。
  if (from === "auto" && reading && /^[\u3400-\u9fff\s！？。、…]+$/u.test(input.text) && reading.lines.some(l => detectLanguage(l.text) === "ja")) {
    from = "ja"
  }
  const normal = resolveLanguageDirection(input.text, from, lang, s.pairLanguage)
  const read = input.origin !== "input" || input.mode === "read" || !!reading
  const pair = s.pairLanguage === "auto" ? (lang === "zh" ? "en" : "zh") : s.pairLanguage
  const fallback = input.mode === "write" ? pair : read ? lang : normal.targetLanguage
  const to = input.target ?? reading?.to ?? (s.defaultTargetLanguage === "auto" ? fallback : s.defaultTargetLanguage)
  const allows = isLanguageModelProvider(provider.provider)
  const prior = allows && reading && input.mode !== "single" ? contextWindow(reading.lines, input.text) : undefined
  return {
    owner: provider.id,
    providerName: provider.name,
    origin: originFor(provider),
    fromOcr: input.origin === "ocr" ? true : undefined,
    from,
    to,
    units: prepare(input.text, prior?.at, isIndexProvider(provider.provider)),
    isolated: input.mode === "single",
    contextKind: reading ? "reading" : undefined,
    title: provider.name,
    continuous: !!reading || input.mode === "read",
    task: input.mode === "write" ? "write" : "translate",
    references: prior?.references ?? [],
    link: reading && prior?.used.length ? { session: reading.session, lines: prior.used } : undefined,
    terms: allows && input.mode !== "single" ? matchTerms(input.text, terms) : []
  }
}
export function prepare(text: string, at?: number, batch = false): Unit[] {
  const units: Unit[] = splitText(text).map(({ text: source, before, literal }) => (literal ? { before, source, text: source, fixed: true } : { before, source, text: "", pending: true }))
  if (!at) return units
  let offset = 0
  for (const u of units) {
    if (offset <= at && at <= offset + u.before.length && !u.fixed) {
      u.continues = true
      return units
    }
    offset += u.before.length + u.source.length
  }
  // 同段内的换屏只在能同批翻完时标记，不为了书签多发请求、打断代码块或改动占位符。
  if (batch && units.length === 1 && units[0].pending) {
    const left = text.slice(0, at).trimEnd()
    const head = prepare(left)
    const tail = prepare(text.slice(left.length))
    const split = [...head, ...tail]
    if (head.length && tail.length && split.every(u => u.pending) && passage(split, 0, true).length === split.length) {
      tail[0].continues = true
      return split
    }
  }
  return units
}

export function describeFailure(err: unknown, say: Labels) {
  if (err instanceof Error) {
    if (err.message === "Section alignment unavailable")
      return say("段落边界未对齐。选择继续可分开翻译余下段落。", "Paragraph boundaries changed. Resume to translate the remaining passages separately.")
    if (err.message.startsWith("Word ")) return say("未能在译句中定位这个词，可改选短语。", "Could not align this word. Try selecting a phrase.")
    if (err.message === "Unseparated readings") return say("两种读法未能分开。请单译本句或选中两句合译。", "Readings not separated. Translate alone or combine explicitly.")
    if (err.message.includes("protected markers")) return say("这段的格式或占位符有变化，已保留原文。", "Formatting or placeholders changed. Source kept.")
    if (err instanceof IncompleteTranslationError) return say("响应中断，保留已完成的部分。", "Response interrupted. Finished sections are safe.")
    if (/HTTP 429/.test(err.message)) return say("请求过于频繁，请稍后重试。", "Rate limited. Retry later.")
    const status = err.message.match(/HTTP \d{3}/)?.[0]
    if (status) return status + " · " + say("服务未能完成翻译", "Provider could not complete the request")
    if (/timeout|timed out|超时/i.test(err.message)) return say("请求超时，稍后可重试。", "Timed out. Retry later.")
  }
  return say("未收到完整译文，请检查网络或翻译源。", "No complete result. Check your connection or provider.")
}

export function partsText(e: Edition) {
  return e.units
    .filter(u => !u.pending)
    .map(u => u.before + u.text)
    .join("")
}

// 空行不等于另一次请求。短段落一起交给模型，但分隔、列表前缀和缩进仍由本机保管。
// 代码、表格与受保护的占位符不能跨段串换。遇到这些边界就停，重试也不再合并。
function passage(work: Unit[], index: number, enabled: boolean) {
  const first = work[index]
  const group = [first]
  let size = first.source.length
  const ordinary = (text: string) => !text.includes("[[LX") && !itemParts(text.split(/\r?\n/, 1)[0]) && protectText(text).text === text
  if (enabled && ordinary(first.source)) {
    for (let j = index + 1; j < work.length && group.length < 8; j++) {
      const next = work[j]
      size += next.source.length + 16
      if (!next.pending || size > blockLimit || !ordinary(next.source)) break
      group.push(next)
    }
  }
  return group
}

// 只有整组恢复完边界与占位符才能发布 checked。fragment 仅供当前查询的临时预览。
// 回调只入队，不在流读取或下一组请求之前等待宿主/窗口。
export type Progress = (text: string, state: "fragment" | "checked") => void
export type RequestEvent = (state: "request" | "response") => void

// 使用输入分块快照，单句只发一次；只重试未完成的块，绝不整篇补发。
export async function execute(e: Edition, s: Settings, p: TranslationSource, signal: AbortSignal, onProgress: Progress, say: Labels, event?: RequestEvent) {
  const settings = settingsForSource(s, p)
  const missing = getMissingConfiguration(p.provider, settings)
  e.error = undefined
  e.fragment = undefined
  if (missing) {
    e.error = missing
    return
  }
  if (e.origin !== originFor(p)) {
    e.error = say("服务地址或配置已变化，请重新选择。", "Provider changed. Choose it again.")
    return
  }
  if (!isLanguageModelProvider(p.provider) && (e.references.length || e.terms.length || e.tone)) {
    e.error = say("此来源不支持参考信息，请选择模型翻译。", "Choose a model to use references or terminology.")
    return
  }
  const work = e.units.slice()
  // 下标只针对本次分块，不能拿 alignText 拆句后的位置和它比较。限制没到齐时，
  // 连面板的未校验流片段都不可抢先展示操作本身。
  const through = qualifierEnd(work)
  const batch = isIndexProvider(p.provider) && !e.separate
  const built: Unit[] = []
  let omitReading = false
  function append(unit: Unit, translation: string) {
    const final = e.to === "en" && e.task === "write" ? strictWeekday(unit.source, translation) : translation
    alignText(unit.source, final).forEach((part, idx) => {
      built.push({ before: idx === 0 ? unit.before : "", source: part.source, text: part.translation, continues: (idx === 0 && unit.continues) || undefined, noContext: omitReading || undefined })
    })
  }
  let index = 0
  let protectedBody = false
  let last = 0
  try {
    for (; index < work.length; index++) {
      let unit = work[index]
      if (!unit.pending) {
        built.push(unit)
        continue
      }
      if (signal.aborted) return
      const indexService = isIndexProvider(p.provider)
      const firstLine = unit.source.split(/\r?\n/, 1)[0]
      const item = indexService && e.task === "translate" ? itemParts(firstLine) : undefined
      const next = work[index + 1]
      const separateTitle = !!(
        batch &&
        item &&
        unit.source === firstLine &&
        next?.pending &&
        /^\s+$/.test(next.before) &&
        !itemParts(next.source.split(/\r?\n/, 1)[0]) &&
        !/[|\t]/.test(next.source) &&
        next.source.length + unit.source.length <= blockLimit
      )
      if (separateTitle) unit = { ...unit, source: firstLine + next.before + next.source }
      const group = passage(work, index, batch && !item)
      const explanation = item ? unit.source.slice(firstLine.length).trim() : ""
      const packet = protectText(item?.name ?? unit.source)
      const description = explanation ? protectText(explanation) : undefined
      // 上屏只衔接开头这一组；用户手工指定的参考资料不受此限制。续译不得重发前文。
      omitReading = !!e.link && built.some(u => !u.fixed)
      const references = omitReading ? [] : e.references
      const lastRef = references[references.length - 1]
      const combined = indexService && work.length === 1 && lastRef && e.contextKind === "reading" && unit.source === packet.text ? continuation(lastRef, unit.source) : undefined
      protectedBody = !!combined || group.length > 1 || packet.text !== unit.source
      const originals = group.length > 1 ? group.map(part => part.source).join("\n") : unit.source
      const purpose = combined ? "continuation" : item ? "context" : references.length ? e.contextKind ?? "context" : undefined
      let received = false
      event?.("request")
      const output = await translateText(
        p.provider,
        {
          text:
            group.length > 1
              ? group.map((part, i) => (i ? "\n[[LXB" + i + "]]\n" : "") + part.source).join("")
              : combined
                ? unit.source + "\n[[LXPAIR]]\n" + combined
                : description
                  ? packet.text + "\n[[LXTITLE]]\n" + description.text
                  : packet.text,
          settings,
          direction: fixedDirection(e.from, e.to),
          options: { signal, purpose, references: combined ? [] : references, terms: matchTerms(originals, e.terms), task: e.task, tone: e.tone }
        },
        async partial => {
          if (signal.aborted) return
          if (!received && partial.trim()) {
            received = true
            event?.("response")
          }
          if (index <= through || protectedBody || Date.now() - last < 120) return
          last = Date.now()
          onProgress((built.map(u => u.before + u.text).join("") + unit.before + partial).trimStart(), "fragment")
        }
      )
      if (signal.aborted) return
      if (!received) event?.("response")
      let translated = output.translatedText.trim()
      if (group.length > 1) {
        const segments = translated.split(/\s*\[\[LXB(\d+)\]\]\s*/)
        if (segments.length !== group.length * 2 - 1 || group.some((_, i) => !segments[2 * i].trim() || segments[2 * i].includes("[[LX") || (i && segments[2 * i - 1] !== String(i)))) {
          e.separate = true
          throw new Error("Section alignment unavailable")
        }
        group.forEach((part, i) => append(part, segments[2 * i]))
        index += group.length - 1
      } else {
        if (combined) {
          // 两个解释分开展示；不把解释、分隔符或上句混入默认复制对象。
          const choices = translated.split(/\s*\[\[LXPAIR\]\]\s*/)
          if (choices.length !== 2 || choices.some(part => !part.trim())) throw new Error("Unseparated readings")
          e.ambiguous = true
          e.alternative = choices[1].trim()
          translated = choices[0].trim()
        }
        let detail = ""
        if (description) {
          const split = translated.split(/\s*\[\[LXTITLE\]\]\s*/)
          if (split.length !== 2 || split.some(line => !line.trim())) {
            if (separateTitle) {
              e.separate = true
              throw new Error("Section alignment unavailable")
            }
            throw new Error("Translation changed protected markers")
          }
          translated = split[0]
          detail = description.restore(split[1])
        }
        let final = packet.restore(translated)
        if (item && final) {
          final = final.replace(/\s*[×✕]\s*\d+\s*$/, "") + item.suffix
        }
        if (!final) throw new Error("Empty translation")
        // 即使原文没有占位符，也不能把模型凭空补出的控制标记当作已校验正文。
        if (!unit.source.includes("[[LX") && (final.includes("[[LX") || detail.includes("[[LX") || e.alternative?.includes("[[LX"))) {
          throw new Error("Translation changed protected markers")
        }
        if (detail) {
          // 相隔一行或一个自然段的物品说明使用同一组证据，不把说明并入名称的复制范围。
          const gap = unit.source.slice(firstLine.length).match(/^\s*/)?.[0] || "\n"
          append({ ...work[index], source: firstLine }, final)
          const title = built[built.length - 1]
          const begin = built.length
          append(separateTitle ? work[++index] : { source: explanation, before: gap, text: "" }, detail)
          if (!e.isolated) title.usage = { keys: built.slice(begin).map(revision), text: explanation }
        } else append(work[index], final)
      }
      if (index < work.length - 1) {
        // 切往下一次查询时，未完成的任务也能从上一个完整段落继续。
        e.units = [...built, ...work.slice(index + 1)]
        if (index >= through) onProgress(built.map(u => u.before + u.text).join(""), "checked")
      }
    }
  } catch (error) {
    if (signal.aborted) return
    e.error = describeFailure(error, say)
    if (error instanceof IncompleteTranslationError && !protectedBody && index > through) e.fragment = error.partialText
  }
  e.units = [...built, ...work.slice(index)]
  if (e.error && waitingOnQualifier(e.units)) e.error = say("限制条件未译完，先别操作。", "Wait for the remaining conditions. ") + e.error
  if (!sourceOf(e).trim()) e.error = say("没有可译文字", "No text")
}
