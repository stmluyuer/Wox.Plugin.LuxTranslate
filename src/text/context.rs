use super::{head, len16, sentence_spans, tail, tokens};
use crate::domain::{tr, Edition, ReadingLine, Unit};
use unicode_normalization::UnicodeNormalization;

pub fn detect_language(text: &str) -> &'static str {
    let (mut han, mut latin, mut cyrillic, mut hangul, mut kana, mut arabic, mut total) =
        (0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    for ch in text.chars().filter(|ch| !ch.is_whitespace()) {
        total += 1;
        match ch as u32 {
            0x4e00..=0x9fff | 0x3400..=0x4dbf | 0xf900..=0xfaff => han += 1,
            0x3040..=0x30ff => kana += 1,
            0xac00..=0xd7af => hangul += 1,
            0x0400..=0x04ff => cyrillic += 1,
            0x0600..=0x06ff | 0x0750..=0x077f | 0xfb50..=0xfdff | 0xfe70..=0xfeff => arabic += 1,
            0x41..=0x5a | 0x61..=0x7a | 0x00c0..=0x024f => latin += 1,
            _ => {}
        }
    }
    let significant = |n: u64| n * 10 > total * 3;
    if kana > 0 && significant(kana + han) {
        return "ja";
    }
    if significant(hangul) {
        return "ko";
    }
    if significant(han) {
        return "zh";
    }
    if significant(arabic) {
        return "ar";
    }
    if significant(cyrillic) {
        return "ru";
    }
    if latin * 2 > total {
        if re!(r"[ßüöäÜÖÄ]").is_match(text) {
            return "de";
        }
        if re!(r"[çèêëàâîïôùûœÇÈÊËÀÂÎÏÔÙÛŒ]").is_match(text) {
            return "fr";
        }
    }
    "en"
}

pub fn item_parts(raw: &str) -> Option<(&str, &str)> {
    let parts =
        re!(r"^(\p{L}[\p{L}\p{M}'’.-]*(?:[ \t]+\p{L}[\p{L}\p{M}'’.-]*){0,3})([ \t]*[×✕][ \t]*[0-9]{1,8})$")
            .captures(raw)?;
    Some((parts.get(1)?.as_str(), parts.get(2)?.as_str()))
}

// 只有句尾补语可能改变前句极性或必要条件时才要求两种读法，不按速度或大小写猜测。
pub(crate) fn continuation(previous: &str, raw: &str) -> Option<String> {
    let last = previous.trim().rsplit('\n').next()?.trim();
    let next = raw.trim();
    let turn = re!(r"^(?:[^\s:：]{1,18}[:：]\s*|[-–—]\s+|[「『【])");
    if last.is_empty()
        || len16(last) > 360
        || len16(next) > 110
        || last.ends_with(['.', '!', '?', '。', '！', '？', ':'])
        || turn.is_match(last)
        || turn.is_match(next)
        || next.contains(['\r', '\n'])
        || re!(r"(?i)\[\[LX|[<>{}|%\x60\\]|https?:|[a-z]:/").is_match(&format!("{last}{next}"))
    {
        return None;
    }
    let negative =
        re!(r"(?i)(?-u:\b)(?:can(?:not|['’]t)|could(?:\s+not|n['’]t)|never|not|no)(?-u:\b)").is_match(last);
    let emphasis = negative
        && re!(r"(?i)^(?:enough|too (?:much|often|highly|soon)|any (?:more|less))(?-u:\b)").is_match(next);
    let qualification =
        re!(r"(?i)^(?:unless|except(?:\s+(?:for|when|if))?|only if|provided that|but not)\s+\S")
            .is_match(next);
    (emphasis || qualification).then(|| format!("{last} {next}"))
}

