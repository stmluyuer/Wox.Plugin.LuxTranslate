use super::{head, tail, tokens};
use crate::domain::tr;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

const UNITS: &[&[&str]] = &[
    &["%", "percent", "per cent", "パーセント"],
    &["‰"],
    &["ms", "msec", "milliseconds", "millisecond", "毫秒", "ミリ秒"],
    &["s", "sec", "secs", "seconds", "second", "秒钟", "秒"],
    &["min", "mins", "minutes", "minute", "分钟", "分鐘"],
    &["h", "hr", "hrs", "hours", "hour", "小时", "小時", "時間"],
    &["kg", "kilograms", "kilogram", "千克", "公斤"],
    &["g", "grams", "gram", "克"],
    &["mg", "毫克"],
    &["km", "kilometers", "kilometer", "公里", "千米"],
    &["m", "meters", "meter", "米"],
    &["cm", "厘米"],
    &["mm", "毫米"],
    &["km/h", "公里/小时", "千米/小时"],
    &["m/s", "米/秒"],
    &["°C", "摄氏度"],
    &["°F", "华氏度"],
    &["Hz", "赫兹"],
    &["kHz", "千赫兹"],
    &["MHz", "兆赫兹"],
    &["GHz", "吉赫兹"],
    &["B", "bytes", "byte", "字节"],
    &["KB"],
    &["MB"],
    &["GB"],
    &["TB"],
    &["KiB"],
    &["MiB"],
    &["GiB"],
    &["JPY", "円", "日元", "日圓", "日币", "yen"],
    &["USD", "美元", "美金", "dollars", "dollar", "$"],
    &["EUR", "欧元", "€"],
];

pub(super) fn quantity_pattern() -> &'static str {
    static PATTERN: OnceLock<String> = OnceLock::new();
    PATTERN.get_or_init(|| {
        let mut aliases: Vec<_> = UNITS.iter().flat_map(|group| group.iter().copied()).collect();
        aliases.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let unit = aliases.into_iter().map(regex::escape).collect::<Vec<_>>().join("|");
        [
            r"(百分之|千分之|[$€])?([-+]?[0-9]+\s*[:/]\s*[0-9]+|[-+]?[0-9]{1,3}(?:,[0-9]{3})+(?:\.[0-9]+)?|[-+]?[0-9]+(?:\.[0-9]+)?)(?:[ \t]*(",
            &unit, r"))?",
        ].concat()
    })
}

fn quantity() -> &'static Regex {
    re!(&format!("(?i){}", quantity_pattern()))
}

// 10 ms 与 10 messages 必须区分开；后者只固定数值，不吞掉单词开头的 m。
pub(super) fn without_partial_unit(token: &str) -> Option<usize> {
    let caps = quantity().captures(token)?;
    (caps.get(0)?.as_str() == token && caps.get(3).is_some()).then(|| caps.get(2).unwrap().end())
}

#[derive(Default)]
pub(super) struct Measure {
    pub key: String,
    label: String,
    bound: &'static str,
    direction: &'static str,
    change: &'static str,
}

impl Measure {
    fn context(&mut self, before: &str, after: &str) {
        let left = before.trim_end();
        let right = after.trim_start();
        self.bound = if re!(r"(?:<=|≤|at most|no more than|not more than|up to|不超过|不高于|至多|最多)$")
            .is_match(left)
            || right.starts_with("以下")
        {
            "≤"
        } else if re!(r"(?:>=|≥|at least|no less than|not less than|不少于|不低于|至少)$").is_match(left)
            || right.starts_with("以上")
        {
            "≥"
        } else if re!(r"(?:<|less than|fewer than|under|below|不满|不足|低于|小于|少于)$").is_match(left)
            || re!(r"^未[満满]").is_match(right)
        {
            "<"
        } else if re!(r"(?:>|more than|greater than|over|above|超过|高于|大于|多于)$").is_match(left)
            || right.starts_with("を超え")
        {
            ">"
        } else {
            ""
        };
        if let Some(action) = re!(r"(?-u:\b)(increas\w*|rais\w*|boost\w*|rose|ris\w*|grew|grow\w*|decreas\w*|reduc\w*|lower\w*|drop\w*|cut|fall\w*|fell)(?-u:\b)[^.,;!?]{0,36}(?-u:\b)(to|by)$").captures(left) {
            self.change = if &action[2] == "to" { "to" } else { "by" };
            self.direction = if re!(r"^(?:inc|rai|boo|ro|ris|gr)").is_match(&action[1]) { "↑" } else { "↓" };
        } else if let Some(verb) = re!(r"(增加|提升|提高|增大|上涨|上升|升|增|涨|降低|下降|减少|减小|削减|下跌|降|减|跌)(至|到|了)?$").captures(left) {
            self.change = if matches!(verb.get(2).map(|m| m.as_str()), Some("至" | "到")) { "to" } else { "by" };
            self.direction = if re!(r"^[增提上升涨]").is_match(&verb[1]) { "↑" } else { "↓" };
        }
    }

