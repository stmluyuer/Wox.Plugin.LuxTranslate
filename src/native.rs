//! 每个结果行维护自己的阅读位置与编辑状态，网络、复制和版本切换交给任务层。
use crate::domain::tr;
use crate::text::Occurrence;
use crate::view::*;
use serde_json::{json, Value};
use std::collections::HashMap;

#[path = "view/selection.rs"]
mod selection;
use selection::Selection;

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub enum Lookup {
    #[default]
    Off,
    Confirm,
    Direct,
}

#[derive(Clone, Default)]
pub struct Panel {
    pub id: String,
    pub zh: bool,
    pub raw: String,
    pub text: String,
    pub copy_text: String,
    pub detail: String,
    pub old: String,
    pub old_label: String,
    pub previous: Option<Previous>,
    pub spelling: Option<crate::text::code::OcrSpelling>,
    pub revised_from: String,
    pub candidates: bool,
    pub versions: bool,
    pub section: Option<usize>,
    pub outline: Vec<(usize, String)>,
    pub return_full: bool,
    pub show_source: bool,
    pub lookup: Lookup,
    pub lookup_id: String,
    pub lookup_origin: String,
    pub lookup_site: String,
    pub lookup_context: bool,
    pub capture: bool,
    pub without: bool,
    pub refine: Option<String>,
    pub adopt: bool,
    pub back: bool,
    pub undo: bool,
    pub retry: bool,
    pub continued: String,
    pub done_text: String,
    pub notes: Vec<String>,
    pub extras: String,
    pub context: String,
    pub reference_target: String,
    pub edit_target: String,
    pub interrupted: String,
    pub withheld: bool,
    /// 仅新增的译文、上屏已读的译文。
    pub reading: Option<(String, String)>,
    pub anchors: Vec<selection::Anchor>,
}

