// 由调用方取消和“太久没收到下一段”是两种状态。前者不应重试或显示为服务超时。
export function cancelled(): Error {
  const error = new Error("Translation cancelled. / 已取消翻译。")
  error.name = "AbortError"
  return error
}

export async function fetchWithTimeout(url: string, init: RequestInit, timeoutMs: number): Promise<Response> {
  const signal = init.signal
  if (signal?.aborted) throw cancelled()

  const controller = new AbortController()
  const timeoutError = new Error(`Request timed out after ${timeoutMs}ms / 请求超时。`)
  const expire = () => controller.abort(timeoutError)
  const abort = () => controller.abort(cancelled())
  let timer = setTimeout(expire, timeoutMs)
  const cleanup = () => {
    clearTimeout(timer)
    signal?.removeEventListener("abort", abort)
  }
  signal?.addEventListener("abort", abort, { once: true })

  try {
    // 禁止 307/308 把原文、图片或自配凭据原样转给其他站点。
    const response = await fetch(url, { ...init, redirect: "error", signal: controller.signal })
    if (controller.signal.aborted) throw controller.signal.reason
    if (!response.body) {
      cleanup()
      return response
    }

    // fetch 在响应头到达时即完成。读完整个正文前保留超时，活跃的流每段重新计时。
    const reader = response.body.getReader()
    let stopped = false
    const cancelReader = async () => {
      stopped = true
      cleanup()
      await reader.cancel().catch(() => undefined)
      reader.releaseLock()
    }
    const body = new ReadableStream<Uint8Array>({
      start(stream) {
        controller.signal.addEventListener(
          "abort",
          () => {
            stream.error(controller.signal.reason)
            void cancelReader()
          },
          { once: true }
        )
      },
      async pull(stream) {
        try {
          const chunk = await reader.read()
          if (stopped) return
          clearTimeout(timer)
          if (chunk.done) {
            cleanup()
            reader.releaseLock()
            stream.close()
          } else {
            stream.enqueue(chunk.value)
            timer = setTimeout(expire, timeoutMs)
          }
        } catch {
          cleanup()
          stream.error(controller.signal.reason || new Error("Connection interrupted. / 响应中断。"))
        }
      },
      cancel: cancelReader
    })
    return new Response(body, { status: response.status, headers: response.headers })
  } catch {
    cleanup()
    // 原始异常可能含完整 URL、自定义请求头或凭据，不能透给宿主的日志。
    throw controller.signal.reason || new Error("Request failed. Check the network and service address. / 请求失败，请检查网络和服务地址。")
  }
}

export async function checkStatus(response: Response, providerName: string): Promise<void> {
  if (response.ok) return
  await response.body?.cancel().catch(() => undefined)
  const hint = response.status === 429 ? " / 已限流，请稍后重试。" : response.status === 401 || response.status === 403 ? " / 服务拒绝请求。" : " / 请求失败。"
  throw new Error(`${providerName} request failed with HTTP ${response.status}.${hint}`)
}

export async function parseJsonResponse(response: Response, providerName: string): Promise<unknown> {
  await checkStatus(response, providerName)
  const bodyText = await response.text()
  try {
    return JSON.parse(bodyText) as unknown
  } catch {
    // JSON.parse 的错误可能包含上游回显的原文和图片数据。
    throw new Error(`${providerName} returned invalid JSON. / 响应格式异常。`)
  }
}

export function requireString(value: unknown, errorMessage: string): string {
  if (typeof value !== "string" || value.trim() === "") throw new Error(errorMessage)
  return value
}
