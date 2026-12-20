import { Context, PublicAPI } from "@wox-launcher/wox-plugin"
import { randomUUID } from "node:crypto"
import { DEFAULT_SETTINGS, isValidLanguageCode, LanguageCode, parseProviderTableRows, PluginSettings, ProviderTableRow, TranslationProvider } from "./translate"

export interface Settings extends PluginSettings {
  display: "panel" | "bar" | "copy"
  ocrDisplay: "auto" | "panel" | "bar" | "copy"
  position: "cursor" | "top" | "bottom"
  durationMs: number
  rememberRecent: boolean
}

export interface TranslationSource {
  id: string
  provider: TranslationProvider
  name: string
  row?: ProviderTableRow
}

export interface ProviderRefinement {
  Id: string
  Title: string
  Type: "multiSelect"
  Options: Array<{ Value: string; Title: string }>
  DefaultValue: string[]
  Hotkey: string
}

// Wox 按插件 ID 持久化设置。lux3_ 标记数据结构而非产品版本；2.2 不继承旧授权或转写旧服务表。
const DEFAULT_SOURCE = "lux3_default_provider"
const SELECTED = "lux3_visible_providers"
const MODELS = "lux3_llm_provider_table"
const KEYS = [
  DEFAULT_SOURCE,
  SELECTED,
  MODELS,
  "lux3_default_source_language",
  "lux3_default_target_language",
  "lux3_pair_language",
  "lux3_deepl_api_key",
  "lux3_request_timeout_ms",
  "lux3_history_limit",
  "lux3_show_preview_details",
  "lux3_enable_speech_playback",
  "lux3_quick_display",
  "lux3_ocr_display",
  "lux3_bar_position",
  "lux3_bar_duration_ms",
  "lux3_remember_recent"
]
const BUILTINS: TranslationProvider[] = ["index9", "index35", "microsoft", "youdao", "caiyun"]
const CONFIGURABLE = ["openai", "claude", "deepseek", "llm_custom"]
const NAMES: Record<TranslationProvider, string> = {
  index9: "Bilibili · Index-Translate-9B",
  index35: "Bilibili · Index-Translate-35B-A3B",
  microsoft: "Microsoft",
  youdao: "Youdao",
  caiyun: "Caiyun",
  deepl: "DeepL",
  openai: "OpenAI",
  claude: "Claude",
  deepseek: "DeepSeek",
  llm_custom: "Custom LLM"
}

export function translationSources(settings: PluginSettings): TranslationSource[] {
  const sources: TranslationSource[] = BUILTINS.map(provider => ({
    id: provider,
    provider,
    name: settings.woxLanguage === "zh" ? NAMES[provider].replace("Bilibili", "哔哩哔哩") : NAMES[provider]
  }))
  if (settings.deeplApiKey) sources.push({ id: "deepl", provider: "deepl", name: NAMES.deepl })
  for (const row of settings.providerRows) {
    if (!row.id || !row.provider || !CONFIGURABLE.includes(row.provider)) continue
    const provider = row.provider
    const name = [row.name?.trim() || NAMES[provider], row.model?.trim()].filter(Boolean).join(" · ")
    sources.push({ id: row.id, provider, name, row })
  }
  return sources
}

export function settingsForSource(settings: PluginSettings, source: TranslationSource): PluginSettings {
  // Index 也是语言模型，但绝不继承自配接口的地址、凭据、模型名或参数。其他配置行也不交给单个请求。
  const row = CONFIGURABLE.includes(source.provider) ? source.row : undefined
  return {
    ...settings,
    providerRows: [],
    deeplApiKey: source.provider === "deepl" ? settings.deeplApiKey : "",
    openaiBaseUrl: row?.baseUrl?.trim() || "",
    openaiApiKey: row?.apiKey?.trim() || "",
    openaiModel: row?.model?.trim() || "",
    temperature: row?.temperature?.trim() || undefined,
    reasoningEffort: row?.reasoningEffort?.trim() || undefined,
    requestTimeoutMs: row?.requestTimeoutMs?.trim() ? Number(row.requestTimeoutMs) : settings.requestTimeoutMs,
    supportsImage: source.provider === "index9" || source.provider === "index35" || row?.supportsImage === true
  }
}

