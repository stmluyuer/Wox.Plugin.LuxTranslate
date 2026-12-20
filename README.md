# <img src="images/app.svg" alt="" width="36" height="36"> LuxTranslate

[中文](README.md) | [English](README.en.md)

LuxTranslate 是 [Wox](https://github.com/Wox-launcher/Wox) 的轻量在线翻译插件。输入 `tr` 加正文，第一版直接给译文；有疑问再补参考、换模型或只改某一段。**本文介绍 1.0 开发版**，商店和 [Releases](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/releases/latest) 中的版本可能不同。

## 第一次使用

1. 输入 `tr Bolt ×20`。首次确认接收文字的服务商，或在更多操作里改选、取消。默认用哔哩哔哩 **Index-Translate-9B**，不需要填写个人密钥，不下载模型。
2. 有了译文，按 **Enter** 复制。若 `Bolt` 意思不清，按 **Ctrl+G** 补一句 `Ammo for crossbows.`，提交后只重译原文，不把参考当作正文。也可按 **Ctrl+Shift+G** 带说明直接精译，只请求 35B 一次。
3. **Ctrl+J** 按当前选定范围用 **Index-Translate-35B-A3B** 再译一版，**Ctrl+Enter** 采用候选。原译保留，可撤回。不改变下一次快译的来源。

Windows 下 **Alt+J** 打开 Wox 更多操作。可纠正识别错字、调整方向和语气、在原句中查词、指定译名、打开固定的原译对照窗。固定窗中点原文或译文可对照对应范围，点原词或拖选短语可预览位置，点击带服务名的查询按钮才发送所选词和本句。长文可从「逐句对照 / 局部精译」选择段落；两种语言不便逐句对应时保留较大范围。中断后可只重试未完成的部分。

## 常用输入

| 输入 | 做什么 |
| --- | --- |
| `tr His name was forgotten.` | 直接翻译。`His`、`history`、`ms` 不再被当作命令 |
| `tr /text /help` | 把斜杠开头的内容也当原文 |
| `tr /pro /ja:zh 手紙` | 指定日译中，只调用 35B；`/9` 指定 9B |
| `tr /write /:en 我们会在周一前给出方案。` | 指定对外表达语言。可在结果中再调语气 |
| `tr /bar Hello`、`tr /copy Hello`、`tr /panel Hello` | 本次用轻译条、直接复制或面板。手输时前两者按回车再执行 |
| `tr /last`、`tr /recent` | 打开上一次或最近两次结果，不重新请求 |
| `tr /read`、`tr /once Hello` | 开始或管理连读；只翻这次，不引用也不加入前文 |
| `tr /terms`、`tr /history` | 管理作品词表、查看或搜索已保存历史 |
| `tr /access` | 撤回文字授权、恢复单一来源 |
| `tr /help` | 查看操作入口与示例 |

手输默认根据界面语言和配对语言互译。中文界面下中文默认译为英文，外文译为中文。阅读选区或明确的 OCR 输入默认译为界面语言。可在设置固定方向，或使用单次参数 `/en:zh`、`/:ja` 等。**Ctrl+F** 主动选择多源并列，留空使用默认来源。已保存的新版多选优先于默认值。多源初次确认时可按 **Ctrl+9** 仅发本次原文给 9B，不改筛选；`tr /9 /read 正文` 可直接用 9B 连读。

## 选词、截图和轻译条

- Wox 查询快捷键可绑定 `tr {wox:selected_text}`。如要看一眼即走，可在首次授权后使用静默查询 `tr /bar /text {wox:selected_text}`。轻译条与固定对照窗使用 Windows 自带组件，按需启动；轻译条不接管键盘，位置、时长可调。输入 `tr /last` 可回到面板，`tr /hide` 可收起固定的轻译条。
- **Screenshot OCR 独立安装**。已有 `ocr tr` 继续可用。兼容的版本可自动标记识别文字；内置选区能提供可靠坐标时，轻译条会尝试避开选区。没有坐标则沿用原定位，无需切换截图方式。原图和文件路径不随文字交接。Windows 自动模式下，单源截图优先轻译条，多源对照留在面板；可在设置中单独指定截图结果的显示方式。
- 从译文选「再框一条作参考」，90 秒内仅接收对应框选。回到翻译面板核对后才发送，可改选 35B、取消或单独翻译。普通输入不被拦截，不监听剪贴板。旧组合继续使用普通文字交接；旧 OCR 不标记来源时，可用 `tr /ocr` 显式指定阅读方向，补框则复制识别结果后用 `tr /attach` 粘贴。
- **直接交图不同于 OCR**。在 Wox 中粘贴或拖入 PNG、JPEG、WebP 图片（最大 5 MiB），选择支持图片的服务和语言，提交后发送整张图片。文字授权不等于图片授权。

## 参考范围与存储

默认只翻当前输入。选择「从这里连读」才会启用前文，最多附上最近两条原文；可移除其中一条、另起一段或结束连读。采用或撤回纠错会同步仍在引用范围内的原文。遇到接上句与单独读可能反转意思的片段，会把两种读法分开展示、分别复制，不回写前一句。检测到应用变化或搁置较久时先不带前文。同一窗口切页不一定能识别，临时换任务请用 `/once`。

「指定译名或称谓」可只改本次、在本段连读中沿用，或存入具名作品词表。启用后只把匹配的词条及适用条件发给支持的模型。最近两次临时保留可关闭，长期历史在新安装中默认关闭；开启后原文与译文保存在本机。重看历史不会重新翻译。旧版历史单独显示，不用作上下文。

两档 [Index-Translate](https://github.com/bilibili/Index-Translate) 共用同一在线服务，可能限流或不可用。失败时不自动改发给另一家。可手动选择 Microsoft、有道、彩云、有密钥的 DeepL，或在设置表格中添加在线模型。自配模型需明确填写地址、密钥和模型名，按实际能力启用图片输入；温度、推理强度和超时按需指定。语义核对、详细解读需要支持相关任务的通用模型，只在主动提交时发送所选材料，精译本身不是独立审校。

## 安装与开发

插件声明最低 Wox 版本为 2.4.8；本次开发使用 Windows Wox 2.5.2。商店中可搜索 LuxTranslate。若要从本分支构建，在源码目录下执行：

```bash
pnpm install
pnpm run build
```

输出在 `dist/`；Windows 构建用系统 .NET Framework 的 C# 编译器生成 `TranslationOverlay.exe`。`make package` 会重新构建、生成 `wox.plugin.luxtranslate.wox` 并清理构建目录。`pnpm test` 与 `pnpm run lint` 为独立命令，不随安装构建自动执行。

[反馈问题](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/issues)

<details>
<summary>旧版演示与截图（0.1.x，不代表新版交互）</summary>

![输入文字与切换翻译源的操作演示](screenshots/translation-demo.gif)

![两句上下文翻译的实际结果](screenshots/context-translation.png)

![插件基础设置](screenshots/settings-basic.jpg)

![大模型翻译源配置](screenshots/settings-llm-table.jpg)

![大模型配置编辑](screenshots/settings-llm-edit.jpg)

![快捷查询小技巧](screenshots/quick-query-tip.jpg)

</details>

## AI 协作声明

本项目由作者在 OpenAI Codex 5.5 协助下大量生成、重构和测试。作者负责需求设计、代码审阅、功能验证和发布决策。

## License

MIT License. See [LICENSE](LICENSE).
