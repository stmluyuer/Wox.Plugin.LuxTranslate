/// <reference lib="es2022.intl" />

import { spawn, type ChildProcess } from "node:child_process"
import { Socket } from "node:net"
import { join } from "node:path"
import { createInterface } from "node:readline"
import { selectOccurrence } from "./text"

interface OverlayOptions {
  position: "cursor" | "top" | "bottom"
  durationMs: number
  caption: string
  avoid?: { x: number; y: number; width: number; height: number }
  recall?: boolean
}

interface ReaderOptions {
  segments: { source: string; translation: string; fixed?: boolean }[]
  provider?: string
  lookup?: (word: string, sentence: string, signal: AbortSignal, start: number, segmentIndex: number) => Promise<string>
}

type WindowKind = "strip" | "reader"
type WindowSession = { child: ChildProcess; cancel: () => void }
type Group = { source: string; offset: number; line: string; fixed: boolean }

const encode = (value: string) => Buffer.from(value).toString("base64")
// RichEdit 以单个换行符计数。Node 和读窗统一按这个正文的 UTF-16 偏移定位。
const normalize = (value: string) => value.replace(/\r\n?/g, "\n").replace(/\0/g, "\ufffd")

function matchGroups(source: string, translation: string, segments?: ReaderOptions["segments"]): Group[] {
  const whole = [{ source, offset: 0, line: [0, source.length, 0, translation.length].join(" "), fixed: true }]
  if (!segments?.length || segments.length > 20000) return whole
  const result: Group[] = []
  let a = 0
  let b = 0
  for (const part of segments) {
    const original = normalize(part.source)
    const target = normalize(part.translation)
    const offset = source.indexOf(original, a)
    const opposite = translation.indexOf(target, b)
    // 对应关系只来自调用方的真实分组；若正文和范围不一致，宁可整篇对照。
    if (offset < 0 || opposite < 0) return whole
    const line = [offset, original.length, opposite, target.length].join(" ")
    result.push({ source: original, offset, line, fixed: !!part.fixed })
    a = offset + original.length
    b = opposite + target.length
  }
  return result
}

function selection(group: Group, position: number, length: number) {
  const text = group.source
  if (group.fixed || position < 0 || position >= text.length || position + length > text.length || length > 128) return
  if (!length) {
    const token = new Intl.Segmenter("und", { granularity: "word" }).segment(text).containing(position)
    if (!token?.isWordLike) return
    position = token.index
    length = token.segment.length
  }
  const selected = text.slice(position, position + length)
  const word = selected.trim()
  if (!word || word.length > 128) return
  position += selected.indexOf(word)
  const hit = selectOccurrence(text, position, word)
  if (!hit || hit.sentence.length > 4096) return
  return { word, sentence: hit.sentence, start: hit.offset, offset: group.offset + position }
}

// 点击仅在本机解析位置并回显即将发送的词与原句。只有同一选择的显式查询才能调用服务。
function readerChannel(groups: Group[], lookup: ReaderOptions["lookup"], send: (line: string) => void) {
  let choice: { id: number; index: number; word: string; sentence: string; start: number } | undefined
  let active: AbortController | undefined
  function cancel() {
    choice = undefined
    active?.abort()
    active = undefined
  }
  async function receive(line: string) {
    if (line === "reset") return cancel()
    const [action, ...fields] = line.split(" ")
    const [id, index, offset, length] = fields.map(Number)
    if (action === "pick") {
      cancel()
      const group = groups[index]
      const item = group && selection(group, offset - group.offset, length)
      if (!item || !lookup) return send("skip " + id)
      choice = { id, index, ...item }
      return send(["pick", id, item.offset, item.word.length, item.start, encode(item.sentence)].join(" "))
    }
    if (action !== "query" || !choice || id !== choice.id || !lookup || active) return
    const controller = new AbortController()
    active = controller
    try {
      const value = await lookup(choice.word, choice.sentence, controller.signal, choice.start, choice.index)
      if (active === controller && !controller.signal.aborted) send("answer " + id + " " + encode(value.slice(0, 8192)))
    } catch {
      if (active === controller && !controller.signal.aborted) send("error " + id)
    } finally {
      if (active === controller) active = undefined
    }
  }
  return { receive, cancel }
}

