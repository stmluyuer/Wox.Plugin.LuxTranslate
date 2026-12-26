use crate::desk::{Edit, Focus};
use crate::domain::{tr, Source, Term};
use crate::storage::Notebook;
use crate::ui::{choice, field, value, Action, Outcome, Row, Values};
use crate::{host, pages::jump, text::term_key, App};
use serde_json::Value;
use std::collections::HashSet;
use wox_plugin::{Context, RefreshQueryParam, WoxApi};

fn works(book: &Notebook) -> Vec<String> {
    let mut names = Vec::new();
    let mut known = HashSet::new();
    for name in std::iter::once(&book.book).chain(book.books.iter().map(|t| &t.book)) {
        if !name.is_empty() && known.insert(name) {
            names.push(name.clone());
        }
    }
    names
}

fn fields(zh: bool, term: Option<&Term>) -> Vec<Value> {
    vec![
        field(
            "source",
            tr(zh, "原词、短语或称谓", "Word, phrase or form of address"),
            term.map_or("", |t| &t.source),
            1,
        ),
        field("target", tr(zh, "希望的译法", "Preferred translation"), term.map_or("", |t| &t.target), 1),
        field(
            "note",
            tr(zh, "适用条件（可选，如说话人、义项）", "When to use it (optional: speaker, sense…)"),
            term.map_or("", |t| &t.note),
            1,
        ),
    ]
}

fn term_from(v: &Values, book: &str) -> Term {
    Term {
        book: book.into(),
        source: value(v, "source").into(),
        target: value(v, "target").into(),
        note: value(v, "note").into(),
        lane: String::new(),
    }
}

fn same(a: &Term, b: &Term) -> bool {
    a.book == b.book && a.source == b.source && a.target == b.target && a.note == b.note
}

fn same_sense(a: &Term, b: &Term) -> bool {
    a.book == b.book && a.target == b.target && a.note == b.note && term_key(&a.source) == term_key(&b.source)
}

fn unique_work(book: &Notebook, name: &str, zh: bool) -> Outcome {
    let key = term_key(name);
    if !key.is_empty() && works(book).iter().any(|name| term_key(name) == key) {
        return Err(tr(zh, "作品已存在，请直接选择该作品添加词条。", "Work already exists. Select it to add a term.").into());
    }
    Ok(())
}

fn find_old(zh: bool, terms: &[Term], old: &Term) -> Result<usize, String> {
    terms
        .iter()
        .position(|t| same(t, old))
        .ok_or_else(|| tr(zh, "词条已变更，请重新打开。", "This entry changed. Open it again.").into())
}

fn save(app: &mut App, c: &Context, term: Term, old: Option<&Term>, enable: bool) -> Outcome {
    let zh = app.settings.zh;
    let book = &mut app.book;
    if term.book.is_empty() || term.source.is_empty() || term.target.is_empty() {
        return Err(tr(zh, "请填写作品、原词和译法。", "Enter the work, original and translation.").into());
    }
    // 同名词可按作品、译法和条件区分义项。表单打开后若原项已变，不按旧行号覆盖。
    let index = old.map(|v| find_old(zh, &book.books, v)).transpose()?;
    if book.books.iter().enumerate().any(|(i, t)| index != Some(i) && same_sense(t, &term)) {
        return Err(tr(zh, "该义项已保存。", "This entry is already saved.").into());
    }
    let active = if enable { term.book.clone() } else { book.book.clone() };
    let enabled = term.book == active;
    let mut items = book.books.clone();
    if let Some(i) = index {
        items[i] = term;
    } else {
        items.push(term);
    }
    book.glossary(c, &active, items)?;
    host::notice(
        c,
        if enabled {
            tr(
                zh,
                "已保存。后续命中的词条和条件会随原文发送。",
                "Saved. Future matches and their conditions will accompany the source.",
            )
        } else {
            tr(zh, "已保存，未切换作品。", "Saved without switching works.")
        },
    );
    Ok(())
}

fn refresh(c: &Context) {
    WoxApi.refresh_query(c, RefreshQueryParam::default().preserve_selected_index(true));
}

fn sharing(zh: bool) -> &'static str {
    tr(
        zh,
        "仅模型接收命中的词条和条件。用 Ctrl+F 选择已配置的模型后，输入 /book 和原文。",
        "Only models receive matching terms and conditions. Select a configured model with Ctrl+F and use /book.",
    )
}

