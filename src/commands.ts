import type { Input, Display } from "./ui"
import type { LanguageCode } from "./translate"
import { parseLanguageSpec } from "./translate"

export type Page = "home" | "history" | "last" | "recent" | "terms" | "read" | "literal" | "access" | "sections" | "entry" | "start" | "stop" | "help" | "attach" | "hide" | "expired"
export interface RequestInput {
  text: string
  page?: Page
  provider?: string
  source?: LanguageCode
  target?: LanguageCode
  mode?: "read" | "single" | "write"
  display?: Display
  origin: "input" | "selection" | "ocr"
  explicit: boolean
  attachmentKey?: string
  avoid?: { x: number; y: number; width: number; height: number }
}
const commands: Record<string, Page> = {
  help: "help",
  last: "last",
  history: "history",
  recent: "recent",
  terms: "terms",
  access: "access",
  sections: "sections",
  entry: "entry",
  start: "start",
  stop: "stop",
  attach: "attach",
  hide: "hide"
}
const providers: Record<string, string> = {
  quick: "index9",
  "9": "index9",
  pro: "index35",
  "35": "index35",
  ms: "microsoft",
  microsoft: "microsoft",
  youdao: "youdao",
  caiyun: "caiyun",
  deepl: "deepl",
  openai: "openai",
  claude: "claude",
  custom: "llm_custom",
  deepseek: "deepseek"
}
const owns = (obj: object, key: string) => Object.prototype.hasOwnProperty.call(obj, key)

// 只在显式的指令区认操作；普通词 His、history、ms、en，包括多行中的空白，都属于原文。
export function inputOf(q: Input): RequestInput {
  const data = q.ContextData
  const isSelection = q.Type === "selection"
  const external = !isSelection && data?.["luxtranslate.ocrQuery"]?.replace(/\r\n/g, "\n") === q.RawQuery?.replace(/\r\n/g, "\n") ? data?.["luxtranslate.ocrText"] : undefined
  const input: RequestInput = { text: "", origin: isSelection ? "selection" : external !== undefined ? "ocr" : "input", explicit: false }
  if (isSelection) return { ...input, text: q.Selection.Text || "" }
  let src = external === undefined ? q.Search || "" : data?.["luxtranslate.ocrOptions"] || ""
  if (external !== undefined && src && !src.startsWith("/")) src = "/" + src
  // /ocr、/text 和 -- 将剩余文字整体视为字面输入。手动源或方向可放在它们前面。
  let literal = external !== undefined
  while (src.startsWith("/")) {
    const match = /^\/([^\s]+)(?:[ \t]|\r?\n|$)/.exec(src)
    if (!match) return { ...input, page: "literal", text: src }
    const command = match[1].toLowerCase()
    const spec = parseLanguageSpec(command)
    if (owns(commands, command) && external === undefined) {
      return { ...input, page: commands[command], text: src.slice(match[0].length).trim(), explicit: true }
    }
    // 通知中的标识必须在字面原文之前；原文里的斜线、冒号、换行均不再解释。
    if (command.startsWith("ref:") && external === undefined) {
      const token = command.slice(4)
      return { ...input, explicit: true, origin: "ocr", page: /^[0-9a-f]{32}$/.test(token) ? "attach" : "expired", attachmentKey: token, text: src.slice(match[0].length) }
    }
    if (command === "text" || command === "ocr" || command.startsWith("ocr:")) {
      input.explicit = true
      literal = true
      if (command !== "text") {
        input.origin = "ocr"
        const rect = /^ocr:(-?\d{1,7}),(-?\d{1,7}),(\d{1,6}),(\d{1,6})$/.exec(command)
        if (rect && +rect[3] > 0 && +rect[4] > 0) input.avoid = { x: +rect[1], y: +rect[2], width: +rect[3], height: +rect[4] }
      }
      src = src.slice(match[0].length)
      break
    }
    if (owns(providers, command)) input.provider = providers[command]
    else if (spec?.targetLanguage && spec.targetLanguage !== "auto") {
      input.source = spec.sourceLanguage
      input.target = spec.targetLanguage
    } else if (command === "read" || command === "write") input.mode = command
    else if (command === "once") input.mode = "single"
    else if (command === "bar" || command === "panel" || command === "copy") input.display = command
    else if (command.startsWith("via:") && command.length > 4) input.provider = match[1].slice(4)
    else return { ...input, page: "literal", text: src }
    input.explicit = true
    src = src.slice(match[0].length).trimStart()
  }
  input.text = external ?? (literal ? src : src.replace(/^--[ \t]/, ""))
  if (!input.text.trim()) input.page = input.mode === "read" ? "read" : input.explicit ? "help" : "home"
  return input
}
