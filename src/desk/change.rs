use super::*;
use crate::{engine, runtime::Destination, view::Previous};

#[derive(Clone, Default)]
pub struct Edit {
    pub provider: Option<String>,
    pub text: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub references: Option<Vec<String>>,
    pub resume: Option<(Link, i64)>,
    pub strip_extras: bool,
    pub tone: Option<String>,
    pub term: Option<Term>,
    pub use_book: bool,
    pub retry: bool,
    pub use_new_scope: bool,
    pub merge_next: bool,
    pub plain: bool,
    // 保留菜单展示的拆词，确认时必须与新建请求的材料一致。
    pub fixed_name: Option<String>,
}

#[derive(Clone)]
pub struct Change {
    pub(crate) key: String,
    focus: Focus,
    section_rev: Option<String>,
    edit: Edit,
    raw: String,
    detail: String,
    same: bool,
    basis_changed: bool,
    session: Option<String>,
}

// 进度页和完成页都按当时的来源和选段对照，不能拿全文或首选来源代替。
pub(super) fn prior_text(base: &Edition, span: Option<std::ops::Range<usize>>) -> Option<(&str, String)> {
    let Some(span) = span else {
        return base.complete().then(|| (base.provider_name.as_str(), base.target()));
    };
    let units = base.units.get(span)?;
    let first = units.first()?;
    if units.iter().any(|u| u.pending) || pipeline::waiting_on_qualifier(&base.units) {
        return None;
    }
    let provider = &first.scope.as_deref().unwrap_or(base).provider_name;
    let mut text = first.text.clone();
    for unit in &units[1..] {
        text.push_str(&unit.before);
        text.push_str(&unit.text);
    }
    Some((provider, text))
}

impl Change {
    pub(crate) fn resumes(&self, entry: &str) -> bool {
        self.edit.retry && self.focus.entry == entry
    }

    // 这里比较的是用户启动重译的那一行，不一定是多源结果的首行或已采用版本。
    fn previous(&self, base: &Edition, zh: bool) -> Option<Previous> {
        if self.edit.retry {
            return None;
        }
        let span = if let Some(rev) = &self.section_rev {
            let i = base.units.iter().position(|u| &u.rev == rev)?;
            Some(i..i + if self.edit.merge_next { 2 } else { 1 })
        } else {
            None
        };
        let (provider, text) = prior_text(base, span)?;
        let label = format!("{} · {provider}", tr(zh, "重译前", "Previous translation"));
        Some(Previous { label, text: text.into() })
    }

    fn progress(&self, zh: bool, id: &str, base: &Edition, draft: &Edition, partial: &str) -> Row {
        let title = if self.edit.retry {
            tr(zh, "正在续译", "Resuming translation")
        } else if !partial.is_empty() {
            tr(zh, "正在继续候选", "Resuming candidate")
        } else {
            tr(zh, "正在重译", "Revising")
        };
        let row = Row::new(title, format!("{title} · {}", draft.title)).id(id);
        let mut row = if self.edit.retry && !pipeline::waiting_on_qualifier(&base.units) {
            // 续译会在同一份译本补段。先展示已译部分，后面的进度帧直接在原位补齐。
            let completed = pipeline::interrupted_text(base, zh);
            let mut row = row.loading(&self.raw, &completed);
            if !completed.is_empty() {
                let key = self.key.clone();
                row.actions.push(Action::new(
                    tr(zh, "复制已译部分", "Copy finished text"), move |app, c, _| {
                        let job = app.running_change(&key).ok_or_else(|| app.expired())?;
                        let (_, current) = app.focused(&job.focus)?;
                        if pipeline::waiting_on_qualifier(&current.units) {
                            return Err(app.expired());
                        }
                        host::copy(c, &pipeline::parts_text(current));
                        Ok(())
                    },
                ));
            }
            row
        } else if let Some(previous) = self.previous(base, zh) {
            row.revising(zh, previous, partial)
        } else {
            row.loading(&self.raw, partial)
        };
        let key = self.key.clone();
        let retry = self.edit.retry;
        let stop = if retry {
            tr(zh, "停止续译 · 保留进度", "Stop and keep progress")
        } else {
            tr(zh, "停止重译 · 返回原译", "Stop and return to previous")
        };
        row.actions.push(Action::new(
            stop,
            move |app, c, id| {
                let job = app.running_change(&key).ok_or_else(|| app.expired())?;
                let focus = app.change_focus(job)?;
                // 仅结束这一行。并行来源和别段的在途候选仍按各自的任务归属结算。
                app.stop_change(c, &key);
                if retry {
                    let mut updated = app.focused(&focus)?.0.clone();
                    app.save_doc(c, &mut updated);
                }
                app.repaint(id, &focus)
            },
        ));
        row
    }
}