function selectedIds(value: string): string[] {
  if (!value) return []
  let values: unknown = value.split(",")
  if (value.trim().startsWith("[")) {
    try {
      values = JSON.parse(value)
    } catch {
      return []
    }
  }
  if (!Array.isArray(values)) return []
  return Array.from(
    new Set(
      values
        .filter((id): id is string => typeof id === "string")
        .map(id => id.trim())
        .filter(Boolean)
    )
  )
}

function language(value: string): LanguageCode {
  return isValidLanguageCode(value) ? value : "auto"
}

function milliseconds(raw: string, fallback: number, minimum: number): number {
  const value = Number(raw)
  return raw && Number.isInteger(value) && value >= minimum && value <= 2147483647 ? value : fallback
}

export class Catalog {
  zh = false
  private ready?: Promise<void>
  private language: LanguageCode = "en"
  private queue: Promise<void> = Promise.resolve()
  private snapshot?: Settings
  private revision = 0
  private refinementId = ""
  private lastCatalog = ""
  private lastSelected = ""

  constructor(private readonly api: PublicAPI) {}

  init(ctx: Context): Promise<void> {
    if (!this.ready) this.ready = this.initialize(ctx)
    return this.ready
  }

  private async initialize(ctx: Context): Promise<void> {
    const probe = ((await this.api.GetTranslation(ctx, "language_probe").catch(() => "en")) || "en").trim().toLowerCase().split(/[-_]/)[0]
    this.language = isValidLanguageCode(probe) && probe !== "auto" ? probe : "en"
    this.zh = this.language === "zh"
    await this.api.OnSettingChanged(ctx, (_ctx, key) => {
      // 宿主异步通知，可能晚于后一次写入。仅使快照失效，不直接套用回调值。
      if (KEYS.includes(key)) {
        this.revision++
        this.snapshot = undefined
      }
    })
    // Wox 已支持异步动态设置，当前 SDK 的回调签名仍只声明同步结果。
    const dynamicApi = this.api as unknown as {
      OnGetDynamicSetting(ctx: Context, callback: (ctx: Context, key: string) => Promise<object>): Promise<void>
    }
    await dynamicApi.OnGetDynamicSetting(ctx, (ctx, key) => this.dynamicSetting(ctx, key))
  }

  private serialize<T>(work: () => Promise<T>): Promise<T> {
    const result = this.queue.then(work)
    this.queue = result.then(
      () => undefined,
      () => undefined
    )
    return result
  }

  private async dynamicSetting(ctx: Context, key: string) {
    const multi = key === SELECTED
    if (!multi && key !== DEFAULT_SOURCE) return {}
    const sources = translationSources(await this.load(ctx))
    return {
      Type: "select",
      DisabledInPlatforms: [],
      IsPlatformSpecific: false,
      Value: {
        Key: key,
        Label: multi ? "i18n:settings_visible_providers" : "i18n:settings_provider",
        Tooltip: multi ? "i18n:settings_visible_providers_tip" : "i18n:settings_provider_tip",
        DefaultValue: multi ? "" : "index9",
        IsMulti: multi,
        Options: sources.map(source => ({ Value: source.id, Label: source.name })),
        Style: { Width: 640 }
      }
    }
  }

  private async modelRows(ctx: Context, value: string): Promise<ProviderTableRow[]> {
    const rows = parseProviderTableRows(value)
    if (!rows.length) return []
    // 只为新建行和复制行分配标识，保留用户配置，避免因重排把筛选指向另一条配置。
    const raw: ProviderTableRow[] = JSON.parse(value)
    const ids = new Set<string>(Object.keys(NAMES))
    let changed = false
    for (const row of raw) {
      if (!row || !row.provider || !CONFIGURABLE.includes(row.provider)) continue
      if (typeof row.id !== "string" || !row.id.trim() || row.id.includes(",") || ids.has(row.id)) {
        row.id = "model_" + randomUUID()
        changed = true
      }
      ids.add(row.id)
    }
    if (!changed) return rows
    const updated = JSON.stringify(raw)
    await this.api.SaveSetting(ctx, MODELS, updated, false)
    return parseProviderTableRows(updated)
  }

