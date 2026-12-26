use super::{head, len16, risks, sentence_spans};
use regex::Regex;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub(crate) const BLOCK_LIMIT: usize = 1200;
pub(crate) const MARKER_ERROR: &str = "Translation changed protected markers";

const LOCATION: &str = concat!(
    r#"\]\((?:[^()\r\n]|\([^()\r\n]*\))+\)|(?i:https?|ftp)://[^\s<>"'`，。；！？、：“”‘’（）【】]+"#,
    r#"|(?:[a-zA-Z]:[\\/]|\\\\|~/|(?:^|[\s("'“‘（：=])\.?\.?/"#,
    r"|\p{Han}(?:\.{1,2}/|/[a-zA-Z0-9_.-]+/)",
    r"|(?:\$(?:\([A-Za-z_][\w.]*\)|\{[A-Za-z_]\w*\}|[A-Za-z_]\w*)|%[A-Za-z_]\w*%)[\\/])",
    r#"[^<>:"'|?*\s`，。；！？、：“”‘’（）【】]+|[A-Za-z0-9_.+-]{1,64}@[A-Za-z0-9_.-]+\.[a-zA-Z]{2,}"#,
);
const INLINE: &str = concat!(
    r"``(?:[^`\r\n]|`[^`\r\n])+``|`[^`\r\n]+`",
    r"|</?[a-zA-Z][a-zA-Z0-9_:-]*(?:(?:[ \t]+|=)[^<>\r\n]*)?/?>",
    r"|&(?:#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z][a-zA-Z0-9]+);",
);
const BBCODE: &str = r"(?i:\[/?(?:color|size|font|url|b|i|s|u|spoiler|strike|quote|center|sub|sup)(?:=[^\r\n\[\]]+)?\])";
// 快捷键是具体的按键序列，不是待译短语。两个连续的组合键也不能换序。
const SHORTCUT: &str = concat!(
    r"(?i:(?-u:\b)(?:(?:ctrl|control|shift|alt|opt(?:ion)?|cmd|command|win(?:dows)?|meta)[ \t]*\+[ \t]*){1,5}",
    r"(?:(?:[a-z0-9]|f[0-9]{1,2}|enter|return|esc(?:ape)?|tab|space(?:bar)?|backspace|del(?:ete)?|insert|home|end|page[ \t]?(?:up|down)|up|down|left|right)(?-u:\b)|[+/,.;=-]))"
);
// 允许译源在内部记号中加空格或转换全半角。源文中长得像记号的文字也先收起来，
// 不能把用户写的 [[ LX1 ]] 当作地址或参数来回填。
const MARKER: &str = concat!(
    r"(?i:[\[［][\p{Zs}\t]*[\[［][\p{Zs}\t]*[lｌ][\p{Zs}\t]*[xｘ]+[\p{Zs}\t]*",
    r"(?:(?:[bｂ][\p{Zs}\t]*)?[0-9０-９]+|pair|title|ｐａｉｒ|ｔｉｔｌｅ)[\p{Zs}\t]*[\]］][\p{Zs}\t]*[\]］])",
);

pub(crate) fn canonical_markers(text: &str, streaming: bool) -> Cow<'_, str> {
    if !text.contains(['[', '［']) {
        return Cow::Borrowed(text);
    }
    let text = if streaming {
        let partial = re!(r"[\[［](?:[\p{Zs}\t]*[\[［][\p{Zs}\tA-Za-zＡ-Ｚａ-ｚ0-9０-９]*[\]］]?[\p{Zs}\t]*)?$");
        partial.find(text).map_or(text, |m| &text[..m.start()])
    } else {
        text
    };
    // 只规范记号本身。段号、顺序、重复和缺失仍由原本的结构校验决定。
    re!(MARKER).replace_all(text, |c: &regex::Captures<'_>| {
        c[0].nfkc().filter(|ch| !ch.is_whitespace()).map(|ch| ch.to_ascii_uppercase()).collect::<String>()
    })
}
const PLACEHOLDER: &str = concat!(
    r"\{\{[^\r\n{}]+\}\}|\$?\{[^\s{}\r\n][^{}\r\n]{0,100}\}|\$\([A-Za-z_][\w.]*\)",
    r"|%[A-Za-z_][A-Za-z0-9_]*%|%(?:[0-9]+\$)?[-+0#]*[0-9]*(?:\.[0-9]+)?[diuoxXfFeEgGcsap]|%(?:%|L?[1-9][0-9]*|n)",
    r"|\[(?:[A-Z0-9]|(?i:F[0-9]{1,2}|(?:Ctrl|Shift|Alt|Cmd|Esc|Enter|Tab|Space|Backspace|Delete|Home|End|PageUp|PageDown|Up|Down|Left|Right)(?:\+[A-Za-z0-9_]+)*))\]",
);
const LAYOUT: &str = r"\\[|*_]| {0,32}[|\t][ \t|]*|\*\*|~~|(?-i:__[A-Z][A-Z0-9_]*__)|__|[_*]";

