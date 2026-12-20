# <img src="images/app.svg" alt="" width="36" height="36"> LuxTranslate

[English](README.en.md) | [中文](README.md)

Type `tr` followed by the original text in [Wox](https://github.com/Wox-launcher/Wox). Read the first translation, then add context or refine a single passage without retyping the rest.

**1.1.0 · WoxView · Wox 2.5.2+ · Node.js** · [Upgrade and rollback](#upgrade) · [Published versions](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/releases) · [Report an issue](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/issues)

**Read the result in Wox.** Short translations fit in one row. Screenshots open for reading. Press Enter to copy, Esc to hide. Choose View source to check a word or edit the original; open Actions for refinement, context and section comparison. Use `tr`, not `luxlab`. No floating strip or separate reader is opened.

## Try it: a bolt for a crossbow or a screw?

1. Try `tr Bolt ×20`. Before the first request, confirm the text recipient, choose another service or cancel. The default is Bilibili **Index-Translate-9B**, without a personal API key. Both models run online. There is no local inference service or model download.
2. Press **Enter** to copy a finished translation. Press **Ctrl+G** to add `Ammo for crossbows.` as context. Only the selected source is retranslated; the reference is not part of the output. **Ctrl+Shift+G** sends the source and note directly to 35B in one request.
3. **Ctrl+J** requests a separate **Index-Translate-35B-A3B** translation of the selected source. **Ctrl+Enter** adopts the alternative. Adopt independent edits in any order. Undo just one section there, or undo the last adoption from the full result. Overlapping edits require confirmation; a passage that can no longer be isolated won't overwrite a merged one.

## Working in the preview

- **Words in context:** Try `tr I left the bank and sat on the river bank.` In an authorized Bilibili result, choose View source and click each occurrence of bank. Each new occurrence sends its sentence with position markers to 9B. Reusing the same result at that position makes no extra request. A unique exact match is highlighted without changing the translation. Use a section for longer texts, or the action menu for a phrase.
- **Revisions:** Add context or correct the source without leaving Wox. Check the destination shown next to the form. Copy a candidate without adopting it, adopt it or undo. Click highlighted phrases like `by 30%` and `to 30%` for a local note. Additional actions cover tone, direction and terminology.
- **Long texts:** Navigation appears for longer passages, not just because a short message or a list of device fields contains line breaks. The list initially shows up to 12 translatable sections. Use Contents for longer documents, or choose Compare & refine sections in Actions. Uncertain boundaries stay together. If translation stops, work on finished sections and resume the remaining text from the whole result. Copying completed passages is distinct from copying the whole translation.

## Queries

| Query | Action |
| --- | --- |
| `tr His name was forgotten.` | Translate ordinary text. `His`, `history` and `ms` are not commands |
| `tr /text /help` | Translate literal text starting with a slash |
| `tr /pro /ja:zh 手紙` | Japanese to Chinese, 35B only. `/9` selects 9B |
| `tr /write /:en 我们会在周一前给出方案。` | Write for a recipient in the chosen language |
| `tr /bar Hello`, `tr /copy Hello`, `tr /panel Hello` | Expand the preview, auto-copy or use adaptive layout. Typed auto-copy needs confirmation |
| `tr /last`, `tr /recent` | Reopen the last result or the last two without a new request |
| `tr /read`, `tr /once Hello` | Manage reading; `/once` sends the current text only, bypassing prior context and glossaries without updating the reading session |
| `tr /book Hello` | Bypass reading but keep the active work glossary (formerly the behavior of `/once`) |
| `tr /terms`, `tr /history` | Manage glossaries, view or search saved history |
| `tr /access` | Revoke text permissions or reset the provider filter |
| `tr /help` | Show shortcuts and examples |

For a one-off provider choice, try `tr /microsoft Hello`. Unknown slash commands are not automatically sent for translation. Use `tr /text` to translate a command literally.

Typed input uses the Wox interface language and paired language for automatic direction. Selections and explicit OCR input default to the reading language. Set a fixed direction in settings or override it with `/en:zh` or `/:ja`. Select multiple providers explicitly with **Ctrl+F**; an empty filter uses the default. Saved multi-provider selections take precedence. On the first multi-provider prompt, press **Ctrl+9** to send only the current source to 9B without changing the filter. Use `tr /9 /read text` to read with 9B.

## Plugin settings

The main page shows the default provider, provider filter, target language and how to present typed text and OCR results. More settings opens one group at a time: languages, reading and history, custom services or DeepL. Changing groups never changes your provider selection or clears hidden settings. Source text is collapsed by default; turn on Expand source text to keep it visible. Avoid screen sharing while editing keys.

## Selections and screenshots

- **Screenshot hotkey:** On Wox hosts with query context, the input above the result shows only `tr` followed by a space. `OCR` before the language pair marks recognized text. Start typing to translate new text without the marker. View source keeps the complete OCR text. Opening `tr` manually never resends a capture; `tr screen` and `tr history` translate the words themselves. Use `tr /last` to reopen a result if recent results or history are enabled.

- Bind a Wox query hotkey to `tr /text {wox:selected_text}`. Existing `tr`, `/bar` and screenshot hotkeys still work. Silent queries that need a preview hand off to the launcher without sending twice.
- **[Screenshot OCR](https://github.com/stmluyuer/Wox.Plugin.ScreenshotOCR) is optional.** Keep using `ocr tr`. Only recognized text goes to translation. Older handoffs with coordinates are recognized; Wox handles positioning. No image, path or coordinates are sent with the text.
- **Progress and recovery:** Typed text can show a streaming draft. Multi-group screenshot translations preview checked passages, waiting for qualifying conditions. Esc or `tr /hide` hides Wox. A confirmed single-provider capture can continue. Follow it with `tr /last`; confirm `tr /cancel` to stop. The next capture replaces it. With both recent results and history off, completed results do not persist after leaving the task.
- **Auto-copy:** On Windows the helper checks clipboard sequence numbers before translation and again before writing. No reading clipboard contents or monitoring changes. If the clipboard changed or cannot be checked (including other platforms), copy manually instead. Manual copy is unchanged.
- With Screenshot OCR 1.1.x, choose **Capture a reference** to request one matching capture. Review the reference within 90 seconds before sending, refine with 35B, cancel or translate separately. Ordinary input is never intercepted. There is no clipboard watcher. Mixed installations with older or internal test builds may require manual handoff. If OCR doesn't mark the source, use `tr /ocr` to signal reading input or paste a captured reference into `tr /attach`.
- **Direct image translation is separate.** Paste or drop a PNG, JPEG or WebP image up to 5 MiB into Wox. Select a compatible recipient and language. Submitting sends the full image. Text authorization does not authorize images.

## Context, storage and providers

Ordinary translations do not include previous results. Continuous reading sends up to 360 characters of complete trailing sentences from the last two sources with the first group only. A reliable overlap emphasizes the new lines. Copy the new text by default, or expand and copy the entire screen, including overlap. Remove one, start a new passage or end the session. Adopting or undoing a source correction updates any active reference to that entry. When a continuation could reverse the meaning, both readings can be displayed and copied separately without changing the earlier result. A detected change of application or an idle interval pauses context. Switching tabs in the same window is not always detectable; use `/once` for unrelated text.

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

- **Install:** Enable Node.js in Wox 2.5.2 or newer. Open this version's `wox.plugin.luxtranslate.wox` and confirm. Keep the old installer or version directory for rollback. The store may carry an earlier version.
- **Used an internal 2.x build?** Wox prioritizes the higher version for the same plugin ID. Quit Wox and back up all LuxTranslate `@2.x` directories outside the plugins folder before installing 1.1.0. Leave user data in place. Version 1.1.0 keeps settings, text permissions, glossaries and history from internal builds 2.2 and 2.3. The former strip option expands the Wox preview. Old position and duration settings are ignored.
- **From 0.1.x or internal builds 2.0 and 2.1:** Legacy keys, permissions, terms and history are not imported or removed. Confirm the destination and configure any providers you need. Replace aliases like `/quick` and `/ms` with `/9` and `/microsoft`.
- **Rollback:** Quit Wox. If the old directory is still installed, move only `263fa95c-db99-4dc8-be68-784b5ae421f8@1.1.0` out of the plugins folder and restart Wox. Otherwise reinstall the old package. Do not delete user data.

## Build from source

In the repository root:

```bash
pnpm install --frozen-lockfile
pnpm run package
```

`pnpm run build` writes to `dist/` only. `pnpm run package` (or `make package`) builds and packages the plugin, keeping `dist/`. The Windows build uses the system .NET Framework C# compiler for `ClipboardGuard.exe`, a nonvisual helper used only for automatic copying. Use the stable filename `wox.plugin.luxtranslate.wox` for the store’s `latest/download` link, with the version in the manifest and release. Non-Windows builds create `wox.plugin.luxtranslate-portable.wox` without the Windows helper; this is not a replacement for the release artifact.

## AI Assistance Disclosure

This project was substantially generated, refactored, and tested with assistance from OpenAI Codex 5.5. The author was responsible for requirements, code review, validation, and release decisions.

## License

MIT License. See [LICENSE](LICENSE).
