import { DEFAULT_SETTINGS, detectLanguage, getMissingConfiguration, parseLanguageSpec, parseProviderTableRows, resolveLanguageDirection, translateText } from "../translate"

function jsonResponse(body: unknown, status = 200): Response {
  return {
    ok: status >= 200 && status < 300,
    status,
    text: async () => JSON.stringify(body)
  } as Response
}

function firstFetchCall(fetchMock: jest.Mock): [string, RequestInit] {
  return fetchMock.mock.calls[0] as [string, RequestInit]
}

function headersOf(init: RequestInit): Record<string, string> {
  return init.headers as Record<string, string>
}

function caiyunEncrypt(plainText: string): string {
  const normalKey = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789=.+-_/"
  const cipherKey = "NOPQRSTUVWXYZABCDEFGHIJKLMnopqrstuvwxyzabcdefghijklm0123456789=.+-_/"
  const map: Record<string, string> = {}
  for (let i = 0; i < normalKey.length; i++) {
    map[normalKey[i]] = cipherKey[i]
  }
  return Buffer.from(plainText, "utf8")
    .toString("base64")
    .split("")
    .map(char => map[char] ?? char)
    .join("")
}

describe("language detection (8 languages)", () => {
  test("detects Chinese via CJK", () => {
    expect(detectLanguage("你好世界")).toBe("zh")
    expect(detectLanguage("今天天气不错")).toBe("zh")
  })

  test("detects Japanese via Kana", () => {
    expect(detectLanguage("こんにちは")).toBe("ja")
    expect(detectLanguage("今日はいい天気ですね")).toBe("ja")
    expect(detectLanguage("私は中国人です")).toBe("ja")
  })

  test("detects Korean via Hangul", () => {
    expect(detectLanguage("안녕하세요")).toBe("ko")
    expect(detectLanguage("감사합니다")).toBe("ko")
  })

  test("detects Russian via Cyrillic", () => {
    expect(detectLanguage("Привет")).toBe("ru")
    expect(detectLanguage("Здравствуйте как дела")).toBe("ru")
  })

  test("detects Arabic via Arabic script", () => {
    expect(detectLanguage("مرحبا")).toBe("ar")
    expect(detectLanguage("كيف حالك")).toBe("ar")
  })

  test("detects German via specific chars", () => {
    expect(detectLanguage("schön und großartig")).toBe("de")
    expect(detectLanguage("für die Prüfung")).toBe("de")
  })

  test("detects French via specific chars", () => {
    expect(detectLanguage("Bonjour ça va")).toBe("fr")
    expect(detectLanguage("très bien merci")).toBe("fr")
  })

  test("detects English as default for Latin text", () => {
    expect(detectLanguage("hello world")).toBe("en")
    expect(detectLanguage("this is a test")).toBe("en")
  })

  test("returns English for empty/symbol text", () => {
    expect(detectLanguage("123")).toBe("en")
    expect(detectLanguage("")).toBe("en")
  })
})

describe("resolveLanguageDirection (8 languages)", () => {
  test("translates non-Wox language to Wox language", () => {
    const dir = resolveLanguageDirection("привет мир", "auto", "zh")
    expect(dir.sourceLanguage).toBe("auto")
    expect(dir.targetLanguage).toBe("zh")
    expect(dir.targetLabel).toBe("Chinese")
  })

  test("translates Wox language to paired language", () => {
    const dir = resolveLanguageDirection("你好世界", "auto", "zh")
    expect(dir.sourceLanguage).toBe("auto")
    expect(dir.targetLanguage).toBe("en")
    expect(dir.targetLabel).toBe("English")
  })

  test("can honor a fixed target through the pair language", () => {
    const dir = resolveLanguageDirection("hello", "zh", "zh", "zh")
    expect(dir.targetLanguage).toBe("zh")
    expect(dir.targetLabel).toBe("Chinese")
  })

  test("uses explicit source language", () => {
    const dir = resolveLanguageDirection("hello", "zh", "en")
    expect(dir.sourceLanguage).toBe("zh")
    expect(dir.targetLanguage).toBe("en")
  })

  test("returns correct Microsoft target codes", () => {
    expect(resolveLanguageDirection("你好", "auto", "zh").microsoftTarget).toBe("en")
    expect(resolveLanguageDirection("hello", "auto", "zh").microsoftTarget).toBe("zh-Hans")
    expect(resolveLanguageDirection("こんにちは", "auto", "zh").microsoftTarget).toBe("zh-Hans")
  })

  test("returns correct DeepL target codes", () => {
    expect(resolveLanguageDirection("안녕", "auto", "zh").deeplTarget).toBe("ZH")
    expect(resolveLanguageDirection("hello", "auto", "ko").deeplTarget).toBe("KO")
  })
})

