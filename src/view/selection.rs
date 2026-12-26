//! 可选文本的拖选与复制由宿主负责。插件只处理 Wox 明确回传 Key 的 span 点击。
use super::{Effect, Lookup, Panel};
use crate::domain::{tr, Unit};
use crate::text::{align_text, byte_at, len16, select_occurrence, sentences, word_occurrences};
use crate::view::*;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{hash_map::DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Clone, Hash)]
pub struct Anchor {
    unit: usize,
    rev: String,
    source: Range<usize>,
    target: Range<usize>,
}

impl Panel {
    pub fn bind_units(&mut self, units: &[Unit]) {
        self.anchors.clear();
        // 长文在打开单段后提供逐词操作。不把整篇拆成成千上万个可聚焦控件。
        if !short(&self.raw) || !short(&self.text) || self.withheld {
            return;
        }
        let mut src = 0;
        let mut dst = 0;
        for (i, unit) in units.iter().enumerate() {
            if self.section.is_none() || units.len() > 1 {
                src += unit.before.len();
                dst += unit.before.len();
            }
            let left = src..src + unit.source.len();
            let right = dst..dst + unit.text.len();
            if self.raw.get(left.clone()) != Some(unit.source.as_str())
                || self.text.get(right.clone()) != Some(unit.text.as_str())
            {
                // 双读法、待译占位等展示文本不等于译本，不能把它的下标套到正文。
                self.anchors.clear();
                return;
            }
            if !unit.fixed && !unit.pending {
                let pairs = align_text(&unit.source, &unit.text);
                // 对齐器在锚点冲突、拆句或合句时原样返回整个段落，不能拿它猜对应句。
                if pairs.len() > 1
                    || (!unit.source.contains(['|', '\t'])
                        && sentences(&unit.source).len() == 1
                        && sentences(&unit.text).len() == 1
                        && crate::text::anchors(&unit.source) == crate::text::anchors(&unit.text))
                {
                    for (a, b) in pairs {
                        self.anchors.push(Anchor {
                            unit: self.section.unwrap_or(0) + i,
                            rev: unit.rev.clone(),
                            source: src..src + a.len(),
                            target: dst..dst + b.len(),
                        });
                        src += a.len();
                        dst += b.len();
                    }
                }
            }
            src = left.end;
            dst = right.end;
        }
        if src != self.raw.len() || dst != self.text.len() {
            self.anchors.clear();
        }
    }
}

fn short(s: &str) -> bool {
    s.encode_utf16().take(3501).count() <= 3500
}

pub(super) fn document(p: &Panel) -> u64 {
    let mut hash = DefaultHasher::new();
    (&p.id, p.section, &p.raw, &p.text, &p.anchors, p.lookup, &p.lookup_origin, p.withheld).hash(&mut hash);
    hash.finish()
}

#[derive(Clone)]
struct Hit {
    key: String,
    bytes: Range<usize>,
    start: usize,
    measure: Option<bool>,
    ordinal: usize,
    count: usize,
}

impl Hit {
    fn command(&self, source: bool) -> &'static str {
        if self.measure.is_some() {
            "measure"
        } else if source {
            "word"
        } else {
            "targetWord"
        }
    }
}

fn hits(text: &str, source: bool, doc: u64, words: bool) -> Vec<Hit> {
    let mut spans = vec![];
    if source {
        static MEASURE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"(?i)\b(?:reduc\w*|decreas\w*|increas\w*|lower\w*|rais\w*|drop\w*|fell|cut|rose)\b[^.,;!?\n]{0,36}?\b((by|to)\s+\d+(?:\.\d+)?\s*%)"
        ).expect("quantity expression")
        });
        for cap in MEASURE.captures_iter(text).take(280) {
            let value = cap.get(1).unwrap();
            let start = len16(&text[..value.start()]);
            spans.push(Hit {
                key: format!("measure-{doc:x}-{start}"),
                bytes: value.range(),
                start,
                measure: Some(cap[2].eq_ignore_ascii_case("by")),
                ordinal: 1,
                count: 1,
            });
        }
    }
    if !words || !short(text) {
        return spans;
    }
    let side = if source { "word" } else { "targetWord" };
    for word in word_occurrences(text).into_iter().take(280) {
        let start = word.start;
        let Some(i) = byte_at(text, start) else { continue };
        if !text[i..].starts_with(&word.word) || word.word.is_empty() {
            continue;
        }
        let end = start + len16(&word.word);
        spans.push(Hit {
            key: format!("{side}-{doc:x}-{start}-{end}"),
            bytes: i..i + word.word.len(),
            start,
            measure: None,
            ordinal: 0,
            count: 0,
        });
    }
    spans.sort_by_key(|hit| hit.start);
    let mut cursor = 0;
    let mut counts = HashMap::new();
    spans.retain_mut(|hit| {
        if hit.bytes.start < cursor {
            return false;
        }
        cursor = hit.bytes.end;
        let count = counts.entry(&text[hit.bytes.clone()]).or_insert(0);
        *count += 1;
        hit.ordinal = *count;
        true
    });
    for hit in &mut spans {
        hit.count = counts[&text[hit.bytes.clone()]];
    }
    spans
}

