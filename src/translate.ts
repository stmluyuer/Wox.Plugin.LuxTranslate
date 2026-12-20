import { createHash, createHmac, randomUUID } from "node:crypto"
import { cancelled, fetchWithTimeout, parseJsonResponse, requireString } from "./engine/http"
import { INDEX_MODELS, isIndexProvider, supportsAnalysis, translateModel, type TranslationProgress } from "./engine/model"

export { fetchWithTimeout } from "./engine/http"
export {
  INDEX_MODELS,
  IncompleteTranslationError,
  isIndexProvider,
  isSupportedImagePath,
  supportsAnalysis,
  translateWithClaude,
  translateWithClaudeStream,
  translateWithOpenAICompatible,
  translateWithOpenAICompatibleStream,
  type StreamCallbacks,
  type TranslationProgress
} from "./engine/model"

export type TranslationProvider = "index9" | "index35" | "microsoft" | "youdao" | "caiyun" | "openai" | "claude" | "deepseek" | "llm_custom" | "deepl" | "openai_compatible"

export type LanguageCode = "auto" | "zh" | "en" | "ja" | "ko" | "ru" | "ar" | "fr" | "de"

/** 语言显示名称（用于 LLM prompt 和 UI） */
export const LANGUAGE_LABEL: Record<string, string> = {
  zh: "Chinese",
  en: "English",
  ja: "Japanese",
  ko: "Korean",
  ru: "Russian",
  ar: "Arabic",
  fr: "French",
  de: "German"
}

/** Microsoft Translator API 语言代码 */
export const LANGUAGE_MICROSOFT: Record<string, string> = {
  zh: "zh-Hans",
  en: "en",
  ja: "ja",
  ko: "ko",
  ru: "ru",
  ar: "ar",
  fr: "fr",
  de: "de"
}

/** DeepL API 语言代码 */
export const LANGUAGE_DEEPL: Record<string, string> = {
  zh: "ZH",
  en: "EN-US",
  ja: "JA",
  ko: "KO",
  ru: "RU",
  ar: "AR",
  fr: "FR",
  de: "DE"
}

export interface PluginSettings {
  defaultProvider: TranslationProvider
  defaultSourceId: string
  visibleProviders: string[]
  providerRows: ProviderTableRow[]
  sourceId?: string
  defaultSourceLanguage: LanguageCode
  defaultTargetLanguage: LanguageCode
  /** 配对语言：当源语言等于 Wox 界面语言时翻译成此语言 */
  pairLanguage: LanguageCode
  /** Wox 界面语言（由插件 init 时通过 i18n 探针检测，不需要持久化） */
  woxLanguage?: LanguageCode
  deeplApiKey: string
  openaiBaseUrl: string
  openaiApiKey: string
  openaiModel: string
  supportsImage?: boolean
  temperature?: string
  reasoningEffort?: string
  requestTimeoutMs: number
  showPreviewDetails: boolean
  enableSpeechPlayback: boolean
  historyLimit: number
}

export interface ParsedQuery {
  provider: TranslationProvider
  text: string
  forcedProvider: boolean
  /** 用户通过 tr 指令指定的目标语言，覆盖设置中的目标语言 */
  targetLanguage?: LanguageCode
  /** 用户通过 tr 指令指定的源语言，覆盖设置中的源语言 */
  sourceLanguage?: LanguageCode
  forceRefresh?: boolean
  configurationId?: string
}

export interface LanguageDirection {
  sourceLanguage: LanguageCode
  targetLanguage: LanguageCode
  targetLabel: string
  microsoftTarget: string
  deeplTarget: string
}

export interface TranslationOptions {
  purpose?: "reading" | "context" | "word" | "continuation"
  wordOffset?: number
  references?: string[]
  terms?: Array<{ source: string; target: string; note?: string }>
  task?: "translate" | "review" | "explain" | "word" | "write"
  candidate?: string
  tone?: string
  signal?: AbortSignal
}

export interface TranslationRequest {
  options?: TranslationOptions
  text: string
  imagePath?: string
  direction: LanguageDirection
  settings: PluginSettings
}

export interface TranslationResponse {
  translatedText: string
  providerName: string
  detectedSourceLanguage?: string
}

