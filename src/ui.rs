use crate::{commands, desk::Focus, domain::*, host, native, view, with_app, App};
use serde_json::{json, Value};
use std::{collections::HashMap, rc::Rc};
use wox_plugin::*;

pub type Values = HashMap<String, String>;
pub type Outcome = Result<(), String>;
type Run = dyn Fn(&mut App, &Context, &str, &Values) -> Outcome;

#[derive(Clone)]
pub struct Action {
    pub label: String,
    pub name: String,
    hotkey: String,
    fields: Vec<Value>,
    stay: bool,
    run: Rc<Run>,
}

impl Action {
    pub fn new(label: impl Into<String>, f: impl Fn(&mut App, &Context, &str) -> Outcome + 'static) -> Self {
        Self::form(label, Vec::new(), move |app, c, id, _| f(app, c, id))
    }
    pub fn form(
        label: impl Into<String>,
        fields: Vec<Value>,
        f: impl Fn(&mut App, &Context, &str, &Values) -> Outcome + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            name: String::new(),
            hotkey: String::new(),
            fields,
            stay: true,
            run: Rc::new(f),
        }
    }
    pub fn copy(label: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let mut a = Self::new(label, move |_, c, _| {
            host::copy(c, &text);
            Ok(())
        });
        a.stay = false;
        a
    }
    pub fn go(label: impl Into<String>, route: impl Into<String>) -> Self {
        let route = route.into();
        Self::new(label, move |app, c, _| {
            app.go(c, &route);
            Ok(())
        })
    }
    pub fn named(mut self, name: &str) -> Self {
        self.name = name.into();
        self
    }
    pub fn key(mut self, hotkey: &str) -> Self {
        self.hotkey = hotkey.into();
        self
    }
}

pub fn field(key: &str, label: &str, default: &str, lines: usize) -> Value {
    json!({"Type":"textbox","Value":{"Key":key,"Label":label,"DefaultValue":default,"MaxLines":lines,
        "Tooltip":"","Suffix":"","Validators":[],"Style":{"Width":520}},
        "DisabledInPlatforms":[],"IsPlatformSpecific":false})
}
pub fn choice(key: &str, label: &str, items: &[(String, String)], default: &str) -> Value {
    json!({"Type":"select","Value":{"Key":key,"Label":label,"DefaultValue":default,
        "Options":items.iter().map(|(id,name)|json!({"Value":id,"Label":name})).collect::<Vec<_>>(),
        "Style":{"Width":520}},"DisabledInPlatforms":[],"IsPlatformSpecific":false})
}
pub fn languages(zh: bool, auto: bool) -> Vec<(String, String)> {
    let labels = if zh {
        ["自动", "中文", "英语", "日语", "韩语", "俄语", "阿拉伯语", "法语", "德语"]
    } else {
        ["Auto", "Chinese", "English", "Japanese", "Korean", "Russian", "Arabic", "French", "German"]
    };
    commands::LANGUAGES
        .iter()
        .zip(labels)
        .filter(|(code, _)| auto || **code != "auto")
        .map(|(code, label)| (code.to_string(), label.to_owned()))
        .collect()
}
pub fn value<'a>(values: &'a Values, key: &str) -> &'a str {
    values.get(key).map(|s| s.trim()).unwrap_or("")
}

pub enum Surface {
    Empty,
    Card { text: Rc<str>, page: usize },
    Loading(view::Loading),
    Panel(Box<native::Panel>, Box<native::State>),
    Image(String),
}

pub struct Row {
    pub id: String,
    pub doc: String,
    binding: Option<String>,
    pub title: String,
    pub sub: String,
    pub score: i64,
    pub actions: Vec<Action>,
    card_buttons: Option<usize>,
    pub surface: Surface,
    pub focus: Option<Focus>,
}