// 保护和“复制路径或链接”必须使用同一处边界。引号和句号属于正文，但 URL 自己的括号要保留。
fn location_range(text: &str, mut range: Range<usize>) -> Range<usize> {
    // 汉字和绝对路径常常紧贴；只有 /目录/ 这类明确路径才吃掉边界，避免把“确定/取消”当成文件。
    if let Some(first) = text[range.clone()].chars().next().filter(|c| !c.is_ascii() && c.is_alphabetic()) {
        let rest = &text[range.start + first.len_utf8()..range.end];
        if rest.starts_with(['/', '.']) && rest.contains('/') {
            range.start += first.len_utf8();
        }
    }
    let raw = &text[range.clone()];
    if raw.starts_with("](") {
        return range;
    }
    let variable = raw.starts_with(['$', '%']) && raw.contains(['/', '\\']);
    let windows = raw.starts_with(r"\\") || variable && raw.contains('\\') || raw.as_bytes().get(1) == Some(&b':')
        && raw.as_bytes().get(2).is_some_and(|b| matches!(b, b'/' | b'\\'));
    let url = raw.split_once("://").is_some_and(|(scheme, _)| {
        ["http", "https", "ftp"].iter().any(|s| scheme.eq_ignore_ascii_case(s))
    });
    if !windows && !url && !variable {
        let path = raw.trim_start_matches([' ', '\t', '\r', '\n', '(', '（', '"', '\'', '“', '‘', '：', '=']);
        if !path.starts_with(['/', '.', '~']) || !path.contains('/') {
            return range;
        }
        range.start += raw.len() - path.len();
    }
    let quote = text[..range.start].chars().next_back().and_then(|c| match c {
        '"' | '\'' => Some(c),
        '“' => Some('”'),
        '‘' => Some('’'),
        _ => None,
    });
    if url {
        // BBCode 闭标签不是地址的一部分；还原时仍要单独核对标签顺序。
        if let Some(tag) = re!(BBCODE).find_iter(raw).find(|m| m.as_str().starts_with("[/")) {
            range.end = range.start + tag.start();
        }
    } else {
        if let Some(close) = quote {
            let rest = &text[range.start..];
            if let Some(end) = rest.find([close, '\r', '\n']) {
                if rest[end..].starts_with(close) {
                    return range.start..range.start + end;
                }
            }
        }
        if text[range.end..].starts_with(' ') {
            // Program Files、Application Support 等中间目录允许空格，不跨过另一个独立路径或句子。
            let suffix = text[range.end..].split(['\r','\n','\t','"', '\'', '<','>',':','|','?','*','`','，','。','；','！','？','、','：','“','”','‘','’',',',';']).next().unwrap_or("");
            let file = re!(r"\.[a-zA-Z0-9]{1,12}\.?$");
            if !file.is_match(raw) {
                let mut end = range.end;
                let mut boundary = false;
                for segment in suffix.split(' ') {
                    if segment.starts_with(['/', '~', '$', '%']) || segment.starts_with(r"\\") || segment.starts_with("--")
                        || re!(r"(?i-u)^(?:and|or|then|is|was|not|could|cannot|does|from|to|with)$").is_match(segment)
                    {
                        boundary = true;
                        break;
                    }
                    end += segment.len();
                    if segment.contains(['/', '\\']) || file.is_match(segment) {
                        range.end = end;
                    }
                    if file.is_match(segment) {
                        boundary = true;
                        break;
                    }
                    end += 1;
                }
                // 单独一行、没有明确文件扩展名时，空格可能属于用户目录名。不要外发后半个目录。
                if windows && !boundary && text[..range.start].rsplit(['\r', '\n']).next().is_none_or(|s| s.trim().is_empty())
                    && !re!(r"(?i)^\s+(?:is|was|not|could|cannot|can['’]t|does|doesn['’]t)\b").is_match(&text[range.end..])
                {
                    range.end = end - 1;
                }
            }
        }
        // 中文说明常紧跟扩展名。只认明确的句法衔接，目录名和中文文件名本身仍受保护。
        let last = text[range.clone()].rsplit(['/', '\\']).next().unwrap_or("");
        if let Some(m) = re!(r"\.[a-zA-Z0-9]{1,12}(查看|然后|之后|重试|即可|并|进行|文件中|中的)").captures(last) {
            range.end -= last.len() - m.get(1).unwrap().start();
        }
    }
    let value = &text[range.clone()];
    let mut kept = value.trim_end_matches(['.', ',', ';', ':', '!', '?']);
    for mark in ["**", "~~", "__", "_", "*"] {
        if let Some(plain) = kept.strip_suffix(mark) {
            let line = text[..range.start].rsplit(['\r', '\n']).next().unwrap_or("");
            if (line.ends_with(mark) || matches!(mark, "**" | "~~")) && line.matches(mark).count() % 2 == 1 {
                kept = plain;
                break;
            }
        }
    }
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        if kept.ends_with(close) {
            let excess = kept.matches(close).count().saturating_sub(kept.matches(open).count());
            let trim = kept.chars().rev().take(excess).take_while(|c| *c == close).count();
            kept = &kept[..kept.len() - trim];
        }
    }
    if !kept.is_empty() {
        range.end = range.start + kept.len();
    }
    range
}

