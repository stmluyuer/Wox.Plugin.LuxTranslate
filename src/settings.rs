use crate::domain::{tr, Reading, Settings, Source};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
use wox_plugin::{Context, SetSettingOption, WoxApi};

const DEFAULT_SOURCE: &str = "lux3_default_provider";
const DEFAULT_PROVIDER_ID: &str = "microsoft";
const SELECTED: &str = "lux3_visible_providers";
const MODELS: &str = "lux3_llm_provider_table";
const SECTION: &str = "lux3_settings_section";
const TIMEOUT: &str = "lux3_request_timeout_ms";
const HISTORY_LIMIT: &str = "lux3_history_limit";
const DEFAULT_TIMEOUT_MS: i32 = 10_000;
const KEYS: &[&str] = &[
    DEFAULT_SOURCE,
    SELECTED,
    MODELS,
    SECTION,
    "lux3_default_source_language",
    "lux3_default_target_language",
    "lux3_pair_language",
    "lux3_deepl_api_key",
    TIMEOUT,
    HISTORY_LIMIT,
    "lux3_show_preview_details",
    "lux3_enable_speech_playback",
    "lux3_quick_display",
    "lux3_ocr_display",
    "lux3_remember_recent",
];
const BUILTINS: &[&str] = &[DEFAULT_PROVIDER_ID, "index9", "index35", "youdao", "caiyun", "deepl"];
const CUSTOM: &[&str] = &["openai", "claude", "deepseek", "llm_custom"];

// SDK 的 get_setting 在宿主报错时也返回空串，无法区分“未设置”和“读失败”。
// 这里沿用相同的公开 ABI 参数，但把错误传回上层，避免清空旧数据或误选默认源。
pub(crate) fn read_setting(_ctx: &Context, key: &str) -> Result<String, String> {
    wox_plugin::abi::call_wox_api("GetSetting", &json!({"key": key}))
        .map_err(|_| format!("无法读取设置 / Cannot read setting: {key}"))
}

pub(crate) fn save_setting(ctx: &Context, key: &str, value: String) -> Result<(), String> {
    let result = WoxApi.set_setting(ctx, SetSettingOption::new(key, value));
    if result.success {
        Ok(())
    } else {
        Err(format!("无法保存设置 / Cannot save setting: {key}"))
    }
}

pub(crate) fn invalid(key: &str) -> String {
    format!("设置格式错误，已保留原值 / Invalid setting kept unchanged: {key}")
}

fn language(s: &str) -> &str {
    match s {
        "zh" | "en" | "ja" | "ko" | "ru" | "ar" | "fr" | "de" => s,
        _ => "auto",
    }
}

// Wox 切组时也会校验动态控件的空串。留空表示使用默认值，只有非空非法输入才需要提示。
fn timeout_ms(raw: &str) -> Option<i32> {
    match raw.trim() {
        "" => Some(DEFAULT_TIMEOUT_MS),
        text => text.parse::<i32>().ok().filter(|&v| v > 0),
    }
}

fn history_limit(raw: &str) -> Option<usize> {
    match raw.trim() {
        "" => Some(0),
        text => text
            .parse::<u64>()
            .ok()
            .filter(|&v| v <= 9_007_199_254_740_991)
            .map(|v| v.min(500) as usize),
    }
}