export interface TranslationHistoryEntry {
  sourceText: string
  translatedText: string
  provider: TranslationProvider
  providerName: string
  sourceLanguage: LanguageCode
  targetLanguage: LanguageCode
  detectedSourceLanguage?: string
  timestamp: number
  configurationKey?: string
  configurationId?: string
}

export interface ProviderTableRow {
  id?: string
  provider?: string
  name?: string
  note?: string
  apiKey?: string
  baseUrl?: string
  model?: string
  supportsImage?: boolean
  temperature?: string
  reasoningEffort?: string
  requestTimeoutMs?: string
}

const PROVIDER_ALIASES: Record<string, TranslationProvider> = {
  index9: "index9",
  index35: "index35",
  ms: "microsoft",
  microsoft: "microsoft",
  youdao: "youdao",
  yd: "youdao",
  caiyun: "caiyun",
  cy: "caiyun",
  deepl: "deepl",
  openai: "openai",
  claude: "claude",
  anthropic: "claude",
  deepseek: "deepseek",
  custom: "llm_custom",
  llm: "llm_custom",
  llm_custom: "llm_custom",
  openai_compatible: "llm_custom"
}

const MICROSOFT_TRANSLATOR_PRIVATE_KEY = Buffer.from([
  0xa2, 0x29, 0x3a, 0x3d, 0xd0, 0xdd, 0x32, 0x73, 0x97, 0x7a, 0x64, 0xdb, 0xc2, 0xf3, 0x27, 0xf5, 0xd7, 0xbf, 0x87, 0xd9, 0x45, 0x9d, 0xf0, 0x5a, 0x09, 0x66, 0xc6, 0x30, 0xc6, 0x6a, 0xaa, 0x84, 0x9a,
  0x41, 0xaa, 0x94, 0x3a, 0xa8, 0xd5, 0x1a, 0x6e, 0x4d, 0xaa, 0xc9, 0xa3, 0x70, 0x12, 0x35, 0xc7, 0xeb, 0x12, 0xf6, 0xe8, 0x23, 0x07, 0x9e, 0x47, 0x10, 0x95, 0x91, 0x88, 0x55, 0xd8, 0x17
])
const CAIYUN_DEFAULT_TOKEN = "token:qgemv4jr1y38jyq6vhvi"
const CAIYUN_BROWSER_ID = "beba19f9d7f10c74c98334c9e8afcd34"

export const DEFAULT_SETTINGS: PluginSettings = {
  defaultProvider: "index9",
  defaultSourceId: "index9",
  visibleProviders: [],
  providerRows: [],
  defaultSourceLanguage: "auto",
  defaultTargetLanguage: "auto",
  pairLanguage: "auto",
  deeplApiKey: "",
  openaiBaseUrl: "https://api.openai.com/v1",
  openaiApiKey: "",
  openaiModel: "gpt-4o-mini",
  requestTimeoutMs: 10000,
  showPreviewDetails: true,
  enableSpeechPlayback: false,
  historyLimit: 10
}

export function normalizeProvider(value: string): TranslationProvider {
  if (value === "openai_compatible") {
    return "llm_custom"
  }
  if (isTranslationProvider(value)) {
    return value
  }
  return DEFAULT_SETTINGS.defaultProvider
}

function isTranslationProvider(value: string): value is TranslationProvider {
  return (
    value === "index9" ||
    value === "index35" ||
    value === "microsoft" ||
    value === "youdao" ||
    value === "caiyun" ||
    value === "openai" ||
    value === "claude" ||
    value === "deepseek" ||
    value === "llm_custom" ||
    value === "deepl" ||
    value === "openai_compatible"
  )
}

export const LANGUAGE_CODES: LanguageCode[] = ["auto", "zh", "en", "ja", "ko", "ru", "ar", "fr", "de"]

export function isValidLanguageCode(value: string): value is LanguageCode {
  return LANGUAGE_CODES.includes(value as LanguageCode)
}

export function parseProviderList(value: string): TranslationProvider[] {
  const providers: TranslationProvider[] = []

  let rawValues = value.split(",")
  try {
    const parsed = JSON.parse(value) as unknown
    if (Array.isArray(parsed)) {
      rawValues = parsed.filter(item => typeof item === "string")
    }
  } catch {
    // Wox commonly stores multi-select values as a comma separated string.
  }

  for (const rawValue of rawValues) {
    const trimmed = rawValue.trim()
    if (trimmed === "") {
      continue
    }
    if (!isTranslationProvider(trimmed)) {
      continue
    }
    const provider = normalizeProvider(trimmed)
    if (!providers.includes(provider)) {
      providers.push(provider)
    }
  }
  return providers
}