pub fn copyable_locations(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut cursor = 0;
    while let Some(m) = re!(LOCATION).find_at(source, cursor) {
        let range = location_range(source, m.range());
        cursor = range.end;
        let raw = &source[range];
        let location = if raw.starts_with("](") {
            // Markdown 末尾的标题和尖括号属于链接语法，不是可直接打开的地址。
            let body = raw[2..raw.len() - 1].trim();
            let title = re!(r#"\s+(?:"[^"]*"|'[^']*'|\([^()]*\))$"#).find(body);
            let target = title.map_or(body, |m| &body[..m.start()]);
            target.strip_prefix('<').and_then(|s| s.strip_suffix('>')).unwrap_or(target)
        } else {
            raw.trim()
        };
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
        let parts = [INLINE, BBCODE, LOCATION, MARKER, PLACEHOLDER, SHORTCUT, LAYOUT].join("|");
        let expression = if row { format!("(?i){parts}|{}", risks::quantity_pattern()) } else { parts };
        Regex::new(&expression).expect("invalid protected part pattern")
    })
}

pub(super) fn spans(text: &str, row: bool) -> impl Iterator<Item = Range<usize>> + '_ {
    let matcher = pattern(row);
    let mut cursor = 0;
    std::iter::from_fn(move || loop {
        let m = matcher.find_at(text, cursor)?;
        if matches!(m.as_str(), "*" | "_" | "__") {
            let left = text[..m.start()].chars().next_back();
            let right = text[m.end()..].chars().next();
            // 标识符内部的下划线和乘法星号不是排版边界。
            if left.is_some_and(char::is_alphanumeric) == right.is_some_and(char::is_alphanumeric) {
                cursor = m.end();
                continue;
            }
        }
        if !valid_placeholder(m.as_str(), &text[m.end()..]) {
            cursor = m.start() + 1;
            continue;
        }
        let mut range = location_range(text, m.range());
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
    replace_ranges(text, spans(text, row), |part, _| replace(part))
}

fn replace_ranges(
    text: &str,
    ranges: impl IntoIterator<Item = Range<usize>>,
    mut replace: impl FnMut(&str, Range<usize>) -> String,
) -> String {
    let mut output = String::with_capacity(text.len());
    let mut offset = 0;
    for span in ranges {
        output.push_str(&text[offset..span.start]);
        offset = span.end;
        output.push_str(&replace(&text[span.clone()], span));
    }
    output.push_str(&text[offset..]);
    output
}

pub(super) fn plain(text: &str) -> String {
    replace_spans(text, false, |_| " ".to_owned())
}

// 固定值不能参与命中，也不能把占位符两边的词拼成一个词组。强调标记本身不隔断词组。
pub(super) fn term_material(text: &str) -> String {
    let row = text.contains(['|', '\t']);
    replace_ranges(text, link_ranges(text, row), |span, _| {
        if matches!(span, "**" | "~~" | "__" | "_" | "*") { String::new() } else { "\0".into() }
    })
}

#[derive(Clone)]
pub(crate) struct Protected {
    pub text: String,
    prefix: String,
    offset: usize,
    parts: Vec<Literal>,
}

#[derive(Clone, PartialEq)]
struct Literal {
    value: String,
    boundary: bool,
    tight_left: bool,
    tight_right: bool,
}

pub(crate) fn protect(source: &str) -> Protected {
    protect_at(source, 0)
}

// 只在未保护的正文里找开括号，避免把行内代码里的方括号当成链接。
// 遇到 LOCATION 已识别的链接尾部再补入开头，标签里的其他标记仍按原位置编号。
fn link_ranges(source: &str, row: bool) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut opening = None;
    let mut cursor = 0;
    for span in spans(source, row) {
        let plain = &source[cursor..span.start];
        if let Some(at) = plain.rfind(['[', ']', '\r', '\n']) {
            opening = None;
            if plain.as_bytes()[at] == b'[' && !plain[..at].ends_with('\\') {
                let start = cursor + at - usize::from(plain[..at].ends_with('!'));
                opening = Some((ranges.len(), start..cursor + at + 1));
            }
        }
        if source[span.clone()].starts_with("](") {
            if let Some((index, open)) = opening.take() {
                ranges.insert(index, open);
            }
        }
        cursor = span.end;
        ranges.push(span);
    }
    ranges
}