pub fn alternatives(e: &Edition, standalone: &str, zh: bool) -> String {
    if !e.ambiguous {
        return String::new();
    }
    let emphasis = e.references.last().is_some_and(|s| {
        re!(r"(?i)(?-u:\b)(?:can(?:not|['’]t)|could(?:\s+not|n['’]t)|never)\s+(?:recommend|thank|praise|stress|emphasize|emphasise|appreciate|say)(?-u:\b)").is_match(s)
    }) && e.units.first().is_some_and(|u| re!(r"(?i)^enough(?-u:\b)").is_match(u.source.trim()));
    let label = if emphasis {
        tr(zh, "若接上句（强调程度）：", "If continued (emphasis): ")
    } else {
        tr(zh, "若接上句：", "If continued: ")
    };
    let joined = if e.alternative.is_empty() {
        tr(zh, "可能改变上句含义，请显式合译", "Meaning may change. Translate both together.")
    } else {
        &e.alternative
    };
    let separator = if e.previous_target.is_empty() { "" } else { " —— " };
    format!(
        "{label}{joined}\n{}{}{separator}{standalone}",
        tr(zh, "若独立说：", "If separate: "),
        e.previous_target
    )
}

pub fn identity_notice(raw: &str, text: &str, from: &str, to: &str, zh: bool) -> String {
    let name = item_parts(raw).map_or(raw.trim(), |(name, _)| name);
    if from == to
        || raw.trim() != text.trim()
        || !matches!(to, "zh" | "ja" | "ko")
        || !re!(r"^[A-Za-z][a-z]{2,}(?: [A-Za-z][a-z]+){0,2}$").is_match(name)
    {
        return String::new();
    }
    tr(zh, "原词未变化 · 可补用途或带参考精译", "Unchanged · Add context or refine").to_owned()
}

// 只有两个版本都只出现同一个星期、且没有其它时点时，才把明确的开区间纠正为 before。
pub(crate) fn strict_weekday(raw: &str, translation: &str) -> String {
    let mut dates = re!(r"[本下这]?(?:周|星期)([一二三四五六日天])").captures_iter(raw);
    let Some(date) = dates.next() else {
        return translation.to_owned();
    };
    if dates.next().is_some()
        || !raw[date.get(0).unwrap().end()..].starts_with("之前")
        || re!(r"不晚于|截至|最迟|之前或|[早晚]上|下午|中午|[0-9]+[点时:]").is_match(raw)
    {
        return translation.to_owned();
    }
    let day = match &date[1] {
        "一" => "monday",
        "二" => "tuesday",
        "三" => "wednesday",
        "四" => "thursday",
        "五" => "friday",
        "六" => "saturday",
        _ => "sunday",
    };
    let mut english =
        re!(r"(?i-u)\b(?:Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday)\b").find_iter(translation);
    let Some(first) = english.next() else {
        return translation.to_owned();
    };
    if english.next().is_some() || !first.as_str().eq_ignore_ascii_case(day) {
        return translation.to_owned();
    }
    let Some(by) = re!(r"(?i)(?-u:\b)by\s+(?:(?:next|this)\s+)?$").find(&translation[..first.start()]) else {
        return translation.to_owned();
    };
    let start = by.start();
    let replacement = match &translation[start..start + 2] {
        "By" => "Before",
        "BY" => "BEFORE",
        _ => "before",
    };
    format!("{}{replacement}{}", &translation[..start], &translation[start + 2..])
}

fn spans(text: &str) -> Vec<(usize, &str)> {
    sentence_spans(text)
        .into_iter()
        .filter_map(|(at, s)| {
            let sentence = s.trim();
            (!sentence.is_empty()).then_some((at, sentence))
        })
        .collect()
}

