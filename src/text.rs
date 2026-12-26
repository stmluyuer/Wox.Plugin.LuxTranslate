use crate::domain::{Term, Unit};
use icu_segmenter::{SentenceSegmenter, WordSegmenter};
use std::collections::HashMap;
use std::sync::Arc;
use unicode_normalization::UnicodeNormalization;

macro_rules! re {
    ($pattern:expr) => {{
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| regex::Regex::new($pattern).expect("invalid text pattern"))
    }};
}

pub(crate) use re;
pub(crate) mod code;
mod context;
mod risks;
mod tokens;

pub use context::*;
pub use risks::{edition_notes, quality_notes};
pub use tokens::copyable_locations;
pub(crate) use tokens::{canonical_markers, grouped_parts, protect, protect_at, retry_halves, split_blocks, split_text, Protected, BLOCK_LIMIT, MARKER_ERROR};

pub fn len16(text: &str) -> usize {
    text.encode_utf16().count()
}

// 所有公开偏移均为 UTF-16。禁止把落在代理对中间的选区挪到相邻词。
pub fn byte_at(text: &str, mut utf16: usize) -> Option<usize> {
    for (byte, ch) in text.char_indices() {
        if utf16 == 0 {
            return Some(byte);
        }
        utf16 = utf16.checked_sub(ch.len_utf16())?;
    }
    (utf16 == 0).then_some(text.len())
}

fn head(text: &str, mut budget: usize) -> &str {
    for (i, ch) in text.char_indices() {
        if ch.len_utf16() > budget {
            return &text[..i];
        }
        budget -= ch.len_utf16();
    }
    text
}

fn tail(text: &str, mut budget: usize) -> &str {
    for (i, ch) in text.char_indices().rev() {
        if ch.len_utf16() > budget {
            return &text[i + ch.len_utf8()..];
        }
        budget -= ch.len_utf16();
    }
    text
}

fn sentence_ranges<'a: 'b, 'b>(
    text: &'a str,
    boundaries: impl Iterator<Item = usize> + 'b,
) -> impl Iterator<Item = (usize, &'a str)> + 'b {
    let mut start = 0;
    boundaries.skip(1).map(move |end| {
        let span = (start, &text[start..end]);
        start = end;
        span
    })
}

fn sentence_spans(text: &str) -> Vec<(usize, &str)> {
    let segmenter = SentenceSegmenter::new(Default::default());
    sentence_ranges(text, segmenter.segment_str(text)).collect()
}

pub(crate) fn sentences(text: &str) -> Vec<&str> {
    let mut starts = sentence_spans(text)
        .into_iter()
        .filter_map(|(i, s)| (i == 0 || !s.trim().is_empty()).then_some(i))
        .collect::<Vec<_>>();
    starts.push(text.len());
    starts.windows(2).map(|pair| &text[pair[0]..pair[1]]).collect()
}

pub(crate) fn anchors(sentence: &str) -> Vec<String> {
    let mut keys: Vec<_> = tokens::spans(sentence, false).map(|span| sentence[span].to_owned()).collect();
    keys.extend(risks::quantities(sentence).into_iter().map(|m| m.key));
    keys.sort_unstable();
    keys
}

fn names(parts: &[&str]) -> HashMap<String, Option<usize>> {
    let mut positions = HashMap::new();
    for (i, sentence) in parts.iter().enumerate() {
        let plain = tokens::plain(sentence);
        for token in re!(r"[A-Za-z][A-Za-z0-9_-]*|[\u3400-\u9fff]{2,}").find_iter(&plain) {
            let name = token.as_str();
            if !re!(r"[A-Z\u3400-\u9fff]").is_match(name)
                && !re!(r"(?i)^(shift|ctrl|alt|esc|enter|tab|space)$").is_match(name)
            {
                continue;
            }
            positions
                .entry(name.to_lowercase())
                .and_modify(|prior| {
                    if *prior != Some(i) {
                        *prior = None;
                    }
                })
                .or_insert(Some(i));
        }
    }
    positions
}

// 句数相同只是必要条件。数字或格式错位、唯一保留的原名换句时，宁可保留整段。
pub(crate) fn align_text<'a>(source: &'a str, translation: &'a str) -> Vec<(&'a str, &'a str)> {
    let whole = || vec![(source, translation)];
    if source.contains(['|', '\t']) {
        return whole();
    }
    let left = sentences(source);
    if left.len() < 2 {
        return whole();
    }
    let right = sentences(translation);
    // 分句器不知道反引号或占位符范围。若切点落在保护项内，下一次单句重译会泄出其内部文字。
    let crosses = |text: &str, parts: &[&str]| {
        let mut ranges = tokens::spans(text, false).peekable();
        let mut at = 0;
        parts.iter().any(|part| {
            at += part.len();
            while ranges.peek().is_some_and(|r| r.end <= at) {
                ranges.next();
            }
            ranges.peek().is_some_and(|r| r.start < at)
        })
    };
    if left.len() != right.len()
        || crosses(source, &left) || crosses(translation, &right)
        || left
            .iter()
            .zip(&right)
            .any(|(a, b)| a.trim().is_empty() || b.trim().is_empty() || anchors(a) != anchors(b))
    {
        return whole();
    }
    let other = names(&right);
    if names(&left)
        .into_iter()
        .any(|(name, i)| matches!((i, other.get(&name)), (Some(a), Some(Some(b))) if a != *b))
    {
        return whole();
    }
    left.into_iter().zip(right).collect()
}

