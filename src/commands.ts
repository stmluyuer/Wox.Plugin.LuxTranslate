import type { Input, Display } from "./ui"
import type { LanguageCode } from "./translate"
import { parseLanguageSpec } from "./translate"

export type Page = "home" | "history" | "last" | "recent" | "terms" | "read" | "literal" | "access" | "sections" | "entry" | "start" | "stop" | "help" | "attach"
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
  attach: "attach"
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
  while (src.startsWith("/")) {
    const match = /^\/([^\s]+)(?:[ \t]|\r?\n|$)/.exec(src)
    if (!match) return { ...input, page: "literal", text: src }
    const command = match[1].toLowerCase()
    const spec = parseLanguageSpec(command)
    if (owns(commands, command) && external === undefined) {
      return { ...input, page: commands[command], text: src.slice(match[0].length).trim(), explicit: true }
    }
    if (command === "text" || command === "ocr") {
      input.explicit = true
      if (command === "ocr") input.origin = "ocr"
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
  input.text = external ?? src.replace(/^--[ \t]/, "")
  if (!input.text.trim()) input.page = input.mode === "read" ? "read" : input.explicit ? "help" : "home"
  return input
}