fn enable(zh: bool, name: &str) -> Action {
    let name = name.to_owned();
    let label = if name.is_empty() {
        tr(zh, "停用作品词表", "Disable work glossary")
    } else {
        tr(zh, "启用此作品 · 命中词条随原文发送", "Enable · send matches with source")
    };
    Action::new(label, move |app, c, _| {
        app.book.glossary(c, &name, app.book.books.clone())?;
        host::notice(
            c,
            if name.is_empty() {
                tr(
                    zh,
                    "已停用作品词表，连读临时词条不变。",
                    "Work glossary off. Reading terms are unchanged.",
                )
            } else {
                sharing(zh)
            },
        );
        refresh(c);
        Ok(())
    })
}

fn edit(zh: bool, name: &str, old: Option<&Term>) -> Action {
    let name = name.to_owned();
    let mut form = fields(zh, old);
    if name.is_empty() {
        form.insert(0, field("book", tr(zh, "作品名称", "Work name"), "", 1));
        form.push(choice(
            "activate",
            tr(zh, "保存后", "After saving"),
            &[
                ("keep".into(), tr(zh, "保留当前选择", "Keep current selection").into()),
                (
                    "enable".into(),
                    tr(zh, "启用该作品 · 命中词条随原文发送", "Enable this work · send matches with source")
                        .into(),
                ),
            ],
            "keep",
        ));
    }
    let label = if old.is_some() {
        tr(zh, "编辑词条", "Edit term")
    } else if name.is_empty() {
        tr(zh, "新建作品词表并添加首条", "Create glossary with its first term")
    } else {
        tr(zh, "添加词条", "Add term")
    };
    let old = old.cloned();
    Action::form(label, form, move |app, c, _, v| {
        let work = if name.is_empty() { value(v, "book") } else { &name };
        let activate = name.is_empty() && value(v, "activate") == "enable";
        if name.is_empty() {
            unique_work(&app.book, work, zh)?;
        }
        save(app, c, term_from(v, work), old.as_ref(), activate)?;
        refresh(c);
        Ok(())
    })
}

fn delete(zh: bool, title: &str, term: &Term) -> Action {
    let term = term.clone();
    let form = vec![choice(
        "confirm",
        title,
        &[
            ("keep".into(), tr(zh, "保留", "Keep").into()),
            ("delete".into(), tr(zh, "从此作品删除", "Delete from this work").into()),
        ],
        "keep",
    )];
    Action::form(tr(zh, "删除词条", "Delete term"), form, move |app, c, _, v| {
        if value(v, "confirm") != "delete" {
            return Ok(());
        }
        let mut items = app.book.books.clone();
        let index = find_old(zh, &items, &term)?;
        items.remove(index);
        let name = app.book.book.clone();
        app.book.glossary(c, &name, items)?;
        refresh(c);
        Ok(())
    })
}

fn reading_row(zh: bool, session: &str, term: &Term) -> Vec<Action> {
    let term = term.clone();
    let session = session.to_owned();
    vec![
        Action::copy(tr(zh, "复制译法", "Copy term"), term.target.clone()),
        Action::new(tr(zh, "移除临时词条", "Remove reading term"), move |app, c, _| {
            if let Some(r) = app.book.reading.as_mut().filter(|r| r.session == session) {
                r.terms.retain(|t| !same(t, &term));
            }
            refresh(c);
            Ok(())
        }),
    ]
}