impl Row {
    pub fn new(title: impl Into<String>, sub: impl Into<String>) -> Self {
        Self {
            id: format!("lux-{}", uid()),
            doc: uid(),
            binding: None,
            title: title.into(),
            sub: sub.into(),
            score: 100,
            actions: Vec::new(),
            card_buttons: None,
            surface: Surface::Empty,
            focus: None,
        }
    }
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.surface = Surface::Card { text: Rc::from(body.into()), page: 0 };
        self
    }
    pub fn loading(mut self, source: &str, partial: &str) -> Self {
        self.surface = Surface::Loading(view::Loading {
            source: view::brief(source, 140), partial: partial.into(), ..Default::default()
        });
        self
    }
    pub fn revising(mut self, zh: bool, previous: view::Previous, partial: &str) -> Self {
        // 不使用普通的复制动作：它会收起 Wox，连带取消仍在执行的重译。
        let text = previous.text.clone();
        self.actions.push(Action::new(tr(zh, "复制重译前译文", "Copy previous translation"), move |_, c, _| {
            host::copy(c, &text);
            Ok(())
        }));
        self.surface = Surface::Loading(view::Loading {
            partial: partial.into(), previous: Some(previous), ..Default::default()
        });
        self
    }
    pub fn score(mut self, n: i64) -> Self {
        self.score = n;
        self
    }
    pub fn actions(mut self, actions: Vec<Action>) -> Self {
        self.actions = actions;
        self
    }
    pub fn card_buttons(mut self, n: usize) -> Self {
        self.card_buttons = Some(n);
        self
    }
    fn buttons(&self) -> impl Iterator<Item = &Action> {
        self.actions.iter().filter(|a| a.fields.is_empty())
    }
    pub(crate) fn preview(&mut self, zh: bool) -> WoxPreview {
        let mut labels: Vec<_> = self.buttons().map(|a| a.label.clone()).collect();
        if matches!(self.surface, Surface::Card { .. }) {
            labels.truncate(self.card_buttons.unwrap_or(if labels.len() > 1 { 2 } else { 0 }));
        }
        let tree = match &mut self.surface {
            Surface::Empty => return WoxPreview::default(),
            Surface::Image(path) => return WoxPreview::image_raw(format!("absolute:{path}")),
            Surface::Loading(state) => view::loading(state, zh, &self.sub, &labels),
            Surface::Card { text, page } => view::card(*page, zh, &self.title, &self.sub, text, &labels),
            Surface::Panel(model, state) => state.render(model),
        };
        WoxApi.wox_view_preview(self.doc.clone(), tree.to_string(), |c, _, row, doc, ev| {
            with_app(|app| {
                if let Err(err) = app.view_event(c, &row, &doc, ev) {
                    host::notice(c, err);
                }
            });
        })
    }
    fn bind(&mut self, ctx: &Context, zh: bool) -> QueryResult {
        // 同一预览可以在慢源返回后更新菜单。旧菜单的下标不能指向新动作。
        let binding = uid();
        self.binding = Some(binding.clone());
        let actions = self
            .actions
            .iter()
            .enumerate()
            .map(|(index, a)| {
                let id = self.id.clone();
                let key = binding.clone();
                let act = if a.fields.is_empty() {
                    WoxApi.action(ctx, &a.label, move |c, _, _| dispatch(c, &id, &key, index, &Values::new()))
                } else {
                    WoxApi
                        .form_action(ctx, &a.label, move |c, _, form| {
                            dispatch(c, &id, &key, index, &form.values)
                        })
                        .with_form(a.fields.clone())
                };
                act.with_default(index == 0).with_prevent_hide(a.stay).with_hotkey(&a.hotkey)
            })
            .collect();
        QueryResult::new(view::literal(&view::brief(&self.title, 170)))
            .with_subtitle(view::literal(&view::brief(&self.sub, 190)))
            .with_id(&self.id)
            .with_icon(WoxImage::relative_path("images/app.svg"))
            .with_actions(actions)
            .with_score(self.score)
            .with_preview(self.preview(zh))
    }
}

fn dispatch(c: &Context, id: &str, key: &str, index: usize, values: &Values) {
    with_app(|app| {
        let action = app.rows.get(id).filter(|r| r.binding.as_deref() == Some(key))
            .and_then(|r| r.actions.get(index)).cloned();
        if let Some(action) = action {
            if let Err(message) = (action.run)(app, c, id, values) {
                host::notice(c, message);
            }
        } else if app.rows.contains_key(id) {
            host::notice(
                c,
                tr(app.settings.zh, "此项已更新，请重新打开操作。", "This result changed. Reopen Actions."),
            );
        }
    });
}