// 整篇重译和改写有自己的分组，不能拿已采用译本的 units 重建进度。
// 快照只留在可回到的内存条目旁，不参与采用、撤销、复制和历史投影。
pub struct Candidate {
    job: Change,
    proposal: Edition,
}

impl Candidate {
    pub(super) fn belongs_to(&self, d: &Entry) -> bool {
        self.job.focus.entry == d.id && self.job.focus.index(d).is_some()
    }
}

fn keep_edges(old: &str, new: &str) -> String {
    let left = &old[..old.len() - old.trim_start().len()];
    let right = &old[old.trim_end().len()..];
    format!("{left}{}{right}", new.trim())
}

pub fn refs(value: &str) -> Vec<String> {
    let v = value.trim();
    if v.is_empty() {
        vec![]
    } else {
        vec![v.to_owned()]
    }
}

impl App {
    pub fn inline_edit(&mut self, c: &Context, id: &str, f: &Focus, value: String, correct: bool) -> Outcome {
        let edit = if correct {
            Edit { text: Some(value), ..Edit::default() }
        } else {
            let (_, e) = self.focused(f)?;
            let scope = revisions::scope_of(e, f.section);
            Edit {
                provider: Some(self.settings.preferred_model(Some(&scope))
                    .ok_or_else(|| self.expired())?.id.clone()),
                references: Some(refs(&value)),
                ..Edit::default()
            }
        };
        self.revise(c, id, f, edit)
    }

    pub fn revise(&mut self, c: &Context, id: &str, f: &Focus, edit: Edit) -> Outcome {
        self.revise_inner(c, id, f, edit, None)
    }

