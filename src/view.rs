//! WoxView v1 的文档层。宿主的预览 ID、回调寿命和结果行由调用方绑定。
use crate::{domain::tr, text::byte_at};
use serde_json::{json, Value};

pub fn literal(value: &str) -> String {
    if value.starts_with("i18n:") {
        format!("\u{200b}{value}")
    } else {
        value.to_owned()
    }
}

pub fn brief(value: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in value.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
            count += 1;
        }
        for ch in word.chars() {
            if count + ch.len_utf16() > max {
                while count >= max && count > 0 {
                    count -= out.pop().unwrap().len_utf16();
                }
                if max > 0 {
                    out.push('…');
                }
                return out;
            }
            count += ch.len_utf16();
            out.push(ch);
        }
    }
    out
}

pub(crate) fn accent() -> Value {
    json!({"light":"#007463","dark":"#79dfc4"})
}
pub(crate) fn warning() -> Value {
    json!({"light":"#935000","dark":"#ffc27a"})
}
pub(crate) fn soft() -> Value {
    json!("$textSecondary")
}
pub(crate) fn ink() -> Value {
    json!("$text")
}
pub(crate) fn handler(name: &str) -> Value {
    json!({"$handler":name})
}

pub(crate) fn node(kind: &str, key: &str, props: Value, children: Vec<Value>) -> Value {
    let mut obj = json!({"type":kind, "key":key});
    obj["props"] = props;
    if !children.is_empty() {
        obj["children"] = Value::Array(children);
    }
    obj
}

pub(crate) fn row(key: &str, children: Vec<Value>) -> Value {
    node("row", key, json!({"wrap":true,"style":{"gap":7}}), children)
}

pub(crate) fn group(key: &str, children: Vec<Value>) -> Value {
    node(
        "column",
        key,
        json!({"style":{
            "gap":7,"padding":12,"alignItems":"stretch","borderRadius":8,
            "backgroundColor":{"light":"#e4f3ef","dark":"#203f3d"}
        }}),
        children,
    )
}

pub(crate) fn button(id: &str, name: &str, variant: &str) -> Value {
    node(
        "button",
        &format!("b-{id}"),
        json!({
            "label":literal(name),"variant":variant,"onPress":handler(id),
            "style":{"height":31,"borderRadius":7,"fontSize":13}
        }),
        vec![],
    )
}

pub(crate) fn paper(key: &str, children: Vec<Value>, offset: Option<f64>) -> Value {
    let mut props = json!({"style":{"alignItems":"stretch"}});
    if let Some(offset) = offset {
        props["onOffsetChange"] = handler("offset");
        props["initialOffset"] = json!(offset);
    }
    let body = node(
        "column",
        "body",
        json!({"style":{
            "alignItems":"stretch","gap":12,"padding":{"horizontal":16,"vertical":14}
        }}),
        children,
    );
    let mut doc = json!({"version":1});
    doc["root"] = node("scroll", key, props, vec![body]);
    doc
}

pub(crate) fn reading_size(value: &str) -> u8 {
    if !value.contains(['\r', '\n']) && value.encode_utf16().take(33).count() <= 32 {
        17
    } else {
        16
    }
}

// 列表摘要有长度预算。分页正文与所有复制动作仍读取完整任务数据。
pub(crate) fn excerpt(text: &str) -> &str {
    if text.len() <= 10_000 {
        return text;
    }
    let end = crate::text::byte_at(text, 10_000).or_else(|| crate::text::byte_at(text, 9_999));
    &text[..end.unwrap_or(text.len())]
}

// Wox 分别解析各段的 i18n: 前缀。可选正文把前缀拆在两个 span 中，避免
// 用于标签的零宽字符随宿主的原生选区复制到剪贴板。
pub(crate) fn plain_span(spans: &mut Vec<Value>, key: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let value = if text.starts_with("i18n:") {
        spans.push(node("span", &format!("{key}-i"), json!({"text":"i"}), vec![]));
        &text[1..]
    } else {
        text
    };
    spans.push(node("span", key, json!({"text":value}), vec![]));
}

