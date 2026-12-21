use super::{head, len16, risks, sentence_spans};
use regex::Regex;
use std::ops::Range;
use std::sync::OnceLock;

pub(crate) const BLOCK_LIMIT: usize = 1200;
pub(crate) const MARKER_ERROR: &str = "Translation changed protected markers";

const LOCATION: &str = r#"\]\((?:[^()\r\n]|\([^()\r\n]*\))+\)|(?:https?|ftp)://[^\s<>"'`，。；！？]*[^\s<>"'`，。；！？.,;:!?)\]]|(?:[a-zA-Z]:[\\/]|\\\\|(?:^|\s)[.~]?\.?/)[^<>:"|?*\s`]+|[A-Za-z0-9_.+-]{1,64}@[A-Za-z0-9_.-]+\.[a-zA-Z]{2,}"#;
const INLINE: &str = r"``[^`\r\n]+``|`[^`\r\n]+`|</?[a-zA-Z][a-zA-Z0-9_:-]*(?:[ \t]+[^<>\r\n]*)?/?>";
const PLACEHOLDER: &str = r"\{\{[^\r\n{}]+\}\}|\$?\{[^\s{}\r\n][^{}\r\n]{0,100}\}|%[A-Za-z_][A-Za-z0-9_]*%|%(?:[0-9]+\$)?[-+0#]*[0-9]*(?:\.[0-9]+)?[diuoxXfFeEgGcsap]|\[(?:[A-Z0-9]|F[0-9]{1,2}|(?:Ctrl|Shift|Alt|Cmd|Esc|Enter|Tab|Space|Backspace|Delete|Home|End|PageUp|PageDown|Up|Down|Left|Right)(?:\+[A-Za-z0-9_]+)*)\]";
const LAYOUT: &str = r"\\\|| {0,32}[|\t][ \t|]*|\*\*|~~";

pub fn copyable_locations(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    for m in re!(LOCATION).find_iter(source) {
        let raw = m.as_str();
        let location = if raw.starts_with("](") { &raw[2..raw.len() - 1] } else { raw.trim() };
        if !location.is_empty() && !found.iter().any(|item| item == location) {
            found.push(location.to_owned());
        }
    }
    found
}

// Rust 正则没有负向前瞻。只查看后一个字符，不消耗它，避免吞掉紧邻的下一个占位符。
fn valid_placeholder(token: &str, following: &str) -> bool {
    if token.starts_with('[') {
        return !following.starts_with('(');
    }
    !token.starts_with('%')
        || token.ends_with('%')
        || !following.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
}

pub(super) fn placeholders(text: &str) -> impl Iterator<Item = &str> {
    re!(PLACEHOLDER)
        .find_iter(text)
        .filter_map(move |m| valid_placeholder(m.as_str(), &text[m.end()..]).then_some(m.as_str()))
}

fn pattern(row: bool) -> &'static Regex {
    static BASE: OnceLock<Regex> = OnceLock::new();
    static TABLE: OnceLock<Regex> = OnceLock::new();
    let cell = if row { &TABLE } else { &BASE };
    cell.get_or_init(|| {
        let parts = [INLINE, LOCATION, PLACEHOLDER, LAYOUT].join("|");
        let expression = if row { format!("(?i){parts}|{}", risks::quantity_pattern()) } else { parts };
        Regex::new(&expression).expect("invalid protected part pattern")
    })
}

pub(super) fn spans(text: &str, row: bool) -> impl Iterator<Item = Range<usize>> + '_ {
    let matcher = pattern(row);
    let mut cursor = 0;
    std::iter::from_fn(move || loop {
        let m = matcher.find_at(text, cursor)?;
        if !valid_placeholder(m.as_str(), &text[m.end()..]) {
            cursor = m.start() + 1;
            continue;
        }
        let mut range = m.range();
        if row && text.as_bytes().get(m.end()).is_some_and(u8::is_ascii_alphabetic) {
            if let Some(shorter) = risks::without_partial_unit(m.as_str()) {
                range.end = range.start + shorter;
            }
        }
        cursor = range.end;
        return Some(range);
    })
}