fn selected_ids(raw: &str) -> Result<Vec<String>, String> {
    let values: Vec<String> = if raw.trim_start().starts_with('[') {
        serde_json::from_str(raw).map_err(|_| invalid(SELECTED))?
    } else {
        raw.split(',').map(str::to_owned).collect()
    };
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for value in &values {
        let id = value.trim();
        if id.contains(',') {
            return Err(invalid(SELECTED));
        }
        if !id.is_empty() && seen.insert(id) {
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}

fn label(provider: &str, zh: bool) -> &str {
    match provider {
        "index9" => tr(zh, "哔哩哔哩 · Index-Translate-9B", "Bilibili · Index-Translate-9B"),
        "index35" => tr(zh, "哔哩哔哩 · Index-Translate-35B-A3B", "Bilibili · Index-Translate-35B-A3B"),
        "microsoft" => "Microsoft",
        "youdao" => "Youdao",
        "caiyun" => "Caiyun",
        "deepl" => "DeepL",
        "openai" => "OpenAI",
        "claude" => "Claude",
        "deepseek" => "DeepSeek",
        _ => "Custom LLM",
    }
}

impl Settings {
    pub(crate) fn missing_label(&self, id: &str) -> String {
        if id == "deepl" {
            tr(self.zh, "DeepL · 请先填写密钥", "DeepL · API key required").into()
        } else if let Some(issue) = &self.model_issue {
            issue.clone()
        } else {
            format!("{} · {}", tr(self.zh, "来源已移除", "Provider removed"), crate::view::brief(id, 40))
        }
    }
}

fn filter_problem(zh: bool) -> String {
    tr(zh, "来源筛选无法读取 · 请在 /access 重置筛选，或用 /9 等指令指定来源",
        "Cannot read the filter. Reset it in /access or specify a provider such as /9.").into()
}

fn source(id: &str, provider: &str, zh: bool, row: &Value) -> Source {
    // 名称和模型列有时误粘贴了完整接口或密钥。不能让这些内容进入筛选、历史和复制候选。
    let key = row["apiKey"].as_str().unwrap_or_default().trim();
    let display = |field: &str| row[field].as_str().map(str::trim).filter(|v| {
        !v.is_empty() && !v.contains("://") && !v.chars().any(char::is_control)
            && (key.is_empty() || !v.contains(key))
    });
    let mut name = display("name").unwrap_or_else(|| label(provider, zh)).to_owned();
    if let Some(model) = display("model") {
        name.push_str(" · ");
        name.push_str(model);
    }
    // 授权针对服务身份，不能将剪裁过的请求 URL、模型名或显示文案拿来计算摘要。
    // 缺失字段在 JS 的数组中是 null；两档 Index 仅共享文字许可。
    let identity = if matches!(provider, "index9" | "index35") {
        "bilibili-text-v3".to_owned()
    } else {
        json!([id, provider, row["baseUrl"], row["model"]]).to_string()
    };
    let origin = format!("{:x}", Sha256::digest(identity.as_bytes()));
    let mut entry = Source {
        id: id.into(),
        provider: provider.into(),
        site: name.clone(),
        name,
        origin,
        row: row.clone(),
    };
    set_site(&mut entry);
    entry
}

fn set_site(p: &mut Source) {
    p.site = match crate::engine::host(p) {
        Ok(host) if p.general() => format!("{host} · {}", p.name),
        Ok(host) => format!("{} · {host}", p.name),
        Err(_) => p.name.clone(),
    };
}

fn distinguish_models(sources: &mut [Source]) {
    let mut counts = HashMap::new();
    for source in sources.iter() {
        *counts.entry(source.name.to_lowercase()).or_insert(0usize) += 1;
    }
    // 两个不同端点可以使用同一模型名；同一端点也可能有多行不同参数。
    // 标注模型列表中的序号，主机只在选来源、确认发送时显示，不写进历史。
    for (index, source) in sources.iter_mut().filter(|p| p.general()).enumerate() {
        if counts[&source.name.to_lowercase()] > 1 {
            source.name.push_str(&format!(" · #{}", index + 1));
            set_site(source);
        }
    }
}

fn option_title(source: &Source) -> &str {
    if source.general() { &source.site } else { &source.name }
}

fn model_rows(ctx: &Context, raw: &str, zh: bool) -> Result<Vec<Source>, String> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows: Vec<Value> = serde_json::from_str(raw).map_err(|_| invalid(MODELS))?;
    let mut ids: HashSet<String> = BUILTINS.iter().chain(CUSTOM).map(|s| s.to_string()).collect();
    let mut changed = false;
    let mut sources = Vec::new();
    for row in &mut rows {
        let Some(provider) = row["provider"].as_str().filter(|p| CUSTOM.contains(p)).map(str::to_owned)
        else {
            continue;
        };
        let mut id = row["id"].as_str().unwrap_or_default().to_owned();
        if id.trim().is_empty() || id.contains(',') || ids.contains(&id) {
            id = format!("model_{}", Uuid::new_v4());
            row["id"] = Value::String(id.clone());
            changed = true;
        }
        ids.insert(id.clone());
        sources.push(source(&id, &provider, zh, row));
    }
    // 只修复新建或复制行，在原 JSON 上改 id，保留未知列和字符串类型。
    if changed {
        save_setting(ctx, MODELS, serde_json::to_string(&rows).map_err(|_| invalid(MODELS))?)?;
    }
    Ok(sources)
}

#[derive(Default)]
pub struct Catalog {
    snapshot: Option<Settings>,
    refinement_id: String,
    last_selected: String,
    last_catalog: Vec<(String, String, String)>,
    reading_session: Option<String>,
    outside_reading: bool,
}

impl Catalog {
    pub fn invalidate(&mut self) {
        // 设置通知可能晚于下一次写入，不能用通知里的值回填。
        self.snapshot = None;
    }

    pub fn load(&mut self, ctx: &Context) -> Result<Settings, String> {
        if let Some(settings) = &self.snapshot {
            return Ok(settings.clone());
        }
        let probe = WoxApi.get_translation(ctx, "language_probe").trim().to_lowercase();
        let lang = language(probe.split(['-', '_']).next().unwrap_or_default());
        let zh = lang == "zh";
        let mut values = HashMap::new();
        for &key in KEYS {
            values.insert(key, read_setting(ctx, key)?.trim().to_owned());
        }
        // 配置损坏时仍可看本机历史、撤回授权和使用明确指定的有效来源。不能猜测收件方。
        let (visible, filter_issue) = match selected_ids(&values[SELECTED]) {
            Ok(ids) => (ids, None),
            Err(_) => (Vec::new(), Some(filter_problem(zh))),
        };
        let deepl_key = values["lux3_deepl_api_key"].clone();
        let mut sources = Vec::new();
        for &id in BUILTINS {
            if id != "deepl" || !deepl_key.is_empty() {
                sources.push(source(id, id, zh, &Value::Null));
            }
        }
        let model_issue = match model_rows(ctx, &values[MODELS], zh) {
            Ok(models) => {
                sources.extend(models);
                distinguish_models(&mut sources);
                None
            }
            Err(reason) => Some(format!("{} · {reason}", tr(zh, "自配模型表不可用，请在设置中修复",
                "Custom model table unavailable. Repair it in settings"))),
        };
        let settings = Settings {
            zh,
            language: if lang == "auto" { "en" } else { lang }.to_owned(),
            default_id: if values[DEFAULT_SOURCE].is_empty() {
                DEFAULT_PROVIDER_ID.into()
            } else {
                values[DEFAULT_SOURCE].clone()
            },
            visible,
            sources,
            filter_issue,
            model_issue,
            deepl_key,
            from: language(&values["lux3_default_source_language"]).to_owned(),
            to: language(&values["lux3_default_target_language"]).to_owned(),
            pair: language(&values["lux3_pair_language"]).to_owned(),
            timeout_ms: timeout_ms(&values[TIMEOUT]).unwrap_or(DEFAULT_TIMEOUT_MS),
            history_limit: history_limit(&values[HISTORY_LIMIT]).unwrap_or(0),
            details: values["lux3_show_preview_details"] == "true",
            speech: values["lux3_enable_speech_playback"] == "true",
            display: match values["lux3_quick_display"].as_str() {
                v @ ("copy" | "bar") => v,
                _ => "panel",
            }
            .into(),
            ocr_display: match values["lux3_ocr_display"].as_str() {
                v @ ("copy" | "bar" | "panel") => v,
                _ => "auto",
            }
            .into(),
            remember: values["lux3_remember_recent"] != "false",
        };
        self.snapshot = Some(settings.clone());
        Ok(settings)
    }

    pub fn use_default(&mut self, ctx: &Context) -> Result<(), String> {
        save_setting(ctx, SELECTED, String::new())?;
        self.invalidate();
        self.refinement_id.clear();
        self.outside_reading = false;
        Ok(())
    }

    pub fn leave_filters(&mut self) {
        if self.reading_session.take().is_some() {
            self.refinement_id.clear();
            self.outside_reading = false;
        }
    }

    pub fn outside_reading(&self) -> bool {
        self.outside_reading
    }

    pub fn refinements(
        &mut self,
        ctx: &Context,
        s: &mut Settings,
        chosen: &HashMap<String, String>,
        reading: Option<&Reading>,
    ) -> Result<(Value, bool), String> {
        let mut stored = read_setting(ctx, SELECTED)?;
        let Ok(mut ids) = selected_ids(&stored) else {
            self.invalidate();
            self.leave_filters();
            s.filter_issue = Some(filter_problem(s.zh));
            return Ok((json!([]), false));
        };
        s.filter_issue = None;
        let catalog: Vec<_> =
            s.sources.iter().map(|v| (v.id.clone(), v.name.clone(), v.origin.clone())).collect();
        // 旧查询携带的 Ctrl+F 值只对其对应的一代目录有效。
        let session = reading.map(|r| r.session.clone());
        if self.refinement_id.is_empty() || self.last_selected != stored || self.last_catalog != catalog
            || self.reading_session != session
        {
            self.refinement_id = format!("translation_providers_{}", Uuid::new_v4());
            self.last_catalog = catalog;
            self.reading_session = session;
            self.outside_reading = false;
        }
        // 连读来源是当前实际接收方，不是用户保存的多选。宿主回显默认值时不能把二者互相覆盖。
        let mut effective = match reading {
            Some(r) if !self.outside_reading => vec![r.owner.clone()],
            _ => ids.clone(),
        };
        let mut changed = false;
        if let Some(raw) = chosen.get(&self.refinement_id) {
            if let Ok(next) = selected_ids(raw) {
                if (!next.is_empty() || raw.trim().is_empty() || raw == "[]")
                    && next != effective
                    && next.iter().all(|id| s.source(id).is_some() || effective.contains(id))
                {
                    if next != ids {
                        stored = next.join(",");
                        save_setting(ctx, SELECTED, stored.clone())?;
                    }
                    changed = true;
                    self.outside_reading = reading.is_some_and(|r| next.as_slice() != std::slice::from_ref(&r.owner));
                    effective.clone_from(&next);
                    ids = next;
                }
            }
        }
        self.last_selected = stored;
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.visible.clone_from(&ids);
        }
        s.visible = ids;
        let mut options: Vec<_> = s.sources.iter().map(|v| json!({"Value":v.id,"Title":option_title(v)})).collect();
        // 保留有效选择，不把已删除的模型悄悄改成默认来源。用户仍可在筛选里逐项取消它。
        for id in effective.iter().filter(|id| s.source(id).is_none()) {
            options.push(json!({"Value":id, "Title":s.missing_label(id)}));
        }
        let title = if self.outside_reading {
            tr(s.zh, "翻译源 · 暂不连读", "Translation providers · Reading paused")
        } else if reading.is_some() {
            tr(s.zh, "翻译源 · 连读", "Translation provider · Reading")
        } else {
            tr(s.zh, "翻译源", "Translation providers")
        };
        Ok((json!([{
            "Id": self.refinement_id, "Title": title,
            "Type": "multiSelect", "Options": options, "DefaultValue": effective, "Hotkey": ""
        }]), changed))
    }

    pub fn dynamic(&mut self, ctx: &Context, key: &str) -> Result<Value, String> {
        let mut field = if key == DEFAULT_SOURCE || key == SELECTED {
            let settings = self.load(ctx)?;
            provider_field(key, &settings)
        } else {
            // 不依赖服务表成功解析，损坏的配置也应能在对应分组中修复。
            let section = read_setting(ctx, SECTION)?;
            let definitions: Value =
                serde_json::from_str(include_str!("advanced-settings.json")).map_err(|_| invalid(SECTION))?;
            let Some(item) = definitions[section.trim()]
                .as_array()
                .and_then(|items| items.iter().find(|field| field["Value"]["Key"] == key))
            else {
                return Ok(json!({}));
            };
            item.clone()
        };
        field["DisabledInPlatforms"] = json!([]);
        field["IsPlatformSpecific"] = json!(false);
        let value = &mut field["Value"];
        match key {
            HISTORY_LIMIT if history_limit(&read_setting(ctx, key)?).is_none() => {
                value["Label"] = json!("i18n:settings_history_limit_invalid");
            }
            TIMEOUT if timeout_ms(&read_setting(ctx, key)?).is_none() => {
                value["Label"] = json!("i18n:settings_timeout_invalid");
            }
            _ => {}
        }
        // 动态控件先读取清单空值。单选把空串映到默认项，不能借此写回默认设置。
        if key != SELECTED && value["Options"].is_array() && read_setting(ctx, key)?.trim().is_empty() {
            let default = value["DefaultValue"].clone();
            if let Some(options) = value["Options"].as_array_mut() {
                for option in options {
                    if option["Value"] == default {
                        option["Value"] = json!("");
                    }
                }
            }
        }
        Ok(field)
    }
}