#[derive(Clone, Default)]
pub(super) struct Selection {
    doc: u64,
    pub(super) request: u64,
    prepared: bool,
    left: Vec<Hit>,
    right: Vec<Hit>,
    selected: Option<(bool, Hit)>,
    cache: HashMap<usize, String>,
    busy: bool,
    meaning: String,
    error: String,
}

impl Selection {
    pub(super) fn new(doc: u64, previous: u64) -> Self {
        Self { doc, request: previous.wrapping_add(1), ..Self::default() }
    }

    pub(super) fn active(&self) -> bool {
        self.selected.is_some()
    }

    pub(super) fn clear(&mut self) {
        self.request = self.request.wrapping_add(1);
        self.selected = None;
        self.busy = false;
        self.meaning.clear();
        self.error.clear();
    }

    pub(super) fn prepare(&mut self, p: &Panel) {
        if self.prepared {
            return;
        }
        if p.raw.encode_utf16().take(10_001).count() <= 10_000 {
            self.left = hits(&p.raw, true, self.doc, p.lookup != Lookup::Off || !p.anchors.is_empty());
        }
        if !p.anchors.is_empty() {
            self.right = hits(&p.text, false, self.doc, true);
        }
        self.prepared = true;
    }

    pub(super) fn press(&mut self, p: &Panel, command: &str, key: &str) -> Effect {
        let source = command != "targetWord";
        let available = if source { &self.left } else { &self.right };
        let Some(hit) = available.iter().find(|h| h.key == key && h.command(source) == command).cloned()
        else {
            return Effect::None;
        };
        if self.selected.as_ref().is_some_and(|(_, h)| h.key == key)
            && self.error.is_empty()
            && (self.busy || !self.meaning.is_empty() || !source || p.lookup != Lookup::Direct)
        {
            return Effect::None;
        }
        self.clear();
        self.selected = Some((source, hit.clone()));
        if !source || hit.measure.is_some() || p.lookup == Lookup::Off {
            return Effect::Redraw;
        }
        if let Some(text) = self.cache.get(&hit.start) {
            self.meaning = text.clone();
            return Effect::Redraw;
        }
        if p.lookup == Lookup::Confirm {
            return Effect::Redraw;
        }
        self.query_word(p)
    }

    pub(super) fn confirm(&mut self, p: &Panel, handler: &str) -> Effect {
        // 快速改选时，上一张词卡的确认不能发送刚选中的另一句。
        if p.lookup != Lookup::Confirm || self.busy || !self.meaning.is_empty()
            || handler != format!("lookupOnce{}", self.request)
        {
            return Effect::None;
        }
        self.query_word(p)
    }

    fn query_word(&mut self, p: &Panel) -> Effect {
        let Some((true, hit)) = &self.selected else { return Effect::None };
        if hit.measure.is_some() {
            return Effect::None;
        }
        // 从脱敏文本校验词和所在句，绝不用第一次字符串命中。
        match select_occurrence(&p.raw, hit.start, &p.raw[hit.bytes.clone()]) {
            Some(word) => {
                self.busy = true;
                self.error.clear();
                Effect::Lookup(word)
            }
            _ => {
                self.error = tr(p.zh, "当前无法查词", "Lookup unavailable").to_owned();
                Effect::Redraw
            }
        }
    }

    pub(super) fn finish(&mut self, request: u64, text: String, error: String) -> bool {
        if !self.busy || self.request != request {
            return false;
        }
        let Some((true, hit)) = &self.selected else { return false };
        self.busy = false;
        self.error = error;
        if self.error.is_empty() && !text.is_empty() {
            self.cache.insert(hit.start, text.clone());
            self.meaning = text;
        }
        true
    }

    pub(super) fn copy_text(&self) -> &str {
        &self.meaning
    }