    fn revise_inner(
        &mut self,
        c: &Context,
        id: &str,
        f: &Focus,
        edit: Edit,
        confirmed: Option<(&str, &str)>,
    ) -> Outcome {
        let (doc, base) = self.focused(f)?;
        let zh = self.settings.zh;
        if edit.retry {
            if !base.units.iter().any(|u| u.pending) {
                return self.repaint(id, f);
            }
            if self.translating_parts(&doc.id, base) {
                return Err(tr(
                    zh,
                    "剩余段落正在翻译。",
                    "The remaining sections are already being translated.",
                )
                .into());
            }
        }
        let scope =
            if edit.retry { revisions::pending_scope(base) } else { revisions::scope_of(base, f.section) };
        let service = edit.provider.as_deref().unwrap_or(&scope.owner);
        let p = self.settings.source(service).cloned().ok_or_else(|| {
            tr(zh, "原翻译源已移除，请换源。", "Provider removed. Choose another.").to_owned()
        })?;
        let same = p.origin == scope.origin;
        let same_provider = same && p.id == scope.owner;
        if confirmed.is_some_and(|(owner, origin)| owner != p.id || origin != p.origin) {
            return Err(tr(zh, "接收方已改变，未发送。", "Recipient changed. Nothing sent.").into());
        }
        if edit.plain || edit.fixed_name.is_some() {
            if !same_provider || f.section.is_some() || !base.complete() {
                return Err(self.expired());
            }
            if edit.plain && base.code.as_ref().is_none_or(|m| m.manual()) {
                return Err(self.expired());
            }
            if edit.fixed_name.is_some() && pipeline::fixed_name(base) != edit.fixed_name {
                return Err(self.expired());
            }
        }
        if let Some((link, _)) = &edit.resume {
            let valid = self.book.reading.as_ref().is_some_and(|r| {
                r.session == link.session && r.origin == p.origin && same
            });
            if !valid || link.lines.iter().any(|l| self.book.line_removed(&l.id)) {
                return Err(tr(zh, "连读已变更，未发送。", "Reading changed. Nothing sent.").into());
            }
        }
        if edit.retry && edit.provider.is_none() && !same {
            return Err(tr(
                zh,
                "待译段的来源已改变，请明确换源后再继续。",
                "The pending provider changed. Choose a provider to resume.",
            )
            .into());
        }
        let mut original = if edit.retry {
            base.units
                .iter()
                .filter(|u| u.pending)
                .flat_map(|u| [u.before.as_str(), u.source.as_str()])
                .collect()
        } else {
            pair(base, f.section).0
        };
        if edit.merge_next {
            let next = f
                .section
                .and_then(|r| base.units.get(r + 1))
                .filter(|u| !u.fixed && !u.pending)
                .ok_or_else(|| self.expired())?;
            original.push_str(&next.before);
            original.push_str(&next.source);
        }
        let raw = edit.text.clone().unwrap_or(original);
        if raw.trim().is_empty() {
            return Err(tr(zh, "原文不能为空", "Source cannot be empty").into());
        }
        if !p.model()
            && (edit.term.is_some()
                || edit.tone.as_ref().is_some_and(|s| !s.is_empty())
                || edit.references.as_ref().is_some_and(|r| !r.is_empty()))
        {
            return Err(tr(zh, "请选择支持上下文的模型。", "Choose a model with context support.").into());
        }
        let basis = revisions::basis(&self.book, doc, base, &scope, f.section);
        let inherit = same && p.model() && !edit.strip_extras;
        let mut terms = if edit.use_book {
            self.book.terms(false)
        } else if inherit { basis.terms } else { Vec::new() };
        if let Some(term) = &edit.term {
            let override_key = text::term_key(&term.source);
            terms.retain(|t| text::term_key(&t.source) != override_key);
            terms.insert(0, term.clone());
        }
        // None 延续原依据，Some([]) 是主动清空，不可回读旧语境。
        let carry = inherit && edit.references.is_none();
        let detail = if carry && !edit.merge_next { basis.detail } else { String::new() };
        let mut references =
            if carry { basis.references } else { edit.references.clone().unwrap_or_default() };
        if !detail.is_empty() {
            references.push(detail.clone());
        }
        let mark = if f.section.is_none() && edit.text.is_none() {
            base.units.iter().position(|u| u.continues).filter(|i| *i > 0).map(|i| {
                base.units[..i].iter().map(|u| text::len16(&u.before) + text::len16(&u.source)).sum::<usize>()
                    + text::len16(&base.units[i].before)
            })
        } else {
            None
        };
        let units = if edit.retry {
            base.units.clone()
        } else {
            pipeline::prepare(if f.section.is_some() { raw.trim() } else { &raw }, mark, p.model())
        };
        let terms = if p.model() { text::unit_terms(&units, &terms) } else { Vec::new() };
        if edit.use_book && terms.is_empty() {
            return Err(tr(zh, "当前作品词表没有匹配词条，未发送。", "No terms match the active glossary. Nothing sent.").into());
        }
        if edit.term.as_ref().is_some_and(|term| !terms.contains(term)) {
            return Err(tr(zh, "可翻译正文中未找到此词。代码、路径和占位符原样保留。",
                "Term not found in translatable text. Code, paths and placeholders are preserved.").into());
        }
        let title = f.section.map_or_else(|| p.name.clone(), |i| format!("§{} · {}", i + 1, p.name));
        let mut proposal = Edition {
            title,
            owner: p.id.clone(),
            provider_name: p.name.clone(),
            origin: p.origin.clone(),
            from_ocr: base.from_ocr,
            isolated: base.isolated,
            from: edit.from.clone().unwrap_or_else(|| scope.from.clone()),
            to: edit.to.clone().unwrap_or_else(|| scope.to.clone()),
            tone: if p.model() {
                edit.tone.clone().unwrap_or_else(|| if inherit { scope.tone.clone() } else { String::new() })
            } else {
                String::new()
            },
            task: if edit.tone.as_ref().is_some_and(|t| !t.is_empty()) {
                "write".into()
            } else {
                scope.task.clone()
            },
            paused: base.paused && edit.resume.is_none() && !edit.strip_extras,
            continuous: edit.resume.is_some() || (base.continuous && inherit),
            terms,
            references,
            link: if carry {
                basis.link
            } else {
                edit.resume.as_ref().map(|(link, _)| link).filter(|link| !link.lines.is_empty()).cloned()
            },
            units,
            range: f.section,
            context_kind: if edit.resume.as_ref().is_some_and(|(link, _)| !link.lines.is_empty()) {
                "reading".into()
            } else if edit.references.as_ref().is_some_and(|v| !v.is_empty()) || !detail.is_empty() {
                "context".into()
            } else if carry {
                scope.context_kind.clone()
            } else {
                String::new()
            },
            separate: edit.retry && base.separate,
            ..Edition::default()
        };
        if proposal.task == "write" && !p.model() {
            proposal.mode_note = Some(ModeNote::PlainWrite);
        } else if edit.retry && same_provider {
            proposal.mode_note = base.mode_note;
        }

        if let Some(words) = &edit.fixed_name {
            if pipeline::enable_fixed_name(&mut proposal).as_ref() != Some(words) {
                return Err(self.expired());
            }
        } else if edit.retry && edit.provider.is_none() && base.code.is_some() {
            proposal.code_enabled = base.code_enabled;
            proposal.code = base.code.clone();
        } else if edit.retry
            || (f.section.is_none()
                && edit.provider.is_some()
                && matches!(&base.code, Some(CodeReading::Name { manual: false, .. })))
        {
            // 换源或恢复待译任务时仍按原文拆词，不把普通重译扩展成整段代码解读。
            pipeline::detect_code(&mut proposal, &p, false);
        } else if edit.plain {
            // 本次不用释义；下次纠正原文时再根据新文字识别。
            proposal.code_enabled = base.code_enabled;
        } else if base.code_enabled
            && f.section.is_none()
            && same_provider
            && edit.text.is_some()
            && edit.tone.as_deref().is_none_or(str::is_empty)
            && edit.references.is_none()
            && !edit.strip_extras
        {
            pipeline::detect_code(&mut proposal, &p, true);
        }

        let local = proposal.complete();
        if !local {
            engine::validate(&p, &self.settings)?;
        }
        if !local && confirmed.is_none()
            && (edit.fixed_name.is_some()
                || !self.book.ok(&p)
                || (!same && edit.provider.is_none())
                || !host::connected(c, std::slice::from_ref(&p)))
        {
            let mut parts = vec![p.site.clone(), proposal.code.as_ref()
                .and_then(CodeReading::material).map(str::to_owned).unwrap_or(raw)];
            parts.extend(proposal.references);
            parts.extend(proposal.terms.iter().map(|t| format!("{} → {} {}", t.source, t.target, t.note)));
            if !proposal.tone.is_empty() {
                parts.push(format!("{}{}", tr(zh, "语气：", "Tone: "), proposal.tone));
            }
            let label = p.site.clone();
            let focus = f.clone();
            let confirm_label = if edit.fixed_name.is_some() {
                tr(zh, "同意仅发送以上拆词并翻译", "Allow and translate only these words")
            } else {
                tr(zh, "仅本次使用此来源并翻译", "Allow once and translate")
            };
            let (owner, origin) = (p.id, p.origin);
            let yes = Action::new(confirm_label, move |app, c, id| {
                app.revise_inner(c, id, &focus, edit.clone(), Some((&owner, &origin)))
            });
            let focus = f.clone();
            let back = Action::new(tr(zh, "返回", "Back"), move |app, _, id| app.repaint(id, &focus));
            self.replace(
                Row::new(tr(zh, "确认文字发送范围", "Confirm text sharing"), label)
                    .id(id)
                    .body(parts.join("\n\n"))
                    .actions(vec![yes, back]),
            );
            return Ok(());
        }

        let job = Change {
            key: uid(),
            focus: f.clone(),
            section_rev: f.section.and_then(|i| base.units.get(i)).map(|u| u.rev.clone()),
            edit,
            raw,
            detail,
            same,
            basis_changed: basis.changed || basis.unavailable,
            session: self.book.reading.as_ref().map(|r| r.session.clone()),
        };
        if local {
            return self.changed(c, id, job, proposal);
        }
        let row = job.progress(zh, id, base, &proposal, "");
        let once = confirmed.map(|_| self.permit_once(c, &p)).transpose()?;
        if self.replace(row) {
            // 用户已经确认换源。即便这一组返回前切走，也不能再把待译段交回先前的服务。
            if job.edit.retry && job.edit.provider.is_some() {
                self.checkpoint_change(&job, &proposal);
            }
            self.start_passage(c, id, &p, proposal, Destination::Revision(Box::new(job)), false, once);
        }
        Ok(())
    }

