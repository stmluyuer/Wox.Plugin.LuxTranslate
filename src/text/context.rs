use super::{head, len16, sentence_spans, tail, tokens};
use crate::domain::{tr, Edition, Qualifier, ReadingLine, Unit};
use unicode_normalization::UnicodeNormalization;

pub fn detect_language(text: &str) -> &'static str {
    detect_prose(&tokens::plain(text))
}

pub(crate) fn document_language(units: &[Unit]) -> &'static str {
    // 目标语言跟随实际可译正文。路径、链接、标记和固定代码块的长度不应决定翻译方向。
    let mut prose = String::new();
    for u in units.iter().filter(|u| !u.fixed) {
        prose.push_str(&tokens::plain(&u.source));
    }
    detect_prose(&prose)
}

fn detect_prose(text: &str) -> &'static str {
    let (mut han, mut latin, mut cyrillic, mut hangul, mut kana, mut arabic, mut total) =
        (0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    for ch in text.chars().filter(|ch| ch.is_alphabetic()) {
        total += 1;
        match ch as u32 {
            0x4e00..=0x9fff | 0x3400..=0x4dbf | 0xf900..=0xfaff | 0x20000..=0x323af => han += 1,
            0x3040..=0x30ff | 0xff66..=0xff9f => kana += 1,
            0xac00..=0xd7af => hangul += 1,
            0x0400..=0x04ff => cyrillic += 1,
            0x0600..=0x06ff | 0x0750..=0x077f | 0xfb50..=0xfdff | 0xfe70..=0xfeff => arabic += 1,
            0x41..=0x5a | 0x61..=0x7a | 0x00c0..=0x024f => latin += 1,
            _ => {}
        }
    }
    let east = han + hangul + kana;
    if east >= 2 && latin > 0 {
        let start = text.trim_start();
        // “What is 明日方舟?” 一类句子由英语承载语法，后面的短名词不是翻译方向。
        if latin >= east && re!(r"(?i-u)^(?:what|why|how|who|when|where|which|can|could|would|should|will|do|does|did|is|are|i|we|you|he|she|they|this|that)\s+[a-z]+\b")
            .is_match(start)
        {
            return "en";
        }
        // API、长标识符、产品名不能按每个字母各算一个实词；普通英文句子则保留原有权重。
        let words = re!(r"[A-Za-z][A-Za-z0-9._+#-]*").find_iter(start);
        for word in words {
            let s = word.as_str().trim_end_matches('.');
            let n = s.bytes().filter(u8::is_ascii_alphabetic).count() as u64;
            let technical = s.bytes().skip(1).any(|b| b.is_ascii_uppercase() || !b.is_ascii_alphabetic());
            let weight = if technical {
                1
            } else if word.start() > 0 && s.as_bytes()[0].is_ascii_uppercase() {
                2
            } else if word.start() > 0 && n == latin {
                3
            } else {
                n
            };
            total -= n.saturating_sub(weight);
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
    if e.alternative.is_empty() {
        return format!("{}\n{}{standalone}",
            tr(zh, "接上句时含义可能不同 · 历史未保存接读译法", "Meaning may differ in context · Only standalone text was saved"),
            tr(zh, "若独立说：", "If separate: "));
    }
    let joined = &e.alternative;
    let separator = if e.previous_target.is_empty() { "" } else { " —— " };
    format!(
        "{label}{joined}\n{}{}{separator}{standalone}",
        tr(zh, "若独立说：", "If separate: "),
        e.previous_target
    )
}

pub fn identity_notice(raw: &str, text: &str, from: &str, to: &str, zh: bool) -> String {
    if from == to || raw.trim() != text.trim() {
        return String::new();
    }
    let name = item_parts(raw).map_or(raw.trim(), |(name, _)| name);
    if matches!(to, "zh" | "ja" | "ko")
        && re!(r"^[A-Za-z][a-z]{2,}(?: [A-Za-z][a-z]+){0,2}$").is_match(name)
    {
        return tr(zh, "原词未变化 · 可补用途或带参考精译", "Unchanged · Add context or refine").into();
    }
    // 不凭专名或缩写判错。整句仍为源语言时指出事实，让用户有机会纠正方向。
    let prose = tokens::plain(raw);
    if (from != "auto" || detect_prose(&prose) != to)
        && (re!(r"[a-z]{2,}\s+[A-Za-z]{2,}").is_match(&prose)
            || re!(r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}\p{Arabic}\p{Cyrillic}]{3,}").is_match(&prose))
    {
        return tr(zh, "译文与原文相同 · 可调整方向或换源", "Unchanged text · Check direction or provider").into();
    }
    String::new()
}

// 只有两个版本都只出现同一个星期、且没有其它时点时，才把明确的开区间纠正为 before。
pub(crate) fn strict_weekday(raw: &str, translation: &str) -> String {
    if !raw.contains("之前") {
        return translation.to_owned();
    }
    let raw = tokens::plain(raw);
    let mut dates = re!(r"[本下这]?(?:周|星期)([一二三四五六日天])").captures_iter(&raw);
    let Some(date) = dates.next() else {
        return translation.to_owned();
    };
    if dates.next().is_some()
        || !raw[date.get(0).unwrap().end()..].starts_with("之前")
        || re!(r"不晚于|截至|最迟|之前或|[早晚]上|下午|中午|[0-9]+[点时:]").is_match(&raw)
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
    // drop by / stop by 的 by 可能属于动词短语。只提示期限差异，不改写成另一个动作。
    if re!(r"(?i-u)\b(?:drop|swing|stop|come|go|pass|drive|walk|run|stand|call)(?:s|ped|ping|ing|ed)?\s+$")
        .is_match(&translation[..start])
    {
        return translation.to_owned();
    }
    // 这里已经恢复了行内代码和链接，不能把其中的字面量当成交付期限改写。
    if tokens::spans(translation, false).any(|r| r.start < first.end() && r.end > start) {
        return translation.to_owned();
    }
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

impl ReadingLine {
    pub(crate) fn new(id: &str, text: String) -> Self {
        // 先在整屏中定位围栏、缩进代码和行内保护项。先截尾或分句会丢掉开头的定界符，
        // 让首译时未发送的路径、代码等在下一屏变成普通前文。
        let mut context_start = 0;
        let mut offset = 0;
        for part in tokens::split_text(&text) {
            offset += part.before.len();
            if part.literal || part.text.contains("[[LX") {
                if !part.text.trim().is_empty() {
                    context_start = offset + part.text.len();
                }
            } else if let Some(span) = tokens::spans(&part.text, false)
                .filter(|r| part.text[r.clone()].contains(char::is_alphanumeric)).last()
            {
                context_start = offset + span.end;
            }
            offset += part.text.len();
        }
        Self { id: id.into(), text, context_start, removed: false }
    }
}

// 重框同一段长文时，仍翻译这次的全文，但不要把它再当作上一句。短促对话可能有意重复。
pub(crate) fn repeated_screen(previous: &str, current: &str) -> bool {
    let text = current.trim();
    text == previous.trim() && (text.contains(['\r', '\n']) || len16(text) >= 24)
}

pub fn context_window(mut lines: &[ReadingLine], current: &str) -> ContextWindow {
    if let Some((last, rest)) = lines.split_last() {
        if !last.removed && repeated_screen(&last.text, current) {
            lines = rest;
        }
    }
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
        source = source.trim_end();
        if source.is_empty() {
            continue;
        }
        // 只取最近的完整句，整句放不下时不截掉句首否定词，也不跳去更早的前文。
        let sample = tail(source, 1024);
        let sentences = spans(sample);
        let mut kept = "";
        for &(start, _) in sentences.iter().rev().take(remaining) {
            if start == 0 && sample.len() != source.len()
                || source.len() - sample.len() + start < line.context_start
                || len16(&sample[start..]) > budget
            {
                break;
            }
            kept = &sample[start..];
            remaining -= 1;
        }
        if kept.is_empty() {
            break;
        }
        window.used.insert(0, line.clone());
        window.references.insert(0, kept.trim_start().to_owned());
        budget -= len16(kept);
        if kept.len() < source.len() {
            break;
        }
    }
    window
}

pub struct ReadingView {
    pub fresh: String,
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
    Some(ReadingView { fresh, preview, start })
}

// 回车、预览和条件复制的默认范围一致。两种读法并存时仍复制独立句，而非说明或整段前文。
pub fn copy_target<'a>(target: &'a str, reading: Option<&'a ReadingView>, ambiguous: bool) -> &'a str {
    if ambiguous {
        target
    } else {
        reading.map_or(target, |r| &r.fresh)
    }
}

fn qualifier(source: &str) -> Qualifier {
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
    let text = source.nfkc().collect::<String>().replace('’', "'");
    let mut found = false;
    for (index, pattern) in [warning, condition, forbid].iter().enumerate() {
        for cue in pattern.find_iter(&text) {
            let rest = &text[cue.end()..];
            if index == 0 && !cue.as_str().contains('⚠')
                && !re!(r"^(?:$|[:!。.\n\]】」)*]| +[-—])").is_match(rest)
            {
                continue;
            }
            if cue.as_str() == "只有" && !re!(r"^.{1,40}才").is_match(rest)
                || cue.as_str() == "ただし" && rest.starts_with('い')
            {
                continue;
            }
            // 独立的 Warning: 或句尾「ただし、」还没说出条件，必须等下一段也完成。
            if !re!(r"[\p{L}\p{N}]").is_match(rest) {
                return Qualifier::WithNext;
            }
            found = true;
        }
    }
    if found || consequence.is_match(&text) { Qualifier::Here } else { Qualifier::None }
}

pub fn qualifier_end(units: &[Unit]) -> Option<usize> {
    let mut next = None;
    for (i, unit) in units.iter().enumerate().rev() {
        let source = unit.source.trim();
        if source.is_empty() || (unit.fixed && !source.contains('⚠')) {
            continue;
        }
        match unit.qualifier.get_or_init(|| qualifier(source)) {
            Qualifier::Here => return Some(i),
            Qualifier::WithNext => return next.or(Some(i)),
            Qualifier::None => next = Some(i),
        }
    }
    None
}

pub fn waiting_on_qualifier(units: &[Unit]) -> bool {
    let Some(first_pending) = units.iter().position(|u| u.pending) else { return false };
    qualifier_end(units).is_some_and(|end| first_pending <= end)
}
