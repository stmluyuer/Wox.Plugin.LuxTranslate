mod decode;
mod plain;
mod prompt;

pub use decode::Decoder;
pub use plain::{caiyun_login, caiyun_token};

use crate::domain::{tr, Request, Settings, Source};
use serde_json::{json, Value};
use url::{Position, Url};
use wox_plugin::StartHttpRequestOption;

// const INDEX: &str = "https://index-translate.bilibili.com/v1/chat/completions";
const DEEPL: &str = "https://api-free.deepl.com/v2/translate";

fn field<'a>(p: &'a Source, key: &str) -> &'a str {
    p.row[key].as_str().unwrap_or_default().trim()
}

// 授权展示和发送共用同一解析结果；展示时不带路径、查询参数或用户信息。
fn endpoint(p: &Source) -> Result<Url, &'static str> {
    let invalid = "Invalid model base URL. / 模型接口地址无效。";
    let fixed = match p.provider.as_str() {
        // "index9" | "index35" => INDEX,
        "deepl" => DEEPL,
        "microsoft" => plain::MICROSOFT,
        "youdao" => plain::YOUDAO,
        "caiyun" => plain::CAIYUN,
        _ => "",
    };
    if !fixed.is_empty() {
        return Url::parse(fixed).map_err(|_| invalid);
    }
    if !p.model() {
        return Err("Unsupported provider. / 不支持此翻译源。");
    }
    let mut url = Url::parse(field(p, "baseUrl")).map_err(|_| invalid)?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid);
    }
    let claude = p.provider == "claude";
    let route = if claude { "/messages" } else { "/chat/completions" };
    let path = url.path().trim_end_matches('/');
    // 设置里常见的是文档里的完整端点，不能再拼第二遍。代理的版本、前缀和查询参数原样保留。
    let path = if path.ends_with(route) {
        path.to_owned()
    } else if path.ends_with("/v1/responses") || path.ends_with("/chat/completions")
        || path.ends_with("/v1/messages")
    {
        return Err("Endpoint does not match the selected protocol. / 端点与所选协议不匹配。");
    } else if path.is_empty() && matches!((url.host_str(), claude),
        (Some("api.openai.com"), false) | (Some("api.anthropic.com"), true))
    {
        format!("/v1{route}")
    } else {
        format!("{path}{route}")
    };
    url.set_path(&path);
    Ok(url)
}

pub fn host(p: &Source) -> Result<String, String> {
    let url = endpoint(p)?;
    Ok(url[Position::BeforeHost..Position::AfterPort].to_owned())
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::String(s) => s.trim().parse().ok(),
        _ => value.as_f64(),
    }
}

fn blank(value: &Value) -> bool {
    value.is_null() || value.as_str().is_some_and(|s| s.trim().is_empty())
}

pub fn idle_ms(p: &Source, s: &Settings) -> Result<i32, String> {
    let row = &p.row["requestTimeoutMs"];
    let ms =
        if p.model() && !blank(row) { number(row).unwrap_or_default() } else { f64::from(s.timeout_ms) };
    if !(1.0..=f64::from(i32::MAX)).contains(&ms) || ms.fract() != 0.0 {
        return Err(tr(
            s.zh,
            "请求超时须为 1 到 2147483647 毫秒的整数。",
            "Request timeout must be an integer between 1 and 2147483647 ms.",
        )
        .into());
    }
    Ok(ms as i32)
}

