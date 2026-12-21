import type { Settings, TranslationSource } from "./catalog"
import advanced from "./advanced-settings.json"

export const SECTION = "lux3_settings_section"

const fields = new Map(Object.entries(advanced).flatMap(([section, definitions]) => definitions.map(field => [field.Value.Key, { section, field }] as const)))

// Wox 先读清单中的 dynamic 占位值（空串），而不是回调中给出的默认值。
// 未保存时让空串对应默认选项，不写回配置。默认开启的“临时回看”也用选择框，因为空串会被开关显示为关闭。
function optionsFor(options: Array<{ Label: string; Value: string }>, fallback: string, unset: boolean) {
  return unset ? options.map(option => (option.Value === fallback ? { ...option, Value: "" } : option)) : options
}

export class SettingsPage {
  private readonly section: string
  private readonly unset: Set<string>

  constructor(values: Record<string, string>, private readonly invalidLabels: Record<string, string | undefined> = {}) {
    // 不持有服务表、密钥或翻译内容，切换分组不改变实际请求配置。
    this.section = values[SECTION]
    this.unset = new Set(Object.keys(values).filter(key => !values[key]))
  }

  provider(key: string, multi: boolean, settings: Settings, sources: TranslationSource[]) {
    const ids = multi ? settings.visibleProviders : [settings.defaultSourceId]
    const options = sources.map(source => ({ Value: source.id, Label: source.name }))
    // 来源被删除时保留一个可取消的占位项，避免 Wox 回显列表首项，误以为已切回 9B。
    const missing = ids.filter(id => !sources.some(source => source.id === id))
    for (const id of missing) options.push({ Value: id, Label: "i18n:settings_source_missing" })

    let tooltip = ""
    if (multi) {
      tooltip = ids.length ? "i18n:settings_filter_active" : "i18n:settings_visible_providers_tip"
      if (ids.length > 1) {
        // Wox 的多选框会截断长名称；数量和发送范围始终放在框外，不拼入用户配置的名称。
        tooltip =
          settings.woxLanguage === "zh"
            ? `已选 ${ids.length} 个来源，原文会分别发送给每个来源。清空后恢复默认。`
            : `Each of the ${ids.length} selected providers receives the text. Clear to use the default.`
      }
      if (missing.length) tooltip = "i18n:settings_filter_missing"
    } else if (missing.length) {
      tooltip = "i18n:settings_provider_missing"
    }

    return {
      Type: "select",
      DisabledInPlatforms: [],
      IsPlatformSpecific: false,
      Value: {
        Key: key,
        Label: multi ? "i18n:settings_visible_providers" : "i18n:settings_provider",
        Tooltip: tooltip,
        DefaultValue: multi ? "" : "index9",
        IsMulti: multi,
        // 多选的空串表示没有筛选，不能替换为某个来源。
        Options: multi ? options : optionsFor(options, "index9", this.unset.has(key))
      }
    }
  }

  advanced(key: string) {
    const item = fields.get(key)
    // 与 OCR 相同：Wox 把空对象视为隐藏。返回 null 会被 Node 宿主拒绝，返回 dynamic 则会记录未替换错误。
    if (!item || item.section !== this.section) return {}
    const { Type, Value } = item.field
    // Wox 的 is_number 会拦截空串和整张表单的保存。只在非空值无效时提示，不改写输入。
    const label = this.invalidLabels[key]
    const value = "Options" in Value && Value.Options ? { ...Value, Options: optionsFor(Value.Options, Value.DefaultValue, this.unset.has(key)) } : Value
    return {
      Type,
      Value: label ? { ...value, Label: label } : value,
      DisabledInPlatforms: [],
      IsPlatformSpecific: false
    }
  }
}
