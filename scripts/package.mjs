import { execFileSync } from "node:child_process"
import { randomUUID } from "node:crypto"
import { existsSync, renameSync, statSync, unlinkSync } from "node:fs"
import { join } from "node:path"
// 与 pnpm run build 走同一条构建路径；只有 Windows 包含新编译的 WinForms 辅助程序。
import { dist, files, root } from "./build.mjs"

const windows = process.platform === "win32"
const output = join(root, windows ? "wox.plugin.luxtranslate.wox" : "wox.plugin.luxtranslate-portable.wox")
const archive = join(root, ".lux-package-" + randomUUID() + ".zip")
const options = { cwd: dist, stdio: "inherit", windowsHide: true }

try {
  if (windows) {
    const powershell = join(process.env.SystemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe")
    // 包内文件名直接采用白名单中的相对路径，让 plugin.json 位于根目录且分隔符一致。
    const compress = String.raw`
      $ErrorActionPreference = 'Stop'
      Add-Type -AssemblyName System.IO.Compression.FileSystem
      $zip = [IO.Compression.ZipFile]::Open($env:LUX_ARCHIVE, 'Create')
      try {
        foreach ($name in $env:LUX_FILES.Split(';')) {
          $path = Join-Path $env:LUX_DIST $name
          [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $path, $name, 'Optimal')
        }
      } finally {
        $zip.Dispose()
      }
    `
    execFileSync(powershell, ["-NoProfile", "-NonInteractive", "-Command", compress], {
      ...options, env: { ...process.env, LUX_ARCHIVE: archive, LUX_DIST: dist, LUX_FILES: files.join(";") }
    })
  } else {
    execFileSync("zip", ["-q", archive, ...files], options)
  }
  if (!statSync(archive).size) throw new Error("Empty LuxTranslate package")
  renameSync(archive, output)
  console.log("Packaged LuxTranslate: " + output)
} finally {
  if (existsSync(archive)) unlinkSync(archive)
}