pub(super) fn replace_spans(text: &str, row: bool, mut replace: impl FnMut(&str) -> String) -> String {
    let mut output = String::with_capacity(text.len());
    let mut offset = 0;
    for span in spans(text, row) {
        output.push_str(&text[offset..span.start]);
        output.push_str(&replace(&text[span.clone()]));
        offset = span.end;
    }
    output.push_str(&text[offset..]);
    output
}

pub(super) fn plain(text: &str) -> String {
    replace_spans(text, false, |_| " ".to_owned())
}

#[derive(Clone)]
pub(crate) struct Protected {
    pub text: String,
    prefix: String,
    parts: Vec<String>,
    row: bool,
}

pub(crate) fn protect(source: &str) -> Protected {
    let mut prefix = "[[LX".to_owned();
    while source.contains(&prefix) {
        prefix.push('X');
    }
    let row = source.contains(['|', '\t']);
    let mut parts = Vec::new();
    let text = replace_spans(source, row, |part| {
        parts.push(part.to_owned());
        format!("{prefix}{}]]", parts.len())
    });
    Protected { text, prefix, parts, row }
}

impl Protected {
    pub fn restore(&self, mut result: &str) -> Result<String, &'static str> {
        if self.parts.is_empty() {
            return Ok(result.to_owned());
        }
        let mut seen = vec![false; self.parts.len()];
        let mut boundary = None;
        let mut restored = String::with_capacity(result.len());
        while let Some((before, rest)) = result.split_once(&self.prefix) {
            restored.push_str(before);
            let (raw, after) = rest.split_once("]]").ok_or(MARKER_ERROR)?;
            let i = raw.parse::<usize>().ok().and_then(|id| id.checked_sub(1)).ok_or(MARKER_ERROR)?;
            let part = self.parts.get(i).ok_or(MARKER_ERROR)?;
            if seen[i] || !raw.bytes().all(|c| c.is_ascii_digit()) {
                return Err(MARKER_ERROR);
            }
            seen[i] = true;
            // 普通参数可随语序移动，但表格列、标签和格式边界不可交换。
            if self.row || part.starts_with([' ', '\t', '|', '<', '*', '~']) {
                if boundary.is_some_and(|last| i < last) {
                    return Err(MARKER_ERROR);
                }
                boundary = Some(i);
            }
            restored.push_str(part);
            result = after;
        }
        restored.push_str(result);
        if seen.contains(&false) || restored.contains(&self.prefix) {
            return Err(MARKER_ERROR);
        }
        Ok(restored)
    }
}

fn chunks(text: &str) -> Vec<&str> {
    if len16(text) <= BLOCK_LIMIT {
        return vec![text];
    }
    let mut ranges = spans(text, false).peekable();
    let mut result = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let remaining = &text[start..];
        let block = head(remaining, BLOCK_LIMIT);
        if block.len() == remaining.len() {
            result.push(remaining);
            break;
        }
        let after = remaining[block.len()..].chars().next().unwrap().len_utf8();
        let window = &remaining[..block.len() + after];
        let cut = sentence_spans(window).last().map(|s| s.0).filter(|&at| at != 0).unwrap_or_else(|| {
            block
                .char_indices()
                .rev()
                .find_map(|(i, c)| {
                    (c.is_whitespace() || ",;:，；、：".contains(c)).then_some(i + c.len_utf8())
                })
                .unwrap_or(block.len())
        });
        let mut end = start + cut;
        while ranges.peek().is_some_and(|span| span.end <= end) {
            ranges.next();
        }
        // 不可拆标记单独就超长时，也要完整保留，不能在下一轮重复选择同一个切点。
        if let Some(span) = ranges.peek().filter(|span| span.start < end) {
            end = if span.start > start { span.start } else { span.end };
        }
        result.push(&text[start..end]);
        start = end;
    }
    result
}