// 同一请求内连续编号；模型把标记移到别段时，不能碰巧换回那一段的同号内容。
pub(crate) fn protect_at(source: &str, offset: usize) -> Protected {
    let mut prefix = "[[LX".to_owned();
    while source.contains(&prefix) {
        prefix.push('X');
    }
    let row = source.contains(['|', '\t']);
    let mut parts = Vec::new();
    let (mut bold, mut strike) = (false, false);
    let mark = |part: &str, span: Range<usize>| {
        // 译源会在标记两边补空格，Markdown 的 ** 贴不住正文就不再是加粗。
        // 只去掉内侧新增的水平空白，不动原文刻意留下的间距和段落边界。
        let open = match part {
            "**" => { bold = !bold; Some(bold) }
            "~~" => { strike = !strike; Some(strike) }
            "__" | "_" | "*" => Some(source[span.end..].starts_with(char::is_alphanumeric)),
            "[" | "![" => Some(true),
            _ if part.starts_with("](") => Some(false),
            _ => None,
        };
        parts.push(Literal {
            value: part.to_owned(),
            boundary: row || open.is_some() || part.starts_with([' ', '\t', '|', '<'])
                || part == r"\|" || (part.starts_with('[') && re!(BBCODE).is_match(part))
                || (part.contains('+') && re!(SHORTCUT).is_match(part)),
            tight_left: open == Some(false) && !source[..span.start].ends_with(char::is_whitespace),
            tight_right: open == Some(true) && !source[span.end..].starts_with(char::is_whitespace),
        });
        format!("{prefix}{}]]", offset + parts.len())
    };
    let text = if source.contains("](") {
        replace_ranges(source, link_ranges(source, row), mark)
    } else {
        replace_ranges(source, spans(source, row), mark)
    };
    Protected { text, prefix, offset, parts }
}

