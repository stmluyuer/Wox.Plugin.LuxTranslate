import { Context, PluginInitParams, Query, Result } from "@wox-launcher/wox-plugin"
import { plugin } from "../index"
import * as translate from "../translate"
import { translationSources } from "../catalog"
import { originFor } from "../notebook"

const ctx = {} as Context

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(done => {
    resolve = done
  })
  return { promise, resolve }
}

function createHost(selected = "model_openai") {
  const registered = deferred()
  const settings: Record<string, string> = {
    lux3_visible_providers: selected,
    lux3_history_limit: "10",
    lux3_llm_provider_table: JSON.stringify([{ id: "model_openai", provider: "openai", name: "OpenAI", model: "test-model", baseUrl: "https://example.invalid/v1", apiKey: "offline-test" }])
  }
  const visible: Result[] = []
  const cached = new Map<string, Result>()
  const api = {
    OnSettingChanged: jest.fn(async () => undefined),
    OnUnload: jest.fn(async () => undefined),
    OnLeavePluginQuery: jest.fn(async () => undefined),
    OnGetDynamicSetting: jest.fn(async () => undefined),
    GetSetting: jest.fn(async (_ctx: Context, key: string) => key === "lux3_text_access"
      ? JSON.stringify(translationSources({ ...translate.DEFAULT_SETTINGS, providerRows: JSON.parse(settings.lux3_llm_provider_table) }).map(originFor))
      : settings[key] || ""),
    GetTranslation: jest.fn(async (_ctx: Context, key: string) => (key === "language_probe" ? "en" : key)),
    SaveSetting: jest.fn(async (_ctx: Context, key: string, value: string) => {
      settings[key] = value
    }),
    Log: jest.fn(async () => undefined),
    PushResults: jest.fn(async (_ctx: Context, _query: Query, results: Result[]) => {
      // 复现 Wox 2.4.9：核心发全量缓存快照，界面继续追加。第二次推送就会复制旧行。
      for (const result of results) cached.set(result.Id as string, { ...result })
      visible.push(...Array.from(cached.values()).map(result => ({ ...result })))
      registered.resolve()
      return true
    }),
    UpdateResult: jest.fn(async (_ctx: Context, result: Partial<Result>) => {
      const index = visible.findIndex(row => row.Id === result.Id)
      if (index < 0) return false
      visible[index] = { ...visible[index], ...result }
      cached.set(result.Id as string, visible[index])
      return true
    })
  }
  const query = () => plugin.query(ctx, { Id: "query-one", SessionId: "session-one", Type: "input", Search: "hello" } as unknown as Query)
  return { api, settings, visible, registered, query }
}

beforeEach(() => {
  jest.spyOn(global, "fetch").mockRejectedValue(new Error("Unexpected network request"))
})

afterEach(() => jest.restoreAllMocks())

test("streaming keeps one row from placeholder through throttled updates and final return", async () => {
  const ready = deferred()
  const h = createHost()
  jest.spyOn(translate, "translateText").mockImplementation(async (_provider, _request, onProgress) => {
    await ready.promise
    await onProgress?.("A")
    await onProgress?.("AB")
    return { translatedText: "AB", providerName: "OpenAI" }
  })
  jest.spyOn(Date, "now").mockReturnValue(1000)
  await plugin.init(ctx, { API: h.api } as unknown as PluginInitParams)
  const pending = h.query()
  await h.registered.promise
  const id = h.visible[0].Id
  expect(h.visible[0].Title).toContain("Translating…")
  ready.resolve()
  const response = await pending
  expect(h.api.PushResults).toHaveBeenCalledTimes(1)
  expect(h.api.UpdateResult).toHaveBeenCalledTimes(2)
  expect(response.Results).toHaveLength(1)
  expect(h.visible).toHaveLength(1)
  expect(response.Results[0]).toMatchObject({ Id: id, Title: "AB" })
  expect(h.visible[0]).toEqual(response.Results[0])
  expect(h.api.SaveSetting).toHaveBeenCalledWith(ctx, "lux3_history", expect.stringContaining('"text":"AB"'), false)
})

test("fast results and failures replace their rows while a slow model is still running", async () => {
  const ready = deferred()
  const fastRows = deferred()
  const h = createHost("microsoft,youdao,model_openai")
  const update = h.api.UpdateResult.getMockImplementation()!
  let fastCompleted = 0
  h.api.UpdateResult.mockImplementation(async (context, result) => {
    const accepted = await update(context, result)
    if (result.Actions?.length && ++fastCompleted === 2) fastRows.resolve()
    return accepted
  })
  jest.spyOn(translate, "translateText").mockImplementation(async (provider, _request, onProgress) => {
    if (provider === "microsoft") return { translatedText: "你好", providerName: "Microsoft" }
    if (provider === "youdao") throw new Error("offline provider failure")
    await ready.promise
    await onProgress?.("您好")
    return { translatedText: "您好", providerName: "OpenAI" }
  })
  await plugin.init(ctx, { API: h.api } as unknown as PluginInitParams)
  const pending = h.query()
  try {
    await fastRows.promise
    expect(h.visible).toHaveLength(3)
    expect(h.visible[0].Title).toBe("你好")
    expect(h.visible[1].Title).toBe("Alternative · No complete result. Check your connection or provider.")
    expect(h.visible[2].Title).toContain("Translating…")
  } finally {
    ready.resolve()
  }
  const response = await pending
  expect(h.api.PushResults).toHaveBeenCalledTimes(1)
  expect(response.Results).toHaveLength(3)
  expect(h.visible).toHaveLength(3)
  expect(new Set(h.visible.map(result => result.Id)).size).toBe(3)
  expect(h.visible).toEqual(response.Results)
  expect(h.visible.every(result => !result.Title.includes("Translating…"))).toBe(true)
})

test("missing configuration updates its original row without a request", async () => {
  const h = createHost()
  h.settings.lux3_llm_provider_table = JSON.stringify([{ id: "model_openai", provider: "openai", name: "OpenAI" }])
  const request = jest.spyOn(translate, "translateText")
  await plugin.init(ctx, { API: h.api } as unknown as PluginInitParams)
  const response = await h.query()
  expect(request).not.toHaveBeenCalled()
  expect(h.api.PushResults).toHaveBeenCalledTimes(1)
  expect(h.visible).toHaveLength(1)
  expect(h.visible).toEqual(response.Results)
  expect(h.visible[0].Title).toMatch(/base url.*required/i)
})
