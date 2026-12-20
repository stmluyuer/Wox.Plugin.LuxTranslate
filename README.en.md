# <img src="images/app.svg" alt="" width="36" height="36"> LuxTranslate

[English](README.en.md) | [中文](README.md)

Type `tr` followed by the original text in [Wox](https://github.com/Wox-launcher/Wox). Read the first translation, then add context or refine a single passage without retyping the rest.

**1.0.2 development build · Wox 2.5.2+ · Node.js** · [Upgrade and rollback](#upgrade) · [Published versions](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/releases) · [Report an issue](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/issues)

![Example Windows strip with a translated sentence about a fix plan](screenshots/strip-en.png)

*The Windows strip in 1.0, rendered with sample text. Open `tr /last` to compare the translation with the source in Wox.*

## Try it: a bolt for a crossbow or a screw?

1. Try `tr Bolt ×20`. Before the first request, confirm the text recipient, choose another service or cancel. The default is Bilibili **Index-Translate-9B**, without a personal API key. Both models run online. There is no local inference service or model download.
2. Press **Enter** to copy a finished translation. Press **Ctrl+G** to add `Ammo for crossbows.` as context. Only the selected source is retranslated; the reference is not part of the output. **Ctrl+Shift+G** sends the source and note directly to 35B in one request.
3. **Ctrl+J** requests a separate **Index-Translate-35B-A3B** translation of the selected source. **Ctrl+Enter** adopts the alternative. Adopt independent edits in any order. Undo just one section there, or undo the last adoption from the full result. Overlapping edits require confirmation; a passage that can no longer be isolated won't overwrite a merged one.

Open more actions with **Alt+J** on Windows to correct the source, adjust the direction or tone, look up a word in context, specify a name or pin a comparison window. In the pinned reader, click either side to highlight matching passages. Click or select source text to preview a word or phrase. Only pressing the labelled provider button sends that selection and its sentence. For longer texts, use the section view to revise one passage. If sentence boundaries do not match, larger units stay together. Interrupted translations can resume from unfinished sections.

## Queries

| Query | Action |
| --- | --- |
| `tr His name was forgotten.` | Translate ordinary text. `His`, `history` and `ms` are not commands |
| `tr /text /help` | Translate literal text starting with a slash |
| `tr /pro /ja:zh 手紙` | Japanese to Chinese, 35B only. `/9` selects 9B |
| `tr /write /:en 我们会在周一前给出方案。` | Write for a recipient in the chosen language |
| `tr /bar Hello`, `tr /copy Hello`, `tr /panel Hello` | Use the strip, clipboard or panel once. For typed input press Enter to send for strip or clipboard |
| `tr /last`, `tr /recent` | Reopen the last result or the last two without a new request |
| `tr /read`, `tr /once Hello` | Manage reading; `/once` sends the current text only, bypassing prior context and glossaries without updating the reading session |
| `tr /book Hello` | Bypass reading but keep the active work glossary (formerly the behavior of `/once`) |
| `tr /terms`, `tr /history` | Manage glossaries, view or search saved history |
| `tr /access` | Revoke text permissions or reset the provider filter |
| `tr /help` | Show shortcuts and examples |

For a one-off provider choice, try `tr /microsoft Hello`. Unknown slash commands are not automatically sent for translation. Use `tr /text` to translate a command literally.

Typed input uses the Wox interface language and paired language for automatic direction. Selections and explicit OCR input default to the reading language. Set a fixed direction in settings or override it with `/en:zh` or `/:ja`. Select multiple providers explicitly with **Ctrl+F**; an empty filter uses the default. Saved multi-provider selections take precedence. On the first multi-provider prompt, press **Ctrl+9** to send only the current source to 9B without changing the filter. Use `tr /9 /read text` to read with 9B.

## Selection, screenshots and the strip

- A Wox quick query can use `tr /text {wox:selected_text}`. After granting text access, use the silent query `tr /bar /text {wox:selected_text}` for a non-focusing strip. The strip and pinned reader use built-in Windows components on demand. Adjust position and duration in settings. While a capture is running or the strip is visible, `tr /last` opens the full result even with both recent results and history disabled. With both off, the result is released when viewing ends. `tr /hide` only closes the strip.
- **[Screenshot OCR](https://github.com/stmluyuer/Wox.Plugin.ScreenshotOCR) is optional.** You can translate text without it. Existing `ocr tr` bindings work. Compatible builds can identify recognized text and pass reliable selection bounds from its built-in selector. The strip avoids that area when possible. Without bounds it uses the usual position. No image or file path is passed. On Windows, automatic mode prefers the strip for a single provider and the panel for comparisons. The screenshot display setting overrides this.
- **Read longer captures as they finish.** For a single provider with multiple request groups, the strip shows verified passages as “Translating” and updates the same window. A title alone, unverified text or a single batch may still need to wait. Explicit warnings and exceptions can delay a preview until the conditions are translated. Interrupted conditions are flagged. This wording check cannot detect every implied restriction. An excerpt is labelled and never copied as the full translation.
- **Reopen, hide or cancel.** During a capture, `tr /last` follows the same translation in the panel without another request. `tr /hide` leaves translation running. Enter `tr /cancel` and press Enter to cancel a single-provider capture. A new capture supersedes the old one. If interrupted, use Resume on the saved result to request only unfinished parts.
- **Auto-copy:** On Windows the helper checks clipboard sequence numbers before translation and again before writing. No reading clipboard contents or monitoring changes. If the clipboard changed or cannot be checked (including other platforms), copy manually instead. Manual copy is unchanged.
- Choose **Capture a reference** to request one matching capture. Review the reference within 90 seconds before sending, refine with 35B, cancel or translate separately. Ordinary input is never intercepted. There is no clipboard watcher. Older combinations still use plain text. For older OCR, use `tr /ocr` to signal reading input or paste a captured reference into `tr /attach`.
- **Direct image translation is separate.** Paste or drop a PNG, JPEG or WebP image up to 5 MiB into Wox. Select a compatible recipient and language. Submitting sends the full image. Text authorization does not authorize images.

## Context, storage and providers

Ordinary translations do not include previous results. Continuous reading sends up to 360 characters of complete trailing sentences from the last two sources with the first group only. A reliable overlap starts the strip at the new content. The panel marks the reading position and copying the full result preserves repeated text. Remove one, start a new passage or end the session. Adopting or undoing a source correction updates any active reference to that entry. When a continuation could reverse the meaning, both readings can be displayed and copied separately without changing the earlier result. A detected change of application or an idle interval pauses context. Switching tabs in the same window is not always detectable; use `/once` for unrelated text.

When a name and description were translated as a pair, refining the name shows and uses that description as context with the same service. No other adjacent passage is added automatically. Edit or clear context with Ctrl+G. The panel distinguishes original and corrected context. History omits temporary references, terms and tone instructions; missing evidence is flagged rather than replaced with another work’s glossary.

Apply terminology once, for the current reading session or in a named glossary. Only matching terms and usage notes from an enabled glossary accompany requests to a compatible model. The last two temporary entries can be disabled. Long-term local history is off for new installations and stores source texts and translations when enabled. Reopening a result does not resend it. Only history saved by this generation is shown.

Both [Index-Translate](https://github.com/bilibili/Index-Translate) models run on the same service, which may be rate limited or unavailable. Nothing is automatically forwarded to another service on failure. Switch explicitly to Microsoft, Youdao, Caiyun, DeepL with a key, or a configured online model. Custom rows specify the endpoint, key and model; image support, temperature, reasoning effort and timeout depend on that model. Optional review and detailed explanations require a capable general-purpose model and are only sent on request. Refinement alone is not an independent review.

<details>
<summary>Continuous reading: when the next screen changes the meaning</summary>

1. Enter `tr /9 /read I can’t recommend this plan` and confirm continuous reading.
2. On the next screen, enter `tr enough.`. The first fragment sounds negative; the two together strongly endorse the plan. Compare the separate and combined readings without overwriting the first result.
3. Use `tr /once Save the game.` for unrelated text. Open `tr /read` to remove context or end the session.

This is a usage example. Exact wording depends on the service.

</details>

<a id="upgrade"></a>

## Installation, upgrade and rollback

**1.0 is a breaking upgrade with no settings migration.** The plugin ID, `tr` keyword and repository stay the same. The store and releases may still carry an earlier version.

- **Install:** Enable the Node.js runtime in Wox 2.5.2 or newer. Open this version’s `wox.plugin.luxtranslate.wox` and confirm installation in Wox. Keep the old installer or version directory if you may need to roll back.
- **Start fresh:** Use a regular query to confirm the text recipient. Bilibili 9B is the sole default. The optional 35B model shares the same service’s text permission. Previous filters, keys, languages, display preferences and permissions are not inherited. Set up any additional providers, glossaries or long-term history again.
- **Data:** Version 1.0 uses a separate set of settings and records. Old keys, glossaries and history remain untouched and are not read, migrated or cleared. Keyboard bindings are not edited. Replace obsolete aliases such as `/quick` and `/ms` in your queries with `/9` and `/microsoft` as needed.
- **Roll back:** Quit Wox. If the previous directory is still installed, move only `263fa95c-db99-4dc8-be68-784b5ae421f8@1.0.2` out of the Wox plugins folder and restart Wox. Otherwise reinstall the old package. No data deletion or OCR downgrade is required. Older versions may not read 1.0 data.

## Build from source

In the repository root:

```bash
pnpm install --frozen-lockfile
pnpm run package
```

`pnpm run build` writes to `dist/` only. `pnpm run package` (or `make package`) builds and packages the plugin, keeping `dist/`. The Windows build uses the system .NET Framework C# compiler for `TranslationOverlay.exe`. Use the stable filename `wox.plugin.luxtranslate.wox` for the store’s `latest/download` link, with the version in the manifest and release. Non-Windows builds create `wox.plugin.luxtranslate-portable.wox` without the Windows helper; this is not a replacement for the release artifact.

## AI Assistance Disclosure

This project was substantially generated, refactored, and tested with assistance from OpenAI Codex 5.5. The author was responsible for requirements, code review, validation, and release decisions.

## License

MIT License. See [LICENSE](LICENSE).