export function parseProviderTableRows(value: string): ProviderTableRow[] {
  if (value.trim() === "") {
    return []
  }

  try {
    const parsed = JSON.parse(value) as unknown
    if (!Array.isArray(parsed)) {
      return []
    }

    return (parsed as (Omit<ProviderTableRow, "supportsImage"> & { supportsImage?: unknown })[])
      .filter(row => typeof row === "object" && row !== null && typeof row.provider === "string" && isTranslationProvider(row.provider))
      .map(({ supportsImage, ...row }) => {
        const normalizedRow = { ...row, provider: normalizeProvider(row.provider!) }
        if (supportsImage === undefined) return normalizedRow
        return { ...normalizedRow, supportsImage: supportsImage === true || supportsImage === "true" }
      })
  } catch {
    return []
  }
}

export function parseHistoryEntries(value: string): TranslationHistoryEntry[] {
  if (value.trim() === "") {
    return []
  }

  try {
    const parsed = JSON.parse(value) as unknown
    if (!Array.isArray(parsed)) {
      return []
    }

    return parsed.filter((item): item is TranslationHistoryEntry => {
      if (typeof item !== "object" || item === null) {
        return false
      }
      const candidate = item as Partial<TranslationHistoryEntry>
      return (
        typeof candidate.sourceText === "string" &&
        typeof candidate.translatedText === "string" &&
        typeof candidate.provider === "string" &&
        typeof candidate.providerName === "string" &&
        typeof candidate.sourceLanguage === "string" &&
        typeof candidate.targetLanguage === "string" &&
        typeof candidate.timestamp === "number"
      )
    })
  } catch {
    return []
  }
}

export function historyKeyMatches(entry: TranslationHistoryEntry, provider: TranslationProvider, sourceText: string, direction: LanguageDirection, configurationKey?: string): boolean {
  return (
    entry.provider === provider &&
    entry.sourceText === sourceText &&
    entry.sourceLanguage === direction.sourceLanguage &&
    entry.targetLanguage === direction.targetLanguage &&
    entry.configurationKey === configurationKey
  )
}

function sameHistoryEntry(left: TranslationHistoryEntry, right: TranslationHistoryEntry): boolean {
  return (
    left.provider === right.provider &&
    left.sourceText === right.sourceText &&
    left.sourceLanguage === right.sourceLanguage &&
    left.targetLanguage === right.targetLanguage &&
    left.configurationKey === right.configurationKey
  )
}

export function isLanguageModelProvider(provider: TranslationProvider): boolean {
  return isIndexProvider(provider) || supportsAnalysis(provider)
}

export function supportsImageTranslation(provider: TranslationProvider, supportsImage?: boolean): boolean {
  return isLanguageModelProvider(provider) && (supportsImage ?? isIndexProvider(provider))
}

export function translationConfigurationKey(provider: TranslationProvider, settings: PluginSettings): string | undefined {
  if (isIndexProvider(provider)) return INDEX_MODELS[provider]
  if (!isLanguageModelProvider(provider)) return undefined
  // Model, endpoint, and account changes must not reuse another configuration's translation.
  // Hash the inputs so history never stores a second copy of the credential.
  return createHash("sha256")
    .update(
      JSON.stringify([
        provider,
        settings.openaiBaseUrl.replace(/\/+$/, ""),
        settings.openaiModel,
        settings.openaiApiKey,
        settings.sourceId,
        settings.temperature,
        settings.reasoningEffort,
        settings.requestTimeoutMs
      ])
    )
    .digest("hex")
}

export function trimHistoryEntries(entries: TranslationHistoryEntry[], historyLimit: number): TranslationHistoryEntry[] {
  return entries.slice(0, Math.max(0, historyLimit))
}

export function upsertHistoryEntry(entries: TranslationHistoryEntry[], entry: TranslationHistoryEntry, historyLimit: number): TranslationHistoryEntry[] {
  const withoutDuplicate = entries.filter(existing => !sameHistoryEntry(existing, entry))
  return trimHistoryEntries(
    [entry, ...withoutDuplicate].sort((left, right) => right.timestamp - left.timestamp),
    historyLimit
  )
}

