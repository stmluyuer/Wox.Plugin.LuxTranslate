use super::{head, tail, tokens};
use crate::domain::tr;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

mod calendar;

const UNITS: &[&[&str]] = &[
    &["%", "percent", "per cent", "パーセント"],
    &["‰"],
    &["ms", "msec", "milliseconds", "millisecond", "毫秒", "ミリ秒"],
    &["s", "sec", "secs", "seconds", "second", "秒钟", "秒"],
    &["min", "mins", "minutes", "minute", "分钟", "分鐘"],
    &["h", "hr", "hrs", "hours", "hour", "小时", "小時", "个小时", "個小時", "時間"],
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
    &["KB", "kB", "千字节"],
    &["MB", "兆字节"],
    &["GB", "吉字节"],
    &["TB", "太字节"],
    &["bit", "bits", "比特"],
    &["Kb", "kb", "千比特"],
    &["Mb", "兆比特"],
    &["Gb", "吉比特"],
    &["Mbps", "Mb/s", "兆比特/秒"],
    &["MB/s", "MBps", "兆字节/秒"],
    &["Gbps", "Gb/s", "吉比特/秒"],
    &["GB/s", "GBps", "吉字节/秒"],
    &["KiB"],
    &["MiB"],
    &["GiB"],
    &["JPY", "円", "日元", "日圓", "日币", "yen"],
    &["USD", "美元", "美金", "dollars", "dollar", "$"],
    &["EUR", "欧元", "€"],
];

fn unit_pattern() -> &'static str {
    static PATTERN: OnceLock<String> = OnceLock::new();
    PATTERN.get_or_init(|| {
        let mut aliases: Vec<_> = UNITS.iter().flat_map(|group| group.iter().copied()).collect();
        aliases.sort_by_key(|s| std::cmp::Reverse(s.len()));
        aliases.into_iter().map(regex::escape).collect::<Vec<_>>().join("|")
    })
}

pub(super) fn quantity_pattern() -> &'static str {
    static PATTERN: OnceLock<String> = OnceLock::new();
    PATTERN.get_or_init(|| {
        [
            r"(百分之|千分之|[$€])?([-+]?[0-9]+\s*[:/]\s*[0-9]+|[-+]?[0-9]{1,3}(?:,[0-9]{3})+(?:\.[0-9]+)?|[-+]?[0-9]+(?:\.[0-9]+)?)(?:[ \t]*-?(",
            unit_pattern(), r"))?",
        ].concat()
    })
}

fn spoken_number(s: &str) -> Option<u32> {
    let words = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
        "ten", "eleven", "twelve"];
    if s.is_ascii() {
        return words.iter().position(|n| n.eq_ignore_ascii_case(s)).map(|i| i as u32);
    }
    let (mut sum, mut digit, mut previous) = (0, None, 10_000);
    for ch in s.chars() {
        let scale = match ch {
            '十' => 10, '百' => 100, '千' => 1000,
            '零' | '〇' => { digit = Some(0); continue; }
            _ => {
                if digit.is_some_and(|d| d != 0) { return None; }
                digit = Some(if ch == '两' { 2 } else { "零一二三四五六七八九".chars().position(|v| v == ch)? as u32 });
                continue;
            }
        };
        if scale >= previous { return None; }
        sum += digit.take().unwrap_or(1) * scale;
        previous = scale;
    }
    Some(sum + digit.unwrap_or(0))
}

