import { spawn } from "node:child_process"
import { isAbsolute, join } from "node:path"
import { createInterface } from "node:readline"

type CopyResult = "copied" | "changed" | "unavailable"
type Copy = (text: string, signal: AbortSignal) => Promise<CopyResult>

// 取序号和提交各用一个短进程。翻译期间没有助手等待，也不用为中途失败的请求单独清理。
function request(directory: string, write?: { sequence: string; text: string; signal: AbortSignal }) {
  return new Promise<string>(resolve => {
    const deadline = Date.now() + 1500
    const child = spawn(join(directory, "TranslationOverlay.exe"), [], { stdio: ["pipe", "pipe", "ignore"], windowsHide: true })
    let committed = false
    let done = false
    const finish = (reply: string) => {
      if (done) return
      done = true
      clearTimeout(timer)
      write?.signal.removeEventListener("abort", failed)
      child.stdin.destroy()
      child.stdout.destroy()
      // 提交后不能在 EmptyClipboard 与 SetClipboardData 之间强杀助手。
      if (!reply && !committed) child.kill()
      child.unref()
      resolve(reply)
    }
    const failed = () => finish("")
    const timer = setTimeout(failed, 1500)
    child.on("error", failed)
    child.once("close", failed)
    child.stdin.on("error", failed)
    child.stdout.on("error", failed)
    const lines = createInterface({ input: child.stdout })
    lines.on("error", failed)
    lines.on("line", line => {
      if (done) return
      if (!write || committed) return finish(line)
      // 助手已准备好内存与隐藏句柄、尚未打开剪贴板，此时才确认任务仍有效。
      if (line !== "ready" || write.signal.aborted || Date.now() >= deadline) return failed()
      write.signal.removeEventListener("abort", failed)
      committed = true
      child.stdin.end("commit\n")
    })
    if (write) {
      write.signal.addEventListener("abort", failed, { once: true })
      const data = Buffer.from(write.text, "utf16le").toString("base64")
      child.stdin.write(["clipboard " + write.sequence + " " + deadline, data, ""].join("\n"))
    } else {
      child.stdin.end("clipboard\n")
    }
  }).catch(() => "")
}

export async function beginCopy(directory: string): Promise<Copy> {
  const sequence = process.platform === "win32" && isAbsolute(directory) ? await request(directory) : ""
  return async (text, signal) => {
    // CF_UNICODETEXT 以 NUL 结尾；不能把含 NUL 的译文静默截短。
    if (!/^[1-9]\d{0,9}$/.test(sequence) || Number(sequence) > 0xffffffff || signal.aborted || !text || text.includes("\0")) return "unavailable"
    const result = await request(directory, { sequence, text, signal })
    return result === "copied" || result === "changed" ? result : "unavailable"
  }
}