function normalizeHistorySearchText(text: string): string {
  return text.trim().toLowerCase()
}

export function searchHistoryEntries(entries: TranslationHistoryEntry[], query: string): TranslationHistoryEntry[] {
  const normalizedQuery = normalizeHistorySearchText(query)
  if (normalizedQuery === "") {
    return entries
  }

  return entries.filter(entry => {
    const source = normalizeHistorySearchText(entry.sourceText)
    const translated = normalizeHistorySearchText(entry.translatedText)
    return source.includes(normalizedQuery) || translated.includes(normalizedQuery)
  })
}

export function parseTranslationQuery(search: string, defaultProvider: TranslationProvider): ParsedQuery {
  const trimmed = search.trim()
  if (trimmed === "") {
    return { provider: defaultProvider, text: "", forcedProvider: false }
  }

  const words = trimmed.split(/\s+/)
  let idx = 0
  let provider = defaultProvider
  let forcedProvider = false
  let targetLanguage: LanguageCode | undefined
  let sourceLanguage: LanguageCode | undefined
  let forceRefresh = false
  let configurationId: string | undefined

  // 1. 检查第一个单词是否是翻译源别名
  const first = words[0].toLowerCase()
  const providerAlias = PROVIDER_ALIASES[first]
  if (providerAlias) {
    provider = providerAlias
    forcedProvider = true
    idx++
  }

  if (forcedProvider && words[idx]?.startsWith("--config=")) {
    configurationId = words[idx].slice("--config=".length)
    idx++
  }

  if (words[idx] === "--refresh") {
    forceRefresh = true
    idx++
  }

  // 2. 检查下一个单词是否是语言规格（en:zh / :zh / zh）
  if (idx < words.length) {
    const spec = parseLanguageSpec(words[idx].toLowerCase())
    if (spec) {
      targetLanguage = spec.targetLanguage
      sourceLanguage = spec.sourceLanguage
      idx++
    }
  }

  // Only consume command tokens; splitting and joining the body destroys paragraphs and indentation.
  let textStart = 0
  for (let token = 0; token < idx; token++) {
    const match = /^[^\s]+\s*/.exec(trimmed.slice(textStart))
    textStart += match?.[0].length || 0
  }
  const text = trimmed.slice(textStart)

  return { provider, text, forcedProvider, targetLanguage, sourceLanguage, forceRefresh, configurationId }
}

/** 解析语言规格指令，支持格式：zh / :zh / en:zh / auto:zh */
export function parseLanguageSpec(word: string): { targetLanguage?: LanguageCode; sourceLanguage?: LanguageCode } | null {
  // ":zh" — 仅目标语言（冒号开头）
  if (word.startsWith(":") && word.length >= 3 && word.length <= 5) {
    const lang = word.slice(1)
    if (isValidLanguageCode(lang) && lang !== "auto") {
      return { targetLanguage: lang as LanguageCode }
    }
    return null
  }

  // "en:zh" 或 "auto:zh" — 显式 source:target
  const colonParts = word.split(":")
  if (colonParts.length === 2) {
    const left = colonParts[0]
    const right = colonParts[1]
    if (left === "auto" && isValidLanguageCode(right)) {
      return { sourceLanguage: "auto", targetLanguage: right as LanguageCode }
    }
    if (isValidLanguageCode(left) && isValidLanguageCode(right)) {
      return {
        sourceLanguage: left === "auto" ? undefined : (left as LanguageCode),
        targetLanguage: right === "auto" ? undefined : (right as LanguageCode)
      }
    }
    return null
  }

  // "zh" — 裸语言代码（仅 2 字母，排除 "auto"）
  if (/^[a-z]{2}$/.test(word) && isValidLanguageCode(word) && word !== "auto") {
    return { targetLanguage: word as LanguageCode }
  }

  return null
}

type ScriptFamily = "cjk" | "kana" | "hangul" | "cyrillic" | "arabic" | "latin" | null

/** 法语特征字符 */
const FRENCH_SPECIFIC = /[çèêëàâîïôùûœÇÈÊËÀÂÎÏÔÙÛŒ]/

/** 德语特征字符 */
const GERMAN_SPECIFIC = /[ßüöäÜÖÄ]/