describe("language and model settings", () => {
  test("parses target language from bare code", () => {
    expect(parseLanguageSpec("zh")).toEqual({ targetLanguage: "zh" })
    expect(parseLanguageSpec("en")).toEqual({ targetLanguage: "en" })
    expect(parseLanguageSpec("ja")).toEqual({ targetLanguage: "ja" })
  })

  test("parses source:target language spec", () => {
    expect(parseLanguageSpec("en:zh")).toEqual({ sourceLanguage: "en", targetLanguage: "zh" })
    expect(parseLanguageSpec("ja:en")).toEqual({ sourceLanguage: "ja", targetLanguage: "en" })
  })

  test("parses auto:zh and :zh syntax", () => {
    expect(parseLanguageSpec("auto:zh")).toEqual({ sourceLanguage: "auto", targetLanguage: "zh" })
    expect(parseLanguageSpec(":zh")).toEqual({ targetLanguage: "zh" })
  })

  test("ignores non-language words as target spec", () => {
    expect(parseLanguageSpec("hello")).toBeNull()
    expect(parseLanguageSpec("xx")).toBeNull()
  })

  test("parses provider configuration rows", () => {
    const rows = [{ id: "a", provider: "llm_custom" }, { id: "b", provider: "openai", apiKey: "openai-key", baseUrl: "https://example.com/v1", model: "model-a" }]
    expect(parseProviderTableRows(JSON.stringify([...rows, { provider: "unknown" }]))).toEqual(rows)
  })

  test("reports missing provider settings", () => {
    expect(getMissingConfiguration("microsoft", DEFAULT_SETTINGS)).toBeNull()
    expect(getMissingConfiguration("deepl", DEFAULT_SETTINGS)).toContain("DeepL API key")
    expect(getMissingConfiguration("openai", { ...DEFAULT_SETTINGS, openaiBaseUrl: "https://example.com/v1" })).toContain("API key")
  })
})