impl Protected {
    pub(crate) fn next_offset(&self) -> usize {
        self.offset + self.parts.len()
    }

    pub fn restore(&self, result: &str) -> Result<String, &'static str> {
        self.restore_inner(result, false)
    }

    pub(crate) fn preview(&self, result: &str) -> Option<String> {
        self.restore_inner(result, true).ok().filter(|s| !s.trim().is_empty())
    }

    fn restore_inner(&self, mut result: &str, streaming: bool) -> Result<String, &'static str> {
        if streaming {
            // 原文自带 [[LX 时无法区分字面内容和跨包前缀，只在终态按避碰后的前缀还原。
            if self.prefix != "[[LX" {
                return Err(MARKER_ERROR);
            }
            result = visible_prefix(result);
        }
        if self.parts.is_empty() {
            return if result.contains(&self.prefix) { Err(MARKER_ERROR) } else { Ok(result.to_owned()) };
        }
        let mut seen = vec![false; self.parts.len()];
        let mut boundary = None;
        let mut restored = String::with_capacity(result.len());
        while let Some((before, rest)) = result.split_once(&self.prefix) {
            let (raw, after) = rest.split_once("]]").ok_or(MARKER_ERROR)?;
            let id = raw.parse::<usize>().map_err(|_| MARKER_ERROR)?;
            let i = id.checked_sub(self.offset + 1).ok_or(MARKER_ERROR)?;
            let part = self.parts.get(i).ok_or(MARKER_ERROR)?;
            if seen[i] || raw.starts_with(['+', '0']) {
                return Err(MARKER_ERROR);
            }
            seen[i] = true;
            // 普通参数可随语序移动，但表格列、链接目标、标签和格式边界不可交换。
            if part.boundary {
                if boundary.is_some_and(|last| i < last) {
                    return Err(MARKER_ERROR);
                }
                boundary = Some(i);
            }
            let horizontal = [' ', '\t', '　', '\u{a0}'];
            restored.push_str(if part.tight_left { before.trim_end_matches(horizontal) } else { before });
            restored.push_str(&part.value);
            result = if part.tight_right { after.trim_start_matches(horizontal) } else { after };
        }
        restored.push_str(result);
        if (!streaming && seen.contains(&false)) || restored.contains(&self.prefix) {
            return Err(MARKER_ERROR);
        }
        Ok(restored)
    }
}

// 只隐藏包尾仍可能补全的标记；已闭合的标记始终交给还原逻辑校验。
fn visible_prefix(text: &str) -> &str {
    let text = text.trim_end();
    if let Some((body, raw)) = text.rsplit_once("[[LX") {
        let raw = raw.strip_prefix('B').unwrap_or(raw);
        if raw.strip_suffix(']').unwrap_or(raw).bytes().all(|c| c.is_ascii_digit()) {
            return body.trim_end();
        }
    }
    for prefix in ["[[L", "[[", "["] {
        if let Some(body) = text.strip_suffix(prefix) {
            return body.trim_end();
        }
    }
    text
}