function detectScriptFamily(text: string): ScriptFamily {
  let cjk = 0,
    latin = 0,
    cyrillic = 0,
    hangul = 0,
    kana = 0,
    arabic = 0,
    total = 0

  for (const char of text) {
    if (/\s/.test(char)) continue
    const code = char.codePointAt(0)!
    total++
    if ((code >= 0x4e00 && code <= 0x9fff) || (code >= 0x3400 && code <= 0x4dbf) || (code >= 0xf900 && code <= 0xfaff)) {
      cjk++
    } else if ((code >= 0x3040 && code <= 0x309f) || (code >= 0x30a0 && code <= 0x30ff)) {
      kana++
    } else if (code >= 0xac00 && code <= 0xd7af) {
      hangul++
    } else if (code >= 0x0400 && code <= 0x04ff) {
      cyrillic++
    } else if ((code >= 0x0600 && code <= 0x06ff) || (code >= 0x0750 && code <= 0x077f) || (code >= 0xfb50 && code <= 0xfdff) || (code >= 0xfe70 && code <= 0xfeff)) {
      arabic++
    } else if ((code >= 0x0041 && code <= 0x005a) || (code >= 0x0061 && code <= 0x007a) || (code >= 0x00c0 && code <= 0x024f)) {
      latin++
    }
  }

  if (total === 0) return null
  if (kana > 0 && (kana + cjk) / total > 0.3) return "kana"
  if (hangul / total > 0.3) return "hangul"
  if (cjk / total > 0.3) return "cjk"
  if (arabic / total > 0.3) return "arabic"
  if (cyrillic / total > 0.3) return "cyrillic"
  if (latin / total > 0.5) return "latin"
  return null
}

/** 检测文本的 8 大语言 */
export function detectLanguage(text: string): LanguageCode {
  const script = detectScriptFamily(text)

  if (script === "kana") return "ja"
  if (script === "hangul") return "ko"
  if (script === "cjk") return "zh"
  if (script === "arabic") return "ar"
  if (script === "cyrillic") return "ru"

  if (script === "latin") {
    if (GERMAN_SPECIFIC.test(text)) return "de"
    if (FRENCH_SPECIFIC.test(text)) return "fr"
    return "en"
  }

  return "en"
}

function resolvePairLanguage(woxLanguage: LanguageCode, pairLanguage: LanguageCode): LanguageCode {
  if (pairLanguage !== "auto") {
    return pairLanguage
  }
  return woxLanguage === "zh" ? "en" : "zh"
}

export function resolveLanguageDirection(text: string, sourceLanguage: LanguageCode = "auto", woxLanguage: LanguageCode = "en", pairLanguage: LanguageCode = "auto"): LanguageDirection {
  const detected = detectLanguage(text)
  const source = sourceLanguage === "auto" ? detected : sourceLanguage

  // 智能目标：源 != Wox 界面语言 -> Wox 界面语言；源 == Wox 界面语言 -> 配对语言。
  const target = source === woxLanguage ? resolvePairLanguage(woxLanguage, pairLanguage) : woxLanguage

  return {
    sourceLanguage: sourceLanguage === "auto" ? "auto" : source,
    targetLanguage: target,
    targetLabel: LANGUAGE_LABEL[target] || "English",
    microsoftTarget: LANGUAGE_MICROSOFT[target] || target,
    deeplTarget: LANGUAGE_DEEPL[target] || target.toUpperCase()
  }
}