    pub fn prune_candidates(&mut self) {
        let book = &self.book;
        self.candidates.retain(|v| book.current.iter().chain(&book.recent).any(|d| v.belongs_to(d)));
    }

    fn keep_candidate(&mut self, job: Change, proposal: Edition) -> Rc<Candidate> {
        self.candidates.retain(|v| v.job.key != job.key);
        let item = Rc::new(Candidate { job, proposal });
        self.candidates.push_back(item.clone());
        while self.candidates.len() > 24 {
            self.candidates.pop_front();
        }
        item
    }

    // 一处补段可能让其右侧所有段号发生移动，包括另一条正在精修的段。
    // 候选沿用提交时的版本和原段身份，不能把结果写到旧下标上的另一句话。
    fn change_focus(&self, job: &Change) -> Result<Focus, String> {
        let mut focus = job.focus.clone();
        if let Some(rev) = &job.section_rev {
            let (_, e) = self.focused(&focus)?;
            let at = e.units.iter().position(|u| &u.rev == rev).ok_or_else(|| self.expired())?;
            focus.section = Some(at);
        }
        Ok(focus)
    }

    // 同一缺段可被多个版本共用。只重绑发生位移或刚完成的段，候选、表单和
    // 正在请求的行仍由各自的操作持有；全文在本轮全部返回后才开放完整操作。
    fn resumed_rows(&self, before: &Entry, after: &Entry, finished: bool) -> Vec<Row> {
        let mut rows = Vec::new();
        for (id, row) in &self.rows {
            let Some(f) = row.focus.as_ref().filter(|f| f.entry == before.id && f.overlay.is_none()) else {
                continue;
            };
            let Some(version) = f.index(before) else { continue };
            let old = &before.editions[version];
            let new = &after.editions[version];
            let mut next = f.clone();
            if let Some(i) = f.section {
                let Some(unit) = old.units.get(i) else { continue };
                let Some(at) = new.units.iter().position(|u| u.rev == unit.rev) else { continue };
                if at == i && unit.pending == new.units[at].pending && unit.failed == new.units[at].failed {
                    continue;
                }
                next.section = Some(at);
            } else if !finished || !old.units.iter().any(|u| u.pending) {
                continue;
            }
            rows.push(self.result_row(after, next).id(id));
        }
        rows
    }