pub(crate) fn passage_context(prior: &[Unit], current: &str) -> Vec<String> {
    let capitalized = re!(r"\b\p{Lu}[\p{L}\p{M}'’-]+\b");
    let mut names = std::collections::HashMap::new();
    for (_, sentence) in spans(current) {
        for word in capitalized.find_iter(sentence) {
            // 至少一次出现在句中，避免把两处恰好在句首的普通词当作专名。
            *names.entry(word.as_str()).or_insert(false) |= word.start() != 0;
        }
    }

    let mut references = Vec::new();
    let mut budget = 600;
    let mut lookback = 8192;
    for unit in prior.iter().rev().take(32) {
        if unit.fixed || unit.pending || unit.failed {
            break;
        }
        let source = unit.source.as_str();
        let size = len16(source);
        if size > lookback {
            break;
        }
        lookback -= size;
        // 先按整段识别保护项，避免分句切开标记后误收其中一部分。
        if source.contains("[[LX") || tokens::spans(source, false).next().is_some() {
            continue;
        }
        for (_, sentence) in spans(source).into_iter().rev() {
            let size = len16(sentence);
            if size > budget || references.iter().any(|s| s == sentence) {
                continue;
            }
            // 最近两句保留衔接；更早的句子只补本组再次出现的名字。
            if references.len() >= 2 && !capitalized.find_iter(sentence).any(|word| {
                names.get(word.as_str()).is_some_and(|&inside| inside || word.start() != 0)
            }) {
                continue;
            }
            references.insert(0, sentence.to_owned());
            budget -= size;
            if references.len() == 4 || budget == 0 {
                return references;
            }
        }
    }
    references
}

// 仅比较上屏末尾与本屏开头完整句。返回本屏 UTF-16 书签和前屏裁剪用的字节位置。
fn overlap(previous: &str, current: &str) -> Option<(usize, usize)> {
    if previous.is_empty() || current.is_empty() || previous.trim() == current.trim() {
        return None;
    }
    let end = tail(previous, 4096);
    let all = spans(end);
    let mut a = &all[all.len().saturating_sub(32)..];
    if previous.len() > end.len() && a.first().is_some_and(|s| s.0 == 0) && a.len() < 32 {
        a = &a[1..];
    }
    let b = spans(head(current, 4096));
    let count = a.len().min(b.len().saturating_sub(1));
    for n in (1..=count).rev() {
        let suffix = &a[a.len() - n..];
        if !suffix.iter().zip(&b).all(|(x, y)| x.1 == y.1) {
            continue;
        }
        if suffix.iter().all(|s| s.1 == suffix[0].1) && (n > 1 || len16(suffix[0].1) < 24) {
            continue;
        }
        let at = b[n].0;
        if at == 0 || re!(r"[\x60|\t]|~~~").is_match(&current[..at]) || b[n].1 == b[n - 1].1 {
            continue;
        }
        return Some((len16(&current[..at]), previous.len() - end.len() + suffix[0].0));
    }
    None
}

#[derive(Default)]
pub struct ContextWindow {
    pub references: Vec<String>,
    pub used: Vec<ReadingLine>,
    pub at: Option<usize>,
}

pub fn context_window(lines: &[ReadingLine], current: &str) -> ContextWindow {
    let seam = lines.last().filter(|l| !l.removed).and_then(|line| overlap(&line.text, current));
    let mut window = ContextWindow { at: seam.map(|s| s.0), ..Default::default() };
    let mut budget = 360;
    let mut remaining = 2;
    for (i, line) in lines.iter().enumerate().rev().take(2) {
        if budget == 0 || remaining == 0 {
            break;
        }
        if line.removed {
            continue;
        }
        let mut source = line.text.as_str();
        if let Some((_, end)) = seam.filter(|_| i + 1 == lines.len()) {
            source = &source[..end];
        }
        source = source.trim();
        if source.is_empty() {
            continue;
        }
        // 只取最近的完整句，整句放不下时不截掉句首否定词，也不跳去更早的前文。
        let sample = tail(source, 1024);
        let sentences = spans(sample);
        let mut kept = "";
        for &(start, _) in sentences.iter().rev().take(remaining) {
            if start == 0 && sample.len() != source.len() || len16(&sample[start..]) > budget {
                break;
            }
            kept = &sample[start..];
            remaining -= 1;
        }
        if kept.is_empty() {
            break;
        }
        window.used.insert(0, line.clone());
        window.references.insert(0, kept.to_owned());
        budget -= len16(kept);
        if kept.len() < source.len() {
            break;
        }
    }
    window
}