impl App {
    pub fn glossary_page(&self, filter: &str) -> Vec<Row> {
        let zh = self.settings.zh;
        let book = &self.book;
        let hint = tr(
            zh,
            "在 /terms 后输入作品名、原词、译法或条件筛选。",
            "Filter after /terms by work, term, translation or condition.",
        );
        let query = term_key(filter);
        let keywords: Vec<_> = query.split_whitespace().collect();
        let matches = |text: &str| {
            let text = term_key(text);
            keywords.iter().all(|k| text.contains(k))
        };
        let mut body = format!("{}\n\n{hint}", sharing(zh));
        if book.reading.as_ref().is_some_and(|r| !r.terms.is_empty()) {
            body.push_str(tr(
                zh,
                "\n\n连读时，同名的临时词条优先。",
                "\n\nReading terms override work terms with the same name.",
            ));
        }
        let mut rows = Vec::new();
        if book.book.is_empty() {
            rows.push(
                Row::new(
                    tr(zh, "作品词表已停用", "Work glossary off"),
                    tr(zh, "回车新建作品词表", "Enter to create a work glossary"),
                )
                .body(body)
                .actions(vec![edit(zh, "", None)])
                .score(1000),
            );
        } else {
            rows.push(
                Row::new(
                    format!("{}{}", tr(zh, "启用中 · ", "Active · "), book.book),
                    tr(zh, "回车添加词条", "Enter to add a term"),
                )
                .body(body)
                .actions(vec![edit(zh, &book.book, None), enable(zh, "")])
                .score(1000),
            );
            rows.push(
                Row::new(
                    tr(zh, "新建作品词表", "New work glossary"),
                    tr(zh, "回车填写作品和首条词", "Enter to name the work and add its first term"),
                )
                .body(sharing(zh))
                .actions(vec![edit(zh, "", None)])
                .score(990),
            );
        }
        // 筛选和排序覆盖全部词条，昂贵的编辑表单及回调只为当前页创建。
        const SIZE: usize = 30;
        enum Hit<'a> {
            Work(String),
            Term(&'a Term, Option<&'a str>),
        }
        let mut hits = Vec::new();
        for name in works(book) {
            if name != book.book && (keywords.is_empty() || matches(&name)) {
                hits.push((950, Hit::Work(name)));
            }
        }
        let temporary = book
            .reading
            .iter()
            .flat_map(|lane| lane.terms.iter().map(move |t| (t, Some(lane.session.as_str()))));
        for (term, lane) in temporary.chain(book.books.iter().map(|t| (t, None))) {
            let owner = if lane.is_some() { tr(zh, "本段连读", "Current reading") } else { &term.book };
            let mut score = if lane.is_some() { 910 } else if owner == book.book { 900 } else { 800 };
            if !keywords.is_empty() {
                if !matches(&format!("{owner} {} {} {}", term.source, term.target, term.note)) {
                    continue;
                }
                score += if term_key(&term.source) == query || term_key(&term.target) == query { 600 } else { 300 };
            }
            hits.push((score, Hit::Term(term, lane)));
        }
        hits.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
        let total = hits.len();
        let start = self.list_offset.min(total.saturating_sub(1) / SIZE * SIZE);
        for (score, hit) in hits.into_iter().skip(start).take(SIZE) {
            let (term, lane) = match hit {
                Hit::Term(term, lane) => (term, lane),
                Hit::Work(name) => {
                    rows.push(
                        Row::new(
                            format!("{}{name}", tr(zh, "启用 · ", "Enable · ")),
                            tr(zh, "切换作品 · 下次命中时发送", "Switch work · Send matches next time"),
                        )
                        .body(sharing(zh))
                        .actions(vec![enable(zh, &name), edit(zh, &name, None)])
                        .score(score),
                    );
                    continue;
                }
            };
            let owner = if lane.is_some() { tr(zh, "本段连读", "Current reading") } else { &term.book };
            let title = format!("{} → {}", term.source, term.target);
            let (actions, status) = if let Some(session) = lane {
                (
                    reading_row(zh, session, term),
                    tr(
                        zh,
                        "仅在本段连读中随命中发送，结束连读时清除。",
                        "Sent on matches only in this reading. Cleared when reading ends.",
                    ),
                )
            } else {
                let mut actions = vec![
                    edit(zh, owner, Some(term)),
                    Action::copy(tr(zh, "复制译法", "Copy translation"), term.target.clone()),
                ];
                if owner != book.book {
                    actions.push(enable(zh, owner));
                }
                actions.push(delete(zh, &title, term));
                if owner == book.book {
                    (actions, sharing(zh))
                } else {
                    (
                        actions,
                        tr(
                            zh,
                            "此作品未启用，词条不会随原文发送。",
                            "This work is off. Its terms are not sent.",
                        ),
                    )
                }
            };
            let detail =
                if term.note.is_empty() { owner.to_owned() } else { format!("{owner} · {}", term.note) };
            let body = [title.as_str(), term.note.as_str(), status]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            rows.push(Row::new(title, detail).body(body).actions(actions).score(score));
        }
        let range = format!("{}–{} / {total}", start + 1, total.min(start + SIZE));
        if start + SIZE < total {
            rows.push(jump(tr(zh, "下一页", "Next page"), &range, start + SIZE).score(750));
        }
        if start > 0 {
            rows.push(jump(tr(zh, "上一页", "Previous page"), &range, start.saturating_sub(SIZE)).score(740));
        }
        if !filter.is_empty() {
            let found = total > 0 || !book.book.is_empty() && matches(&book.book);
            let title = if found {
                tr(zh, "清除筛选", "Clear filter")
            } else {
                tr(zh, "没有匹配的词条", "No matching terms")
            };
            rows.push(
                Row::new(title, filter)
                    .body(hint)
                    .actions(vec![Action::go(tr(zh, "显示全部", "Show all"), "/terms")])
                    .score(if found { 700 } else { 1100 }),
            );
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.score));
        rows
    }

    pub fn term_actions(
        &self,
        focus: &Focus,
        source: &str,
        target: &str,
        alternate: Option<&Source>,
    ) -> Vec<Action> {
        let zh = self.settings.zh;
        let names = works(&self.book);
        let session = self.book.reading.as_ref().map(|r| r.session.clone());
        let mut once =
            tr(zh, "只改本次 · 发送选段和词条重译", "Once · send selection and term to retranslate").to_owned();
        if let Some(p) = alternate {
            once.push_str(" · ");
            once.push_str(&p.site);
        }
        let provider = alternate.map(|p| p.id.clone());
        let mut scopes = Vec::new();
        if provider.is_some() {
            scopes.push(("once".into(), once));
        }
        if session.is_some() {
            scopes.push((
                "reading".into(),
                tr(zh, "本段连读 · 下次命中时随原文发送", "Current reading · send on future matches").into(),
            ));
        }
        for (i, name) in names.iter().enumerate() {
            let state = if name == &self.book.book {
                tr(zh, "已启用", "Active")
            } else {
                tr(zh, "仅保存", "Save only")
            };
            scopes.push((i.to_string(), format!("{state} · {name}")));
        }
        scopes.push(("new".into(), tr(zh, "存入新作品 · 不启用", "Save in a new work · leave off").into()));
        let short = source.encode_utf16().count() <= 32
            && target.encode_utf16().count() <= 48
            && !source.contains(['\r', '\n', '。', '！', '？', '!', '?']);
        let initial = short.then(|| Term {
            source: source.trim().into(),
            target: target.trim().into(),
            ..Term::default()
        });
        let mut form = fields(zh, initial.as_ref());
        form.push(choice(
            "scope",
            tr(
                zh,
                "保存不重译；启用时命中词条随原文发送",
                "Saving does not retranslate. Enabled matches accompany the source.",
            ),
            &scopes,
            &scopes[0].0,
        ));
        form.push(field("book", tr(zh, "作品名（仅新建时填）", "Work name (new only)"), "", 1));
        let focus = focus.clone();
        vec![Action::form(
            tr(zh, "指定译名或称谓", "Set a term or form of address"),
            form,
            move |app, c, id, v| {
                // 表单编号只映射到打开时的作品名称，不允许提交时按重排后的下标重定向。
                let scope = value(v, "scope");
                if !scopes.iter().any(|(key, _)| key == scope) {
                    return Err(tr(zh, "请选择作用范围。", "Choose a scope.").into());
                }
                let work = match scope {
                    "new" => value(v, "book"),
                    "once" | "reading" => "",
                    _ => scope.parse::<usize>().ok().and_then(|i| names.get(i)).map_or("", String::as_str),
                };
                let term = term_from(v, work);
                if term.source.is_empty() || term.target.is_empty() {
                    return Err(tr(zh, "请填写原词和译法。", "Enter the original and translation.").into());
                }
                match scope {
                    "once" => {
                        app.revise(
                            c,
                            id,
                            &focus,
                            Edit { provider: provider.clone(), term: Some(term), ..Edit::default() },
                        )
                    }
                    "reading" => {
                        let Some(reading) =
                            app.book.reading.as_mut().filter(|r| Some(&r.session) == session.as_ref())
                        else {
                            return Err(tr(
                                zh,
                                "连读已变更，未添加词条。",
                                "Reading changed. No term added.",
                            )
                            .into());
                        };
                        if !reading.terms.iter().any(|t| same_sense(t, &term)) {
                            reading.terms.push(term);
                        }
                        host::notice(
                            c,
                            tr(
                                zh,
                                "仅本段连读有效，后续命中时随原文发送。",
                                "Saved for this reading only. Future matches accompany the source.",
                            ),
                        );
                        Ok(())
                    }
                    "new" => {
                        unique_work(&app.book, &term.book, zh)?;
                        save(app, c, term, None, false)
                    }
                    _ => save(app, c, term, None, false),
                }
            },
        )]
    }
}
