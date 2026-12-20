import { execFile } from "node:child_process"

export type SpeechPlayerKind = "windows" | "none"

export interface SpeechPlayer {
  kind: SpeechPlayerKind
  speak(text: string, language?: string): Promise<void>
}

class NoopSpeechPlayer implements SpeechPlayer {
  kind: SpeechPlayerKind = "none"

  async speak(): Promise<void> {
    return undefined
  }
}

class WindowsSpeechPlayer implements SpeechPlayer {
  kind: SpeechPlayerKind = "windows"

  async speak(text: string): Promise<void> {
    const trimmed = text.trim()
    if (trimmed === "") {
      return
    }

    await new Promise<void>((resolve, reject) => {
      const player = execFile(
        "powershell.exe",
        [
          "-NoProfile",
          "-NonInteractive",
          "-Command",
          "[Console]::InputEncoding = [Text.Encoding]::UTF8; $words = [Console]::In.ReadToEnd(); Add-Type -AssemblyName System.Speech; $speaker = New-Object System.Speech.Synthesis.SpeechSynthesizer; try { $speaker.Speak($words) } finally { $speaker.Dispose() }"
        ],
        { windowsHide: true },
        error => {
          if (error) {
            reject(error)
            return
          }
          resolve()
        }
      )
      // 只通过标准输入传递待朗读文字，避免正文进入 PowerShell 命令或进程参数。
      player?.stdin?.on("error", reject)
      player?.stdin?.end(trimmed, "utf8")
    })
  }
}

export function resolveDefaultSpeechPlayer(platform: NodeJS.Platform = process.platform): SpeechPlayerKind {
  return platform === "win32" ? "windows" : "none"
}

export function createSpeechPlayer(platform: NodeJS.Platform = process.platform): SpeechPlayer {
  return resolveDefaultSpeechPlayer(platform) === "windows" ? new WindowsSpeechPlayer() : new NoopSpeechPlayer()
}

export async function speakText(text: string, language?: string): Promise<void> {
  await createSpeechPlayer().speak(text, language)
}
