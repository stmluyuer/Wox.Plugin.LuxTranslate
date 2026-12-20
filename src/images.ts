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
import { uid } from "./notebook"
import { UI, choice, row } from "./ui"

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
    const id = "lux-" + uid()
    const name = basename(imagePath)
    const preview: WoxPreview = { PreviewType: "image", PreviewData: "absolute:" + imagePath, PreviewProperties: {} }
    // 未确认前保留宿主的本地图片预览，只有明确提交本张图片的表单才允许上传。
    const result = { ...row(name, "", "", [], 100 - index), Id: id, Preview: preview }
    if (!initial) {
      return { ...result, SubTitle: ui.say("未发送 · 请在设置中选择支持图片输入的模型", "Not sent · Select an image model in Settings") }
    }

    let version = 0
    let previous: { text: string; label: string } | undefined
    function form(sourceId: string, language: string, primary: boolean): ResultAction {
      const current = version
      const fields = [
        choice(
          "source",
          ui.say("仅本次 · 提交后发送整张图片给", "This request only · Submit the full image to"),
          options.map(item => [item.source.id, item.label]),
          sourceId
        ),
        choice("targetLanguage", ui.say("目标语言", "Translate into"), languages, language)
      ]
      return ui.form(
        ui.say("选择接收方并确认上传…", "Choose recipient and confirm upload…"),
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
          const request = ++version
          const currentRequest = () => !signal.aborted && version === request
          const { source, config, label } = selected
          const subtitle = [label, labelFor(language), name].join(" · ")
          const pending = ui.say("正在翻译图片…", "Translating image…")
          const progressCard = (value: string) => ui.card(id, row(pending, subtitle, value), { actions: [] })
          if (!(await ui.update(c, id, progressCard(""))) || !currentRequest()) return

          // 在原行切换本地原图和译文，重试仍须重新提交，切换本身不产生请求。
          function finish(title: string, body: string, actions: ResultAction[], caption: string) {
            const show = (ctx: Context, image: boolean): Promise<unknown> => {
              if (!currentRequest()) return Promise.resolve()
              const toggle = ui.action(image ? ui.say("查看译文", "View translation") : ui.say("查看原图", "View image"), next => show(next, !image))
              const item = row(title, subtitle, body, [...actions, toggle])
              return ui.update(ctx, id, image ? { ...item, Preview: preview } : ui.card(id, item, { title: caption }))
            }
            return show(c, false)
          }

          const direction = resolveLanguageDirection("", settings.defaultSourceLanguage, language, language)
          let partial = ""
          let lastUpdate = 0
          const progress = ui.progress(c, id, currentRequest)
          try {
            const response = await translateText(source.provider, { text: "", imagePath, direction, settings: config, options: { signal } }, async text => {
              if (!currentRequest()) throw new Error("Query no longer visible")
              partial = text
              if (Date.now() - lastUpdate < 100) return
              lastUpdate = Date.now()
              progress.publish(progressCard(text))
            })
            await progress.flush()
            if (!currentRequest()) return
            const text = response.translatedText
            if (!text.trim()) throw new Error("Empty image translation")
            previous = { text, label: subtitle }
            await finish(text, text, [ui.copy(text, ui.say("复制译文", "Copy translation"), true), form(source.id, language, false)], ui.say("图片译文", "Image translation"))
          } catch (error) {
            await progress.flush()
            if (!currentRequest()) return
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
            const title = partial ? ui.say("图片翻译中断", "Image translation interrupted") : ui.say("图片未译出", "No image translation")
            lines.unshift(ui.say("请检查图片（最大 5 MiB）和在线服务。回车重新确认上传。", "Check the image (up to 5 MiB) and service. Press Enter to review the upload again."))
            await finish(title, lines.join("\n\n"), actions, title)
          }
        },
        primary
      )
    }

    return {
      ...result,
      SubTitle: ui.say("未上传 · 回车确认整张图片的接收方 · ", "Not sent · Enter to review full image upload · ") + initial.label + " → " + labelFor(target),
      Actions: [form(initial.source.id, target, true)]
    }
  })
}