// 只换算紧连单位的明确写法，不能因为译文中有“一下”“两人”就跳过整篇的丢数检查。
fn written_amounts(text: &str) -> std::borrow::Cow<'_, str> {
    const CN: &str = "[零〇一二三四五六七八九十百千两]+";
    let pattern = re!(&format!(r"(?i)(百分之|千分之)[ \t]*({CN})|({CN}|半|(?-u:\b)(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|half(?: an?)?|an?)(?-u:\b)|[0-9]+,[0-9]{{1,2}})([ \t]*)({})", unit_pattern()));
    pattern.replace_all(text, |c: &regex::Captures<'_>| {
        let m = c.get(0).unwrap();
        if let Some(prefix) = c.get(1) {
            return spoken_number(&c[2]).map(|n| format!("{}{n}", prefix.as_str()))
                .unwrap_or_else(|| m.as_str().to_owned());
        }
        if text.as_bytes().get(m.end()).is_some_and(u8::is_ascii_alphabetic) {
            return m.as_str().to_owned();
        }
        let number = if &c[3] == "半" || c[3].to_ascii_lowercase().starts_with("half") { "0.5".into() }
            else if matches!(&c[3], "a" | "A" | "an" | "An") {
                // a second chance 是“第二次机会”，仅在明确的时长短语里按一秒处理。
                if !re!(r"(?i)^(?:second|minute|hour)$").is_match(&c[5])
                    || !re!(r"(?i-u)\b(?:wait|in|for|after|within|about)\s+$").is_match(tail(&text[..m.start()], 24))
                    || re!(r"(?i-u)^\s+(?:chance|time|try|attempt|round|player|copy)\b").is_match(&text[m.end()..])
                {
                    return m.as_str().to_owned();
                }
                "1".into()
            }
            else if c[3].contains(',') { c[3].replace(',', ".") }
            else if let Some(n) = spoken_number(&c[3]) { n.to_string() }
            else { return m.as_str().to_owned() };
        format!("{number}{}{}", &c[4], &c[5])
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
    unit: &'static str,
    bound: &'static str,
    direction: &'static str,
    change: &'static str,
    baseline: bool,
    destination: bool,
}

// 只用于核对与对齐，不改译文。用整数和小数位比较，避免把 1.5 s → 1500 ms、
// 3.0 → 3 或省略正号当成数值变化；无法精确换算的写法仍按原值比较。
fn amount_key(number: &str, unit: &str) -> String {
    let (base, scale) = match unit {
        "s" => ("ms", 1000),
        "min" => ("ms", 60_000),
        "h" => ("ms", 3_600_000),
        "g" => ("mg", 1000),
        "kg" => ("mg", 1_000_000),
        "cm" => ("mm", 10),
        "m" => ("mm", 1000),
        "km" => ("mm", 1_000_000),
        "m/s" => ("speed", 18),
        "km/h" => ("speed", 5),
        "kHz" => ("Hz", 1000),
        "MHz" => ("Hz", 1_000_000),
        "GHz" => ("Hz", 1_000_000_000),
        "%" => ("‰", 10),
        "KB" => ("B", 1000),
        "MB" => ("B", 1_000_000),
        "GB" => ("B", 1_000_000_000),
        "TB" => ("B", 1_000_000_000_000),
        "Kb" => ("bit", 1000),
        "Mb" => ("bit", 1_000_000),
        "Gb" => ("bit", 1_000_000_000),
        "MB/s" => ("Mbps", 8),
        "Gbps" => ("Mbps", 1000),
        "GB/s" => ("Mbps", 8000),
        "KiB" => ("B", 1024),
        "MiB" => ("B", 1024 * 1024),
        "GiB" => ("B", 1024 * 1024 * 1024),
        _ => (unit, 1),
    };
    let (numerator, denominator) = number.split_once('/').unwrap_or((number, "1"));
    let Some(divisor) = denominator.parse::<i128>().ok().filter(|d| *d > 0) else {
        return format!("{number}{unit}");
    };
    let mut places = numerator.split_once('.').map_or(0, |(_, tail)| tail.len());
    let Some(mut value) = numerator.replace('.', "").parse::<i128>().ok()
        .and_then(|n| n.checked_mul(scale)) else {
        return format!("{number}{unit}");
    };
    while value % divisor != 0 {
        let Some(next) = value.checked_mul(10).filter(|_| places < 12) else {
            return format!("{number}{unit}");
        };
        value = next;
        places += 1;
    }
    value /= divisor;
    while places > 0 && value % 10 == 0 {
        value /= 10;
        places -= 1;
    }
    format!("{value}:{places}:{base}")
}

