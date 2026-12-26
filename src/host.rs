use crate::{domain::*, engine, App};
use serde_json::{json, Value};
use wox_plugin::*;

pub fn notice(c: &Context, message: impl Into<String>) {
    WoxApi.show_toast_msg(c, ShowToastMsgOption::new(message).title("LuxTranslate"));
}

pub fn copy(c: &Context, text: &str) {
    WoxApi.copy(c, CopyParams::text(text));
}

pub fn manual_copy(platform: &str) -> bool {
    platform.is_empty()
}

pub fn clipboard_mark(c: &Context, platform: &str) -> Option<String> {
    if manual_copy(platform) {
        return None;
    }
    let mark = WoxApi.get_clipboard_revision(c, GetClipboardRevisionOption::default());
    (mark.success && mark.supported && !mark.revision.is_empty()).then_some(mark.revision)
}

pub fn guarded_copy(c: &Context, revision: Option<&str>, text: &str) -> CopyIfUnchangedStatus {
    let Some(token) = revision else {
        return CopyIfUnchangedStatus::SkippedUnsupported;
    };
    let result = WoxApi.copy_if_unchanged(c, CopyIfUnchangedOption::new(token, CopyParams::text(text)));
    if result.written {
        CopyIfUnchangedStatus::Written
    } else if result.status == CopyIfUnchangedStatus::SkippedChanged {
        CopyIfUnchangedStatus::SkippedChanged
    } else {
        CopyIfUnchangedStatus::Failed
    }
}