pub enum Effect {
    None,
    Redraw,
    Action(String),
    Copy(String),
    Lookup(Occurrence),
    Edit(String, bool),
    Section(usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Editor {
    Source,
    Context,
    Spelling,
}

// 像素偏移只对对应的页码和展开状态有意义。目录、选词卡和编辑器是临时浮层，不复原。
#[derive(Clone, Copy, Default)]
struct Bookmark {
    offset: f64,
    pages: [usize; 7],
    outline_page: usize,
    show_all: bool,
    source_visible: bool,
    details: bool,
}

#[derive(Clone, Default)]
pub struct State {
    document: Option<u64>,
    source_visible: bool,
    details: bool,
    show_all: bool,
    navigator: bool,
    outline_page: usize,
    pages: [usize; 7],
    offset: f64,
    sheet: u64,
    positions: HashMap<Option<usize>, Bookmark>,
    editing: Option<Editor>,
    keep_spelling: bool,
    draft: String,
    selection: Selection,
}

// 独立翻页，避免长原文挤掉译文。显示预算不参与复制、修订或查词。
#[derive(Clone, Copy)]
enum Pane {
    Target,
    Source,
    Old,
    Original,
    Basis,
    Fragment,
    Previous,
}

impl Pane {
    fn commands(self) -> (&'static str, &'static str) {
        match self {
            Self::Target => ("prev", "next"),
            Self::Source => ("prevRaw", "nextRaw"),
            Self::Old => ("prevOld", "nextOld"),
            Self::Original => ("prevOriginal", "nextOriginal"),
            Self::Basis => ("prevBasis", "nextBasis"),
            Self::Fragment => ("prevFragment", "nextFragment"),
            Self::Previous => ("prevVersion", "nextVersion"),
        }
    }

    fn text(self, p: &Panel, all: bool) -> &str {
        match self {
            Self::Target if !all => p.reading.as_ref().map_or(&p.text, |(fresh, _)| fresh),
            Self::Target => &p.text,
            Self::Source => &p.raw,
            Self::Old => &p.old,
            Self::Original => &p.revised_from,
            Self::Basis => &p.extras,
            Self::Fragment => &p.interrupted,
            Self::Previous => p.previous.as_ref().map_or("", |v| &v.text),
        }
    }
}

impl State {
    pub fn open_page(&mut self, p: &Panel, page: usize) {
        self.sync(p);
        self.pages[Pane::Target as usize] = page;
    }

    pub fn lookup_id(&self) -> u64 {
        self.selection.request
    }

    pub fn finish_lookup(&mut self, id: u64, text: String, error: String) -> bool {
        self.selection.finish(id, text, error)
    }

    fn top(&mut self) {
        self.offset = 0.0;
        self.sheet = self.sheet.wrapping_add(1);
    }

    fn sync(&mut self, p: &Panel) {
        let doc = selection::document(p);
        if self.document == Some(doc) {
            return;
        }
        let positions = std::mem::take(&mut self.positions);
        let saved = positions.get(&p.section).copied()
            .unwrap_or(Bookmark { source_visible: p.show_source, ..Bookmark::default() });
        *self = State {
            document: Some(doc),
            sheet: self.sheet.wrapping_add(1),
            offset: saved.offset,
            pages: saved.pages,
            outline_page: saved.outline_page,
            show_all: saved.show_all,
            details: saved.details,
            positions,
            source_visible: saved.source_visible,
            selection: Selection::new(doc, self.selection.request),
            ..Self::default()
        };
    }

    fn can_review(&self, p: &Panel) -> bool {
        !p.candidates && !p.retry && !p.withheld && self.editing.is_none()
    }

    fn edit(&mut self, mode: Editor, draft: String) {
        self.selection.clear();
        self.navigator = false;
        self.top();
        self.editing = Some(mode);
        self.draft = draft;
    }

    fn decisions(&self, p: &Panel) -> Vec<Value> {
        let mut items = vec![];
        let zh = p.zh;
        if p.retry {
            let name = if !p.done_text.is_empty() {
                tr(zh, "继续翻译", "Resume")
            } else {
                tr(zh, "重试", "Retry")
            };
            items.push(button("retry", name, "primary"));
            if p.without {
                items.push(button("without", tr(zh, "不带前文续译", "Resume without context"), "secondary"));
            }
            if !p.done_text.is_empty() && !p.withheld {
                items.push(button("completed", tr(zh, "复制已译部分", "Copy finished text"), "secondary"));
            }
        } else if p.candidates {
            if p.adopt {
                let name = if p.section.is_some() {
                    tr(zh, "采用本段", "Use section")
                } else {
                    tr(zh, "采用此版", "Use this version")
                };
                items.push(button("adopt", name, "primary"));
            }
            if p.back {
                items.push(button("back", tr(zh, "回到当前采用", "Back to current"), "text"));
            }
        } else if !p.withheld {
            if !p.continued.is_empty() {
                items.push(button("continued", tr(zh, "复制接读译法", "Copy continuation"), "secondary"));
            }
            if p.reading.is_some() {
                let name = if self.show_all {
                    tr(zh, "只看新句", "Show new")
                } else {
                    tr(zh, "查看整屏", "Show full screen")
                };
                items.push(button("expand", name, "text"));
                items.push(button("all", tr(zh, "复制整屏", "Copy all"), "text"));
            }
            if p.undo {
                let name = if p.section.is_some() {
                    tr(zh, "撤回本段", "Undo section")
                } else {
                    tr(zh, "撤回采用", "Undo adoption")
                };
                items.push(button("undo", name, "text"));
            }
        }
        items
    }

    fn editor(&self, p: &Panel, mode: Editor) -> Value {
        let zh = p.zh;
        let (key, caption, target, placeholder, submit) = match mode {
            Editor::Source | Editor::Spelling => (
                "edit-source",
                tr(zh, "纠正原文 · ", "Edit source · "),
                &p.edit_target,
                tr(zh, "更正后的原文", "Corrected source"),
                tr(zh, "重译", "Revise"),
            ),
            Editor::Context => (
                "edit-context",
                tr(zh, "发送原文和本次参考 · ", "Send source and context · "),
                &p.reference_target,
                tr(zh, "补充用途、说话人或上下文", "Usage, speaker or context"),
                tr(zh, "带参考重译", "Use context"),
            ),
        };
        let mut controls = vec![node(
            "submit",
            &format!("send-{}", self.sheet),
            json!({
                "label":submit, "variant":"primary", "style":{"height":31,"borderRadius":7}
            }),
            vec![],
        )];
        if mode == Editor::Context && p.capture {
            controls.push(button("capture", tr(zh, "另框参考", "Capture reference"), "secondary"));
        }
        controls.push(button("cancel", tr(zh, "取消", "Cancel"), "text"));
        node(
            "form",
            key,
            json!({"style":{"gap":9,"alignItems":"stretch"},"onSubmit":handler("submit")}),
            vec![
                label("destination", &format!("{caption}{target}"), accent()),
                node(
                    "text-field",
                    &format!("field-{}", self.sheet),
                    json!({
                        "name":"body","maxLines":4,"autofocus":true,"value":self.draft,"placeholder":placeholder,
                        "onChange":handler("draft"),"style":{"borderRadius":6}
                    }),
                    vec![],
                ),
                row("confirm", controls),
            ],
        )
    }

    fn navigation(&self, p: &Panel, items: &mut Vec<Value>) {
        let zh = p.zh;
        let mut nav = vec![];
        if p.return_full {
            nav.push(button("full", tr(zh, "回到全文", "Whole text"), "text"));
        }
        if p.versions {
            nav.push(button("versions", tr(zh, "对照版本", "Compare versions"), "text"));
        }
        if !p.outline.is_empty() {
            let name = if self.navigator {
                tr(zh, "收起目录", "Hide contents")
            } else {
                tr(zh, "目录", "Contents")
            };
            nav.push(button("outline", name, "text"));
        }
        if !nav.is_empty() {
            items.push(row("nav", nav));
        }
        if !self.navigator || p.outline.is_empty() {
            return;
        }
        let mut parts = p
            .outline
            .iter()
            .skip(self.outline_page * 8)
            .take(8)
            .map(|(index, title)| {
                button(&format!("goto{index}"), &format!("§{}    {}", index + 1, brief(title, 39)), "text")
            })
            .collect::<Vec<_>>();
        let count = p.outline.len().div_ceil(8);
        if count > 1 {
            let mut range = vec![];
            if self.outline_page > 0 {
                range.push(button("up", tr(zh, "上一组", "Previous"), "secondary"));
            }
            range.push(label("range-id", &format!("{} / {count}", self.outline_page + 1), soft()));
            if self.outline_page + 1 < count {
                range.push(button("down", tr(zh, "下一组", "Next"), "secondary"));
            }
            parts.push(row("range", range));
        }
        items.push(group("navigator", parts));
    }

    fn pane(&self, p: &Panel, pane: Pane, items: &mut Vec<Value>) {
        let text = pane.text(p, self.show_all);
        if text.is_empty() {
            return;
        }
        let pages = chunks(text);
        let index = self.pages[pane as usize].min(pages.len() - 1);
        let value = pages[index];
        let content = match pane {
            Pane::Target if self.source_visible && self.editing.is_none() && value == p.text => {
                self.selection.paragraph(p, false)
            }
            Pane::Target => txt("target", value, reading_size(value), ink(), true),
            Pane::Source if pages.len() == 1 => self.selection.paragraph(p, true),
            Pane::Source => txt("source", value, 14, soft(), true),
            Pane::Old => txt("old", value, 15, ink(), true),
            Pane::Previous => txt("previous", value, 15, ink(), true),
            Pane::Original => txt("before-source", value, 14, soft(), true),
            Pane::Basis => txt("context", value, 14, ink(), true),
            Pane::Fragment => txt("incomplete", value, 14, ink(), true),
        };
        items.push(content);
        if pages.len() > 1 {
            items.push(pager(pane.commands(), matches!(pane, Pane::Source), index, pages.len(), p.zh));
        }
    }

    fn source(&self, p: &Panel, items: &mut Vec<Value>) {
        let zh = p.zh;
        let name = if self.source_visible {
            tr(zh, "收起原文", "Hide source")
        } else {
            tr(zh, "查看原文", "View source")
        };
        let mut reading = vec![button("source", name, "text")];
        if !p.extras.is_empty() {
            let name = if self.details {
                tr(zh, "收起依据", "Hide context")
            } else {
                tr(zh, "翻译依据", "Context used")
            };
            reading.push(button("details", name, "text"));
        }
        items.push(row("reading", reading));
        if self.details && !p.extras.is_empty() {
            let mut basis = Vec::new();
            self.pane(p, Pane::Basis, &mut basis);
            if p.without && !p.retry {
                basis.push(button(
                    "without",
                    tr(zh, "不带前文重译本屏", "Translate without prior context"),
                    "outline",
                ));
            }
            items.push(group("basis", basis));
        }
        if self.source_visible {
            self.selection.card(p, items);
            self.pane(p, Pane::Source, items);
        }
    }

    pub fn render(&mut self, p: &Panel) -> Value {
        self.sync(p);
        let zh = p.zh;
        let prefix = if p.candidates { tr(zh, "候选 · ", "Candidate · ") } else { "" };
        let mut items =
            vec![label("meta", &format!("{prefix}{}", p.detail), if p.retry { warning() } else { soft() })];
        if let Some(mode) = self.editing {
            items.push(self.editor(p, mode));
        } else {
            if self.source_visible {
                self.selection.prepare(p);
            }
            self.outline_page = self.outline_page.min(p.outline.len().saturating_sub(1) / 8);
            self.navigation(p, &mut items);
            if p.retry {
                items.push(row("retry", self.decisions(p)));
            }
        }
        let notes = p.notes.iter().filter(|s| !s.is_empty()).map(String::as_str).collect::<Vec<_>>();
        // 长文和长对照可能占满好几页，不能让核对提示只出现在读完全文以后。
        let early_note = !notes.is_empty() && (p.text.chars().nth(280).is_some()
            || p.old.chars().nth(280).is_some() || p.text.lines().nth(7).is_some());
        if early_note {
            items.push(label("notes", &notes.join(" · "), warning()));
        }
        if p.withheld {
            items.push(label(
                "wait",
                tr(zh, "限制条件尚未译完，暂不显示片段。", "Waiting for complete conditions."),
                warning(),
            ));
        } else {
            if let Some((_, previous)) = &p.reading {
                if !self.show_all {
                    items.push(label(
                        "overlap",
                        &format!("{}{}", tr(zh, "上屏已读：", "Seen: "), brief(previous, 70)),
                        soft(),
                    ));
                }
            }
            self.pane(p, Pane::Target, &mut items);
        }
        if let Some(previous) = &p.previous {
            let mut block = vec![label("previous-label", &previous.label, accent())];
            self.pane(p, Pane::Previous, &mut block);
            block.push(button("previous", tr(zh, "回到重译前", "Return to previous"), "text"));
            items.push(group("prior", block));
        }
        if !p.old.is_empty() {
            let mut old = vec![label("caption", &p.old_label, accent())];
            self.pane(p, Pane::Old, &mut old);
            if !p.revised_from.is_empty() {
                old.push(label("before-label", tr(zh, "修改前的原文", "Previous source"), soft()));
            }
            self.pane(p, Pane::Original, &mut old);
            items.push(group("before", old));
        }
        if !early_note && !notes.is_empty() {
            items.push(label("notes", &notes.join(" · "), warning()));
        }
        if let Some(spelling) = p.spelling.as_ref().filter(|_| !self.keep_spelling) {
            if self.editing.is_none() || self.editing == Some(Editor::Spelling) {
                let hint = tr(zh, "OCR 核对：数字 1 还是小写 l？", "OCR: 1 or lowercase L?");
                let mut parts = vec![label("spelling-hint", &format!("{hint}  {}", spelling.examples), warning())];
                if self.editing.is_none() {
                    let review = format!("{} ({})", tr(zh, "预览更正", "Review suggestions"), spelling.count());
                    parts.push(button("spelling", &review, "text"));
                    parts.push(button("keepSpelling", tr(zh, "保留原样", "Keep as read"), "text"));
                } else {
                    parts.push(label("spelling-review", tr(zh, "仅改了草稿，请核对后再重译。", "Draft only. Check the spelling before sending."), soft()));
                }
                items.push(row("spelling-check", parts));
            }
        }
        if self.editing.is_none() {
            if !p.retry {
                let decisions = self.decisions(p);
                if !decisions.is_empty() {
                    items.push(row("decision", decisions));
                }
            }
            self.source(p, &mut items);
        }
        if !p.interrupted.is_empty() && !p.withheld {
            let mut interrupted =
                vec![label("fragment", tr(zh, "中断片段 · 未采纳", "Incomplete · not adopted"), warning())];
            self.pane(p, Pane::Fragment, &mut interrupted);
            items.push(group("interrupted", interrupted));
        }
        if self.editing.is_none() && self.source_visible {
            let mut other = vec![button("raw", tr(zh, "复制原文", "Copy source"), "text")];
            if self.can_review(p) {
                other.push(button("correct", tr(zh, "纠正原文", "Edit source"), "text"));
                if !p.reference_target.is_empty() {
                    other.push(button("context", tr(zh, "补充参考", "Context"), "text"));
                }
                if let Some(name) = &p.refine {
                    other.push(button("refine", name, "text"));
                }
            }
            items.push(row("other", other));
        }
        if self.editing.is_none() {
            let saved = self.positions.entry(p.section).or_default();
            if !self.navigator && !self.selection.active() {
                saved.offset = self.offset;
            }
            saved.pages = self.pages;
            saved.outline_page = self.outline_page;
            saved.show_all = self.show_all;
            saved.source_visible = self.source_visible;
            saved.details = self.details;
        }
        paper(&format!("sheet-{}", self.sheet), items, Some(self.offset))
    }

    pub fn event(&mut self, p: &Panel, handler: &str, kind: &str, key: &str, args: &Value) -> Effect {
        if !kind.is_empty() {
            return Effect::None;
        }
        // 换文档时 render 已切换状态，宿主按预览 ID 分发。滚动事件无需反复扫描整篇正文。
        if self.document.is_none() {
            self.sync(p);
        }
        let value = &args[0];
        if handler == "offset" {
            if key == format!("sheet-{}", self.sheet) {
                if let Some(offset) = value.as_f64().filter(|n| *n >= 0.0 && n.is_finite()) {
                    self.offset = offset;
                    if self.editing.is_none() && !self.navigator && !self.selection.active() {
                        self.positions.entry(p.section).or_default().offset = offset;
                    }
                }
            }
            return Effect::None;
        }
        for pane in [Pane::Target, Pane::Source, Pane::Old, Pane::Original, Pane::Basis, Pane::Fragment, Pane::Previous] {
            let (prev, next) = pane.commands();
            if handler != prev && handler != next {
                continue;
            }
            let count = chunks(pane.text(p, self.show_all)).len();
            let index = &mut self.pages[pane as usize];
            *index = if handler == prev { index.saturating_sub(1) } else { (*index + 1).min(count - 1) };
            self.selection.clear();
            if matches!(pane, Pane::Target) && self.editing.is_none() {
                self.top();
            }
            return Effect::Redraw;
        }
        if let Some(editor) = self.editing {
            return match handler {
                "draft" if key == format!("field-{}", self.sheet) => {
                    if let Some(body) = value.as_str() {
                        self.draft = body.to_owned();
                    }
                    Effect::None
                }
                "cancel" => {
                    self.editing = None;
                    self.draft.clear();
                    self.offset = self.positions.get(&p.section).map_or(0.0, |saved| saved.offset);
                    self.sheet = self.sheet.wrapping_add(1);
                    Effect::Redraw
                }
                "capture" if editor == Editor::Context && p.capture => Effect::Action(handler.to_owned()),
                // 允许主动清空参考。没有 body 表示非本表单的事件，不能当成清空。
                // onSubmit 绑定在 form，但 Wox 报的是触发它的输入框或提交按钮的 Key。
                "submit"
                    if key == format!("send-{}", self.sheet) || key == format!("field-{}", self.sheet) =>
                {
                    match value["body"].as_str() {
                        Some(body) => Effect::Edit(body.to_owned(), editor != Editor::Context),
                        None => Effect::None,
                    }
                }
                _ => Effect::None,
            };
        }
        match handler {
            "measure" | "word" | "targetWord" if self.source_visible => {
                return self.selection.press(p, handler, key);
            }
            name if self.source_visible && name.starts_with("lookupOnce") => {
                return self.selection.confirm(p, name);
            }
            "close" => self.selection.clear(),
            "source" => {
                self.source_visible = !self.source_visible;
                if !self.source_visible {
                    self.selection.clear();
                }
            }
            // 昵称中可能有意用数字。只收起当前面板的提示，不把选择记成全局替换规则。
            "keepSpelling" if p.spelling.is_some() => self.keep_spelling = true,
            // 对照其他来源时也能从当前所见的原文校对；提交生成候选，不会直接采用。
            "spelling" if !self.keep_spelling => {
                let Some(spelling) = &p.spelling else { return Effect::None };
                self.edit(Editor::Spelling, spelling.draft(&p.raw));
            }
            "correct" if self.can_review(p) => self.edit(Editor::Source, p.raw.clone()),
            "context" if !p.reference_target.is_empty() && self.can_review(p) => self.edit(Editor::Context, p.context.clone()),
            "outline" if !p.outline.is_empty() => self.navigator = !self.navigator,
            "up" if self.navigator => self.outline_page = self.outline_page.saturating_sub(1),
            "down" if self.navigator => {
                self.outline_page = (self.outline_page + 1).min(p.outline.len().saturating_sub(1) / 8)
            }
            goto if self.navigator && goto.starts_with("goto") => {
                if let Some((index, _)) = p
                    .outline
                    .iter()
                    .skip(self.outline_page * 8)
                    .take(8)
                    .find(|(index, _)| goto == format!("goto{index}"))
                {
                    self.selection.clear();
                    return Effect::Section(*index);
                }
                return Effect::None;
            }
            "details" if !p.extras.is_empty() => self.details = !self.details,
            "expand" if p.reading.is_some() => {
                self.selection.clear();
                self.show_all = !self.show_all;
                self.pages[Pane::Target as usize] = 0;
                self.top();
            }
            "raw" | "copyWord" | "copy" | "completed" | "continued" | "all" => {
                let text = match handler {
                    "raw" => p.raw.as_str(),
                    "copyWord" => self.selection.copy_text(),
                    "completed" if !p.withheld => &p.done_text,
                    _ if p.retry || p.withheld => "",
                    "continued" => &p.continued,
                    "copy" => p.reading.as_ref().map_or(p.copy_text.as_str(), |(fresh, _)| fresh.as_str()),
                    "all" => &p.copy_text,
                    _ => "",
                };
                return if text.is_empty() { Effect::None } else { Effect::Copy(text.to_owned()) };
            }
            _ => {
                let allowed = match handler {
                    "without" => p.without && (p.retry || self.details),
                    "refine" => p.refine.is_some() && self.can_review(p),
                    "adopt" => p.candidates && p.adopt && !p.retry,
                    "back" => p.back,
                    "previous" => p.previous.is_some(),
                    "versions" => p.versions,
                    "undo" => p.undo && self.can_review(p),
                    "retry" => p.retry,
                    "full" => p.return_full,
                    _ => false,
                };
                if allowed {
                    self.selection.clear();
                    return Effect::Action(handler.to_owned());
                }
                return Effect::None;
            }
        }
        Effect::Redraw
    }
}
