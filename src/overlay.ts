import { spawn, type ChildProcess } from "node:child_process"
import { Socket } from "node:net"
import { join } from "node:path"

interface OverlayOptions {
  position: "cursor" | "top" | "bottom"
  durationMs: number
  caption: string
}

type WindowKind = "strip" | "reader"

export class TranslationOverlay {
  private strip?: ChildProcess
  private reader?: ChildProcess

  constructor(
    private readonly pluginDirectory: string,
    private readonly zh = true
  ) {}

  show(text: string, options: OverlayOptions): Promise<boolean> {
    const duration = Math.min(2147483647, Math.max(0, Math.round(options.durationMs)))
    return this.open("strip", options.position, duration, options.caption, text, "")
  }

  read(source: string, translation: string, caption: string): Promise<boolean> {
    return this.open("reader", "reader", 0, caption, translation, source)
  }

  hide(): void {
    this.stop("strip")
  }

  dispose(): void {
    this.hide()
    this.stop("reader")
  }

  private stop(kind: WindowKind): void {
    const child = this[kind]
    this[kind] = undefined
    child?.stdin?.destroy()
    child?.kill()
  }

  private open(kind: WindowKind, position: OverlayOptions["position"] | "reader", duration: number, caption: string, translation: string, source: string): Promise<boolean> {
    this.stop(kind)
    if (process.platform !== "win32") return Promise.resolve(false)

    // 正文只走匿名管道，按行编码避免换行、引号等内容被解释成控制数据。
    const header = [position, duration, this.zh ? "zh" : "en"].join(" ")
    const packet = [header, ...[caption, translation, source].map(value => Buffer.from(value).toString("base64"))].join("\n") + "\n"

    return new Promise<boolean>(resolve => {
      // 辅助程序本身是 WinExe，无控制台；不要用 SW_HIDE 干扰它首次显示窗口。
      const child = spawn(join(this.pluginDirectory, "TranslationOverlay.exe"), [], { stdio: ["pipe", "pipe", "ignore"] })
      this[kind] = child

      const failed = (): void => {
        clearTimeout(timeout)
        // 已被下一条替换或主动关闭，不触发宿主的旧译通知兜底。
        const superseded = this[kind] !== child
        resolve(superseded)
        if (!superseded) this.stop(kind)
      }
      const timeout = setTimeout(failed, 5000)

      child.on("error", failed)
      child.once("close", failed)
      child.stdin.on("error", failed)
      child.stdout.on("error", failed)
      child.stdout.once("data", (data: Buffer) => {
        if (data[0] !== 1) return failed()
        clearTimeout(timeout)
        // stdin 不写 EOF：父进程消失时，子窗口据此自动退出；反过来不让固定窗拖住宿主退出。
        child.unref()
        if (child.stdin instanceof Socket) child.stdin.unref()
        if (child.stdout instanceof Socket) child.stdout.unref()
        resolve(true)
      })
      child.stdin.write(packet)
    }).catch(() => false)
  }
}
