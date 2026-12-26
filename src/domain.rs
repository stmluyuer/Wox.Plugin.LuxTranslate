use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

// WASI 没有时区数据。用 400 年周期把毫秒时间戳换算成 UTC 的年、月、日。
pub fn civil_date(ms: u64) -> (u64, usize, u64) {
    let days = ms / 86_400_000;
    let mut year = 1970 + days / 146_097 * 400;
    let mut rest = days % 146_097;
    let leap = |y: u64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    loop {
        let length = if leap(year) { 366 } else { 365 };
        if rest < length {
            break;
        }
        rest -= length;
        year += 1;
    }
    let mut month = 1;
    for length in [31, if leap(year) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if rest < length {
            break;
        }
        rest -= length;
        month += 1;
    }
    (year, month, rest + 1)
}

pub fn uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_owned()
}

#[derive(Clone, Default)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub row: Value,
    pub origin: String,
    pub site: String,
}

impl Source {
    pub fn model(&self) -> bool {
        matches!(self.provider.as_str(), "openai" | "deepseek" | "claude" | "llm_custom")
    }
    pub fn images(&self) -> bool {
        self.model() && (self.row["supportsImage"] == true || self.row["supportsImage"] == "true")
    }
    pub fn keyless(&self) -> bool {
        matches!(self.provider.as_str(), "microsoft" | "youdao" | "caiyun")
    }
}

#[derive(Clone, Default)]
pub struct Settings {
    pub zh: bool,
    pub language: String,
    pub default_id: String,
    pub visible: Vec<String>,
    pub sources: Vec<Source>,
    pub filter_issue: Option<String>,
    pub model_issue: Option<String>,
    pub settings_warning: String,
    pub from: String,
    pub to: String,
    pub pair: String,
    pub deepl_key: String,
    pub timeout_ms: i32,
    pub history_limit: usize,
    pub details: bool,
    pub speech: bool,
    pub display: String,
    pub ocr_display: String,
    pub remember: bool,
}

impl Settings {
    pub fn source(&self, id: &str) -> Option<&Source> {
        self.sources.iter().find(|s| s.id == id)
    }