    // 对侧只标出同一锚点内的唯一词，不把整段当成译词。重复的同形词保留所点位置。
    fn counterpart(&self, p: &Panel, source: bool) -> Option<Range<usize>> {
        let (from_source, hit) = self.selected.as_ref()?;
        if source == *from_source || hit.measure.is_some() {
            return None;
        }
        let (here, other) = if source { (&p.text, &p.raw) } else { (&p.raw, &p.text) };
        let (a, b) = p
            .anchors
            .iter()
            .map(|a| if source { (&a.target, &a.source) } else { (&a.source, &a.target) })
            .find(|(a, _)| a.start <= hit.bytes.start && a.end >= hit.bytes.end)?;
        let word = &here[hit.bytes.clone()];
        let needle = if self.meaning.is_empty() { word } else { self.meaning.as_str() };
        if needle.starts_with("i18n:") {
            return None;
        }
        let local = &here[a.clone()];
        // 单词直译没有词位信息，不能用第一处的词义标亮同句中的另一处。
        if (self.meaning.is_empty() || !p.lookup_context) && local.find(word) != local.rfind(word) {
            return None;
        }
        // 先找有效分词的边界，再判断是否唯一。art 在 cart 中不算一次，
        // 代码和路径里的同名文本也不能挤掉真正的对应词。释义可以跨多个词。
        let tokens = if source { &self.left } else { &self.right };
        let mut ranges = tokens.iter().filter_map(|token| {
            let start = token.bytes.start;
            let end = start + needle.len();
            if start < b.start || end > b.end || token.measure.is_some()
                || !other.get(start..end)?.eq_ignore_ascii_case(needle)
            {
                return None;
            }
            if token.bytes.end != end
                && (self.meaning.is_empty()
                    || !tokens.iter().any(|h| h.bytes.end == end && h.measure.is_none())
                    || select_occurrence(other, token.start, &other[start..end]).is_none())
            {
                return None;
            }
            Some(start..end)
        });
        let only = ranges.next()?;
        ranges.next().is_none().then_some(only)
    }

    pub(super) fn paragraph(&self, p: &Panel, source: bool) -> Value {
        let (text, key, hits, color, size) = if source {
            (&p.raw, "source", &self.left, soft(), 14)
        } else {
            (&p.text, "target", &self.right, ink(), reading_size(&p.text))
        };
        let linked = self.counterpart(p, source);
        if hits.is_empty() && linked.is_none() {
            return txt(key, text, size, color, true);
        }
        let mut spans = vec![];
        let mut cursor = 0;
        // 模型给出的释义可能跨多个目标词，只高亮整段匹配，不重写或切掉原有正文。
        let mut linked = linked;
        for hit in hits {
            if let Some(range) = &linked {
                if hit.bytes.end > range.start && &hit.bytes != range {
                    plain_span(&mut spans, &format!("{key}-gap-{cursor}"), &text[cursor..range.start]);
                    spans.push(marked(&text[range.clone()]));
                    cursor = range.end;
                    linked = None;
                }
            }
            if hit.bytes.start < cursor {
                continue;
            }
            plain_span(&mut spans, &format!("{key}-gap-{cursor}"), &text[cursor..hit.bytes.start]);
            let value = &text[hit.bytes.clone()];
            let matched = linked.as_ref() == Some(&hit.bytes);
            if matched {
                linked = None;
            }
            let active = matched || self.selected.as_ref().is_some_and(|(_, h)| h.key == hit.key);
            let strong = active || hit.measure.is_some() || (source && hit.count > 1 && len16(value) >= 3);
            let mut props = json!({
                "text":value,"onPress":handler(hit.command(source)),
                "style":{"color":if strong { accent() } else { color.clone() },
                    "underline":strong,"fontWeight":if active { "semibold" } else { "regular" }}
            });
            if hit.measure.is_some() {
                props["tooltip"] =
                    json!(tr(p.zh, "查看变化量 · 本地说明", "Change in quantity · local note"));
            } else if source && p.lookup == Lookup::Direct {
                props["tooltip"] = json!(format!("{} · {}", if p.lookup_context {
                    tr(p.zh, "查本句中的词义", "Meaning in context")
                } else {
                    tr(p.zh, "仅翻译该词", "Translate word only")
                }, p.lookup_site));
            } else if source && p.lookup == Lookup::Confirm {
                props["tooltip"] = json!(tr(p.zh, "选中原词 · 不发送", "Select word · No request"));
            }
            spans.push(node("span", &hit.key, props, vec![]));
            cursor = hit.bytes.end;
        }
        if let Some(range) = linked {
            plain_span(&mut spans, &format!("{key}-gap-{cursor}"), &text[cursor..range.start]);
            spans.push(marked(&text[range.clone()]));
            cursor = range.end;
        }
        plain_span(&mut spans, &format!("{key}-tail"), &text[cursor..]);
        rich(key, size, color, spans)
    }