fn validate_model(p: &Source, zh: bool) -> Result<(), String> {
    let model = field(p, "model");
    if model.is_empty() {
        return Err(tr(zh, "请填写模型名称。", "Enter a model name.").into());
    }
    let temp = &p.row["temperature"];
    let max = if p.provider == "claude" { 1.0 } else { 2.0 };
    if !blank(temp) && !number(temp).is_some_and(|n| (0.0..=max).contains(&n)) {
        return Err(tr(
            zh,
            "温度范围：Claude 为 0–1，其余为 0–2；留空使用模型默认。",
            "Use temperature 0–1 for Claude, 0–2 otherwise, or leave it blank.",
        )
        .into());
    }
    let effort = field(p, "reasoningEffort");
    if !blank(&p.row["reasoningEffort"]) {
        if !matches!(effort, "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max") {
            return Err(tr(
                zh,
                "请选择有效的推理强度或模型默认。",
                "Choose a valid reasoning effort or Model default.",
            )
            .into());
        }
        if !matches!(p.provider.as_str(), "openai" | "llm_custom") {
            return Err(tr(
                zh,
                "Claude 和 DeepSeek 的推理强度请选模型默认。",
                "Set reasoning effort to Model default for Claude and DeepSeek.",
            )
            .into());
        }
    }
    // 仅按明确的模型族限制采样参数，不给自配的同名模型套用厂商规则。
    let name = model.to_ascii_lowercase();
    if p.provider == "openai" && (name == "gpt-6" || name.starts_with("gpt-6.") || name.starts_with("gpt-6-"))
    {
        let required = ["gpt-6-astra", "gpt-6.1-sol"].iter().any(|prefix| {
            name.strip_prefix(*prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        });
        if required && effort == "none" {
            return Err(tr(
                zh,
                "此模型不支持关闭推理，请选 low 或模型默认。",
                "This model requires reasoning. Choose low or Model default.",
            )
            .into());
        }
        if !blank(temp) && effort != "none" {
            return Err(tr(
                zh,
                "启用推理或使用默认推理强度时，请将温度留空。",
                "Leave temperature blank with reasoning enabled or at its default.",
            )
            .into());
        }
    }
    Ok(())
}

fn destination(p: &Source, s: &Settings) -> Result<Url, String> {
    if p.model() && field(p, "baseUrl").is_empty() {
        return Err(tr(s.zh, "请填写模型接口地址。", "Enter a model base URL.").into());
    }
    let url = endpoint(p)?;
    if p.model() || p.provider == "deepl" {
        let key = if p.model() { field(p, "apiKey") } else { s.deepl_key.trim() };
        if key.is_empty() || key.chars().any(char::is_control) {
            return Err(tr(
                s.zh,
                "请为此来源填写有效的 API 密钥。",
                "Enter a valid API key for this provider.",
            )
            .into());
        }
    }
    idle_ms(p, s)?;
    if p.model() {
        validate_model(p, s.zh)?;
    }
    Ok(url)
}

pub fn validate(p: &Source, s: &Settings) -> Result<(), String> {
    destination(p, s).map(|_| ())
}

fn image_part(mime: &str, data: &str, claude: bool) -> Value {
    if claude {
        json!({"type":"image", "source":{"type":"base64", "media_type":mime, "data":data}})
    } else {
        let mut part = json!({"type":"image_url", "image_url":{}});
        part["image_url"]["url"] = Value::String(format!("data:{mime};base64,{data}"));
        part
    }
}

fn model_body(p: &Source, s: &Settings, r: &Request, analysis: bool) -> Result<Value, String> {
    /* 暂停内置 Index 协议；通用约束由 prompt::translation 统一生成。
    if matches!(p.provider.as_str(), "index9" | "index35") {
        let model = if p.provider == "index9" { "Index-Translate-9B" } else { "Index-Translate-35B-A3B" };
        let mut body = json!({
            "model":model, "messages":[{"role":"user"}], "temperature":0, "max_tokens":4096,
            "chat_template_kwargs":{"enable_thinking":false}, "stream":true
        });
        body["messages"][0]["content"] = if let Some((mime, data)) = &r.image {
            Value::Array(vec![
                json!({"type":"text", "text":prompt::translation(r)}),
                image_part(mime, data, false),
            ])
        } else {
            Value::String(format!("{}\n\n【源文】\n{}", prompt::translation(r), r.text))
        };
        return Ok(body);
    }
    */

    let claude = p.provider == "claude";
    let system = if analysis { prompt::analysis(r, s)? } else { prompt::translation(r) };
    let model = field(p, "model");
    let mut body = if claude {
        json!({"model":model, "system":system, "messages":[{"role":"user"}], "max_tokens":2048, "stream":true})
    } else {
        json!({"model":model, "messages":[{"role":"system","content":system}, {"role":"user"}], "stream":true})
    };
    // 消息骨架先建好，再移入图像内容，避免 JSON 宏复制整个 Base64 数组。
    body["messages"][usize::from(!claude)]["content"] = if let Some((mime, data)) = &r.image {
        Value::Array(vec![
            image_part(mime, data, claude),
            json!({"type":"text","text":"Translate the visible text in this image."}),
        ])
    } else if r.task == "review" {
        Value::String(json!({"原文":r.text,"候选译文":r.candidate}).to_string())
    } else {
        Value::String(r.text.clone())
    };
    if let Some(temp) = number(&p.row["temperature"]) {
        body["temperature"] = json!(temp);
    }
    let effort = field(p, "reasoningEffort");
    if !effort.is_empty() {
        body["reasoning_effort"] = json!(effort);
    }
    Ok(body)
}

// jwt 仅彩云使用，其他来源传空串。
pub fn build(
    p: &Source,
    s: &Settings,
    r: &Request,
    jwt: &str,
) -> Result<(StartHttpRequestOption, Decoder), String> {
    let url = destination(p, s)?;
    let analysis = !matches!(r.task.as_str(), "" | "translate" | "write");
    if analysis
        && (!p.model() || r.image.is_some() || !matches!(r.task.as_str(), "word" | "explain" | "review"))
    {
        return Err(tr(s.zh, "请选择支持文字解读的模型。", "Choose a text analysis model.").into());
    }
    if r.task == "review" && r.candidate.trim().is_empty() {
        return Err(tr(s.zh, "请提供要核对的候选译文。", "Provide a translation to review.").into());
    }
    if !prompt::valid_direction(r) {
        return Err(tr(s.zh, "请选择支持的语言方向。", "Choose a supported language pair.").into());
    }
    if let Some((mime, data)) = &r.image {
        if !p.images() {
            return Err(tr(s.zh, "请选择支持图片的模型。", "Choose an image-capable model.").into());
        }
        if !matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/webp") || data.is_empty() {
            return Err(
                tr(s.zh, "请选择 PNG、JPEG 或 WebP 图片。", "Choose a PNG, JPEG or WebP image.").into()
            );
        }
    } else if r.text.trim().is_empty() {
        return Err(tr(s.zh, "原文不能为空。", "Source cannot be empty.").into());
    }
    if !p.model() && (!r.references.is_empty() || !r.terms.is_empty() || !r.tone.is_empty()) {
        return Err(tr(
            s.zh,
            "使用参考、术语或语气时请选择模型翻译。",
            "Choose a model for context, terminology or tone.",
        )
        .into());
    }
    let decoder = Decoder::new(p, s, r);
    let start = if p.keyless() {
        plain::request(p, r, jwt)
    } else {
        StartHttpRequestOption::new(url.as_str()).header("Content-Type", "application/json")
    };
    let mut option = start
        .method("POST")
        .follow_redirects(false)
        .max_response_bytes(decoder.limit() as i64)
        // 宿主此处是整个请求的时限，不能把每次收包重置的空闲期填进来。
        .timeout_ms(300_000);
    if p.keyless() {
        return Ok((option, decoder));
    }
    let body = if p.provider == "deepl" {
        option = option.header("Authorization", format!("DeepL-Auth-Key {}", s.deepl_key.trim()));
        let target = if r.to == "en" { "EN-US".into() } else { r.to.to_ascii_uppercase() };
        let mut body = json!({"text":[r.text], "target_lang":target});
        if r.from != "auto" {
            body["source_lang"] = json!(r.from.to_ascii_uppercase());
        }
        body
    } else {
        option = if p.provider == "claude" {
            option.header("x-api-key", field(p, "apiKey")).header("anthropic-version", "2023-06-01")
        } else {
            option.header("Authorization", format!("Bearer {}", field(p, "apiKey")))
        };
        model_body(p, s, r, analysis)?
    };
    Ok((option.body(body.to_string()), decoder))
}