fn literal_text(text: &str) -> bool {
    !re!(r"\p{L}").is_match(&replace_spans(text, text.contains(['|','\t']), |_| String::new()))
        || re!(r#"^(?:[A-Za-z]:\\|\\\\)[^<>:"|?*]+$"#).is_match(text)
        || re!(r"(?i-u)^(?:0x[0-9a-f]+|[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}|[a-z]\w*_\w+|[\w.]+::\w+|[\w.]+\(\))$").is_match(text)
}

fn table_shape(line: &str) -> Option<(char, usize)> {
    let body = re!(r"`[^`]*`|\\\|").replace_all(line.trim(), "");
    let tabs = body.matches('\t').count();
    if tabs > 0 {
        return Some(('\t', tabs));
    }
    let body = body.strip_prefix('|').unwrap_or(&body);
    let pipes = body.strip_suffix('|').unwrap_or(body).matches('|').count();
    (pipes > 0).then_some(('|', pipes))
}

pub(crate) struct Segment {
    pub text: String,
    pub before: String,
    pub literal: bool,
}

#[derive(Default)]
struct Splitter {
    before: String,
    paragraph: String,
    parts: Vec<Segment>,
}

impl Splitter {
    fn add(&mut self, raw: &str, literal: bool) {
        let body = raw.trim();
        if body.is_empty() {
            self.before.push_str(raw);
            return;
        }
        let offset = raw.len() - raw.trim_start().len();
        self.before.push_str(&raw[..offset]);
        self.parts.push(Segment {
            before: std::mem::take(&mut self.before),
            text: body.to_owned(),
            literal: literal || literal_text(body),
        });
        self.before.push_str(&raw[offset + body.len()..]);
    }

    fn flush(&mut self) {
        if !self.paragraph.is_empty() {
            for piece in chunks(&std::mem::take(&mut self.paragraph)) {
                self.add(piece, false);
            }
        }
    }
}

pub(crate) fn split_text(source: &str) -> Vec<Segment> {
    let lines: Vec<_> = re!(r"[^\r\n]*(?:\r\n?|\n|$)")
        .find_iter(source)
        .map(|m| m.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    let shapes: Vec<_> = lines.iter().map(|line| table_shape(line)).collect();
    let mut split = Splitter::default();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let start = i;
        i += 1;
        if let Some(fence) = re!(r"^\s*(`{3,}|~{3,})").captures(line) {
            split.flush();
            let marker = fence[1].chars().next().unwrap();
            // 未闭合围栏仍是代码，不能把剩余内容送到翻译服务。
            while i < lines.len() {
                let end = lines[i].trim();
                i += 1;
                if end.len() >= fence[1].len() && end.chars().all(|ch| ch == marker) { break; }
            }
            split.add(&lines[start..i].concat(), true);
        } else if line.trim().is_empty() {
            split.flush();
            split.before.push_str(line);
        } else if re!(r"^(?: {4}|\t)\S").is_match(line)
            && re!(r"[;{}]\s*$|^\s*(?:#|//|def |class |function |import |return |const |let |var )|^\s*[a-zA-Z0-9_]+\s*(?:=|\()").is_match(line) {
            split.flush();
            while i < lines.len() && (lines[i].starts_with("    ") || lines[i].starts_with('\t')) { i += 1; }
            split.add(&lines[start..i].concat(), true);
        } else if shapes[start].is_some()
            && (start > 0 && shapes[start-1] == shapes[start] || shapes.get(i) == Some(&shapes[start])) {
            split.flush();
            for piece in chunks(line) { split.add(piece, false); }
        } else if let Some(prefix) = re!(r"^\s*(?:#{1,6}|>|[-*+]|[0-9]+[.)])[ \t]+").find(line) {
            split.flush();
            split.before.push_str(prefix.as_str());
            for piece in chunks(&line[prefix.end()..]) { split.add(piece, false); }
        } else {
            split.paragraph.push_str(line);
        }
    }
    split.flush();
    if !split.before.is_empty() {
        split.parts.push(Segment { before: String::new(), text: split.before, literal: true });
    }
    split.parts
}