export class TranslationOverlay {
  private strip?: WindowSession
  private reader?: WindowSession

  constructor(
    private readonly pluginDirectory: string,
    private readonly zh = true
  ) {}

  show(text: string, options: OverlayOptions): Promise<boolean> {
    const duration = Math.min(2147483647, Math.max(0, Math.round(options.durationMs)))
    const r = options.avoid
    const coords = r ? [r.x, r.y, r.width, r.height].map(Math.round) : []
    const valid = coords[2] > 0 && coords[3] > 0 && coords.every(n => Math.abs(n) < 1000000)
    const header = [options.position, duration, this.zh ? "zh" : "en", ...(valid ? coords : [0, 0, 0, 0]), options.recall === false ? 0 : 1]
    return this.open("strip", [header.join(" "), encode(options.caption), encode(text.slice(0, 2049))])
  }

  read(source: string, translation: string, caption: string, options?: ReaderOptions): Promise<boolean> {
    source = normalize(source)
    translation = normalize(translation)
    const groups = matchGroups(source, translation, options?.segments)
    const provider = options?.lookup && groups.some(group => !group.fixed) ? options.provider?.trim() || "" : ""
    const header = ["reader", 0, this.zh ? "zh" : "en", groups.length]
    const lines = [header.join(" "), encode(caption), encode(translation), encode(source), encode(provider), ...groups.map(group => group.line)]
    return this.open("reader", lines, groups, provider ? options?.lookup : undefined)
  }

  hide(): void {
    this.stop("strip")
  }

  dispose(): void {
    this.hide()
    this.stop("reader")
  }

  private stop(kind: WindowKind): void {
    const session = this[kind]
    this[kind] = undefined
    session?.cancel()
    session?.child.stdin?.destroy()
    session?.child.kill()
  }

  private open(kind: WindowKind, lines: string[], groups: Group[] = [], lookup?: ReaderOptions["lookup"]): Promise<boolean> {
    this.stop(kind)
    if (process.platform !== "win32") return Promise.resolve(false)

    return new Promise<boolean>(resolve => {
      // WinExe 本身无控制台。正文只经匿名管道，按行编码避免换行或引号被解释为控制数据。
      const child = spawn(join(this.pluginDirectory, "TranslationOverlay.exe"), [], { stdio: ["pipe", "pipe", "ignore"] })
      const channel = readerChannel(groups, lookup, line => {
        if (this[kind]?.child === child && child.stdin.writable) child.stdin.write(line + "\n")
      })
      this[kind] = { child, cancel: channel.cancel }

      const failed = (): void => {
        clearTimeout(timeout)
        // 已被下一条替换或主动关闭，不触发宿主的旧译通知兜底。
        const superseded = this[kind]?.child !== child
        resolve(superseded)
        if (!superseded) this.stop(kind)
      }
      const timeout = setTimeout(failed, 5000)
      child.on("error", failed)
      child.once("exit", channel.cancel)
      child.once("close", failed)
      child.stdin.on("error", failed)
      child.stdout.on("error", failed)
      const replies = createInterface({ input: child.stdout })
      replies.on("line", line => {
        if (this[kind]?.child !== child) return
        if (line !== "\x01") {
          void channel.receive(line).catch(failed)
          return
        }
        clearTimeout(timeout)
        // stdin 不写 EOF：父进程消失时，子窗口据此自动退出；反过来不让固定窗拖住宿主退出。
        child.unref()
        if (child.stdin instanceof Socket) child.stdin.unref()
        if (child.stdout instanceof Socket) child.stdout.unref()
        resolve(true)
      })
      child.stdin.write(lines.join("\n") + "\n")
    }).catch(() => false)
  }
}