    pub(super) fn card(&self, p: &Panel, items: &mut Vec<Value>) {
        let zh = p.zh;
        if let Some((source, hit)) = &self.selected {
            let word = if *source { &p.raw[hit.bytes.clone()] } else { &p.text[hit.bytes.clone()] };
            let close = button("close", tr(zh, "收起", "Close"), "text");
            if let Some(by) = hit.measure {
                let hint = if by {
                    tr(zh, "by 表示变化了多少，不是变化后的数值。", "by indicates the size of the change.")
                } else {
                    tr(zh, "to 表示变化后的数值，不是变化了多少。", "to indicates the resulting value.")
                };
                items.push(group(
                    "quantity",
                    vec![
                        label(
                            "where",
                            &format!("{word} · {}", tr(zh, "原文提示 · 本地", "Source hint · local")),
                            accent(),
                        ),
                        txt("amount", hint, 15, ink(), true),
                        close,
                    ],
                ));
            } else {
                let count = if hit.count > 1 {
                    format!("   ·   {} / {}", hit.ordinal, hit.count)
                } else {
                    String::new()
                };
                let lookup = *source && p.lookup != Lookup::Off;
                let offer = lookup && p.lookup == Lookup::Confirm && !self.busy && self.meaning.is_empty();
                let caption = if lookup && !offer {
                    if p.lookup_context { tr(zh, "句中义", "In context") } else { tr(zh, "单词直译", "Word only") }
                } else if *source {
                    tr(zh, "原文", "Source")
                } else {
                    tr(zh, "译文", "Translation")
                };
                let mut card = vec![label("where", &format!("{word}{count}   ·   {caption}"), accent())];
                let mut controls = vec![];
                if offer {
                    if !self.error.is_empty() {
                        card.push(txt("lookup", &self.error, 14, warning(), true));
                    }
                    let scope = if p.lookup_context {
                        tr(zh, "仅本次发送该词和所在原句给", "Share word and sentence once with")
                    } else {
                        tr(zh, "仅本次发送所选词给", "Share only this word once with")
                    };
                    card.push(label("scope", &format!("{scope} {}", p.lookup_site), soft()));
                    controls.push(button(&format!("lookupOnce{}", self.request),
                        tr(zh, "确认查词", "Look up once"), "secondary"));
                } else if lookup {
                    let value = if self.busy {
                        tr(zh, "正在查词…", "Looking up…")
                    } else if !self.error.is_empty() {
                        &self.error
                    } else if self.meaning.is_empty() {
                        tr(zh, "查询未完成", "Lookup unavailable")
                    } else {
                        &self.meaning
                    };
                    card.push(txt(
                        "lookup",
                        value,
                        16,
                        if self.error.is_empty() { ink() } else { warning() },
                        true,
                    ));
                    if !self.meaning.is_empty() {
                        controls.push(button("copyWord", tr(zh, "复制释义", "Copy meaning"), "secondary"));
                    }
                }
                controls.push(close);
                card.push(row("wordops", controls));
                items.push(group("meaning", card));
            }
        }
        if p.lookup != Lookup::Off && self.left.iter().any(|h| h.measure.is_none()) {
            let hint = if p.lookup == Lookup::Direct {
                if p.lookup_context {
                    tr(zh, "点词查义 · 发送该词和所在句给", "Click to send word and sentence to")
                } else {
                    tr(zh, "点词直译 · 仅发送该词给", "Click to send only the word to")
                }
            } else {
                tr(zh, "点原词选择 · 确认查义才发送", "Select a word · Only sent after confirmation")
            };
            let hint = if p.lookup == Lookup::Direct { format!("{hint} {}", p.lookup_site) } else { hint.into() };
            items.push(label("help", &hint, soft()));
        } else if !short(&p.raw) && !p.outline.is_empty() {
            items.push(label("help", tr(zh, "打开单段可点词查义", "Open a section to look up a word"), soft()));
        }
    }
}

fn marked(value: &str) -> Value {
    node(
        "span",
        "match",
        json!({"text":value, "style":{"color":accent(),"fontWeight":"semibold","underline":true}}),
        vec![],
    )
}