impl App {
    pub fn go(&self, c: &Context, route: &str) {
        let hidden = commands::document_route(route);
        let mut q = PlainQuery::input(format!("{} {}", self.trigger, if hidden { "" } else { route }));
        if hidden {
            q.context_data.insert("luxDocument".into(), route.into());
        }
        WoxApi.change_query(c, q);
    }
    fn register(&mut self, mut row: Row) -> QueryResult {
        let result = row.bind(&self.ctx, self.settings.zh);
        self.rows.insert(row.id.clone(), row);
        result
    }
    pub fn reply(&mut self, rows: Vec<Row>, ratio: f64, refinements: Vec<QueryRefinement>) -> QueryResponse {
        self.refinements.clone_from(&refinements);
        let results = rows.into_iter().map(|r| self.register(r)).collect();
        QueryResponse::from_results(results)
            .with_refinements(refinements)
            .with_layout(QueryLayout::default().preview_width_ratio(ratio))
    }
    pub fn replace(&mut self, mut row: Row) -> bool {
        let Some(current) = self.rows.get_mut(&row.id) else {
            return false;
        };
        // 首帧返回前宿主还没有该行，同步完成或失败的结果直接替换本地占位。
        if current.binding.is_none() {
            row.score = current.score;
            *current = row;
            return true;
        }
        // 读到第二页以后才收到终态，不把人送回第一屏。只有正在读的译文延续页码，
        // 不能把旧译的页码搬到新候选、错误页或确认页上。
        if let Surface::Loading(loading) = &current.surface {
            if loading.page > 0 {
                if let Surface::Panel(panel, state) = &mut row.surface {
                    if !panel.retry && panel.text.starts_with(view::chunks(&loading.partial)[0]) {
                        state.open_page(panel, loading.page);
                    }
                }
            }
        }
        // 后台截图可能已在 /last 重新展示，动作和预览要绑定当前结果页。
        let r = row.bind(&self.ctx, self.settings.zh);
        let patch = UpdatableResult::new(r.id)
            .with_title(r.title)
            .with_subtitle(r.sub_title)
            .with_icon(r.icon)
            .with_preview(r.preview)
            .with_actions(r.actions);
        if !WoxApi.update_result(&self.ctx, patch) {
            wox_plugin::callback::release_wox_view_event(&row.doc);
            self.rows.remove(&row.id);
            return false;
        }
        self.rows.insert(row.id.clone(), row);
        true
    }
    pub fn redraw(&mut self, id: &str) {
        if let Some(row) = self.rows.get_mut(id) {
            let preview = row.preview(self.settings.zh);
            if !WoxApi.update_result(&self.ctx, UpdatableResult::new(id).with_preview(preview)) {
                wox_plugin::callback::release_wox_view_event(&row.doc);
                self.rows.remove(id);
            }
        }
    }
    // 只有正文行占用等待提示；查词排队不能覆盖正在阅读的译文，也不能使行内操作失效。
    pub(crate) fn queue_status(&mut self, id: &str, doc: &str, waiting: bool) {
        let Some(row) = self.rows.get_mut(id).filter(|r| r.doc == doc) else { return };
        let Surface::Loading(state) = &mut row.surface else { return };
        let zh = self.settings.zh;
        if waiting {
            let provider = row.sub.split_once(" · ").map_or(row.sub.as_str(), |s| s.1);
            let sub = format!("{} · {provider}", tr(zh, "等待空位 · 尚未发送", "Queued · Not sent yet"));
            let title = tr(zh, "排队中…", "Queued…");
            state.before_queue = Some((
                std::mem::replace(&mut row.title, title.into()),
                std::mem::replace(&mut row.sub, sub),
            ));
        } else if let Some((title, sub)) = state.before_queue.take() {
            row.title = title;
            row.sub = sub;
        } else {
            return;
        }
        if row.binding.is_some() {
            let patch = UpdatableResult::new(id)
                .with_title(view::literal(&row.title))
                .with_subtitle(view::literal(&row.sub))
                .with_preview(row.preview(zh));
            if !WoxApi.update_result(&self.ctx, patch) {
                wox_plugin::callback::release_wox_view_event(&row.doc);
                self.rows.remove(id);
            }
        }
    }
    fn view_event(&mut self, c: &Context, id: &str, doc: &str, ev: WoxViewPreviewEvent) -> Outcome {
        let Some(row) = self.rows.get_mut(id).filter(|r| r.doc == doc) else {
            return Ok(());
        };
        let effect = match &mut row.surface {
            Surface::Panel(p, state) => state.event(p, &ev.handler, &ev.event_type, &ev.key, &ev.args),
            Surface::Card { text, page } if ev.event_type.is_empty()
                && matches!(ev.handler.as_str(), "cardPrev" | "cardNext") =>
            {
                *page = if ev.handler == "cardPrev" {
                    page.saturating_sub(1)
                } else {
                    (*page + 1).min(view::chunks(text).len() - 1)
                };
                native::Effect::Redraw
            }
            Surface::Loading(state) if ev.event_type.is_empty() && !ev.handler.starts_with("act") =>
            {
                if state.press(&ev.handler) { native::Effect::Redraw } else { native::Effect::None }
            }
            _ => {
                if !ev.event_type.is_empty() {
                    return Ok(());
                }
                let Some(n) = ev.handler.strip_prefix("act").and_then(|n| n.parse::<usize>().ok()) else {
                    return Ok(());
                };
                let action = row.buttons().nth(n).cloned();
                return if let Some(a) = action { (a.run)(self, c, id, &Values::new()) } else { Ok(()) };
            }
        };
        let focus = row.focus.clone();
        match effect {
            native::Effect::None => (),
            native::Effect::Redraw => self.redraw(id),
            native::Effect::Copy(text) => host::copy(c, &text),
            native::Effect::Action(name) => {
                if let Some(a) = row.actions.iter().find(|a| a.name == name).cloned() {
                    return (a.run)(self, c, id, &Values::new());
                }
            }
            native::Effect::Section(index) => {
                if let Some(mut f) = focus {
                    f.section = Some(index);
                    self.repaint(id, &f)?;
                }
            }
            native::Effect::Edit(text, correct) => {
                if let Some(f) = focus {
                    self.inline_edit(c, id, &f, text, correct)?;
                }
            }
            native::Effect::Lookup(hit) => {
                if let Some(f) = focus {
                    self.lookup(c, id, &f, hit)?;
                }
            }
        }
        Ok(())
    }
}
