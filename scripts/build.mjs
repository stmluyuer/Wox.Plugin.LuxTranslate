import { execFileSync } from "node:child_process"
import { resolve } from "node:path"
import { fileURLToPath } from "node:url"

// 仅保留 pnpm 的旧入口，正式构建不依赖 Node。
export function build(args = []) {
  const shell = process.platform === "win32" ? "powershell.exe" : "pwsh"
  const script = fileURLToPath(new URL("./build-wasm.ps1", import.meta.url))
  execFileSync(shell, ["-NoProfile", "-NonInteractive", "-File", script, ...args], {
    stdio: "inherit",
    windowsHide: true
  })
}

if (resolve(process.argv[1]) === fileURLToPath(import.meta.url)) build()
