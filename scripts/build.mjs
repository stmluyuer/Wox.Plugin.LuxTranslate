import { cpSync, existsSync, mkdirSync, readFileSync } from "node:fs"
import { spawnSync } from "node:child_process"
import { createRequire } from "node:module"
import { join } from "node:path"
import { fileURLToPath } from "node:url"

const require = createRequire(import.meta.url)
const root = fileURLToPath(new URL("../", import.meta.url))
const out = join(root, "dist")
function run(exe, args) {
  const child = spawnSync(exe, args, { cwd: root, stdio: "inherit", windowsHide: true })
  if (child.error) throw child.error
  if (child.status !== 0) process.exit(child.status ?? 1)
}

// 构建只处理实际入口和资源，避免打包时把工作树中无关 JSON、测试和文档写回。
const manifest = JSON.parse(readFileSync(join(root, "plugin.json"), "utf8"))
mkdirSync(out, { recursive: true })
run(process.execPath, [require.resolve("@vercel/ncc/dist/ncc/cli.js"), "build", "src/index.ts", "-o", out, "--minify"])
if (process.platform === "win32") {
  const csc = ["Framework64", "Framework"].map(f => join(process.env.WINDIR, "Microsoft.NET", f, "v4.0.30319", "csc.exe")).find(p => existsSync(p))
  if (!csc) throw new Error("Windows .NET Framework C# compiler not found.")
  run(csc, [
    "/nologo",
    "/target:winexe",
    "/optimize+",
    "/codepage:65001",
    "/utf8output",
    "/r:System.Drawing.dll",
    "/r:System.Windows.Forms.dll",
    "/out:" + join(out, "TranslationOverlay.exe"),
    join(root, "src", "overlay", "TranslationOverlay.cs")
  ])
}
cpSync(join(root, "images"), join(out, "images"), { recursive: true })
cpSync(join(root, "plugin.json"), join(out, "plugin.json"))
console.log("Built LuxTranslate " + manifest.Version)