    // 仅用于用户主动发起的操作。优先沿用原接收方，其次看筛选和默认值。
    pub fn preferred_model(&self, scope: Option<&Edition>) -> Option<&Source> {
        scope.and_then(|e| self.source(&e.owner).filter(|p| p.origin == e.origin))
            .into_iter()
            .chain(self.visible.iter().filter_map(|id| self.source(id)))
            .chain(self.source(&self.default_id))
            .chain(&self.sources)
            .find(|p| p.model() && crate::engine::validate(p, self).is_ok())
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Input {
    pub text: String,
    pub page: String,
    pub provider: String,
    pub from: String,
    pub to: String,
    pub mode: String,
    pub display: String,
    pub origin: String,
    pub explicit: bool,
    pub attachment_key: String,
}

#[derive(Clone, Default)]
pub struct Request {
    pub text: String,
    pub from: String,
    pub to: String,
    pub task: String,
    pub purpose: String,
    pub references: Vec<String>,
    // 本次请求临时附带的篇内原文，不写入译本或连读记录。
    pub preceding: Vec<String>,
    pub terms: Vec<Term>,
    pub candidate: String,
    pub tone: String,
    pub word_offset: Option<usize>,
    // MIME 类型和整张图片的 Base64；不用路径来延长表单授予的访问权。
    pub image: Option<(String, String)>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Term {
    pub book: String,
    pub source: String,
    pub target: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub lane: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReadingLine {
    pub id: String,
    pub text: String,
    // 本地比对重叠仍用整屏，自动附给模型的完整句只能取自最后一个保护项之后。
    #[serde(skip)]
    pub context_start: usize,
    #[serde(skip_serializing_if = "is_false")]
    pub removed: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub session: String,
    pub lines: Vec<ReadingLine>,
}

#[derive(Clone, Default)]
pub struct Reading {
    pub session: String,
    pub limit: usize,
    pub owner: String,
    pub origin: String,
    pub label: String,
    pub pid: i64,
    pub at: u64,
    pub last_order: u64,
    pub from: String,
    pub to: String,
    pub lines: Vec<ReadingLine>,
    pub terms: Vec<Term>,
}

impl Reading {
    pub fn paused(&self, pid: i64, origin: &str) -> bool {
        // 只有完全空白的新段可以由首条有效输入认领。历史缺 PID 不是任意应用的通行证。
        let unbound = self.pid <= 0 && self.lines.is_empty() && self.terms.is_empty();
        pid <= 0
            || (!unbound && pid != self.pid)
            || self.origin != origin
            || now().saturating_sub(self.at) > 300_000
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub keys: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
}

#[derive(Clone, Copy)]
pub enum Qualifier {
    None,
    Here,
    WithNext,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Unit {
    pub before: String,
    pub source: String,
    // 只缓存本段原文中的限制提示。翻译拆句或人工改写会生成新 Unit，不能缓存易变的段号。
    #[serde(skip)]
    pub qualifier: std::cell::OnceCell<Qualifier>,
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rev: String,
    // 同一响应拆出的后续句跟随首句的原段身份回填。仅用于这一次任务的内存快照。
    #[serde(skip)]
    pub split_from: String,
    // 请求失败仍是 pending；没有启动的段不标失败，在途请求由调度器持有。
    #[serde(skip)]
    pub failed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub continues: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub no_context: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub fixed: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<Box<Edition>>,
}

// 原始文字仍在 Unit.source；只有送译的拆词串和本地缺项提示需要另外保留。
#[derive(Clone, PartialEq, Eq)]
pub enum CodeReading {
    Name { words: String, manual: bool },
    Fields { declarations: String },
    Calls,
    Direct { words: String, gap: Option<CodeGap> },
}

#[derive(Clone, PartialEq, Eq)]
pub enum CodeGap {
    Fields(Vec<String>),
    Calls,
}

impl CodeReading {
    pub fn label(&self, zh: bool) -> &'static str {
        match self {
            Self::Name { .. } | Self::Direct { .. } => tr(zh, "名称直译", "Name translation"),
            Self::Fields { .. } => tr(zh, "字段释义", "Field meanings"),
            Self::Calls => tr(zh, "操作释义", "Call meanings"),
        }
    }

    pub fn manual(&self) -> bool {
        matches!(self, Self::Name { manual: true, .. })
    }

    pub fn material(&self) -> Option<&str> {
        match self {
            Self::Name { words, .. } | Self::Direct { words, .. } => Some(words),
            Self::Fields { declarations } => Some(declarations),
            Self::Calls => None,
        }
    }
}

// 只说明用户本次明确要求的模式实际用了什么，不把未用的词表写入译本或历史。
#[derive(Clone, Copy, PartialEq)]
pub enum ModeNote {
    NoBook,
    NoMatch,
    PlainBook,
    PlainWrite,
}

impl ModeNote {
    pub fn label(self, zh: bool) -> &'static str {
        match self {
            Self::NoBook => tr(zh, "未启用作品词表", "No active glossary"),
            Self::NoMatch => tr(zh, "未命中作品词条", "No glossary matches"),
            Self::PlainBook => tr(zh, "普通翻译 · 此来源不使用命中的词条", "Plain translation · Matched terms not used"),
            Self::PlainWrite => tr(zh, "普通翻译 · 此来源不调整措辞", "Plain translation · No writing guidance"),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Edition {
    // 同一版本续译时可能重分句。身份只在本次实例中使用，不改变历史格式。
    #[serde(skip)]
    pub instance: String,
    #[serde(skip)]
    pub revised_from: String,
    // 并列来源精译时，原版本的选段和将要采用的选段分别属于两条修订链。
    #[serde(skip)]
    pub revised_slots: Vec<String>,
    pub owner: String,
    pub provider_name: String,
    pub origin: String,
    #[serde(skip_serializing_if = "is_false")]
    pub from_ocr: bool,
    // 入口资格与本次命中分开：纠正 OCR 可能让普通文本首次成为可辨的声明。
    // 历史只读已落定的正文，不猜旧模式，也不保存另一份送译材料。
    #[serde(skip)]
    pub code_enabled: bool,
    #[serde(skip)]
    pub code: Option<CodeReading>,
    #[serde(skip)]
    pub mode_note: Option<ModeNote>,
    pub from: String,
    pub to: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub units: Vec<Unit>,
    pub references: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    #[serde(skip_serializing_if = "is_false")]
    pub missing_basis: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub isolated: bool,
    pub terms: Vec<Term>,
    pub task: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tone: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fragment: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_section: Option<usize>,
    #[serde(skip_serializing_if = "is_false")]
    pub paused: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub continuous: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub context_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alternative: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub previous_target: String,
    #[serde(skip_serializing_if = "is_false")]
    pub ambiguous: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub unchanged: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub separate: bool,
}

impl Edition {
    pub fn source(&self) -> String {
        self.units.iter().flat_map(|u| [u.before.as_str(), u.source.as_str()]).collect()
    }
    pub fn target(&self) -> String {
        self.units.iter().flat_map(|u| [u.before.as_str(), u.text.as_str()]).collect()
    }
    pub fn complete(&self) -> bool {
        self.error.is_empty() && !self.units.is_empty() && !self.units.iter().any(|u| u.pending)
    }

    // 局部采用和换源续译不改变首译的 owner；检索和展示应使用真正译出这些段落的来源。
    pub fn translated_by(&self, section: Option<usize>) -> Vec<&str> {
        let units = section.and_then(|i| self.units.get(i)).map(std::slice::from_ref).unwrap_or(&self.units);
        let mut providers = Vec::new();
        for u in units.iter().filter(|u| !u.fixed && !u.pending) {
            let name = u.scope.as_deref().unwrap_or(self).provider_name.as_str();
            if !providers.contains(&name) {
                providers.push(name);
            }
        }
        providers
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    // 关闭历史时生成的正文和它的后续版本共用同一份记录。以后打开历史也不能补写旧正文。
    #[serde(skip)]
    pub memory_only: bool,
    // 回到 /last 或 OCR 空查询时活动窗口可能已是 Wox。只保留最初的 PID，不写入历史。
    #[serde(skip)]
    pub source_pid: i64,
    // 确认连读后，首译或续译真正完成时才允许推进原会话。
    #[serde(skip)]
    pub reading_session: Option<String>,
    // 多源按用户选择的下标回写，慢源返回之前不能把它的占位当成旧候选淘汰。
    #[serde(skip)]
    pub running_sources: usize,
    pub time: u64,
    pub order: u64,
    pub editions: Vec<Edition>,
    pub active: usize,
    pub prior: Vec<usize>,
}

impl Entry {
    pub fn current(&self) -> &Edition {
        &self.editions[self.active]
    }
}

pub fn tr<'a>(zh: bool, cn: &'a str, en: &'a str) -> &'a str {
    if zh {
        cn
    } else {
        en
    }
}