    fn change_label(&self, zh: bool) -> String {
        let verb =
            if self.change == "to" { tr(zh, "变至 ", "to ") } else { tr(zh, "变动幅度 ", "by ") };
        format!("{verb}{}", self.label)
    }
}

pub(super) fn quantities(text: &str) -> Vec<Measure> {
    let plain = tokens::plain(text).nfkc().collect::<String>().replace('−', "-");
    let mut cursor = 0;
    let mut values = Vec::new();
    while let Some(caps) = quantity().captures_at(&plain, cursor) {
        let full = caps.get(0).unwrap();
        let number = caps.get(2).unwrap();
        let partial = plain.as_bytes().get(full.end()).is_some_and(u8::is_ascii_alphabetic);
        cursor = if partial { number.end() } else { full.end() };
        let name =
            caps.get(1).or_else(|| if partial { None } else { caps.get(3) }).map_or("", |m| m.as_str());
        let unit = match name {
            "百分之" => "%",
            "千分之" => "‰",
            _ => UNITS.iter().find(|g| g.iter().any(|s| s.eq_ignore_ascii_case(name))).map_or("", |g| g[0]),
        };
        let key: String = number.as_str().chars().filter(|ch| *ch != ',' && !ch.is_whitespace()).collect();
        let mut value =
            Measure { label: plain[full.start()..cursor].to_owned(), key: key + unit, ..Default::default() };
        value.context(&tail(&plain[..full.start()], 60).to_lowercase(), head(&plain[cursor..], 8));
        values.push(value);
    }
    values
}

// 比较多重集，不要求同序，但不能漏掉同一个参数的第二次出现。
fn unmatched(left: &[Measure], right: &[Measure]) -> String {
    let mut counts = HashMap::new();
    for m in right {
        *counts.entry(m.key.as_str()).or_insert(0usize) += 1;
    }
    let mut labels = Vec::new();
    for m in left {
        if let Some(n) = counts.get_mut(m.key.as_str()).filter(|n| **n > 0) {
            *n -= 1;
        } else if labels.len() < 3 {
            labels.push(m.label.as_str());
        } else {
            return labels.join(", ") + "…";
        }
    }
    labels.join(", ")
}

fn compare(notes: &mut Vec<String>, name: &str, left: &[Measure], right: &[Measure], zh: bool) {
    let missing = unmatched(left, right);
    let extra = unmatched(right, left);
    if missing.is_empty() && extra.is_empty() {
        return;
    }
    let prefix = if zh { format!("请核对{name}：") } else { format!("Check {name}: ") };
    let missing = if missing.is_empty() { "—" } else { missing.as_str() };
    let extra = if extra.is_empty() { "—" } else { extra.as_str() };
    notes.push(format!("{prefix}{missing} → {extra}"));
}

fn unique(values: &[Measure]) -> HashMap<&str, Option<&Measure>> {
    let mut by_key = HashMap::new();
    for m in values {
        by_key.entry(m.key.as_str()).and_modify(|n| *n = None).or_insert(Some(m));
    }
    by_key
}

fn numeric_risk(left: &[Measure], right: &[Measure], zh: bool) -> Option<String> {
    let original = unique(left);
    let translated = unique(right);
    for a in left {
        // 同一数值出现多次时，无法证明它们一一对应。
        let Some(Some(b)) = translated.get(a.key.as_str()) else {
            continue;
        };
        if original[a.key.as_str()].is_none() {
            continue;
        }
        for (x, y, prefix) in [
            (a.bound, b.bound, tr(zh, "请核对条件边界：", "Check threshold: ")),
            (a.direction, b.direction, tr(zh, "请核对增减方向：", "Check direction: ")),
        ] {
            if !x.is_empty() && !y.is_empty() && x != y {
                return Some(format!("{prefix}{x} {} → {y} {}", a.label, b.label));
            }
        }
        if !a.change.is_empty() && !b.change.is_empty() && a.change != b.change {
            return Some(format!(
                "{}{} → {}",
                tr(zh, "请核对变化量：", "Check amount of change: "),
                a.change_label(zh),
                b.change_label(zh)
            ));
        }
    }
    None
}