pub(crate) fn grouped_parts(
    mut text: &str,
    sections: &[Protected],
    streaming: bool,
) -> Option<Vec<String>> {
    let mut parts = Vec::with_capacity(sections.len());
    while let Some((body, rest)) = text.split_once("[[LXB") {
        let index = parts.len() + 1;
        if body.trim().is_empty() || index >= sections.len() {
            return None;
        }
        // 即使分隔符只收到一半，前一段也必须已经收齐所有行内标记。
        parts.push(sections[index - 1].restore(body.trim()).ok()?);
        let marker = format!("{index}]]");
        if streaming && marker.starts_with(rest) {
            return Some(parts);
        }
        text = rest.strip_prefix(&marker)?;
    }

    let section = sections.get(parts.len())?;
    let tail = section.restore_inner(text.trim(), streaming).ok()?;
    if !tail.is_empty() {
        parts.push(tail);
    }
    (!parts.is_empty() && (streaming || parts.len() == sections.len())).then_some(parts)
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

pub(crate) fn retry_halves(text: &str) -> Option<(&str, &str, &str)> {
    if len16(text) < 160 || text.contains(['|', '\t']) || text.contains("[[LX") {
        return None;
    }
    let middle = text.len() / 2;
    let spans = link_ranges(text, false);
    let safe = |&i: &usize| i.abs_diff(middle) <= middle / 2
        && !spans.iter().any(|r| r.start < i && i < r.end);
    // 先找接近中点的完整句，再找分句或词间空白。没有安全断点就不硬切。
    let at = sentence_spans(text).into_iter().map(|(i, _)| i).filter(safe)
        .min_by_key(|i| i.abs_diff(middle))
        .or_else(|| text.char_indices().filter(|(_, c)| c.is_whitespace() || ",;:，；、：".contains(*c))
            .map(|(i, c)| i + c.len_utf8()).filter(safe).min_by_key(|i| i.abs_diff(middle)))?;
    let first = text[..at].trim_end();
    let second = text[at..].trim_start();
    if literal_text(first) || literal_text(second) {
        return None;
    }
    // 改变行首/末可能改变路径等保护项的解析。切分后必须仍保护完全相同的材料。
    let mut parts = protect(first).parts;
    parts.extend(protect(second).parts);
    (parts == protect(text).parts).then(|| (first, &text[first.len()..text.len()-second.len()], second))
}

fn literal_text(text: &str) -> bool {
    !re!(r"\p{L}").is_match(&replace_spans(text, text.contains(['|','\t']), |_| String::new()))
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
    split_blocks(source, false)
}

// 仅为判定围栏、缩进代码剥离引用前缀；原样保留的片段仍取自未修改的输入。
fn quote_body(mut line: &str) -> (usize, &str) {
    let mut depth = 0;
    while let Some(inner) = line.trim_start_matches([' ', '\t']).strip_prefix('>') {
        depth += 1;
        line = inner.strip_prefix([' ', '\t']).unwrap_or(inner);
    }
    (depth, line)
}

pub(crate) fn split_blocks(source: &str, item_lines: bool) -> Vec<Segment> {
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
        let (depth, body) = quote_body(line);
        if let Some(fence) = re!(r"^\s*(?:(?:[-*+]|\d+[.)])[ \t]+)?(`{3,}|~{3,})").captures(body) {
            split.flush();
            let marker = fence[1].chars().next().unwrap();
            // 未闭合围栏在引用内仍是代码，但引用外的下一段不能被一起吞掉。
            while i < lines.len() {
                let (level, inside) = quote_body(lines[i]);
                if level < depth && !inside.trim().is_empty() {
                    break;
                }
                let end = inside.trim();
                i += 1;
                if level == depth && end.len() >= fence[1].len() && end.chars().all(|ch| ch == marker) {
                    break;
                }
            }
            split.add(&lines[start..i].concat(), true);
        } else if line.trim().is_empty() {
            split.flush();
            split.before.push_str(line);
        } else if re!(r"^(?: {4,}|[ \t]*\t[ \t]*)\S").is_match(body)
            && re!(r"[;{}]\s*$|^\s*(?:#|//|def |class |function |import |return |const |let |var )|^\s*[a-zA-Z0-9_]+\s*(?:=|\()").is_match(body) {
            split.flush();
            while i < lines.len() {
                let (level, inside) = quote_body(lines[i]);
                if level != depth || !(inside.starts_with("    ") || inside.starts_with('\t')) {
                    break;
                }
                i += 1;
            }
            split.add(&lines[start..i].concat(), true);
        } else if shapes[start].is_some()
            && (start > 0 && shapes[start-1] == shapes[start] || shapes.get(i) == Some(&shapes[start])) {
            split.flush();
            for piece in chunks(line) { split.add(piece, false); }
        } else if item_lines && line.contains(['×', '✕']) && super::item_parts(line.trim()).is_some() {
            // 截图里相邻的物品名不是第一件物品的用途说明。先分出稳定的行身份，再决定是否合并请求。
            split.flush();
            split.add(line, false);
        } else if let Some(prefix) = re!(r"^\s*(?:#{1,6}|>|[-*+]|[0-9]+[.)])[ \t]+(?:\[[ xX-]\][ \t]+)?").find(line) {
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
