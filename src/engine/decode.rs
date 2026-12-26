use super::plain;
use crate::domain::{tr, Request, Settings, Source};
use serde_json::Value;
use std::{borrow::Cow, mem};

#[derive(Clone, Copy, PartialEq)]
enum Protocol {
    Chat,
    Claude,
    DeepL,
    Microsoft,
    Youdao,
    Caiyun,
}

impl Protocol {
    // 只有模型会流式返回，也只有模型会在正文前夹带思考块。
    fn model(self) -> bool {
        matches!(self, Self::Chat | Self::Claude)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Wire {
    Undecided,
    Json,
    Events,
}

pub struct Decoder {
    protocol: Protocol,
    zh: bool,
    word: bool,
    protected: bool,
    line_breaks: Vec<String>,
    limit: usize,
    received: usize,
    wire: Wire,
    // JSON 暂存整个响应；SSE 只保留当前未结束的一行和一个事件。
    pending: String,
    skip_lf: bool,
    data: String,
    event_error: bool,
    output: String,
    complete: bool,
    pub(crate) limit_reached: bool,
}

impl Decoder {
    pub(super) fn new(p: &Source, s: &Settings, r: &Request) -> Self {
        let protocol = match p.provider.as_str() {
            "claude" => Protocol::Claude,
            "deepl" => Protocol::DeepL,
            "microsoft" => Protocol::Microsoft,
            "youdao" => Protocol::Youdao,
            "caiyun" => Protocol::Caiyun,
            _ => Protocol::Chat,
        };
        let word = p.index() && r.purpose == "word" && r.word_offset.is_some();
        let limit = if !protocol.model() {
            512 * 1024
        } else if word {
            2 * 1024 * 1024
        } else {
            5 * 1024 * 1024
        };
        Self {
            protocol,
            zh: s.zh,
            word,
            protected: r.text.contains("[[LX"),
            line_breaks: if protocol == Protocol::Youdao {
                plain::line_breaks(&r.text)
            } else {
                Vec::new()
            },
            limit,
            received: 0,
            wire: Wire::Undecided,
            pending: String::new(),
            skip_lf: false,
            data: String::new(),
            event_error: false,
            output: String::new(),
            complete: false,
            limit_reached: false,
        }
    }

    pub(super) fn limit(&self) -> usize {
        self.limit
    }

    pub fn push(&mut self, mut text: &str) -> Result<(), String> {
        if text.len() > self.limit - self.received {
            self.limit_reached = true;
            return Err(tr(self.zh, "响应超过大小上限。", "Response size limit exceeded.").into());
        }
        self.received += text.len();
        if self.wire == Wire::Undecided {
            // 自配端点可能忽略 stream 并直接给普通 JSON，不能因此再提交原文。
            text = text.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\u{feff}');
            if text.is_empty() {
                return Ok(());
            }
            self.wire = if text.starts_with('{') || !self.protocol.model() {
                Wire::Json
            } else {
                Wire::Events
            };
        }
        if self.wire == Wire::Json {
            self.pending.push_str(text);
            return Ok(());
        }
        while !text.is_empty() {
            // CR 自身即可结束一行；跨分片的 CRLF 只能算一次。
            if self.skip_lf {
                text = text.strip_prefix('\n').unwrap_or(text);
                self.skip_lf = false;
            }
            let Some(end) = text.find(['\r', '\n']) else {
                self.pending.push_str(text);
                break;
            };
            self.pending.push_str(&text[..end]);
            self.skip_lf = text.as_bytes()[end] == b'\r';
            text = &text[end + 1..];
            self.line()?;
        }
        Ok(())
    }

    fn line(&mut self) -> Result<(), String> {
        if self.pending.is_empty() {
            return self.event();
        }
        let (key, value) = self.pending.split_once(':').unwrap_or((&self.pending, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match key {
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "event" => self.event_error = value.trim() == "error",
            _ => {}
        }
        self.pending.clear();
        Ok(())
    }

    fn event(&mut self) -> Result<(), String> {
        if self.event_error {
            return Err(self.service_error());
        }
        if self.data.is_empty() {
            return Ok(());
        }
        let mut data = mem::take(&mut self.data);
        let result = match data.trim() {
            "" => Ok(()),
            "[DONE]" if self.protocol == Protocol::Chat => {
                self.complete = true;
                Ok(())
            }
            payload => self.consume(payload, true),
        };
        data.clear();
        self.data = data;
        result
    }

    fn service_error(&self) -> String {
        // 错误对象、解析异常和停止原因均可能回显正文、图片或自配请求头。
        tr(
            self.zh,
            "服务返回错误，请检查服务和模型配置。",
            "Service error. Check the service and model settings.",
        )
        .into()
    }

    fn no_text(&self) -> String {
        tr(self.zh, "未返回译文。", "No translation returned.").into()
    }

    fn incomplete(&self) -> String {
        tr(self.zh, "译文不完整：返回的正文格式异常。", "Translation incomplete: invalid content.").into()
    }

    fn chat_text<'a>(&self, message: &'a Value) -> Result<Cow<'a, str>, String> {
        if !message.is_null() && !message.is_object() {
            return Err(self.incomplete());
        }
        if !message["refusal"].is_null() && message["refusal"] != "" {
            return Err(tr(self.zh, "模型未接受这次翻译。", "The model declined this translation.").into());
        }
        match &message["content"] {
            Value::Null => Ok(Cow::Borrowed("")),
            Value::String(s) => Ok(Cow::Borrowed(s)),
            // 有些兼容端点把一段文字拆成多个 text 部件。不能跳过其中一段再拼成“完整译文”。
            Value::Array(parts) => {
                let mut text = String::new();
                for part in parts {
                    let piece = match part["type"].as_str() {
                        Some("text" | "output_text") => part["text"].as_str(),
                        _ => part.as_str(),
                    };
                    text.push_str(piece.ok_or_else(|| self.incomplete())?);
                }
                Ok(Cow::Owned(text))
            }
            _ => Err(self.incomplete()),
        }
    }

    fn append(&mut self, text: &str) -> Result<(), String> {
        if self.complete && !text.is_empty() {
            return Err(tr(self.zh, "响应结束后又收到正文，未合并。", "Unexpected text after completion.").into());
        }
        self.output.push_str(text);
        Ok(())
    }

    fn consume(&mut self, payload: &str, stream: bool) -> Result<(), String> {
        let doc: Value = serde_json::from_str(payload).map_err(|_| {
            if stream {
                tr(self.zh, "流式数据格式异常。", "Invalid stream data.")
            } else {
                tr(self.zh, "响应格式异常。", "Invalid JSON response.")
            }
        })?;
        // 微软成功时返回数组，其余服务都返回对象。
        let shaped = doc.is_object() || self.protocol == Protocol::Microsoft;
        if !shaped || !doc["error"].is_null() || doc["type"] == "error" {
            return Err(self.service_error());
        }
        let mut reason = None;
        match self.protocol {
            Protocol::DeepL => {
                if let Some(text) = doc["translations"][0]["text"].as_str() {
                    self.output.push_str(text);
                }
            }
            Protocol::Microsoft => self.output = plain::microsoft_text(&doc).ok_or_else(|| self.no_text())?,
            Protocol::Youdao => {
                if !doc["errorCode"].is_null() && doc["errorCode"] != 0 && doc["errorCode"] != "0" {
                    return Err(self.service_error());
                }
                self.output = plain::youdao_text(&doc, &self.line_breaks).ok_or_else(|| self.no_text())?;
            }
            Protocol::Caiyun => self.output = plain::caiyun_text(&doc).ok_or_else(|| self.no_text())?,
            Protocol::Chat => {
                // 只读第一条候选，允许不带正文的角色、用量和结束事件。
                let choice = doc["choices"].as_array().and_then(|choices| {
                    choices.iter().find(|v| v["index"].is_null() || v["index"] == 0)
                }).unwrap_or(&Value::Null);
                if stream {
                    let piece = self.chat_text(&choice["delta"])?;
                    self.append(&piece)?;
                }
                // 兼容网关可能用 message 而非 delta 返回整段快照。只补相同前缀之后的新内容。
                let snapshot = self.chat_text(&choice["message"])?;
                if !snapshot.is_empty() {
                    let tail = snapshot.strip_prefix(&self.output).ok_or_else(|| self.incomplete())?;
                    self.append(tail)?;
                }
                if !choice["finish_reason"].is_null() && !choice["finish_reason"].is_string() {
                    return Err(self.incomplete());
                }
                reason = choice["finish_reason"].as_str();
            }
            Protocol::Claude if stream => {
                let delta = &doc["delta"];
                let block = &doc["content_block"];
                match doc["type"].as_str() {
                    Some("content_block_start") if block["type"] == "text" => {
                        self.append(block["text"].as_str().ok_or_else(|| self.incomplete())?)?;
                    }
                    Some("content_block_delta") if delta["type"] == "text_delta" => {
                        self.append(delta["text"].as_str().ok_or_else(|| self.incomplete())?)?;
                    }
                    Some("message_stop") => self.complete = true,
                    _ => {}
                }
                reason = delta["stop_reason"].as_str();
            }
            Protocol::Claude => {
                if let Some(parts) = doc["content"].as_array() {
                    for part in parts.iter().filter(|part| part["type"] == "text") {
                        self.append(part["text"].as_str().ok_or_else(|| self.incomplete())?)?;
                    }
                }
                reason = doc["stop_reason"].as_str();
            }
        }
        // 终止事件可能和最后一段正文同包。先保存片段，再决定是否允许当作译文。
        match reason {
            Some("stop" | "end_turn" | "stop_sequence") => self.complete = true,
            Some("length" | "max_tokens" | "model_context_window_exceeded") => {
                self.limit_reached = true;
                return Err(tr(
                    self.zh,
                    "译文不完整：达到输出长度上限。",
                    "Translation incomplete: output limit reached.",
                )
                .into())
            }
            Some("") | None => {}
            Some(_) => {
                return Err(tr(
                    self.zh,
                    "译文不完整：模型提前停止。",
                    "Translation incomplete: model stopped early.",
                )
                .into())
            }
        }
        if !stream {
            self.complete = true;
        }
        Ok(())
    }

    // 仍含段落和格式标记，须经 Packet 还原，不能直接用于界面或中断片段。
    pub(crate) fn visible(&self) -> &str {
        if !self.protocol.model() {
            return &self.output;
        }
        // 部分兼容模型还会把思考块写在正文前。开标签和闭标签都可能跨包。
        let mut text = self.output.as_str();
        loop {
            let start = text.trim_start();
            if "<think>".starts_with(start) {
                return "";
            }
            if !start.starts_with("<think>") {
                return text;
            }
            let Some((_, rest)) = start.split_once("</think>") else {
                return "";
            };
            text = rest.trim_start();
        }
    }

    pub fn partial(&self) -> String {
        if self.word || self.protected {
            return String::new();
        }
        let text = self.visible();
        if text.contains("[[LX") {
            return String::new();
        }
        for suffix in ["[[L", "[[", "["] {
            if let Some(prefix) = text.strip_suffix(suffix) {
                return prefix.to_owned();
            }
        }
        text.to_owned()
    }

    pub fn finish(&mut self) -> Result<String, String> {
        match self.wire {
            Wire::Undecided => return Err(tr(self.zh, "未返回响应正文。", "Empty response.").into()),
            Wire::Json => {
                let payload = mem::take(&mut self.pending);
                self.consume(&payload, false)?;
            }
            Wire::Events => {
                if !self.pending.is_empty() {
                    self.line()?;
                }
                self.event()?;
            }
        }
        if !self.complete {
            return Err(tr(
                self.zh,
                "译文不完整：未收到结束标记。",
                "Translation incomplete: no completion marker.",
            )
            .into());
        }
        let text = self.visible();
        if text.trim().is_empty() {
            return Err(self.no_text());
        }
        if self.word {
            let error = tr(self.zh, "无法定位所选词的译文。", "Word alignment unavailable.");
            let text = crate::text::canonical_markers(text, false);
            let (_, tail) = text.split_once("[[LX1]]").ok_or(error)?;
            let (word, _) = tail.split_once("[[LX2]]").ok_or(error)?;
            if text.matches("[[LX").count() != 2 || word.trim().is_empty() {
                return Err(error.into());
            }
            return Ok(word.trim().to_owned());
        }
        // 正文自带的保护标记由文本层按段身份回填；拒绝模型凭空生成的控制标记。
        if !self.protected && text.contains("[[LX") {
            return Err(
                tr(self.zh, "译文包含意外的内部标记。", "Unexpected markers in the translation.").into()
            );
        }
        Ok(text.to_owned())
    }
}
