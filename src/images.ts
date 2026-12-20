import { Context, Result, ResultAction, WoxPreview } from "@wox-launcher/wox-plugin"
import { basename } from "node:path"
import { Settings, settingsForSource, translationSources, TranslationSource } from "./catalog"
import {
  getMissingConfiguration,
  IncompleteTranslationError,
  isIndexProvider,
  isSupportedImagePath,
  isValidLanguageCode,
  LANGUAGE_CODES,
  LANGUAGE_LABEL,
  resolveLanguageDirection,
  supportsImageTranslation,
  translateText
} from "./translate"
import { UI, choice, row, plain } from "./ui"

function destination(source: TranslationSource): string {
  if (isIndexProvider(source.provider)) return source.name
  // 自配接口不一定属于模型品牌，必须把实际接收方放在前面。地址里的身份、路径和查询参数不展示。
  try {
    const url = new URL(source.row?.baseUrl?.trim() || "")
    if (!["https:", "http:"].includes(url.protocol) || !url.host) return ""
    const key = source.row?.apiKey?.trim()
    if (/[:][/][/]|@/.test(source.name) || (key && source.name.includes(key))) return url.host
    return url.host + " · " + source.name
  } catch {
    return ""
  }
}

export async function imageResults(ctx: Context, ui: UI, settings: Settings, paths: string[], signal: AbortSignal): Promise<Result[]> {
  const images = Array.from(new Set(paths.filter(isSupportedImagePath)))
  if (!images.length || signal.aborted) return []

  // 只生成选择项。一次提交只会取回一个已展示的快照，既不并发给筛选中的其他来源，也不跨站重试。
  const options = translationSources(settings)
    .map(source => {
      const config = settingsForSource(settings, source)
      return { source, config, label: destination(source) }
    })
    .filter(({ source, config, label }) => label && supportsImageTranslation(source.provider, config.supportsImage) && !getMissingConfiguration(source.provider, config))
  const initial = options.find(item => settings.visibleProviders.includes(item.source.id)) || options.find(item => item.source.id === settings.defaultSourceId) || options[0]
  const languages: Array<[string, string]> = await Promise.all(
    LANGUAGE_CODES.filter(code => code !== "auto").map(async (code): Promise<[string, string]> => {
      const key = "lang_" + code
      const name = await ui.api.GetTranslation(ctx, key).catch(() => "")
      return [code, name && name !== key ? name : LANGUAGE_LABEL[code]]
    })
  )
  if (signal.aborted) return []
  const target = settings.defaultTargetLanguage === "auto" ? settings.woxLanguage || "en" : settings.defaultTargetLanguage
  const labelFor = (code: string) => languages.find(([value]) => value === code)?.[1] || code

  return images.map((imagePath, index) => {
    const name = basename(imagePath)
    const preview: WoxPreview = { PreviewType: "image", PreviewData: "absolute:" + imagePath, PreviewProperties: {} }
    const result = { ...row(name, "", "", [], 100 - index), Preview: preview }
    if (!initial) {
      return { ...result, SubTitle: ui.say("请先在设置中选择支持图片输入的模型", "Choose a model with image input in Settings") }
    }

    let version = 0
    let previous: { text: string; label: string } | undefined
    function form(sourceId: string, language: string, primary: boolean): ResultAction {
      const current = version
      const fields = [
        choice(
          "source",
          ui.say("提交后发送整张图片给", "Send the full image on submit to"),
          options.map(item => [item.source.id, item.label]),
          sourceId
        ),
        choice("targetLanguage", ui.say("目标语言", "Translate into"), languages, language)
      ]
      return ui.form(
        ui.say("发送本张图片并翻译", "Send this image for translation"),
        fields,
        async (c, id, values) => {
          if (signal.aborted || version !== current) return
          const selected = options.find(item => item.source.id === values.source)
          const language = values.targetLanguage
          if (!selected || !isValidLanguageCode(language) || language === "auto") {
            await ui.notice(c, ui.say("请重新选择图片接收方和目标语言", "Choose the recipient and target language again"))
            return
          }
          // 同一表单只能消费一次。重试创建新表单，保留刚才选择的接收方，不能悄悄换回默认来源。
          version++
          const { source, config, label } = selected
          const subtitle = [label, labelFor(language), name].join(" · ")
          const pending = ui.say("正在翻译图片…", "Translating image…")
          if (!(await ui.update(c, id, { Title: pending, SubTitle: subtitle, Preview: preview, Actions: [] })) || signal.aborted) return

          const direction = resolveLanguageDirection("", settings.defaultSourceLanguage, language, language)
          let partial = ""
          let lastUpdate = 0
          let visible = true
          try {
            const response = await translateText(source.provider, { text: "", imagePath, direction, settings: config, options: { signal } }, async text => {
              if (signal.aborted) throw new Error("Query no longer visible")
              partial = text
              if (Date.now() - lastUpdate < 100) return
              lastUpdate = Date.now()
              visible = await ui.update(c, id, { Preview: plain(text) })
              if (!visible) throw new Error("Query no longer visible")
            })
            if (signal.aborted || !visible) return
            const text = response.translatedText
            if (!text.trim()) throw new Error("Empty image translation")
            previous = { text, label: subtitle }
            await ui.update(c, id, {
              Title: text,
              SubTitle: subtitle,
              Preview: plain(text),
              Actions: [ui.copy(text, ui.say("复制译文", "Copy translation"), true), form(source.id, language, false)]
            })
          } catch (error) {
            if (signal.aborted || !visible) return
            if (error instanceof IncompleteTranslationError && error.partialText) partial = error.partialText
            const actions = [form(source.id, language, true)]
            const lines: string[] = []
            if (partial) {
              lines.push(ui.say("未完成", "Incomplete") + "\n" + partial)
              actions.push(ui.copy(partial, ui.say("复制已译部分", "Copy partial translation"), false))
            }
            if (previous) {
              lines.push(ui.say("上次译文 · ", "Previous translation · ") + previous.label + "\n" + previous.text)
              actions.push(ui.copy(previous.text, ui.say("复制上次译文", "Copy previous translation"), false))
            }
            await ui.update(c, id, {
              Title: partial
                ? ui.say("图片翻译中断，可重新提交", "Image translation interrupted. Submit again to retry.")
                : ui.say("图片未译出，请检查图片（最大 5 MiB）和在线服务", "No translation. Check the image (up to 5 MiB) and provider."),
              SubTitle: subtitle,
              Preview: lines.length ? plain(lines.join("\n\n")) : preview,
              Actions: actions
            })
          }
        },
        primary
      )
    }

    return {
      ...result,
      SubTitle: ui.say("提交后发送整张图片 · ", "Send full image on submit · ") + initial.label + " → " + labelFor(target),
      Actions: [form(initial.source.id, target, true)]
    }
  })
}
