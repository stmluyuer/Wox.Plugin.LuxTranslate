import type { Input, Display } from "./ui"
import type { LanguageCode } from "./translate"
import { parseLanguageSpec } from "./translate"

export type Page = "home" | "history" | "last" | "recent" | "terms" | "read" | "literal" | "access" | "sections" | "entry" | "start" | "stop" | "help" | "attach" | "hide" | "cancel" | "expired"
export interface RequestInput {
  text: string
  page?: Page
  provider?: string
  source?: LanguageCode
  target?: LanguageCode
  mode?: "read" | "single" | "book" | "write"
  display?: Display
  origin: "input" | "selection" | "ocr"
  explicit: boolean
  attachmentKey?: string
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
  hide: "hide",
  cancel: "cancel"
}
const providers: Record<string, string> = {
  "9": "index9",
  pro: "index35",
  "35": "index35",
  microsoft: "microsoft",
  youdao: "youdao",
  caiyun: "caiyun",
  deepl: "deepl"
}
const owns = (obj: object, key: string) => Object.prototype.hasOwnProperty.call(obj, key)

// 隐藏上下文只允许定位已有译本；不把宿主传来的任意字符串当成可执行指令或待发送原文。
export function documentRoute(route?: string) {
  return route && /^\/(?:entry|sections) [a-f0-9]{12}(?: \d+)?$/.test(route) ? route : ""
}

// 只在显式的指令区认操作；普通词 His、history、ms、en，包括多行中的空白，都属于原文。
export function inputOf(q: Input): RequestInput {
  const input: RequestInput = { text: "", origin: q.Type === "selection" ? "selection" : "input", explicit: false }
  if (q.Type === "selection") return { ...input, text: q.Selection.Text || "" }
  let src = q.Search || documentRoute(q.ContextData?.luxDocument)
  // 老版本的窗口名称可能出现在 Wox 查询历史里；仅回到首页，不重发。
  if (/^\/(?:截图|screen) \d+$/i.test(src)) return { ...input, page: "home" }
  // 保留显式字面量入口；失效的旧开关不允许隐式变成翻译请求。
  if (/^--(?:refresh|config)(?:=|\s|$)/i.test(src)) return { ...input, text: src, page: "literal" }
  // /ocr、/text 和 -- 将剩余文字整体视为字面输入。手动源或方向可放在它们前面。
  let literal = false
  while (src.startsWith("/")) {
    const match = /^\/([^\s]+)(?:[ \t]|\r?\n|$)/.exec(src)
    if (!match) return { ...input, page: "literal", text: src }
    const command = match[1].toLowerCase()
    const spec = parseLanguageSpec(command)
    if (owns(commands, command)) {
      return { ...input, page: commands[command], text: src.slice(match[0].length).trim(), explicit: true }
    }
    // 通知中的标识必须在字面原文之前；原文里的斜线、冒号、换行均不再解释。
    if (command.startsWith("ref:")) {
      const token = command.slice(4)
      return { ...input, explicit: true, origin: "ocr", page: /^[0-9a-f]{32}$/.test(token) ? "attach" : "expired", attachmentKey: token, text: src.slice(match[0].length) }
    }
    if (command === "text" || command === "ocr" || command.startsWith("ocr:")) {
      input.explicit = true
      literal = true
      if (command !== "text") {
        input.origin = "ocr"
        // 仍接受旧 OCR 的坐标前缀，但不保留位置；原生窗口由 Wox 自己布局。
      }
      src = src.slice(match[0].length)
      break
    }
    if (owns(providers, command)) input.provider = providers[command]
    else if (spec?.targetLanguage && spec.targetLanguage !== "auto") {
      input.source = spec.sourceLanguage
      input.target = spec.targetLanguage
    } else if (command === "read" || command === "write" || command === "book") {
      if (input.mode !== "single") input.mode = command
    } else if (command === "once") input.mode = "single"
    else if (command === "bar" || command === "panel" || command === "copy") input.display = command
    else if (command.startsWith("via:") && command.length > 4) input.provider = match[1].slice(4)
    else return { ...input, page: "literal", text: src }
    input.explicit = true
    src = src.slice(match[0].length).trimStart()
  }
  input.text = literal ? src : src.replace(/^--[ \t]/, "")
  if (!input.text.trim()) input.page = input.mode === "read" ? "read" : input.explicit ? "help" : "home"
  return input
}