fn provider_field(key: &str, s: &Settings) -> Value {
    let multi = key == SELECTED;
    let ids = if multi { s.visible.as_slice() } else { std::slice::from_ref(&s.default_id) };
    let mut options: Vec<_> = s.sources.iter().map(|v| json!({"Value":v.id,"Label":option_title(v)})).collect();
    let mut missing = false;
    for id in ids.iter().filter(|id| s.source(id).is_none()) {
        missing = true;
        options.push(json!({"Value":id, "Label":"i18n:settings_source_missing"}));
    }
    let tooltip = match (multi, missing, ids.len()) {
        (true, _, _) if s.filter_issue.is_some() => filter_problem(s.zh),
        (false, true, _) => "i18n:settings_provider_missing".to_owned(),
        (false, false, _) => String::new(),
        (true, true, _) => "i18n:settings_filter_missing".to_owned(),
        (true, _, 0) => "i18n:settings_visible_providers_tip".to_owned(),
        (true, _, 1) => "i18n:settings_filter_active".to_owned(),
        (true, _, n) if s.zh => format!("已选 {n} 个来源，原文会分别发送给每个来源。清空后恢复默认。"),
        (_, _, n) => {
            format!("Each of the {n} selected providers receives the text. Clear to use the default.")
        }
    };
    json!({"Type":"select","Value":{
        "Key":key, "Label":if multi { "i18n:settings_visible_providers" } else { "i18n:settings_provider" },
        "Tooltip":tooltip, "DefaultValue":if multi { "" } else { DEFAULT_PROVIDER_ID },
        "IsMulti":multi, "Options":options,
    }})
}