    pub fn checkpoint_change(&mut self, job: &Change, proposal: &Edition) {
        if !job.edit.retry {
            self.keep_candidate(job.clone(), proposal.clone());
            return;
        }
        let Ok((doc, base)) = self.focused(&job.focus) else { return };
        let mut d = doc.clone();
        if revisions::resume(&mut d, base, proposal) {
            let rows = self.resumed_rows(doc, &d, false);
            self.book.update(&d);
            if let Some(batch) = self.batches.get_mut(&d.id) {
                batch.doc = d;
            }
            for row in rows {
                self.replace(row);
            }
        }
    }

    pub(super) fn candidate_row(&self, item: Rc<Candidate>) -> Row {
        let zh = self.settings.zh;
        let draft = &item.proposal;
        let mut parts = vec![info(draft)];
        let mut resume = tr(zh, "继续候选 · 只译余下部分", "Resume candidate · Unfinished parts only").to_owned();
        if let Some(source) = self.settings.source(&draft.owner)
            .filter(|p| p.origin == draft.origin && !self.book.ok(p))
        {
            resume = format!("{}{}", tr(zh, "仅本次续译 · 发给 ", "Resume once with "), source.site);
            parts.push(resume.clone());
            parts.extend(draft.references.iter().cloned());
            parts.extend(draft.terms.iter().map(|t| format!("{} → {} {}", t.source, t.target, t.note)));
        }
        if !pipeline::waiting_on_qualifier(&draft.units) {
            let text = pipeline::interrupted_text(draft, zh);
            if !text.trim().is_empty() {
                parts.push(format!("{}\n{text}", tr(zh, "候选已完成部分", "Completed candidate sections")));
            }
            if !draft.fragment.is_empty() {
                parts.push(format!(
                    "{}\n{}",
                    tr(zh, "中断片段 · 未采用", "Interrupted fragment · Not adopted"),
                    draft.fragment
                ));
            }
        }
        if let Some(u) = draft.units.iter().find(|u| u.pending) {
            parts.push(format!("{}{}", tr(zh, "待续：", "Next: "), crate::view::brief(&u.source, 80)));
        }
        if let Ok(f) = self.change_focus(&item.job) {
            if let Ok((_, base)) = self.focused(&f) {
                if let Some(old) = item.job.previous(base, zh) {
                    parts.push(format!("{}\n{}", old.label, old.text));
                }
            }
        }
        parts.push(item.job.raw.clone());
        let back = item.clone();
        let key = item.job.key.clone();
        let mut actions = vec![
            Action::new(resume, move |app, c, id| app.continue_candidate(c, id, &key, false)),
            Action::new(tr(zh, "回到原译", "Back to original"), move |app, _, id| {
                let focus = app.change_focus(&back.job)?;
                app.repaint(id, &focus)
            }),
            Action::copy(tr(zh, "复制原文", "Copy source"), &item.job.raw),
            Action::go(tr(zh, "来源与发送范围", "Providers and sharing"), "/access"),
        ];
        if draft.context_kind == "reading" && !draft.references.is_empty() {
            let key = item.job.key.clone();
            actions.insert(1, Action::new(tr(zh, "不带前文续译候选", "Resume candidate without context"),
                move |app, c, id| app.continue_candidate(c, id, &key, true)));
        }
        let title = if draft.error.is_empty() {
            tr(zh, "候选未完成", "Unfinished candidate")
        } else {
            &draft.error
        };
        Row::new(title, format!("{} · {}", draft.title, tr(zh, "未改动原译", "Original retained")))
            .body(parts.join("\n\n"))
            .actions(actions)
    }