// 用途说明是自动复用的参考，不等同于用户主动输入的补充文字。只引用首译时可见的正文。
pub(crate) fn usage_context(source: &str) -> String {
    let mut out = String::new();
    for part in split_text(source) {
        out.push_str(&part.before);
        if part.literal || part.text.contains("[[LX") {
            if !part.text.trim().is_empty() {
                out.push('…');
            }
        } else {
            out.push_str(&tokens::replace_spans(&part.text, part.text.contains(['|', '\t']), |_| "…".into()));
        }
    }
    if out.chars().any(char::is_alphabetic) { out.trim().to_owned() } else { String::new() }
}

fn bounded(ch: Option<char>) -> bool {
    let Some(ch) = ch else {
        return false;
    };
    !matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
        && re!(r"[\p{L}\p{M}\p{N}_]").is_match(ch.encode_utf8(&mut [0; 4]))
}

pub(crate) fn term_key(text: &str) -> String {
    let normalized = text.nfkc().collect::<String>().to_lowercase();
    normalized.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn unit_terms(units: &[Unit], terms: &[Term]) -> Vec<Term> {
    if terms.is_empty() {
        return Vec::new();
    }
    let mut prose = String::new();
    for u in units.iter().filter(|u| !u.fixed) {
        prose.push_str(&tokens::term_material(&u.source));
        prose.push('\0');
    }
    matching(&prose, terms)
}

pub fn match_terms(source: &str, terms: &[Term]) -> Vec<Term> {
    if terms.is_empty() {
        return Vec::new();
    }
    matching(&tokens::term_material(source), terms)
}

fn matching(prose: &str, terms: &[Term]) -> Vec<Term> {
    let plain = term_key(prose);
    // 先匹配全文，再按每个请求的实译范围筛选。不能在这里截前几条，挤掉后文独有的术语。
    terms
        .iter()
        .filter(|term| {
            let needle = term_key(&term.source);
            if needle.is_empty() || term.target.trim().is_empty() {
                return false;
            }
            let left = bounded(needle.chars().next());
            let right = bounded(needle.chars().next_back());
            let mut offset = 0;
            while let Some(pos) = plain[offset..].find(&needle) {
                let start = offset + pos;
                let end = start + needle.len();
                if !(left && bounded(plain[..start].chars().next_back()))
                    && !(right && bounded(plain[end..].chars().next()))
                {
                    return true;
                }
                offset = start + needle.chars().next().unwrap().len_utf8();
            }
            false
        })
        .cloned()
        .collect()
}

#[derive(Clone, Debug)]
pub struct Occurrence {
    pub word: String,
    pub start: usize,
    pub sentence: Arc<str>,
    pub offset: usize,
}

const MAX_WORD_CHOICES: usize = 280;
const MAX_SENTENCE_LEN: usize = 4096;

fn hide(s: &str) -> String {
    s.encode_utf16()
        .map(|ch| match ch {
            10 => '\n',
            13 => '\r',
            _ => ' ',
        })
        .collect()
}

// 查词上下文也会发往服务，先用同样多的码元遮住代码、路径和参数，再按原位置取句。
fn lookup_text(source: &str) -> String {
    let code = re!(
        r"(?mR)^[ \t]*(?:(?:const|let|var)\s+[A-Za-z0-9_$]+\s*[:=]|(?:def|function)\s+[A-Za-z0-9_]+\s*\(|(?:import|class)\s+[A-Za-z0-9_]+|(?:[A-Za-z0-9_$]+\.)+[A-Za-z0-9_$]+\s*\()[^\r\n]*"
    );
    let mut out = String::with_capacity(source.len());
    for part in split_text(source) {
        out.push_str(&part.before);
        if part.literal {
            out.push_str(&hide(&part.text));
        } else {
            let plain = code.replace_all(&part.text, |c: &regex::Captures<'_>| hide(&c[0]));
            out.push_str(&tokens::replace_spans(&plain, false, hide));
        }
    }
    out
}

pub fn word_occurrences(source: &str) -> Vec<Occurrence> {
    let plain = lookup_text(source);
    let sentences = SentenceSegmenter::new(Default::default());
    let words = WordSegmenter::new_dictionary(Default::default());
    let mut occurrences = Vec::new();
    let mut base = 0;
    for (_, part) in sentence_ranges(&plain, sentences.segment_str(&plain)) {
        let body = part.trim_start();
        let sentence = body.trim_end();
        let length = len16(sentence);
        let sentence_start = base + len16(&part[..part.len() - body.len()]);
        base = sentence_start + length + len16(&body[sentence.len()..]);
        // 超长句不参与查词，仍按原长度推进下一句的 UTF-16 起点。
        if sentence.is_empty() || length > MAX_SENTENCE_LEN {
            continue;
        }
        let mut shared: Option<Arc<str>> = None;
        let mut start = 0;
        let mut offset = 0;
        for (end, kind) in words.segment_str(sentence).iter_with_word_type().skip(1) {
            let word = &sentence[start..end];
            if kind.is_word_like() && re!(r"\p{L}").is_match(word) {
                occurrences.push(Occurrence {
                    word: word.to_owned(),
                    start: sentence_start + offset,
                    sentence: shared.get_or_insert_with(|| Arc::from(sentence)).clone(),
                    offset,
                });
                if occurrences.len() == MAX_WORD_CHOICES {
                    return occurrences;
                }
            }
            offset += len16(word);
            start = end;
        }
    }
    occurrences
}

pub fn select_occurrence(source: &str, start: usize, word: &str) -> Option<Occurrence> {
    if word.trim() != word
        || !re!(r"\p{L}").is_match(word)
        || !source[byte_at(source, start)?..].starts_with(word)
    {
        return None;
    }
    let plain = lookup_text(source);
    let byte = byte_at(&plain, start)?;
    if !plain[byte..].starts_with(word) {
        return None;
    }
    // 手动指定位置可以在候选列表之外，不从自动分词结果中查找。
    let sentences = SentenceSegmenter::new(Default::default());
    let (begin, part) = sentence_ranges(&plain, sentences.segment_str(&plain))
        .find(|(at, s)| *at <= byte && byte + word.len() <= *at + s.len())?;
    let sentence = part.trim();
    if len16(sentence) > MAX_SENTENCE_LEN {
        return None;
    }
    let trimmed = begin + part.len() - part.trim_start().len();
    Some(Occurrence {
        word: word.to_owned(),
        start,
        sentence: Arc::from(sentence),
        offset: len16(&plain[trimmed..byte]),
    })
}
