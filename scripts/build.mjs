import { execFileSync } from "node:child_process"
import { copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, statSync } from "node:fs"
import { createRequire } from "node:module"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { fileURLToPath } from "node:url"

export const root = realpathSync(fileURLToPath(new URL("../", import.meta.url)))
export const dist = join(root, "dist")
const require = createRequire(import.meta.url)
const read = path => JSON.parse(readFileSync(path, "utf8"))
const manifest = read(join(root, "plugin.json"))
const { version } = read(join(root, "package.json"))
if (!/^\d+\.\d+\.\d+(-[\w.-]+)?$/.test(version) || version !== manifest.Version) {
  throw new Error("The release version in package.json and plugin.json must match.")
}
if (manifest.Id !== "263fa95c-db99-4dc8-be68-784b5ae421f8" || manifest.Entry !== "index.js") {
  throw new Error("Unexpected LuxTranslate plugin ID or entry.")
}
const [major, minor, patch] = String(manifest.MinWoxVersion).split(".").map(Number)
if (!/^\d+\.\d+\.\d+$/.test(manifest.MinWoxVersion) ||
    major < 2 || (major === 2 && (minor < 5 || (minor === 5 && patch < 2)))) {
  throw new Error("LuxTranslate requires Wox 2.5.2 or later.")
}

const windows = process.platform === "win32"
const options = { cwd: root, stdio: "inherit", windowsHide: true }
const assets = ["plugin.json", "images/app.svg", "LICENSE"]
export const files = ["index.js", ...assets]
if (windows) files.push("ClipboardGuard.exe")

// 从本轮编译结果组装干净的目录。构建失败保留上次 dist，不从旧目录复用任何资源。
const work = mkdtempSync(join(root, ".lux-build-"))
const output = join(work, "dist")
const previous = join(work, "previous")
let promoted = false
try {
  const bundle = join(work, "bundle")
  const args = [require.resolve("@vercel/ncc/dist/ncc/cli.js"), "build", "src/index.ts", "-o", bundle, "--minify"]
  // ncc 默认在系统临时目录缓存；webpack 不允许 cacheDirectory 路径含「!」。
  if (tmpdir().includes("!")) args.push("--no-cache")
  execFileSync(process.execPath, args, options)
  mkdirSync(join(output, "images"), { recursive: true })
  copyFileSync(join(bundle, "index.js"), join(output, "index.js"))
  for (const asset of assets) copyFileSync(join(root, asset), join(output, asset))

  if (windows) {
    const csc = ["Framework64", "Framework"]
      .map(f => join(process.env.WINDIR, "Microsoft.NET", f, "v4.0.30319", "csc.exe"))
      .find(path => existsSync(path))
    if (!csc) throw new Error("Windows .NET Framework C# compiler not found.")
    execFileSync(csc, [
      "/nologo",
      "/noconfig",
      "/target:winexe",
      "/optimize+",
      "/codepage:65001",
      "/utf8output",
      "/out:" + join(output, "ClipboardGuard.exe"),
      join(root, "src", "clipboard", "ClipboardGuard.cs")
    ], options)
  }
  for (const name of files) {
    const info = statSync(join(output, name))
    if (!info.isFile() || !info.size) throw new Error("Missing build artifact: " + name)
  }
  if (read(join(output, "plugin.json")).Version !== version) throw new Error("Version changed during build.")

  if (existsSync(dist)) {
    if (!lstatSync(dist).isDirectory() || realpathSync(dist) !== dist || read(join(dist, "plugin.json")).Id !== manifest.Id) {
      throw new Error("Refusing to replace an unrelated dist directory.")
    }
    renameSync(dist, previous)
  }
  try {
    renameSync(output, dist)
    promoted = true
  } catch (error) {
    if (existsSync(previous)) renameSync(previous, dist)
    throw error
  }
} finally {
  // 回滚失败时不删除 previous，便于恢复。
  if ((promoted || !existsSync(previous)) && realpathSync(work) === work) rmSync(work, { recursive: true })
}
console.log("Built LuxTranslate " + version)