    fn continue_candidate(&mut self, c: &Context, id: &str, key: &str, without: bool) -> Outcome {
        let zh = self.settings.zh;
        if self.running_change(key).is_some() {
            return Err(tr(zh, "该候选正在翻译。", "This candidate is already running.").into());
        }
        let item =
            self.candidates.iter().find(|v| v.job.key == key).cloned().ok_or_else(|| self.expired())?;
        let draft = &item.proposal;
        let latest = self.catalog.load(c)?;
        let p = latest.source(&draft.owner).filter(|p| p.origin == draft.origin).ok_or_else(|| {
            tr(zh, "候选来源已改变，未发送。", "Candidate provider changed. Nothing sent.").to_owned()
        })?;
        let focus = self.change_focus(&item.job)?;
        let (d, base) = self.focused(&focus)?;
        engine::validate(p, &latest)?;
        let mut proposal = draft.clone();
        let basis = revisions::basis(&self.book, d, draft, draft, None);
        proposal.terms = basis.terms;
        if without {
            proposal.references.clear();
            proposal.link = None;
            proposal.context_kind.clear();
        } else if draft.link.is_some() {
            proposal.references = basis.references;
            proposal.link = basis.link;
        }
        let partial = if pipeline::waiting_on_qualifier(&draft.units) {
            String::new()
        } else {
            pipeline::interrupted_text(draft, zh)
        };
        let mut job = item.job.clone();
        job.focus = focus.clone();
        let row = job.progress(zh, id, base, draft, &partial);
        let once = if !self.book.ok(p) || !host::connected(c, std::slice::from_ref(p)) {
            Some(self.permit_once(c, p)?)
        } else {
            None
        };
        if self.replace(row) {
            // 发起请求并不代表本组已成功。切换查询可能直接取消回调，
            // 在下一次落组或最终完成之前始终保留上一份可继续的快照。
            self.start_passage(c, id, p, proposal, Destination::Revision(Box::new(job)), false, once);
        }
        Ok(())
    }