export function getMissingConfiguration(provider: TranslationProvider, settings: PluginSettings): string | null {
  if (isIndexProvider(provider)) return null
  if (provider === "deepl" && settings.deeplApiKey.trim() === "") {
    return "DeepL API key is required for DeepL translation."
  }
  if (isLanguageModelProvider(provider) && settings.openaiBaseUrl.trim() === "") {
    return "Base URL is required for this model configuration."
  }
  if (supportsAnalysis(provider) && settings.openaiApiKey.trim() === "") {
    return "API key is required for this large language model provider."
  }
  if (supportsAnalysis(provider) && settings.openaiModel.trim() === "") {
    return "Model is required for this large language model provider."
  }
  if (isLanguageModelProvider(provider)) {
    if (!Number.isInteger(settings.requestTimeoutMs) || settings.requestTimeoutMs <= 0 || settings.requestTimeoutMs > 2147483647) {
      return "Request timeout must be an integer between 1 and 2147483647 milliseconds. / 请求超时须为 1 到 2147483647 毫秒的整数。"
    }
    const temperature = settings.temperature
    const effort = settings.reasoningEffort
    if (temperature !== undefined && (!Number.isFinite(Number(temperature)) || Number(temperature) < 0 || Number(temperature) > (provider === "claude" ? 1 : 2))) {
      return "Invalid temperature: use 0–1 for Claude or 0–2 for OpenAI-compatible models, or leave blank for the model default. / 温度范围：Claude 为 0–1，其余为 0–2；留空使用模型默认。"
    }
    if (effort !== undefined && !["none", "minimal", "low", "medium", "high", "xhigh", "max"].includes(effort)) {
      return "Invalid reasoning effort; select a supported value or Model default. / 推理强度无效，请选择支持的值或模型默认。"
    }
    if (effort !== undefined && !["openai", "llm_custom", "openai_compatible"].includes(provider)) {
      return "Reasoning effort is only supported here for OpenAI and explicitly configured compatible endpoints. Set Claude/DeepSeek to Model default. / 此推理强度选项仅用于 OpenAI 和兼容接口，Claude/DeepSeek 请选模型默认。"
    }
    // 只拦截官方明确的模型约束，未知模型由服务端判断，避免猜测能力。
    if (provider === "openai" && /^gpt-6(?:[.-]|$)/i.test(settings.openaiModel)) {
      if (effort === "none" && /^(gpt-6-astra|gpt-6\.1-sol)(?:-|$)/i.test(settings.openaiModel)) {
        return "This model does not support reasoning effort none; choose low or Model default. / 此模型不支持关闭推理，请选择 low 或模型默认。"
      }
      if (temperature !== undefined && effort !== "none") {
        return "Leave Temperature blank when reasoning is enabled or uses the model default. / 启用推理或使用默认推理强度时，请将温度留空。"
      }
    }
  }
  return null
}