impl Measure {
    fn context(&mut self, before: &str, after: &str) {
        let left = before.trim_end();
        // 只越过紧随数值的量词，不能把后一句的“以上/以下”算到前一个数值上。
        let right = re!(r"^[岁歲歳才级級件名個个人張张枚把次份位条條页頁](?:文件|物品|道具|字符|玩家|成员|钥匙|票)?\s*")
            .replace(after.trim_start(), "");
        let right = right.as_ref();
        self.bound = if re!(concat!(
            r"(?:<=|≤|(?-u:\b)(?:at most|(?:no|not|never|don't|mustn't)(?: use| take| spend| select)? (?:more|higher|greater) than|(?:not|never|don't|mustn't) exceed|up to|maximum of)",
            r"|(?:不|(?:请勿|切勿|不得|不要|不能|不可|禁止|严禁|不应)(?:使用|选择|输入|购买|携带|提交|消耗)?)(?:超过|高于|多于|大于)|(?:至多|最多)(?:只能|可以|可)?(?:使用|选择|携带|持有|提交|保留|容纳)?)$"
        )).is_match(left)
            || re!(r"^(?:以下|(?i-u:(?:or|and) (?:less|fewer|lower|younger|below|under)\b))").is_match(right)
        {
            "≤"
        } else if re!(r"(?:>=|≥|(?-u:\b)(?:at least|minimum of|(?:no|not|never|don't|mustn't)(?: use| take| spend)? (?:less|fewer|lower) than)|不得少于|不少于|不低于|至少(?:要|需要?)?(?:使用|选择|携带|持有|保留|拥有|等待|获得|收集|达到|有)?|年满)$").is_match(left)
            || re!(r"^(?:以上|(?i-u:(?:or|and) (?:more|higher|older|greater|above|over)\b))").is_match(right)
        {
            "≥"
        } else if re!(r"(?:<|(?-u:\b)(?:less than|fewer than|younger than|under|below)(?: level)?|未满|不满|不足|低于|小于|少于)$").is_match(left)
            || re!(r"^未[満满]").is_match(right)
        {
            "<"
        } else if re!(r"(?:>|(?-u:\b)(?:more than|greater than|older than|over|above)(?: level)?|超过|高于|大于|多于)$").is_match(left)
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

fn clean(text: &str) -> String {
    tokens::plain(text).nfkc().collect::<String>().replace('−', "-")
}

pub(super) fn quantities(text: &str) -> Vec<Measure> {
    amounts(&clean(text))
}

fn amounts(plain: &str) -> Vec<Measure> {
    let plain = written_amounts(plain);
    let mut cursor = 0;
    let mut values = Vec::new();
    while let Some(caps) = quantity().captures_at(&plain, cursor) {
        let full = caps.get(0).unwrap();
        let number = caps.get(2).unwrap();
        let gap = plain[cursor..full.start()].trim();
        let partial = plain.as_bytes().get(full.end()).is_some_and(u8::is_ascii_alphabetic);
        cursor = if partial { number.end() } else { full.end() };
        let name =
            caps.get(1).or_else(|| if partial { None } else { caps.get(3) }).map_or("", |m| m.as_str());
        let before = &plain[..full.start()];
        let unit = match name {
            // “under 18s only” 指人群，不能将 18s 换算成 18 秒。普通的耗时描述仍按秒核对。
            "s" if re!(r"(?i-u)\b(?:under|over)[ -]$").is_match(tail(before, 12))
                && re!(r"(?i-u)^\s+(?:only|must|may|are|can|require|welcome|admitted|allowed)\b")
                    .is_match(&plain[cursor..]) => "",
            "百分之" => "%",
            "千分之" => "‰",
            // Mb 与 MB 相差八倍，优先精确匹配，再容忍普通单位的大小写差异。
            _ => UNITS.iter().find(|g| g.contains(&name))
                .or_else(|| UNITS.iter().find(|g| g.iter().any(|s| s.eq_ignore_ascii_case(name))))
                .map_or("", |g| g[0]),
        };
        let key: String = number.as_str().chars().filter(|ch| *ch != ',' && !ch.is_whitespace()).collect();
        let number = if key.starts_with('-') && before.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '%' | '‰')) {
            &key[1..] // 1-2 秒中的连字符不是负号。
        } else {
            &key
        };
        let mut value = Measure {
            label: plain[full.start()..cursor].to_owned(),
            key: amount_key(number, unit),
            unit,
            baseline: re!(r"(?i)(?-u:\b)from$|[从從由]$").is_match(tail(before.trim_end(), 8)),
            destination: re!(r"(?i)^(?:to|(?:改|改动|变|变更|调整|提高|提升|增加|降低|减少|上升|下降|升|降|增|减)?(?:为|到|至|成))$").is_match(gap),
            ..Default::default()
        };
        value.context(&tail(&plain[..full.start()], 60).to_lowercase(), head(&plain[cursor..], 20));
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
    fn transition(values: &[Measure]) -> Option<(&Measure, &Measure)> {
        let mut steps = values.windows(2).filter(|v| v[0].baseline && v[1].destination);
        let pair = steps.next()?;
        (steps.next().is_none() && pair[0].key != pair[1].key).then(|| (&pair[0], &pair[1]))
    }
    // 数值集合完全相同，起点和终点却颠倒；不把普通的范围或列举顺序当成方向。
    if let (Some((a, b)), Some((x, y))) = (transition(left), transition(right)) {
        if a.key == y.key && b.key == x.key {
            let label = tr(zh, "请核对起止值：", "Check start and end values: ");
            return Some(format!("{label}{} → {} / {} → {}", a.label, b.label, x.label, y.label));
        }
    }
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

// 必须是同一个只出现一次的按键，且两侧都有直接作用于它的操作词。不能拿下一句的 not 去匹配上一句。
fn key_command(text: &str) -> Option<(&str, bool)> {
    let mut keys = tokens::spans(text, false)
        .filter(|span| text[span.clone()].starts_with('[') && text[span.clone()].ends_with(']'));
    let key = keys.next()?;
    if keys.next().is_some() { return None; }
    let before = tail(text[..key.start].trim_end(), 64).to_lowercase().replace('’', "'");
    let action = re!(r"(?-u:\b)(?:press(?: and hold)?|hold(?: down)?|click|hit|tap|release)(?: the)?$|(?:长按|点按|轻按|按下|按住|按|单击|点击|松开)$")
        .find(&before)?;
    let prefix = before[..action.start()].trim_end();
    let forbidden = re!(r"(?-u:\b)(?:do not|don't|must not|mustn't|never|avoid)$|(?:不要|别|请勿|切勿|禁止|不得|不能|不可|不允许|避免)$")
        .is_match(prefix);
    if !forbidden && re!(r"(?-u:\b)(?:not|without|needn't|don't|cannot)|[不勿别未没无]|无需").is_match(
        prefix.rsplit(['.', ',', '。', '，', '；', ';', '\n']).next().unwrap_or_default())
    {
        return None;
    }
    Some((&text[key], forbidden))
}

// 未加方括号的单键只在两边都有明确按键动作、且只有一处时核对。
// 不把普通文中的 A、I 等单词普遍当作键名固定。
fn bare_key(text: &str) -> Option<&str> {
    let mut hits = re!(concat!(
        r"(?:(?i:(?-u:\b)(?:press(?: and hold)?|hold(?: down)?|hit|tap|release)(?: the)?\s+)",
        r"|(?:按下|长按|按住|点按|轻按|按|松开|点击)(?:键盘上的?)?\s*)",
        r"(F[0-9]{1,2}|[A-Z0-9])(?-u:\b)"
    )).captures_iter(text);
    let hit = hits.next()?.get(1)?;
    if hits.next().is_some() || text[hit.end()..].trim_start().starts_with(['+', '/', '或', '和']) {
        return None;
    }
    Some(hit.as_str())
}

// 否定形式必须先整体匹配，不能把“不包括”里的“包括”、must not 里的 must 再当作正例。
// 同一句有两种关系时不跨短语猜配对。
fn relation<'a>(text: &'a str, pattern: &Regex) -> Option<(usize, &'a str)> {
    let mut seen = None;
    for caps in pattern.captures_iter(text) {
        let kind = (1..caps.len()).find(|&i| caps.get(i).is_some())?;
        if seen.is_some_and(|(k, _)| k != kind) {
            return None;
        }
        seen = Some((kind, caps.get(0)?.as_str()));
    }
    seen
}

fn relation_notes(notes: &mut Vec<String>, a: &str, b: &str, zh: bool) {
    let inclusion = re!(concat!(
        r"((?-u:\b(?:except(?: for)?|exclud(?:e[sd]?|ing)|(?:not|doesn't|don't|isn't|aren't) includ(?:e[sd]?|ing))\b)|(?:不|未)(?:包括|包含|含)|除外|排除)",
        r"|((?-u:\binclud(?:e[sd]?|ing)\b)|包括|包含)"
    ));
    if let (Some((x, left)), Some((y, right))) = (relation(a, inclusion), relation(b, inclusion)) {
        if x != y {
            notes.push(format!("{}{left} → {right}", tr(zh, "请核对包含还是排除：", "Check inclusion versus exclusion: ")));
        }
    }
    let obligation = re!(concat!(
        r"(?:并非不得不|不得不|不能不|不可不|不可避免|不可能|(?-u:\b(?:can|do) not only\b))|",
        r"((?-u:\b(?:do(?:es)? not (?:have|need) to|(?:don't|doesn't) (?:have|need) to|need not|needn't|not required to|optional)\b)|不必|无需|无须|不用|不需要|并非必须|非必填|必要はない)",
        r"|((?-u:\b(?:must not|mustn't|forbidden to|prohibited from|not allowed to|cannot|can't|do not|don't)\b)|禁止|严禁|不得|不能|不允许|不可以|不可|请勿|切勿|不要|してはいけない)",
        r"|((?-u:\b(?:must|have to|has to|required to)\b)|必须|务必|必填)",
        r"|((?-u:\b(?:can|allowed to)\b)|可以|允许)"
    ));
    if let (Some((x, left)), Some((y, right))) = (relation(a, obligation), relation(b, obligation)) {
        let label = match (x.min(y), x.max(y)) {
            (1, 2) => tr(zh, "请核对「不必」与「禁止」：", "Check optional versus prohibited: "),
            (1, 3) => tr(zh, "请核对是否必须：", "Check whether required: "),
            (2, 3) => tr(zh, "请核对「禁止」与「必须」：", "Check prohibited versus required: "),
            (2, 4) => tr(zh, "请核对是否允许：", "Check whether permitted: "),
            _ => return,
        };
        notes.push(format!("{label}{left} → {right}"));
    }
}

// “12 张票，另送 3 张”丢了 3 不能连 12 一起跳过。只在有缺口时用另一边
// 的明确口语数词抵扣缺项，避免把单独出现的“一下”当作新增数量。
fn account_for_words(side: &mut Vec<Measure>, other: &[Measure], text: &str) {
    let mut wanted = HashMap::new();
    for value in other {
        *wanted.entry(&value.key).or_insert(0usize) += 1;
    }
    let words = re!(r"(?-u:\b(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|twice|once|thrice|an?)\b)|[零〇一二三四五六七八九十百千两]+");
    let mut spoken = HashMap::new();
    for m in words.find_iter(text) {
        let n = match m.as_str() {
            "once" | "a" | "an" => Some(1),
            "twice" => Some(2),
            "thrice" => Some(3),
            s => spoken_number(s),
        };
        if let Some(n) = n {
            *spoken.entry(amount_key(&n.to_string(), "")).or_insert(0usize) += 1;
        }
    }
    side.retain(|v| {
        if !v.unit.is_empty() { return true; }
        if let Some(n) = wanted.get_mut(&v.key).filter(|n| **n > 0) {
            *n -= 1;
            return true;
        }
        if let Some(n) = spoken.get_mut(&v.key).filter(|n| **n > 0) {
            *n -= 1;
            return false;
        }
        true
    });
}

// 这里只提醒极端的正文缩短，不判定漏了哪一句。链接、代码和参数不计入长度，
// 中日文等本来就比英文紧凑，不能拿字符数直接相除。
fn unusually_short(source: &str, translation: &str) -> bool {
    if source.len() < 36 {
        return false;
    }
    let weight = |s: &str| s.chars().filter(|ch| ch.is_alphabetic()).map(|ch| {
        match ch as u32 {
            0x3040..=0x30ff | 0x3400..=0x9fff | 0xac00..=0xd7af | 0x20000..=0x323af => 3usize,
            _ => 1,
        }
    }).sum::<usize>();
    let a = weight(source);
    a >= 32 && (a >= 80 && weight(translation) * 5 < a || !translation.chars().any(char::is_alphanumeric))
}

// 数字、否定和按键是某个句段的约束，不能让另一段刚好相反的错误把它抵消。
// 仅使用已经对齐的单元；没有可靠对应关系时仍检查整段，不猜译文句序。
pub fn edition_notes(e: &crate::domain::Edition, source: &str, target: &str, zh: bool) -> Vec<String> {
    if e.units.len() <= 1 || e.code.is_some() {
        return quality_notes(source, target, zh);
    }
    let mut notes = Vec::new();
    for (i, u) in e.units.iter().enumerate().filter(|(_, u)| !u.fixed && !u.pending) {
        let mut part = quality_notes(&u.source, &u.text, zh);
        if part.is_empty() && u.source.trim() == u.text.trim()
            && u.source.trim_end().ends_with(['.', '!', '?', '。', '！', '？'])
            && super::len16(&u.source) >= 12
        {
            let local = u.scope.as_deref().unwrap_or(e);
            let hint = super::identity_notice(&u.source, &u.text, &local.from, &local.to, zh);
            if !hint.is_empty() {
                part.push(hint);
            }
        }
        for hint in part {
            notes.push(format!("§{} · {hint}", i + 1));
            if notes.len() == 3 {
                return notes;
            }
        }
    }
    notes
}

pub fn quality_notes(source: &str, translation: &str, zh: bool) -> Vec<String> {
    let mut notes = Vec::new();
    if incomplete(source) {
        notes.push(tr(zh, "原文末尾可能未截全", "The source may be cut off").to_owned());
    }
    let keys = placeholder_keys(source);
    compare(&mut notes, tr(zh, "占位符", "placeholders"), &keys, &placeholder_keys(translation), zh);
    let source_plain = clean(source);
    let target_plain = clean(translation);
    if unusually_short(&source_plain, &target_plain) {
        notes.push(tr(zh, "译文明显偏短 · 请核对是否漏译", "Very short translation · Check for omissions").into());
    }
    if let (Some(x), Some(y)) = (bare_key(&source_plain), bare_key(&target_plain)) {
        if x != y {
            notes.push(format!("{}{x} → {y}", tr(zh, "请核对按键：", "Check key: ")));
        }
    }
    let (left_text, right_text) = calendar::check(&source_plain, &target_plain, zh, &mut notes);
    let mut left = amounts(&left_text);
    let mut right = amounts(&right_text);
    let risk = numeric_risk(&left, &right, zh);
    let normalize = |s: &str| s.to_lowercase().replace('’', "'");
    if left.len() > right.len() {
        account_for_words(&mut left, &right, &normalize(&right_text));
    } else if right.len() > left.len() {
        account_for_words(&mut right, &left, &normalize(&left_text));
    }
    if !left.is_empty() || right.iter().any(|m| !m.unit.is_empty()) {
        compare(&mut notes, tr(zh, "数值或单位", "numbers or units"), &left, &right, zh);
    }
    if let Some(note) = risk {
        notes.push(note);
    }

    let a = normalize(&source_plain);
    let b = normalize(&target_plain);
    relation_notes(&mut notes, &a, &b, zh);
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
        re!(&format!(r"(?-u:\b)before {DATE}|{DAY}(?:之前|以前|より前|前)")),
        re!(&format!(r"(?-u:\b)after {DATE}|{DAY}(?:之后|以后|より後|后|後)")),
        tr(zh, "请核对在此之前还是之后：", "Check before versus after: "),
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
        if let (Some((key, x)), Some((same, y))) = (key_command(source), key_command(translation)) {
            if key == same && x != y {
                notes.push(format!("{}{}", tr(zh, "请核对按键操作是否被禁止：", "Check whether this key is prohibited: "), key));
            }
        }
    }
    notes
}