fn hosts(sources: &[Source]) -> Result<Vec<String>, String> {
    let mut hosts = Vec::new();
    for source in sources.iter().filter(|p| p.general()) {
        let host = engine::host(source)?;
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    Ok(hosts)
}

pub fn connected(c: &Context, sources: &[Source]) -> bool {
    let Ok(names) = hosts(sources) else {
        return false;
    };
    if names.is_empty() {
        return true;
    }
    network_hosts(c, sources).is_some_and(|allowed| names.iter().all(|h| allowed.contains(h)))
}

// 发送范围页一次读取许可，避免为表格里每个自配模型重复跨越 WASM 边界。
pub fn network_hosts(c: &Context, sources: &[Source]) -> Option<Vec<String>> {
    if !sources.iter().any(Source::general) {
        return Some(Vec::new());
    }
    let grants = WoxApi.list_network_permissions(c, ListNetworkPermissionsOption::default());
    if !grants.success {
        return None;
    }
    let mut allowed = grants.manifest_hosts;
    allowed.extend(grants.granted_hosts);
    Some(allowed)
}

// 只从操作/表单调用，不能把普通 Query 或网络事件当成新的用户授权。
pub fn authorize(c: &Context, sources: &[Source], zh: bool) -> Result<(), String> {
    let names = hosts(sources)?;
    if names.is_empty() {
        return Ok(());
    }
    let opt = NetworkPermissionRequestOption::new(names).with_reason(tr(
        zh,
        "连接所选翻译模型的服务地址",
        "Connect to the selected translation service",
    ));
    let grants = WoxApi.request_network_permission(c, opt);
    if grants.success && grants.denied_hosts.is_empty() {
        Ok(())
    } else {
        Err(tr(zh, "未获所选地址的联网权限，未发送。", "Network access denied. Nothing sent.").into())
    }
}

// 只随本次任务移动，不存到来源配置、译文、历史或重试快照里。
pub struct Once {
    id: String,
    origin: String,
}

impl Once {
    fn for_source(p: &Source) -> Self {
        Self { id: p.id.clone(), origin: p.origin.clone() }
    }

    pub fn covers(&self, p: &Source) -> bool {
        self.id == p.id && self.origin == p.origin
    }
}

impl App {
    fn approve_hosts(&mut self, c: &Context, sources: &[Source]) -> Result<(), String> {
        let latest = self.catalog.load(c)?;
        for source in sources {
            let Some(current) = latest.source(&source.id).filter(|p| p.origin == source.origin) else {
                return Err(tr(
                    latest.zh,
                    "服务地址或模型已变，请重新选择",
                    "Provider changed. Choose again.",
                )
                .into());
            };
            engine::validate(current, &latest)?;
        }
        authorize(c, sources, latest.zh)
    }

    pub fn permit_once(&mut self, c: &Context, p: &Source) -> Result<Once, String> {
        self.approve_hosts(c, std::slice::from_ref(p))?;
        Ok(Once::for_source(p))
    }

    pub fn permit_each_once(&mut self, c: &Context, sources: &[Source]) -> Result<Vec<Once>, String> {
        self.approve_hosts(c, sources)?;
        Ok(sources.iter().map(Once::for_source).collect())
    }

    pub fn permit(&mut self, c: &Context, sources: &[Source]) -> Result<(), String> {
        self.approve_hosts(c, sources)?;
        if sources.iter().any(|p| !self.book.ok(p)) {
            self.book.allow(c, sources)?;
        }
        Ok(())
    }

    pub fn stop_voice(&mut self, c: &Context) {
        if !self.speech.is_empty() {
            WoxApi.stop_speech(c, StopSpeechOption::task(std::mem::take(&mut self.speech)));
        }
    }

    pub fn speak(&mut self, c: &Context, text: &str, lang: &str) -> Result<(), String> {
        let settings = self.catalog.load(c)?;
        if !settings.speech {
            return Ok(());
        }
        let zh = settings.zh;
        let language = if lang == "auto" { crate::text::detect_language(text) } else { lang };
        let list = WoxApi.list_speech_voices(c, ListSpeechVoicesOption::all());
        let msg = tr(zh, "没有可用的朗读声音", "No compatible speech voice");
        if !list.success || !list.supported {
            return Err(msg.into());
        }
        let voice = list
            .voices
            .iter()
            .filter(|voice| {
                voice.language.split(['-', '_']).next().is_some_and(|v| v.eq_ignore_ascii_case(language))
            })
            .max_by_key(|voice| voice.is_default)
            .ok_or_else(|| msg.to_owned())?;
        self.stop_voice(c);
        let option = SpeakTextOption::new(text).language(&voice.language).voice(&voice.id);
        let result = WoxApi.speak_text(
            c,
            option,
            Some(Box::new(move |cx, _, ev| {
                if ev.event_type.is_terminal() {
                    crate::with_app(|app| {
                        if app.speech == ev.task_id {
                            app.speech.clear();
                            if ev.event_type == SpeechEventType::Failed {
                                notice(cx, msg);
                            }
                        }
                    });
                }
            })),
        );
        if !result.success {
            return Err(msg.into());
        }
        self.speech = result.task_id;
        Ok(())
    }
}

// SDK 0.1.9 没有这个查询的高层包装。只读 OCR 插件的可用状态与实际触发词。
pub fn ocr() -> Option<(String, bool)> {
    let data: Value = wox_plugin::abi::call_wox_api(
        "GetPluginInfo",
        &json!({"PluginId":"76d3be7c-7f4d-4a9d-9f8a-1e8d4c6b5a2f"}),
    )
    .ok()?;
    if data["Installed"] != true || data["Enabled"] != true || data["Ready"] == false {
        return None;
    }
    let words = data["TriggerKeywords"].as_array()?;
    let keyword = words
        .iter()
        .filter_map(Value::as_str)
        .find(|s| s.eq_ignore_ascii_case("ocr"))
        .or_else(|| words.first()?.as_str())?;
    if keyword == "*" || keyword.is_empty() {
        return None;
    }
    let version = data["Version"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches('v')
        .split('+')
        .next()
        .unwrap_or("")
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>();
    let enhanced = matches!(
        version.as_deref(),
        Ok([1, 1..=u32::MAX, _] | [2, 9..=u32::MAX, _] | [3..=u32::MAX, _, _])
    );
    Some((keyword.to_owned(), enhanced))
}