pub struct ReadingView {
    pub fresh: String,
    pub label: String,
    pub preview: String,
    pub start: usize,
}

pub fn reading_view(units: &[Unit], zh: bool) -> Option<ReadingView> {
    let start = units.iter().position(|u| u.continues).filter(|i| *i > 0)?;
    let render =
        |parts: &[Unit]| parts.iter().flat_map(|u| [u.before.as_str(), u.text.as_str()]).collect::<String>();
    let fresh = render(&units[start..]).trim_start().to_owned();
    let label = tr(zh, "从这里接读", "Continue here").to_owned();
    let preview = format!("{}\n\n── {label} ──\n{fresh}", render(&units[..start]).trim_end());
    Some(ReadingView { fresh, label, preview, start })
}

pub fn qualifier_end(units: &[Unit]) -> Option<usize> {
    let warning = re!(
        r"(?i)(?:^|[\n。.!?;:,、])[\s#*_>※⚠️【「\[(-]*(?:warning|caution|danger|exceptions?|警告|注意|危険|危险|危險|例外)|⚠"
    );
    let condition = re!(
        r"(?i)(?-u:\b)(?:unless|except|only\s+(?:if|when)|not\s+until|must\s+not|mustn't)(?-u:\b)|除非|仅当|僅當|只有|否则|否則|但し|ただし|を除き"
    );
    let forbid = re!(
        r"(?i)(?:^|[\n.!?;:,])\s*(?:please\s+)?do\s+not(?-u:\b)|(?-u:\b)(?:however|but)[,\s]+(?:do\s+not|don't|never)(?-u:\b)|但(?:是)?[,、\s]*(?:不要|不能|不可|不得|并非|並非)|(?:不过|不過)[,、\s]*(?:不要|不能|不可|不得|并非|並非)|请勿|請勿|切勿|严禁|嚴禁|禁止"
    );
    let consequence = re!(
        r"(?i)(?-u:\b)(?:irreversible|(?:cannot|can't|can not)\s+be\s+(?:undone|reversed|recovered)|(?:also|permanently)\s+delete[sd]?)(?-u:\b)|不可逆|无法(?:撤销|恢复)|無法(?:撤銷|恢復)|永久(?:删除|刪除)|除外|場合(?:のみ|に限り)|を除く|(?:元に戻|取り消)せ(?:ない|ません)|てはいけ(?:ない|ません)"
    );
    let mut next = None;
    for (i, unit) in units.iter().enumerate().rev() {
        if unit.fixed && !unit.source.contains('⚠') {
            continue;
        }
        let text = unit.source.trim().nfkc().collect::<String>().replace('’', "'");
        if text.is_empty() {
            continue;
        }
        let mut found = false;
        for (index, pattern) in [warning, condition, forbid].iter().enumerate() {
            for cue in pattern.find_iter(&text) {
                let rest = &text[cue.end()..];
                if index == 0
                    && cue.as_str() != "⚠"
                    && !re!(r"^(?:$|[:!。.\n\]】」)*]| +[-—])").is_match(rest)
                {
                    if !cue.as_str().contains('⚠') {
                        continue;
                    }
                }
                if cue.as_str() == "只有" && !re!(r"^.{1,40}才").is_match(rest)
                    || cue.as_str() == "ただし" && rest.starts_with('い')
                {
                    continue;
                }
                // 独立的 Warning: 或句尾「ただし、」还没说出条件，必须等下一段也完成。
                if next.is_some() && !re!(r"[\p{L}\p{N}]").is_match(rest) {
                    return next;
                }
                found = true;
            }
        }
        if found || consequence.is_match(&text) {
            return Some(i);
        }
        next = Some(i);
    }
    None
}

pub fn waiting_on_qualifier(units: &[Unit]) -> bool {
    qualifier_end(units).is_some_and(|end| units[..=end].iter().any(|u| u.pending))
}
