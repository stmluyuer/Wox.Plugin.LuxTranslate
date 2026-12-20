import { settingsForSource, type Settings, type TranslationSource } from "./catalog"
import { type RequestInput } from "./commands"
import { originFor, sourceOf, type Edition, type Unit, type Reading, type Term } from "./notebook"
import { alignText, matchTerms, protectText, splitText } from "./text"
import { isLanguageModelProvider, type LanguageCode, getMissingConfiguration, detectLanguage, resolveLanguageDirection, translateText, IncompleteTranslationError } from "./translate"
import type { Labels } from "./ui"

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
  return {
    owner: provider.id,
    providerName: provider.name,
    origin: originFor(provider),
    from,
    to,
    units: prepare(input.text),
    title: provider.name,
    continuous: !!reading || input.mode === "read",
    task: input.mode === "write" ? "write" : "translate",
    references: allows && reading ? reading.lines.map(l => l.text) : [],
    terms: allows ? matchTerms(input.text, terms) : []
  }
}
export function prepare(text: string): Unit[] {
  return splitText(text).map(({ text: source, before, literal }) => (literal ? { before, source, text: source, fixed: true } : { before, source, text: "", pending: true }))
}

export function describeFailure(err: unknown, say: Labels) {
  if (err instanceof Error) {
    if (err.message.includes("protected markers")) return say("格式标记缺失或错位，未采用这段译文。", "Protected formatting changed. This part was not applied.")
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

// 使用输入分块快照，单句只发一次；只重试未完成的块，绝不整篇补发。
export async function execute(e: Edition, s: Settings, p: TranslationSource, signal: AbortSignal, onProgress: (text: string) => Promise<void>, say: Labels) {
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
  const built: Unit[] = []
  let index = 0
  let protectedBody = false
  let last = 0
  try {
    for (; index < work.length; index++) {
      const unit = work[index]
      if (!unit.pending) {
        built.push(unit)
        continue
      }
      if (signal.aborted) return
      const packet = protectText(unit.source)
      protectedBody = packet.text !== unit.source
      const output = await translateText(
        p.provider,
        {
          text: packet.text,
          settings,
          direction: fixedDirection(e.from, e.to),
          options: { signal, references: e.references, terms: matchTerms(unit.source, e.terms), task: e.task, tone: e.tone }
        },
        async partial => {
          if (signal.aborted || protectedBody || Date.now() - last < 120) return
          last = Date.now()
          await onProgress((built.map(u => u.before + u.text).join("") + unit.before + partial).trimStart())
        }
      )
      if (signal.aborted) return
      const final = packet.restore(output.translatedText.trim())
      if (!final) throw new Error("Empty translation")
      alignText(unit.source, final).forEach((part, idx) => {
        built.push({ before: idx === 0 ? unit.before : "", source: part.source, text: part.translation })
      })
      if (index < work.length - 1) {
        // 切往下一次查询时，未完成的任务也能从上一个完整段落继续。
        e.units = [...built, ...work.slice(index + 1)]
        await onProgress(built.map(u => u.before + u.text).join(""))
      }
    }
  } catch (error) {
    if (signal.aborted) return
    e.error = describeFailure(error, say)
    if (error instanceof IncompleteTranslationError && !protectedBody) e.fragment = error.partialText
  }
  e.units = [...built, ...work.slice(index)]
  if (!sourceOf(e).trim()) e.error = say("没有可译文字", "No text")
}
