# <img src="images/app.svg" alt="" width="36" height="36"> LuxTranslate

[English](README.en.md) | [中文](README.md)

Type `tr` followed by the original text in [Wox](https://github.com/Wox-launcher/Wox). Read the first translation, then add context or refine a single passage without retyping the rest.

**1.2.0 · WASM development branch, not a release** · [Upgrade and rollback](#upgrade) · [Published versions](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/releases) · [Report an issue](https://github.com/stmluyuer/Wox.Plugin.LuxTranslate/issues)

Wox loads this branch directly, without Node.js, PowerShell or a C# helper at runtime. The WASM package builds, but runtime behavior has not been fully verified. Wox 2.5.4 is a provisional minimum in the manifest. Keep your working package for everyday use. **On Windows, copy manually.**

**Read the result in Wox.** Short translations fit in one row. Screenshots open for reading. Press Enter to copy, Esc to hide. Choose View source to check a word or edit the original; open Actions for refinement, context and section comparison. Use `tr`, not `luxlab`. No floating strip or separate reader is opened.

## Try it: a bolt for a crossbow or a screw?

1. Try `tr Bolt ×20`. By default, only **Microsoft** receives the text. No personal API key is needed. Before using a provider for the first time, confirm the recipient, choose another service or cancel.
2. Press **Enter** to copy a finished translation. Press **Ctrl+G** to add `Ammo for crossbows.` as context. For a Microsoft result, the form preselects Bilibili **Index-Translate-9B**. Only the source is retranslated; the reference is not part of the output. **Ctrl+Shift+G** sends the source and note directly to 35B in one request.
3. **Ctrl+J** requests a separate **Index-Translate-35B-A3B** translation of the selected source. **Ctrl+Enter** adopts the alternative. Adopt independent edits in any order. Undo just one section there, or undo the last adoption from the full result. Overlapping edits require confirmation; a passage that can no longer be isolated won't overwrite a merged one.

## Working in the preview

- **Words in context:** Try `tr /9 I left the bank and sat on the river bank.` In an authorized Bilibili result, choose View source and click each occurrence of bank. Each new occurrence sends its sentence with position markers to 9B. Reusing the same result at that position makes no extra request. Only a unique match in an aligned sentence is highlighted, without changing the translation. Dragging to select text in Wox does not request a lookup. Use a section for longer texts. For Microsoft results, choose Look up in Actions.
- **Revisions:** Add context or correct the source without leaving Wox. Check the destination shown next to the form. Copy a candidate without adopting it, adopt it or undo. Click highlighted phrases like `by 30%` and `to 30%` for a local note. Additional actions cover tone, direction and terminology.
- **Long texts:** Navigation appears for longer passages, not just because a short message or a list of device fields contains line breaks. The list initially shows up to 12 translatable sections. If the sidebar is missing or you need more sections, open Contents in the preview, eight sections per page. Choose Compare & refine sections in Actions for a closer look. Uncertain boundaries stay together.
- **Resuming:** Stay on the same results page to let the plugin start the next group once the current requests settle. Only unfinished passages are sent. Microsoft, Youdao, Caiyun and DeepL share up to 15 concurrent requests. If a group or the page refresh fails, choose Resume to continue without resending completed passages. Copying completed passages is distinct from copying the whole translation.
- **Interrupted refinements and rewrites:** Resume candidate sends only the unfinished parts of that candidate, without replacing the active translation. With recent results enabled, you can reopen candidates from the last two entries in the current plugin instance. Switching providers for the remainder also changes the default provider for the next resume. Previously translated sections keep their original attribution.

## Queries

Microsoft is the default for ordinary text of any length. When Microsoft is the default and no command or filter selects a provider, `/read` starts continuous reading with Bilibili 9B, `/book` uses 9B with the active glossary, and `/write` uses 9B for writing. An ongoing reading session keeps its own model. A glossary match alone never switches providers.

| Query | Action |
| --- | --- |
| `tr His name was forgotten.` | Translate ordinary text. `His`, `history` and `ms` are not commands |
| `tr /text /help` | Translate literal text starting with a slash |
| `tr /pro /ja:zh 手紙` | Japanese to Chinese, 35B only. `/9` selects 9B |
| `tr /write /:en 我们会在周一前给出方案。` | Write for a recipient in the chosen language |
| `tr /bar Hello`, `tr /copy Hello`, `tr /panel Hello` | Expand the preview, attempt conditional copying or use adaptive layout. Typed `/copy` needs confirmation. Copy manually on Windows |
| `tr /last`, `tr /recent` | Reopen the last result or the last two without a new request |
| `tr /read`, `tr /once Hello` | Manage reading; `/once` sends the current text only, bypassing prior context and glossaries without updating the reading session |
| `tr /book Hello` | Bypass reading but keep the active work glossary (formerly the behavior of `/once`) |
| `tr /terms`, `tr /history` | Manage glossaries, view or search saved history |
| `tr /access` | Review sharing, allow a provider to receive text, revoke all text permissions or just clear the provider filter |
| `tr /help` | Show shortcuts and examples |

For a one-off provider choice, configure a DeepL key and try `tr /deepl Hello`. `/microsoft` (or `/bing`), `/youdao` and `/caiyun` work the same way and need no key. If a provider fails, no substitute is chosen. Unknown slash commands are not automatically sent for translation. Use `tr /text` to translate a command literally.

Typed input uses the Wox interface language and paired language for automatic direction. Selections and explicit OCR input default to the reading language. Set a fixed direction in settings or override it with `/en:zh` or `/:ja`. Select multiple providers explicitly with **Ctrl+F**; an empty filter uses the default. Saved multi-provider selections take precedence. On the first multi-provider prompt, press **Ctrl+9** to send only the current source to 9B without changing the filter. Use `tr /9 /read text` to read with 9B. A misconfigured model, for example one missing a key, gets its own error row and no text. Other approved providers can still translate.

## Plugin settings

The main page shows the default provider, provider filter, target language and how to present typed text and OCR results. More settings opens one group at a time: languages, reading and history, custom services or DeepL. Changing groups never changes your provider selection or clears hidden settings. Source text is collapsed by default; turn on Expand source text to keep it visible. Avoid screen sharing while editing keys.

- **Short results and speech:** Expand a collapsed result from Actions. Rust SDK 0.1.9 lacks the previous `DefaultHidden` field. When speech is enabled, Wox uses an available voice for the selected language. Reading and copying still work if no voice matches.
- **Input and timeouts:** Translation starts 270 ms after you stop typing, or immediately on Enter. Screenshot handoffs skip this delay. Temporary Wox alarms (`alarm` permission) contain no source text or translations. Asynchronous requests are cancelled after 10 seconds of inactivity by default. Response headers or nonempty data restart the timer. Custom models can override the interval. Wox still limits each request to 300 seconds in total. The synchronous Caiyun sign-in waits at most 3 seconds.

## Selections and screenshots

- Bind a Wox query hotkey to `tr /text {wox:selected_text}`. The expanded text counts as ordinary input, not a native Wox selection event. Existing `tr`, `/bar` and screenshot hotkeys still work. Silent queries that need a preview hand off to the launcher without sending twice.
- **[Screenshot OCR](https://github.com/stmluyuer/Wox.Plugin.ScreenshotOCR) is a separate, optional plugin** and may still require Node.js. Keep using `ocr tr`. Only recognized text goes to translation. Older handoffs with coordinates are recognized; Wox handles positioning. No image, path or coordinates are sent with the text.
- **Screenshot hotkey:** On Wox hosts with query context, the input above the result shows only `tr` followed by a space. `OCR` before the language pair marks recognized text. Start typing to translate new text without the marker. View source keeps the complete OCR text. Opening `tr` manually never resends a capture; `tr screen` and `tr history` translate the words themselves. Use `tr /last` to reopen a result if recent results or history are enabled.
- **Progress and recovery:** Typed text can show a streaming draft. Screenshot translations preview only checked text and wait for relevant qualifying conditions. A single Index provider can start two screenshot groups at once; custom models still send one group at a time. Esc or `tr /hide` lets submitted single-provider screenshot requests finish but does not guarantee the next group will start. Use `tr /last` to check progress or resume. Confirm `tr /cancel` to stop. The next capture replaces it. With both recent results and history off, completed results do not persist after leaving the task.
- **Conditional copying:** On Windows there is a gap between Wox checking the clipboard revision and opening the clipboard. Even with `/copy`, this branch displays the translation without writing it automatically. Press Enter to copy manually. On other platforms, automatic copying requires a complete single-provider result, an unchanged clipboard and Wox support for both clipboard revisions and conditional writes. If the revision changes or the write cannot be confirmed, use manual copy. The plugin does not read clipboard contents or monitor the clipboard.
- With Screenshot OCR 1.1.x, choose **Capture a reference** to request one matching capture. Review the reference within 90 seconds before sending, refine with 35B, cancel or translate separately. Ordinary input is never intercepted. There is no clipboard watcher. Mixed installations with older or internal test builds may require manual handoff. If OCR doesn't mark the source, use `tr /ocr` to signal reading input or paste a captured reference into `tr /attach`.
- **Direct image translation is separate.** Paste or drop a PNG, JPEG or WebP image up to 5 MiB into Wox. Choose Index or a custom model with image input explicitly enabled, and select a language. Previewing does not upload the image. Review the recipient before submitting the full image. Confirm each image and each retry separately. Text authorization does not authorize images.

## Context, storage and providers

Ordinary translations do not include previous results. Start continuous reading with `/read` or from a result. Only the first group receives context: up to two complete trailing sentences from the last two sources, limited to 360 UTF-16 code units in total. A reliable overlap emphasizes the new lines. Copy the new text by default, or expand and copy the entire screen, including overlap. Starting a new passage clears the previous text but keeps the app binding and temporary terms. You can also remove one source or end the session. Adopting or undoing a source correction updates any active reference to that entry. When a continuation could reverse the meaning, both readings can be displayed and copied separately without changing the earlier result. Context pauses if the application is unknown, the application changes or more than five minutes pass. Starting from history uses the app active before Wox opened if the original app is unknown. After a pause, choose Resume reading to review the references and translate again. Switching tabs in the same window is not always detectable; use `/once` for unrelated text.

When a name and description were translated as a pair, refining the name shows and uses that description as context with the same service. No other adjacent passage is added automatically. Edit or clear context with Ctrl+G. The panel distinguishes original and corrected context. History omits temporary references, terms and tone instructions; missing evidence is flagged rather than replaced with another work’s glossary.

Apply terminology once, for the current reading session or in a named glossary. Only matching terms and usage notes from an enabled glossary accompany requests to a compatible model. The last two temporary entries can be disabled. Long-term local history is off for new installations and stores source texts and translations when enabled. Reopening a result does not resend it. Only history saved by this generation is shown.

Both Bilibili [Index-Translate](https://github.com/bilibili/Index-Translate) models run online without a local download and share one text permission. The service may be rate limited or unavailable. Nothing is automatically forwarded to another service on failure. Other options include Youdao or Caiyun without a key, DeepL Free with a key, OpenAI, Claude, DeepSeek and custom OpenAI-compatible services. Microsoft, Youdao and Caiyun use unofficial endpoints that may be rate limited or stop working at any time. Like DeepL, they translate the text only, without references, glossary terms or tone. Custom rows specify the endpoint, key and model; image support, temperature, reasoning effort and timeout depend on that model. Optional review and detailed explanations require a capable general-purpose model and are only sent on request. Refinement alone is not an independent review.

Wox grants network access to a custom service by `host[:port]`. This does not authorize the service to receive text. Changing the model or endpoint requires confirming the recipient again. Clearing the filter in `/access` leaves permissions unchanged. Revoking text permissions ends reading and cancels pending references and ongoing screenshot translation. It cannot recall previously sent content.

<details>
<summary>Continuous reading: when the next screen changes the meaning</summary>

1. Enter `tr /9 /read I can’t recommend this plan` and confirm continuous reading.
2. On the next screen, enter `tr enough.`. The first fragment sounds negative; the two together strongly endorse the plan. Compare the separate and combined readings without overwriting the first result.
3. Use `tr /once Save the game.` for unrelated text. Open `tr /read` to remove context or end the session.

This is a usage example. Exact wording depends on the service.

</details>

<a id="upgrade"></a>

## Installation, upgrade and rollback

- **Try the development build:** This branch uses Rust SDK `wox-plugin` 0.1.9 and targets the asynchronous HTTP, alarm, clipboard, speech and file APIs in [Wox commit 79dc17b](https://github.com/Wox-launcher/Wox/tree/79dc17b515ee9baf3fade6f8e196f8e245bea79b). The manifest does not establish compatibility with Wox 2.5.3, 2.5.4 or any other release. Keep your previous package or version directory and the Node.js environment it used. In a Wox build with the required APIs, open the `wox.plugin.luxtranslate.wox` you built and review the WASM permissions. The store version may differ.
- **From 1.1.0-beta.1:** The plugin ID and `lux3_` settings are unchanged, including existing text permissions, glossaries and history. Keep user data in place. In-flight requests, temporary recent results and pending reference tickets do not move to the new runtime.
- **Used an internal 2.x build?** Wox prioritizes the higher version for the same plugin ID. Quit Wox and back up all LuxTranslate `@2.x` directories outside the plugins folder before installing 1.2.0. Leave user data in place. Settings, text permissions, glossaries and history from internal builds 2.2 and 2.3 are retained. The former strip option expands the Wox preview. Old position and duration settings are ignored.
- **From 0.1.x or internal builds 2.0 and 2.1:** Legacy keys, permissions, terms and history are not imported or removed. Confirm the destination and configure any providers you need. Replace `/quick` with `/9`. The `/ms` alias was retired; use `/microsoft` instead.
- **Roll back to 1.1.0-beta.1:** Quit Wox and move `263fa95c-db99-4dc8-be68-784b5ae421f8@1.2.0` out of the plugins folder. If the old directory (manifest version 1.1.0) is still installed, enable its Node.js environment and restart Wox. Otherwise reinstall the saved package. Replace only the program, keeping current user data.

## Build from source

The build machine needs Rust (including rustup and Cargo) and PowerShell. These are not required to run the plugin. In the repository root:

```sh
rustup target add wasm32-wasip1
cargo fetch --locked --target wasm32-wasip1
```

| Platform | Build and package (omit `-Package` to build only) |
| --- | --- |
| Windows | `powershell.exe -NoProfile -File scripts/build-wasm.ps1 -Package` |
| Linux / macOS | `pwsh -NoProfile -File scripts/build-wasm.ps1 -Package` |

With Make, `make install` runs the two setup commands above. `make build` and `make package` call the same script. Builds go to `target/wox/dist/`. All platforms produce `target/wox/wox.plugin.luxtranslate.wox` containing only `plugin.json`, `plugin.wasm`, `images/app.svg` and `LICENSE`. The filename stays fixed for the store's `latest/download` link; the manifest and release carry the version.

The old `pnpm run build` and `pnpm run package` commands only forward to the WASM script. The TypeScript sources remain as a behavioral reference and are not distributed. After `pnpm install --frozen-lockfile`, `pnpm test` runs the legacy Jest suite. It does not verify the WASM implementation.

## AI Assistance Disclosure

The previous implementation was substantially generated, refactored and tested with assistance from OpenAI Codex 5.5. Codex also assisted with the WASM migration on this branch. The author is responsible for requirements, code review, validation and release decisions.

## License

MIT License. See [LICENSE](LICENSE).