pub(crate) fn rich(key: &str, size: u8, color: Value, spans: Vec<Value>) -> Value {
    node("text", key, json!({"text":"","selectable":true,"style":{"color":color,"fontSize":size}}), spans)
}

pub(crate) fn txt(key: &str, text: &str, size: u8, color: Value, selectable: bool) -> Value {
    if selectable && text.starts_with("i18n:") {
        let mut spans = Vec::new();
        plain_span(&mut spans, &format!("{key}-value"), text);
        return rich(key, size, color, spans);
    }
    node(
        "text",
        key,
        json!({
            "text":literal(text),"selectable":selectable,"style":{"color":color,"fontSize":size}
        }),
        vec![],
    )
}

pub(crate) fn label(key: &str, value: &str, color: Value) -> Value {
    txt(key, value, 13, color, false)
}

// 调用方传入与可执行动作同序的标签。表单交给 Wox 原生确认，不能按文案猜动作。
fn controls(actions: &[String], progress: bool) -> Value {
    let buttons = actions
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let variant = if progress {
                "text"
            } else if i == 0 {
                "primary"
            } else {
                "secondary"
            };
            button(&format!("act{i}"), name, variant)
        })
        .collect();
    row("tools", buttons)
}

#[derive(Clone)]
pub struct Previous {
    pub label: String,
    pub text: std::rc::Rc<str>,
}

#[derive(Default)]
pub struct Loading {
    pub before_queue: Option<(String, String)>,
    pub source: String,
    pub partial: String,
    pub previous: Option<Previous>,
    pub expanded: bool,
    pub page: usize,
    pub old_page: usize,
    pub progress: Option<(usize, usize)>,
    pub draft: bool,
}