    pub fn changed(&mut self, c: &Context, id: &str, mut job: Change, mut proposal: Edition) -> Outcome {
        job.focus = self.change_focus(&job)?;
        if !job.edit.retry && !proposal.complete() {
            self.focused(&job.focus)?;
            let item = self.keep_candidate(job, proposal);
            self.replace(self.candidate_row(item).id(id));
            return Ok(());
        }
        self.candidates.retain(|v| v.job.key != job.key);
        let Change { focus, edit, raw, detail, same, basis_changed, session, .. } = job;
        let (doc, origin) = self.focused(&focus)?;
        let mut d = doc.clone();
        let base = origin.clone();
        let version = focus.index(&d).ok_or_else(|| self.expired())?;
        let scope = revisions::scope_of(&base, focus.section);

        if proposal.ambiguous {
            proposal.previous_target = proposal.link.as_ref()
                .and_then(|link| self.book.prior_translation(link))
                .unwrap_or_default();
        }
        if edit.retry {
            if !revisions::resume(&mut d, &base, &proposal) {
                return Err(self.expired());
            }
            let rows = self.resumed_rows(doc, &d, true);
            self.book.finish_reading(&mut d);
            self.save_doc(c, &mut d);
            // 续译只填各版本共用的缺段，不创建候选，也不覆盖缺口两侧已有的译文。
            for row in rows {
                self.replace(row);
            }
            return self.repaint(id, &Focus::new(&d, version, focus.section));
        }
        if let Some(i) = focus.section {
            let mut basis = base.clone();
            let count = if edit.merge_next { 2 } else { 1 };
            let replaced = basis.units.get_mut(i..i + count).ok_or_else(|| self.expired())?;
            let mut slots = Vec::new();
            let mut parents = Vec::new();
            for (offset, u) in replaced.iter_mut().enumerate() {
                slots.extend(revisions::anchors(u));
                if base.range == Some(i + offset) && !u.parents.is_empty() {
                    parents.extend(u.parents.clone());
                } else {
                    parents.push(revisions::revision(u));
                }
            }
            basis.revised_slots.clear();
            if let Some(aligned) = &focus.alignment {
                basis.revised_slots = std::mem::take(&mut slots);
                parents.clear();
                for anchor in aligned.get(i..i + count).ok_or_else(|| self.expired())? {
                    slots.extend_from_slice(&anchor.slots);
                    parents.push(anchor.parent.clone());
                }
            }
            let mut local = revisions::scope_snapshot(&proposal);
            if !detail.is_empty() {
                local.references.pop();
            }
            let original = &replaced[0];
            let usage = original
                .usage
                .as_ref()
                .filter(|_| !detail.is_empty())
                .map(|u| Usage { keys: u.keys.clone(), text: detail });
            let replacement = Unit {
                rev: uid(),
                slots,
                parents,
                before: original.before.clone(),
                continues: original.continues,
                usage,
                scope: Some(local),
                source: keep_edges(if edit.merge_next { &raw } else { &original.source }, &raw),
                text: keep_edges(&replaced[count - 1].text, &proposal.target()),
                ..Unit::default()
            };
            basis.units.splice(i..i + count, [replacement]);
            basis.code = None;
            basis.code_enabled = false;
            basis.title = proposal.title;
            basis.range = Some(i);
            basis.applied_section = None;
            proposal = basis;
        }
        if edit.resume.is_none()
            && base.code.is_none()
            && proposal.code.is_none()
            && !edit.use_new_scope
            && edit.references.is_none()
            && edit.term.is_none()
            && !edit.strip_extras
            && !edit.merge_next
            && edit.tone.is_none()
            && !basis_changed
            && !proposal.ambiguous
            && base.complete()
            && base.source() == proposal.source()
            && base.target() == proposal.target()
            && proposal.from == base.from
            && proposal.to == base.to
        {
            // 同文只更新展示依据，不把并列的第二个来源变成新候选。下一次重译
            // 仍从原来的版本出发，不能沿用临时草稿的空身份。
            proposal.unchanged = true;
            proposal.instance.clone_from(&d.editions[version].instance);
            proposal.revised_from.clone_from(&d.editions[version].revised_from);
            let mut f = focus;
            f.overlay = Some(Rc::new(proposal));
            f.compact = false;
            return self.repaint(id, &f);
        }
        // 记住重译前版本的身份，而非可因候选淘汰而变化的下标。历史仍按原格式保存。
        proposal.unchanged = false;
        proposal.revised_from.clone_from(&d.editions[version].instance);
        let index = revisions::add_version(&mut d, proposal, Some(version));
        if session.is_some() && self.book.reading.as_ref().map(|r| &r.session) == session.as_ref() {
            if let Some((_, pid)) = edit.resume.filter(|_| same) {
                self.book.append_from(&d, &d.editions[index], pid);
            }
            if edit.use_new_scope {
                if let Some(lane) = self.book.reading.as_mut() {
                    lane.from = edit.from.unwrap_or(scope.from);
                    lane.to = edit.to.unwrap_or(scope.to);
                }
            }
        }
        self.save_doc(c, &mut d);
        self.repaint(id, &Focus::new(&d, index, focus.section))
    }
}