  private async read(ctx: Context): Promise<Settings> {
    const values: Record<string, string> = {}
    await Promise.all(
      KEYS.map(async key => {
        values[key] = ((await this.api.GetSetting(ctx, key)) || "").trim()
      })
    )
    const historyLimit = Number(values.lux3_history_limit)
    const settings: Settings = {
      ...DEFAULT_SETTINGS,
      defaultSourceId: values[DEFAULT_SOURCE] || "index9",
      visibleProviders: selectedIds(values[SELECTED]),
      providerRows: await this.modelRows(ctx, values[MODELS]),
      defaultSourceLanguage: language(values.lux3_default_source_language),
      defaultTargetLanguage: language(values.lux3_default_target_language),
      pairLanguage: language(values.lux3_pair_language),
      woxLanguage: this.language,
      deeplApiKey: values.lux3_deepl_api_key,
      requestTimeoutMs: milliseconds(values.lux3_request_timeout_ms, DEFAULT_SETTINGS.requestTimeoutMs, 1),
      showPreviewDetails: values.lux3_show_preview_details !== "false",
      enableSpeechPlayback: values.lux3_enable_speech_playback === "true",
      historyLimit: Number.isSafeInteger(historyLimit) && historyLimit >= 0 ? historyLimit : 0,
      ocrDisplay: values.lux3_ocr_display === "panel" || values.lux3_ocr_display === "bar" || values.lux3_ocr_display === "copy" ? values.lux3_ocr_display : "auto",
      display: values.lux3_quick_display === "copy" || values.lux3_quick_display === "bar" ? values.lux3_quick_display : "panel",
      position: values.lux3_bar_position === "top" || values.lux3_bar_position === "bottom" ? values.lux3_bar_position : "cursor",
      durationMs: milliseconds(values.lux3_bar_duration_ms, 5000, 0),
      rememberRecent: values.lux3_remember_recent !== "false"
    }
    return settings
  }

  async load(ctx: Context): Promise<Settings> {
    await this.init(ctx)
    return this.serialize(async () => {
      const revision = this.revision
      const settings = this.snapshot || (await this.read(ctx))
      if (revision === this.revision) this.snapshot = settings
      return { ...settings, visibleProviders: [...settings.visibleProviders] }
    })
  }

  async useDefault(ctx: Context): Promise<void> {
    await this.init(ctx)
    await this.serialize(async () => {
      await this.api.SaveSetting(ctx, SELECTED, "", false)
      this.snapshot = undefined
      this.refinementId = ""
    })
  }

  async refinements(ctx: Context, settings: Settings, chosen?: Record<string, string>): Promise<ProviderRefinement[]> {
    await this.init(ctx)
    return this.serialize(async () => {
      const sources = translationSources(settings)
      const catalog = JSON.stringify(sources.map(item => [item.id, item.name]))
      // Wox 按 Id 保留上次筛选；设置页改选、删除模型或重置时，必须丢弃旧查询带来的值。
      const stored = (await this.api.GetSetting(ctx, SELECTED)) || ""
      if (!this.refinementId || stored !== this.lastSelected || catalog !== this.lastCatalog) {
        this.refinementId = "translation_providers_" + randomUUID()
        this.lastCatalog = catalog
      }
      const selected = chosen?.[this.refinementId]
      let ids = selectedIds(stored)
      if (typeof selected === "string") {
        const next = selectedIds(selected)
        if ((next.length || !selected.trim() || selected === "[]") && next.every(id => sources.some(item => item.id === id))) {
          ids = next
        }
      }
      const value = ids.join(",")
      if (value !== stored) await this.api.SaveSetting(ctx, SELECTED, value, false)
      this.lastSelected = value
      if (this.snapshot) this.snapshot.visibleProviders = [...ids]
      settings.visibleProviders = ids
      return [
        {
          Id: this.refinementId,
          Title: this.zh ? "翻译源" : "Translation providers",
          Type: "multiSelect",
          Options: sources.map(source => ({ Value: source.id, Title: source.name })),
          DefaultValue: ids,
          Hotkey: ""
        }
      ]
    })
  }
}