fn incomplete(text: &str) -> bool {
    let end = tail(text.trim_end(), 160);
    re!(r"(?i)(?:\[(?:truncated|cut off|已截断|已截斷)\]|【(?:已截断|已截斷)】)$").is_match(end)
        || re!(r"(?i)\S+\s+\S+\s+(?:in order to|as soon as|because of|unless|although|the|an|and|or|but|whether|if|without|must not|do not)(?:\.{3}|…)?$").is_match(end)
        || re!(r"[^\s，、]{4,}[，、]$").is_match(end)
}

fn placeholder_keys(s: &str) -> Vec<Measure> {
    tokens::placeholders(s)
        .map(|token| Measure { key: token.to_owned(), label: token.to_owned(), ..Default::default() })
        .collect()
}

pub fn quality_notes(source: &str, translation: &str, zh: bool) -> Vec<String> {
    let mut notes = Vec::new();
    if incomplete(source) {
        notes.push(tr(zh, "原文末尾可能未截全", "The source may be cut off").to_owned());
    }
    let keys = placeholder_keys(source);
    compare(&mut notes, tr(zh, "占位符", "placeholders"), &keys, &placeholder_keys(translation), zh);
    let left = quantities(source);
    let right = quantities(translation);
    compare(&mut notes, tr(zh, "数字和单位", "numbers and units"), &left, &right, zh);
    if let Some(note) = numeric_risk(&left, &right, zh) {
        notes.push(note);
    }

    let normalize = |s: &str| tokens::plain(s).nfkc().collect::<String>().to_lowercase().replace('’', "'");
    let a = normalize(source);
    let b = normalize(translation);
    // 只在两边分别有互斥证据时提示，不能由单个词消失判定译错。
    let mut contrast = |first: &Regex, second: &Regex, label: &str| {
        let pair = match (first.find(&a), second.find(&a), first.find(&b), second.find(&b)) {
            (Some(x), None, None, Some(y)) | (None, Some(x), Some(y), None) => Some((x, y)),
            _ => None,
        };
        if let Some((x, y)) = pair {
            notes.push(format!("{label}{} → {}", x.as_str(), y.as_str()));
        }
    };
    const DAY: &str = r"(?:本|下|上|这|来)?(?:周[一二三四五六日天]|星期[一二三四五六日天]|明天|今日|明日|[一二三四五六七八九十百0-9]+[日号月]|[月火水木金土日]曜日)";
    const DATE: &str = r"(?:(?:next|this) )?(?:(?:mon|tues|wednes|thurs|fri|satur|sun)day|tomorrow|noon|midnight|week|month|[0-9]{1,2}(?::[0-9]{2})?(?: ?[ap]m)?)(?-u:\b)";
    contrast(
        re!(&format!(r"(?-u:\b)before {DATE}|{DAY}(?:之前|以前|より前|前)")),
        re!(&format!(r"(?-u:\b)(?:by|no later than) {DATE}|(?:不晚于|截至|最迟到){DAY}|{DAY}までに")),
        tr(zh, "请核对期限是否包含当天或截止时点：", "Check whether the deadline is inclusive: "),
    );
    contrast(
        re!(
            r"(?-u:\b(?:do(?:es)? not have to|don't have to|doesn't have to|need not|needn't|not required to)\b)|不必|无需|不用|不需要|必要はない"
        ),
        re!(
            r"(?-u:\b(?:must not|mustn't|forbidden to|prohibited from)\b)|禁止|严禁|不得|不允许|してはいけない"
        ),
        tr(zh, "请核对「不必」与「禁止」：", "Check optional versus prohibited: "),
    );
    contrast(
        re!(
            r"(?-u:\b(?:provide|share|deliver|send|submit)(?: [\w'-]+){0,5} (?:plan|proposal|estimate)\b)|(?:提供|提交|给出|给到|交付|公布)[^。，；\n]{0,8}(?:方案|计划|预估)"
        ),
        re!(
            r"(?-u:\b(?:will|'ll) (?:have (?:this|it|the \w+) (?:fixed|resolved|completed)|fix|resolve|complete|finish|repair)\b)|(?:将|会|保证|承诺)[^。，；\n]{0,12}(?:修好|完成修复|解决问题|修复完毕)"
        ),
        tr(zh, "请核对承诺的是方案还是完成工作：", "Check proposed plan versus completed work: "),
    );
    if keys.iter().any(|key| key.key.starts_with('[') && translation.contains(&key.key)) {
        contrast(
            re!(r"(?-u:\b(?:hold down|press and hold|hold)\b)|按住|长按|長押し"),
            re!(r"(?-u:\b(?:tap|press once|click once)\b)|轻按|点按|按一下|按一次|单击"),
            tr(zh, "请核对按住还是点按：", "Check hold versus tap: "),
        );
    }
    notes
}
