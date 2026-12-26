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
    pub fn index(&self) -> bool {
        matches!(self.provider.as_str(), "index9" | "index35")
    }
    pub fn general(&self) -> bool {
        matches!(self.provider.as_str(), "openai" | "deepseek" | "claude" | "llm_custom")
    }
    pub fn model(&self) -> bool {
        self.index() || self.general()
    }
    pub fn images(&self) -> bool {
        self.index()
            || self.general() && (self.row["supportsImage"] == true || self.row["supportsImage"] == "true")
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

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Unit {
    pub before: String,
    pub source: String,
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
    Fields,
    Calls,
    Direct { words: String, note: String },
}

impl CodeReading {
    pub fn label(&self, zh: bool) -> &'static str {
        match self {
            Self::Name { .. } | Self::Direct { .. } => tr(zh, "名称直译", "Name translation"),
            Self::Fields => tr(zh, "字段释义", "Field meanings"),
            Self::Calls => tr(zh, "操作释义", "Call meanings"),
        }
    }

    pub fn manual(&self) -> bool {
        matches!(self, Self::Name { manual: true, .. })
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
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    // 回到 /last 或 OCR 空查询时活动窗口可能已是 Wox。只保留最初的 PID，不写入历史。
    #[serde(skip)]
    pub source_pid: i64,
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
