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
    Card(String),
    Loading { source: String, partial: String },
    Panel(Box<native::Panel>, Box<native::State>),
    Image(String),
}

pub struct Row {
    pub id: String,
    pub doc: String,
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
        self.surface = Surface::Card(body.into());
        self
    }
    pub fn loading(mut self, source: &str, partial: &str) -> Self {
        self.surface = Surface::Loading { source: source.into(), partial: partial.into() };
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
        if matches!(self.surface, Surface::Card(_)) {
            labels.truncate(self.card_buttons.unwrap_or(if labels.len() > 1 { 2 } else { 0 }));
        }
        let tree = match &mut self.surface {
            Surface::Empty => return WoxPreview::default(),
            Surface::Image(path) => return WoxPreview::image_raw(format!("absolute:{path}")),
            Surface::Loading { source, partial } => {
                view::loading(&self.doc, &self.sub, source, partial, &labels)
            }
            Surface::Card(text) => view::card(&self.doc, zh, &self.title, &self.sub, text, &labels),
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
        let actions = self
            .actions
            .iter()
            .enumerate()
            .map(|(index, a)| {
                let id = self.id.clone();
                let doc = self.doc.clone();
                let act = if a.fields.is_empty() {
                    WoxApi.action(ctx, &a.label, move |c, _, _| dispatch(c, &id, &doc, index, &Values::new()))
                } else {
                    WoxApi
                        .form_action(ctx, &a.label, move |c, _, form| {
                            dispatch(c, &id, &doc, index, &form.values)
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

fn dispatch(c: &Context, id: &str, doc: &str, index: usize, values: &Values) {
    with_app(|app| {
        let action = app.rows.get(id).filter(|r| r.doc == doc).and_then(|r| r.actions.get(index)).cloned();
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
        let results = rows.into_iter().map(|r| self.register(r)).collect();
        QueryResponse::from_results(results)
            .with_refinements(refinements)
            .with_layout(QueryLayout::default().preview_width_ratio(ratio))
    }
    pub fn push(&mut self, rows: Vec<Row>) -> bool {
        if rows.is_empty() {
            return true;
        }
        let results: Vec<_> = rows.into_iter().map(|r| self.register(r)).collect();
        let ids: Vec<_> = results.iter().map(|r| r.id.clone()).collect();
        if WoxApi.push_results(&self.ctx, self.query.clone(), results) {
            return true;
        }
        for id in ids {
            if let Some(row) = self.rows.remove(&id) {
                wox_plugin::callback::release_wox_view_event(&row.doc);
            }
        }
        false
    }
    pub fn replace(&mut self, mut row: Row) -> bool {
        if !self.rows.contains_key(&row.id) {
            return false;
        }
        // 网络回调的 Context 不属于原结果；动作与预览必须绑定原 session/query。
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
    fn view_event(&mut self, c: &Context, id: &str, doc: &str, ev: WoxViewPreviewEvent) -> Outcome {
        let Some(row) = self.rows.get_mut(id).filter(|r| r.doc == doc) else {
            return Ok(());
        };
        let effect = match &mut row.surface {
            Surface::Panel(p, state) => state.event(p, &ev.handler, &ev.event_type, &ev.key, &ev.args),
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