describe("provider requests", () => {
  const originalFetch = global.fetch

  afterEach(() => {
    global.fetch = originalFetch
    jest.useRealTimers()
  })

  test("calls Microsoft no-setup endpoint and parses response", async () => {
    const fetchMock = jest.fn(async () =>
      jsonResponse([
        {
          detectedLanguage: { language: "en" },
          translations: [{ text: "你好" }]
        }
      ])
    )
    global.fetch = fetchMock as typeof fetch

    const result = await translateText("microsoft", {
      text: "hello",
      direction: resolveLanguageDirection("hello", "auto", "zh"),
      settings: DEFAULT_SETTINGS
    })

    const [url, init] = firstFetchCall(fetchMock)
    expect(url).toContain("api.cognitive.microsofttranslator.com/translate")
    expect(headersOf(init)["X-MT-Signature"]).toContain("MSTranslatorAndroidApp::")
    expect(headersOf(init).Authorization).toBeUndefined()
    expect(init.body).toBe(JSON.stringify([{ Text: "hello" }]))
    expect(result.translatedText).toBe("你好")
    expect(result.detectedSourceLanguage).toBe("en")
  })

  test("passes explicit source language to Microsoft endpoint", async () => {
    const fetchMock = jest.fn(async () =>
      jsonResponse([
        {
          translations: [{ text: "world-translated" }]
        }
      ])
    )
    global.fetch = fetchMock as typeof fetch

    const result = await translateText("microsoft", {
      text: "world",
      direction: resolveLanguageDirection("world", "en", "zh"),
      settings: DEFAULT_SETTINGS
    })

    const [url] = firstFetchCall(fetchMock)
    expect(fetchMock).toHaveBeenCalledTimes(1)
    expect(url).toContain("from=en")
    expect(result.translatedText).toBe("world-translated")
  })

  test("calls DeepL free endpoint with auth header and target language", async () => {
    const fetchMock = jest.fn(async () => jsonResponse({ translations: [{ detected_source_language: "EN", text: "你好" }] }))
    global.fetch = fetchMock as typeof fetch

    const result = await translateText("deepl", {
      text: "hello",
      direction: resolveLanguageDirection("hello", "auto", "zh"),
      settings: { ...DEFAULT_SETTINGS, deeplApiKey: "secret" }
    })

    const [url, init] = firstFetchCall(fetchMock)
    expect(url).toBe("https://api-free.deepl.com/v2/translate")
    expect(headersOf(init).Authorization).toBe("DeepL-Auth-Key secret")
    expect(JSON.parse(init.body as string).target_lang).toBe("ZH")
    expect(result.translatedText).toBe("你好")
  })

  test("calls OpenAI-compatible chat completions endpoint", async () => {
    const fetchMock = jest.fn(async () => jsonResponse({ choices: [{ message: { content: "你好" } }] }))
    global.fetch = fetchMock as typeof fetch

    const result = await translateText("llm_custom", {
      text: "hello",
      direction: resolveLanguageDirection("hello", "auto", "zh"),
      settings: { ...DEFAULT_SETTINGS, openaiApiKey: "token", openaiBaseUrl: "https://example.com/v1/", openaiModel: "model-a" }
    })

    const [url, init] = firstFetchCall(fetchMock)
    expect(url).toBe("https://example.com/v1/chat/completions")
    expect(headersOf(init).Authorization).toBe("Bearer token")
    expect(JSON.parse(init.body as string).model).toBe("model-a")
    expect(result.translatedText).toBe("你好")
  })

  test("calls Claude messages endpoint", async () => {
    const fetchMock = jest.fn(async () => jsonResponse({ content: [{ type: "text", text: "你好" }] }))
    global.fetch = fetchMock as typeof fetch

    const result = await translateText("claude", {
      text: "hello",
      direction: resolveLanguageDirection("hello", "auto", "zh"),
      settings: { ...DEFAULT_SETTINGS, openaiApiKey: "token", openaiBaseUrl: "https://api.anthropic.com/v1/", openaiModel: "claude-test" }
    })

    const [url, init] = firstFetchCall(fetchMock)
    expect(url).toBe("https://api.anthropic.com/v1/messages")
    expect(headersOf(init)["x-api-key"]).toBe("token")
    expect(JSON.parse(init.body as string).model).toBe("claude-test")
    expect(result.translatedText).toBe("你好")
  })

  test("calls Youdao no-setup endpoint", async () => {
    const fetchMock = jest.fn(async () => jsonResponse({ translateResult: [[{ tgt: "你好" }]] }))
    global.fetch = fetchMock as typeof fetch

    const result = await translateText("youdao", {
      text: "hello",
      direction: resolveLanguageDirection("hello", "auto", "zh"),
      settings: DEFAULT_SETTINGS
    })

    const [url, init] = firstFetchCall(fetchMock)
    expect(url).toContain("dict.youdao.com/dicttranslate")
    expect(init.method).toBe("POST")
    expect(init.body).toBe("i=hello")
    expect(result.translatedText).toBe("你好")
  })

  test("calls Caiyun no-setup translator endpoint", async () => {
    const fetchMock = jest
      .fn()
      .mockResolvedValueOnce(jsonResponse({}, 204))
      .mockResolvedValueOnce(jsonResponse({ jwt: "jwt-token" }))
      .mockResolvedValueOnce(jsonResponse({}, 204))
      .mockResolvedValueOnce(jsonResponse({ target: caiyunEncrypt("你好"), rc: 0 }))
    global.fetch = fetchMock as typeof fetch

    const direction = resolveLanguageDirection("hello", "auto", "zh")
    const result = await translateText("caiyun", {
      text: "hello",
      direction,
      settings: DEFAULT_SETTINGS
    })

    const [url, init] = fetchMock.mock.calls[3] as [string, RequestInit]
    expect(url).toBe("https://api.interpreter.caiyunai.com/v1/translator")
    expect(headersOf(init)["X-Authorization"]).toContain("token:")
    expect(headersOf(init)["T-Authorization"]).toBe("jwt-token")
    const body = JSON.parse(init.body as string)
    expect(body.source).toBe("hello")
    expect(body.trans_type).toBe("auto2zh")
    expect(body.detect).toBe(true)
    expect(result.translatedText).toBe("你好")
    expect(result.providerName).toBe("Caiyun")
  })

  test("rejects unsupported Caiyun target languages", async () => {
    global.fetch = jest.fn() as typeof fetch

    await expect(
      translateText("caiyun", {
        text: "hello",
        direction: resolveLanguageDirection("hello", "auto", "ja"),
        settings: DEFAULT_SETTINGS
      })
    ).rejects.toThrow("Caiyun only supports Chinese and English target languages.")
    expect(global.fetch).not.toHaveBeenCalled()
  })

  test("surfaces provider failures", async () => {
    global.fetch = jest.fn(async () => jsonResponse({ error: "bad key" }, 403)) as typeof fetch

    await expect(
      translateText("deepl", {
        text: "hello",
        direction: resolveLanguageDirection("hello", "auto", "zh"),
        settings: { ...DEFAULT_SETTINGS, deeplApiKey: "bad" }
      })
    ).rejects.toThrow("403")
  })
})