function strictUriEncode(value: string): string {
  return encodeURIComponent(value).replace(/[!'()*]/g, char => `%${char.charCodeAt(0).toString(16).toUpperCase()}`)
}

function microsoftSignature(url: string): string {
  const guid = randomUUID().replace(/-/g, "")
  const escapedUrl = strictUriEncode(url)
  const dateTime = new Date().toUTCString()
  const bytes = `MSTranslatorAndroidApp${escapedUrl}${dateTime}${guid}`.toLowerCase()
  const signature = createHmac("sha256", MICROSOFT_TRANSLATOR_PRIVATE_KEY).update(bytes, "utf8").digest("base64")
  return `MSTranslatorAndroidApp::${signature}::${dateTime}::${guid}`
}

async function requestMicrosoftTranslation(request: TranslationRequest): Promise<Response> {
  let url = `api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=${encodeURIComponent(request.direction.microsoftTarget)}`
  if (request.direction.sourceLanguage !== "auto") {
    url += `&from=${encodeURIComponent(LANGUAGE_MICROSOFT[request.direction.sourceLanguage] || request.direction.sourceLanguage)}`
  }

  return fetchWithTimeout(
    `https://${url}`,
    {
      method: "POST",
      signal: request.options?.signal,
      headers: {
        "Content-Type": "application/json",
        "X-MT-Signature": microsoftSignature(url)
      },
      body: JSON.stringify([{ Text: request.text }])
    },
    request.settings.requestTimeoutMs
  )
}

export async function translateWithMicrosoft(request: TranslationRequest): Promise<TranslationResponse> {
  const response = await requestMicrosoftTranslation(request)
  const json = (await parseJsonResponse(response, "Microsoft")) as Array<{
    detectedLanguage?: { language?: string }
    translations?: Array<{ text?: string }>
  }>
  const translatedText = requireString(json[0]?.translations?.[0]?.text, "Microsoft returned an empty translation.")

  return {
    translatedText,
    providerName: "Microsoft",
    detectedSourceLanguage: json[0]?.detectedLanguage?.language
  }
}

export async function translateWithDeepL(request: TranslationRequest): Promise<TranslationResponse> {
  const endpoint = "https://api-free.deepl.com/v2/translate"
  const body: Record<string, unknown> = {
    text: [request.text],
    target_lang: request.direction.deeplTarget
  }
  if (request.direction.sourceLanguage !== "auto") {
    body.source_lang = request.direction.sourceLanguage.toUpperCase()
  }

  const response = await fetchWithTimeout(
    endpoint,
    {
      method: "POST",
      signal: request.options?.signal,
      headers: {
        Authorization: `DeepL-Auth-Key ${request.settings.deeplApiKey}`,
        "Content-Type": "application/json"
      },
      body: JSON.stringify(body)
    },
    request.settings.requestTimeoutMs
  )
  const json = (await parseJsonResponse(response, "DeepL")) as {
    translations?: Array<{ detected_source_language?: string; text?: string }>
  }
  const translatedText = requireString(json.translations?.[0]?.text, "DeepL returned an empty translation.")

  return {
    translatedText,
    providerName: "DeepL",
    detectedSourceLanguage: json.translations?.[0]?.detected_source_language
  }
}

export async function translateWithYoudao(request: TranslationRequest): Promise<TranslationResponse> {
  const mysticTime = String(Date.now())
  const client = "deskdict"
  const product = "deskdict"
  const sign = createHash("md5").update(`client=${client}&mysticTime=${mysticTime}&product=${product}&key=cybibtzhdwayqjmrncst`, "utf8").digest("hex")
  const from = request.direction.sourceLanguage === "auto" ? "auto" : request.direction.sourceLanguage === "zh" ? "zh-CHS" : request.direction.sourceLanguage
  const to = request.direction.targetLanguage === "zh" ? "zh-CHS" : request.direction.targetLanguage
  const body = new URLSearchParams({ i: request.text })
  const params = new URLSearchParams({
    keyfrom: "deskdict.main",
    client,
    from,
    to,
    keyid: "deskdict",
    mysticTime,
    pointParam: "client,product,mysticTime",
    sign,
    domain: "0",
    useTerm: "false",
    noCheckPrivate: "false",
    recTerms: "[]",
    id: "0a464aedddbc6e4b9",
    vendor: "fanyiweb_navigation",
    in: "YoudaoDict_fanyiweb_navigation",
    appVer: "11.2.0.0",
    appZengqiang: "0",
    abTest: "0",
    model: "LENOVO",
    screen: "1920*1080",
    OsVersion: "10.0.19045",
    network: "none",
    mid: "windows10.0.19045",
    appVersion: "11.2.0.0",
    product,
    source: "mine_transtab_realtime"
  })
  const response = await fetchWithTimeout(
    `https://dict.youdao.com/dicttranslate?${params.toString()}`,
    {
      method: "POST",
      signal: request.options?.signal,
      headers: {
        Accept: "*/*",
        "Content-Type": "application/x-www-form-urlencoded",
        "User-Agent": "Youdao Desktop Dict (Windows NT 10.0)",
        Cookie: "DESKDICT_VENDOR=unknown"
      },
      body: body.toString()
    },
    request.settings.requestTimeoutMs
  )
  const json = (await parseJsonResponse(response, "Youdao")) as {
    translateResult?: Array<Array<{ tgt?: string }>>
  }
  const translatedText = requireString(
    json.translateResult
      ?.map(row => row.map(item => item.tgt || "").join(""))
      .join("")
      .trim(),
    "Youdao returned an empty translation."
  )

  return {
    translatedText,
    providerName: "Youdao"
  }
}

function caiyunTranslationType(direction: LanguageDirection): string {
  // 彩云只支持中英双向
  if (direction.targetLanguage === "zh") return direction.sourceLanguage === "en" ? "en2zh" : "auto2zh"
  return direction.sourceLanguage === "zh" ? "zh2en" : "auto2en"
}

function caiyunCrypt(ifDecrypt = true): Record<string, string> {
  const normalKey = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789=.+-_/"
  const cipherKey = "NOPQRSTUVWXYZABCDEFGHIJKLMnopqrstuvwxyzabcdefghijklm0123456789=.+-_/"
  const source = ifDecrypt ? cipherKey : normalKey
  const target = ifDecrypt ? normalKey : cipherKey
  const map: Record<string, string> = {}
  for (let i = 0; i < source.length; i++) {
    map[source[i]] = target[i]
  }
  return map
}

function caiyunDecrypt(cipherText: string): string {
  const map = caiyunCrypt(true)
  const normalized = cipherText
    .split("")
    .map(char => map[char] ?? char)
    .join("")
  return Buffer.from(normalized, "base64").toString("utf8")
}

const CAIYUN_HEADERS: Record<string, string> = {
  Accept: "application/json, text/plain, */*",
  "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.8,en-GB;q=0.7,en-US;q=0.6",
  "App-Name": "xy",
  "Cache-Control": "no-cache",
  "Content-Type": "application/json",
  "Device-Id": "",
  Origin: "https://fanyi.caiyunapp.com",
  "Os-Type": "web",
  "Os-Version": "",
  Pragma: "no-cache",
  Referer: "https://fanyi.caiyunapp.com/",
  "X-Authorization": CAIYUN_DEFAULT_TOKEN
}

async function getCaiyunJwt(request: TranslationRequest): Promise<string> {
  const body = JSON.stringify({ browser_id: CAIYUN_BROWSER_ID })
  await fetchWithTimeout(
    "https://api.interpreter.caiyunai.com/v1/user/jwt/generate",
    {
      method: "OPTIONS",
      signal: request.options?.signal,
      headers: CAIYUN_HEADERS,
      body
    },
    request.settings.requestTimeoutMs
  )
  const response = await fetchWithTimeout(
    "https://api.interpreter.caiyunai.com/v1/user/jwt/generate",
    {
      method: "POST",
      signal: request.options?.signal,
      headers: CAIYUN_HEADERS,
      body
    },
    request.settings.requestTimeoutMs
  )
  const json = (await parseJsonResponse(response, "Caiyun JWT")) as { jwt?: string }
  return requireString(json.jwt, "Caiyun returned an empty JWT.")
}

export async function translateWithCaiyun(request: TranslationRequest): Promise<TranslationResponse> {
  if (!["zh", "en"].includes(request.direction.targetLanguage)) {
    throw new Error("Caiyun only supports Chinese and English target languages.")
  }

  const transType = caiyunTranslationType(request.direction)
  const jwt = await getCaiyunJwt(request)
  const headers = {
    ...CAIYUN_HEADERS,
    "T-Authorization": jwt
  }
  const body = JSON.stringify({
    source: request.text,
    trans_type: transType,
    request_id: "web_fanyi",
    media: "text",
    os_type: "web",
    dict: true,
    cached: true,
    replaced: true,
    detect: true,
    browser_id: CAIYUN_BROWSER_ID
  })
  await fetchWithTimeout(
    "https://api.interpreter.caiyunai.com/v1/translator",
    {
      method: "OPTIONS",
      signal: request.options?.signal,
      headers,
      body
    },
    request.settings.requestTimeoutMs
  )
  const response = await fetchWithTimeout(
    "https://api.interpreter.caiyunai.com/v1/translator",
    {
      method: "POST",
      signal: request.options?.signal,
      headers,
      body
    },
    request.settings.requestTimeoutMs
  )
  const json = (await parseJsonResponse(response, "Caiyun")) as {
    target?: string
    rc?: number
  }
  const translatedText = requireString(json.target ? caiyunDecrypt(json.target) : "", "Caiyun returned an empty translation.")

  return {
    translatedText,
    providerName: "Caiyun"
  }
}

export function collapseExtraBlankLines(text: string): string {
  return text.replace(/\n{3,}/g, "\n")
}

export async function translateText(provider: TranslationProvider, request: TranslationRequest, onProgress?: TranslationProgress): Promise<TranslationResponse> {
  if (request.options?.signal?.aborted) throw cancelled()
  if (request.imagePath !== undefined && !supportsImageTranslation(provider, request.settings.supportsImage)) {
    throw new Error("Enable image input for this model in LuxTranslate settings. / 请在 LuxTranslate 设置中为此模型启用图片输入。")
  }
  if (isLanguageModelProvider(provider)) return translateModel(provider, request, onProgress)
  const options = request.options
  if (options?.task && !["translate", "write"].includes(options.task)) {
    throw new Error("Choose a text analysis model. / 请选择支持文字解读的模型。")
  }
  switch (provider) {
    case "microsoft":
      return translateWithMicrosoft(request)
    case "youdao":
      return translateWithYoudao(request)
    case "caiyun":
      return translateWithCaiyun(request)
    case "deepl":
      return translateWithDeepL(request)
    default:
      throw new Error("Unknown translation provider. / 未知翻译来源。")
  }
}