impl Loading {
    pub fn status(&self, zh: bool, subtitle: &str) -> String {
        let stage = if self.draft {
            tr(zh, "草稿", "Draft")
        } else if !self.partial.is_empty() {
            tr(zh, "已译部分", "Translated so far")
        } else {
            ""
        };
        let pos = self.progress.map(|(n, all)| format!("{n}/{all} {}", tr(zh, "段", "sections"))).unwrap_or_default();
        [stage, pos.as_str(), subtitle].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    pub fn press(&mut self, key: &str) -> bool {
        match key {
            "togglePrevious" if self.previous.is_some() => self.expanded = !self.expanded,
            "older" if self.expanded => self.old_page = self.old_page.saturating_sub(1),
            "newer" if self.expanded => self.old_page += 1,
            "draftPrev" => self.page = self.page.saturating_sub(1),
            "draftNext" => self.page += 1,
            _ => return false,
        }
        true
    }
}

pub fn loading(state: &mut Loading, zh: bool, subtitle: &str, actions: &[String]) -> Value {
    let status = state.status(zh, subtitle);
    let previous = state.previous.as_ref();
    let mut children = vec![row(
        "head",
        vec![
            node("loading", "wait", json!({"style":{"width":15,"color":accent()}}), vec![]),
            label("status", &status, accent()),
        ],
    )];
    if let Some(old) = previous {
        // 长篇重译时保留原译可读、可复制，也让新草稿出现在首屏内。
        let long = old.text.encode_utf16().take(181).count() > 180 || old.text.lines().nth(4).is_some();
        let mut heading = vec![label("previous-label", &old.label, accent())];
        if long {
            let name = if state.expanded { tr(zh, "收起", "Collapse") } else { tr(zh, "展开", "Expand") };
            heading.push(button("togglePrevious", name, "text"));
        }
        let mut before = vec![row("previous-heading", heading)];
        if !actions.is_empty() {
            before.push(controls(actions, true));
        }
        if long && !state.expanded {
            before.push(txt("previous", &brief(&old.text, 140), 15, ink(), true));
        } else {
            let pages = chunks(&old.text);
            state.old_page = state.old_page.min(pages.len() - 1);
            if pages.len() > 1 {
                before.push(pager(("older", "newer"), false, state.old_page, pages.len(), zh));
            }
            before.push(txt("previous", pages[state.old_page], 15, ink(), true));
        }
        children.push(group("before", before));
    }
    if previous.is_none() && !actions.is_empty() {
        children.push(controls(actions, true));
    }
    if !state.partial.is_empty() {
        if previous.is_some() {
            children.push(label("candidate", tr(zh, "新译 · 尚未完成", "New translation · In progress"), soft()));
        }
        let pages = chunks(&state.partial);
        state.page = state.page.min(pages.len() - 1);
        if pages.len() > 1 {
            children.push(pager(("draftPrev", "draftNext"), false, state.page, pages.len(), zh));
        }
        let value = pages[state.page];
        children.push(txt("draft", value, reading_size(value), ink(), true));
    } else if !state.source.is_empty() && previous.is_none() {
        children.push(txt("source", &state.source, 14, soft(), true));
    }
    paper(&format!("progress-{}-{}", state.page, state.old_page), children, None)
}

pub(crate) fn chunks(mut value: &str) -> Vec<&str> {
    let mut pages = Vec::new();
    // 10,000 处若正好在代理对中间，往前退一个 UTF-16 码元。
    while value.len() > 10_000 {
        let Some(mut end) = byte_at(value, 10_000).or_else(|| byte_at(value, 9_999)) else { break };
        if end == value.len() {
            break;
        }
        // 连续长段也尽量在句尾或词间翻页，保留分隔符，不截断控制符或改变复制内容。
        let first = byte_at(value, 5_600).or_else(|| byte_at(value, 5_601)).unwrap_or(end);
        let tail = &value[first..end];
        if let Some((i, ch)) = tail.char_indices().rev().find(|(_, c)| *c == '\n')
            .or_else(|| tail.char_indices().rev().find(|(i, c)| matches!(c, '。' | '！' | '？' | '!' | '?')
                || *c == '.' && tail[*i + 1..].starts_with(char::is_whitespace)))
            .or_else(|| tail.char_indices().rev().find(|(_, c)| c.is_whitespace() && *c != '\r'))
        {
            end = first + i + ch.len_utf8();
        }
        pages.push(&value[..end]);
        value = &value[end..];
    }
    pages.push(value);
    pages
}

pub(crate) fn pager((prev, next): (&str, &str), raw: bool, index: usize, count: usize, zh: bool) -> Value {
    let mut items = Vec::new();
    if index > 0 {
        let name =
            if raw { tr(zh, "上页原文", "Previous source") } else { tr(zh, "上一页", "Previous") };
        items.push(button(prev, name, "secondary"));
    }
    items.push(label(&format!("num-{prev}"), &format!("{} / {count}", index + 1), soft()));
    if index + 1 < count {
        let name = if raw { tr(zh, "下页原文", "Next source") } else { tr(zh, "下一页", "Next") };
        items.push(button(next, name, "secondary"));
    }
    row(&format!("pager-{prev}"), items)
}

pub fn card(page: usize, zh: bool, title: &str, subtitle: &str, text: &str, actions: &[String]) -> Value {
    let mut children = vec![];
    // 列表标题常常就是首句或它的截断版。正文只放一次，保持可选、可复制。
    let repeats = text == title || text.strip_prefix(title).is_some_and(|rest| rest.starts_with('\n'))
        || ((title.ends_with('…') || text.contains(['\n', '\r'])) && brief(text, 170) == title);
    if !title.is_empty() && !repeats {
        children.push(txt("heading", excerpt(title), 16, ink(), false));
    }
    if !subtitle.is_empty() && subtitle != title && subtitle != text {
        children.push(label("hint", subtitle, soft()));
    }
    if !text.is_empty() {
        let pages = chunks(text);
        let index = page.min(pages.len() - 1);
        children.push(txt("content", pages[index], 15, ink(), true));
        if pages.len() > 1 {
            children.push(pager(("cardPrev", "cardNext"), false, index, pages.len(), zh));
        }
    }
    if !actions.is_empty() {
        children.push(controls(actions, false));
    }
    paper(&format!("page-{page}"), children, None)
}
