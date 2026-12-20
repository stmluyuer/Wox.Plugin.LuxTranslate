# <img src="images/app.svg" alt="" width="36" height="36"> LuxTranslate

[English](README.en.md) | [中文](README.md)

A lightweight online translator for [Wox](https://github.com/Wox-launcher/Wox). Type `tr` followed by the original text. Add context or refine just one passage when needed. **These instructions describe the 1.0 development version.** The store and [Releases](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/releases/latest) may carry an earlier version.

## First translation

1. Try `tr Bolt ×20`. Before the first request, confirm the text recipient, choose another service or cancel. The default is Bilibili **Index-Translate-9B**, without a personal API key or model download.
2. Press **Enter** to copy a finished translation. Press **Ctrl+G** to add `Ammo for crossbows.` as context. Only the selected source is retranslated; the reference is not part of the output.
3. **Ctrl+J** requests a separate **Index-Translate-35B-A3B** translation of the selected source. **Ctrl+Enter** adopts the alternative. You can undo adoption; the default provider stays the same.

Open more actions with **Alt+J** on Windows to correct the source, adjust the direction or tone, look up a word in context, specify a name or pin a comparison window. For longer texts, use the section view to revise one passage. If sentence boundaries do not match, larger units stay together. Interrupted translations can resume from unfinished sections.

## Queries

| Query | Action |
| --- | --- |
| `tr His name was forgotten.` | Translate ordinary text. `His`, `history` and `ms` are not commands |
| `tr /text /help` | Translate literal text starting with a slash |
| `tr /pro /ja:zh 手紙` | Japanese to Chinese, 35B only. `/9` selects 9B |
| `tr /write /:en 我们会在周一前给出方案。` | Write for a recipient in the chosen language |
| `tr /bar Hello`, `tr /copy Hello`, `tr /panel Hello` | Use the strip, clipboard or panel once. For typed input press Enter to send for strip or clipboard |
| `tr /last`, `tr /recent` | Reopen the last result or the last two without a new request |
| `tr /read`, `tr /once Hello` | Start or manage continuous reading; translate separately without reading or updating earlier context |
| `tr /terms`, `tr /history` | Manage glossaries, view or search saved history |
| `tr /access` | Revoke text permissions or reset the provider filter |
| `tr /help` | Show shortcuts and examples |

Typed input uses the Wox interface language and paired language for automatic direction. Selections and explicit OCR input default to the reading language. Set a fixed direction in settings or override it with `/en:zh` or `/:ja`. Select multiple providers explicitly with **Ctrl+F**; an empty filter uses the default. Previous provider selections are labelled in settings, not silently enabled.

## Selection, screenshots and the strip

- A Wox quick query can use `tr {wox:selected_text}`. After granting text access, use the silent query `tr /bar /text {wox:selected_text}` for a non-focusing strip. The strip and pinned reader use built-in Windows components on demand. Adjust position and duration in settings. `tr /last` opens the same result in the panel.
- **Screenshot OCR is independent.** Existing `ocr tr` bindings work. When OCR supplies plain `tr` plus text, the plugin cannot reliably identify the input as a screenshot. Set the OCR destination prefix to `tr /ocr` to mark reading input or `tr /bar /ocr` for the strip. OCR itself may still bring Wox forward.
- Choose **Capture a reference** on a translation to invoke Screenshot OCR. On return, confirm the source and reference before sending, or translate the new text separately. The pending reference expires after 90 seconds. Cancel via `tr /attach` or bypass with `/once`. There is no clipboard watcher.
- **Direct image translation is separate.** Paste or drop a PNG, JPEG or WebP image up to 5 MiB into Wox. Select a compatible recipient and language. Submitting sends the full image. Text authorization does not authorize images.

## Context, storage and providers

Ordinary translations do not include previous results. Continuous reading can include up to two previous sources. Remove one, start a new passage or end the session. A detected change of application or an idle interval pauses context. Switching tabs in the same window is not always detectable; use `/once` for unrelated text.

Apply terminology once, for the current reading session or in a named glossary. Only matching terms and usage notes from an enabled glossary accompany requests to a compatible model. The last two temporary entries can be disabled. Long-term local history is off for new installations and stores source texts and translations when enabled. Reopening a result does not resend it. Legacy history is shown separately and is not used as context.

Both [Index-Translate](https://github.com/bilibili/Index-Translate) models run on the same service, which may be rate limited or unavailable. Nothing is automatically forwarded to another service on failure. Switch explicitly to Microsoft, Youdao, Caiyun, DeepL with a key, or a configured online model. Custom rows specify the endpoint, key and model; image support, temperature, reasoning effort and timeout depend on that model. Optional review and detailed explanations require a capable general-purpose model and are only sent on request. Refinement alone is not an independent review.

## Installation and development

The manifest declares Wox 2.4.8 or newer. Development used Wox 2.5.2 for Windows. Search the store for LuxTranslate or build this branch in the source directory:

```bash
pnpm install
pnpm run build
```

Output goes to `dist/`. Windows builds use the system .NET Framework C# compiler for `TranslationOverlay.exe`. `make package` rebuilds, creates `wox.plugin.luxtranslate.wox` and removes the build directory. `pnpm test` and `pnpm run lint` are separate commands.

[Report an issue](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/issues)

<details>
<summary>Historical demo and screenshots (0.1.x)</summary>

![Entering text and switching translation providers](screenshots/translation-demo.gif)

![Actual translation of two related sentences](screenshots/context-translation.png)

![Plugin basic settings](screenshots/settings-basic.jpg)

![Large language model provider settings](screenshots/settings-llm-table.jpg)

![Large language model row editor](screenshots/settings-llm-edit.jpg)

![Quick query tip](screenshots/quick-query-tip.jpg)

</details>

## AI Assistance Disclosure

This project was substantially generated, refactored, and tested with assistance from OpenAI Codex 5.5. The author was responsible for requirements, code review, validation, and release decisions.

## License

MIT License. See [LICENSE](LICENSE).