function sseResponse(chunks: string[]): Response {
  const encoder = new TextEncoder()
  const stream = new ReadableStream({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk))
      }
      controller.close()
    }
  })
  return {
    ok: true,
    status: 200,
    body: stream
  } as unknown as Response
}

describe("streaming translation", () => {
  const originalFetch = global.fetch
  const request = {
    text: "hello",
    direction: resolveLanguageDirection("hello", "auto", "zh"),
    settings: { ...DEFAULT_SETTINGS, openaiBaseUrl: "https://example.com/v1", openaiModel: "model-a", openaiApiKey: "test", requestTimeoutMs: 50 }
  }
  const providers = [
    {
      name: "OpenAI",
      provider: "openai" as const,
      token: (text: string) => `data: ${JSON.stringify({ choices: [{ delta: { content: text } }] })}\n\n`,
      done: "data: [DONE]\n\n"
    },
    {
      name: "Claude",
      provider: "claude" as const,
      token: (text: string) => `data: ${JSON.stringify({ type: "content_block_delta", delta: { type: "text_delta", text } })}\n\n`,
      done: 'event: message_stop\ndata: {"type":"message_stop"}\n\n'
    }
  ]

  afterEach(() => {
    global.fetch = originalFetch
    jest.useRealTimers()
  })

  test.each(providers)("$name streams cumulative text and completes", async ({ provider, token, done }) => {
    const fetchMock = jest.fn(async () => sseResponse([token("你好"), token("世界"), done]))
    global.fetch = fetchMock as typeof fetch
    const parts: string[] = []
    const result = await translateText(provider, request, async text => {
      parts.push(text)
    })

    expect(parts).toEqual(["你好", "你好世界"])
    expect(result.translatedText).toBe("你好世界")
    const [url, init] = firstFetchCall(fetchMock)
    expect(url).toBe(request.settings.openaiBaseUrl + (provider === "claude" ? "/messages" : "/chat/completions"))
    expect(JSON.parse(init.body as string)).toMatchObject({ stream: true, model: "model-a" })
  })

  test("reports error when fetch fails with non-ok status", async () => {
    global.fetch = jest.fn(async () => jsonResponse({ error: "invalid key" }, 401)) as typeof fetch
    await expect(translateText("openai", request, jest.fn())).rejects.toThrow("401")
  })

  test("handles empty SSE stream gracefully", async () => {
    global.fetch = jest.fn(async () => sseResponse([providers[0].done])) as typeof fetch
    await expect(translateText("openai", request, jest.fn())).rejects.toThrow("empty translation")
  })

  test("handles per-chunk timeout in SSE stream", async () => {
    global.fetch = jest.fn(async () => {
      const stream = new ReadableStream({
        start(controller) {
          controller.enqueue(new TextEncoder().encode(providers[0].token("hello")))
        }
      })
      return new Response(stream)
    })
    await expect(translateText("openai", request, jest.fn())).rejects.toMatchObject({ name: "IncompleteTranslationError", partialText: "hello" })
  })

  test.each(providers)("$name awaits progress in order", async ({ provider, token, done }) => {
    global.fetch = jest.fn(async () => sseResponse([token("A") + token("B"), done]))
    const events: string[] = []
    const result = await translateText(provider, request, async value => {
      await new Promise(resolve => setTimeout(resolve, 5))
      events.push(value)
    })
    events.push("done:" + result.translatedText)
    expect(events).toEqual(["A", "AB", "done:AB"])
  })

  test.each(providers)("$name reports async callback rejection and cancels the stream", async ({ provider, token }) => {
    const cancel = jest.fn()
    const body = new ReadableStream({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(token("A") + token("B")))
      },
      cancel
    })
    global.fetch = jest.fn(async () => new Response(body))
    const failure = new Error("Query no longer visible")
    await expect(translateText(provider, request, async () => {
      throw failure
    })).rejects.toBe(failure)
    expect(cancel).toHaveBeenCalledTimes(1)
    expect(body.locked).toBe(false)
  })

  test.each(providers)("$name times out while waiting for headers", async ({ provider }) => {
    jest.useFakeTimers()
    let signal: AbortSignal | null | undefined
    global.fetch = jest.fn((_url, init) => {
      signal = init?.signal
      return new Promise<Response>((_resolve, reject) => {
        signal?.addEventListener("abort", () => reject(new Error("request aborted")), { once: true })
      })
    })
    const pending = expect(translateText(provider, request, jest.fn())).rejects.toThrow("timed out")
    await jest.advanceTimersByTimeAsync(50)
    expect(signal?.aborted).toBe(true)
    await pending
    expect(jest.getTimerCount()).toBe(0)
  })

  test.each(providers)("$name allows continued output beyond the header timeout", async ({ provider, token, done }) => {
    jest.useFakeTimers()
    let controller!: ReadableStreamDefaultController<Uint8Array>
    let signal: AbortSignal | null | undefined
    const body = new ReadableStream<Uint8Array>({
      start(value) {
        controller = value
      }
    })
    global.fetch = jest.fn(async (_url, init) => {
      signal = init?.signal
      return new Response(body)
    })
    const pending = translateText(provider, request, jest.fn())
    for (const value of ["A", "B", "C"]) {
      await jest.advanceTimersByTimeAsync(30)
      controller.enqueue(new TextEncoder().encode(token(value)))
    }
    controller.enqueue(new TextEncoder().encode(done))
    controller.close()
    const result = await pending
    expect(signal?.aborted).toBe(false)
    expect(result.translatedText).toBe("ABC")
    expect(jest.getTimerCount()).toBe(0)
  })

  test.each(["\n\n", ""])("OpenAI rejects a mid-stream error, including trailing data (%j)", async ending => {
    global.fetch = jest.fn(async () =>
      sseResponse([providers[0].token("partial"), `data: ${JSON.stringify({ error: { message: "upstream failed" }, choices: [{ delta: {}, finish_reason: "error" }] })}${ending}`])
    )
    await expect(translateText("openai", request, jest.fn())).rejects.toMatchObject({ name: "IncompleteTranslationError", partialText: "partial" })
  })
})
