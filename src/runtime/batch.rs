use super::*;
use crate::{
    desk::{info, needs_navigation, Focus},
    host, pipeline, revisions, text,
};
use std::collections::HashSet;

// 两个生命周期：输入改变只替换前台查询。后台截图只被新截图、确认取消或撤销授权取代。
#[derive(Default)]
pub struct Batches {
    pub(super) foreground: Option<Batch>,
    pub(super) shot: Option<Batch>,
}

impl Batches {
    pub(crate) fn forget_recent(&mut self) {
        for batch in self.foreground.iter_mut().chain(&mut self.shot) {
            batch.remember = false;
        }
    }

    pub fn get(&self, id: &str) -> Option<&Batch> {
        self.foreground.iter().chain(&self.shot).find(|b| b.doc.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Batch> {
        self.foreground.iter_mut().chain(&mut self.shot).find(|b| b.doc.id == id)
    }

    fn put(&mut self, batch: Batch) {
        let slot = if batch.shot { &mut self.shot } else { &mut self.foreground };
        *slot = Some(batch);
    }

    fn take(&mut self, id: &str) -> Option<Batch> {
        self.foreground.take_if(|b| b.doc.id == id).or_else(|| self.shot.take_if(|b| b.doc.id == id))
    }
}

pub struct Batch {
    pub doc: Entry,
    pub rows: Vec<String>,
    // 首批响应预留段落行。用 (行 ID, 初始预览 ID) 认领尚未展示的段，
    // 已开启修订或已采用的行不再由后来的网络事件改写。
    sections: Vec<(String, String)>,
    pub shot: bool,
    pub silent: bool,
    pub suppressed: bool,
    // 仅供 /last 恢复当前截图的预览，可能是尚未校验完的流式草稿。
    pub partial: String,
    pub progress: Option<(usize, usize)>,
    pub draft: bool,
    pub requests: usize,
    completed: HashSet<usize>,
    pub(super) total: usize,
    epoch: u64,
    compact: bool,
    copy: bool,
    clipboard: Option<String>,
    limit: usize,
    remember: bool,
    prior: Option<String>,
    began: u64,
}

impl Batch {
    // 多源首选失败时，回看应先打开成功译本；按原筛选顺序选择，而非按网络返回顺序。
    // 用户已经采用过候选时尊重其选择，失败来源保留在原位，仍可单独续译。
    fn prefer_ready(&mut self) -> Option<usize> {
        if self.total < 2 || !self.doc.prior.is_empty() || self.doc.current().complete() {
            return None;
        }
        let first = self.doc.editions[..self.total].iter().position(Edition::complete)?;
        self.doc.active = first;
        Some(first)
    }

    pub(super) fn advance(&mut self, index: usize, e: &Edition) {
        if self.doc.editions.len() > self.total {
            let before = self.doc.editions[index].clone();
            revisions::resume(&mut self.doc, &before, e);
        }
        self.doc.editions[index].clone_from(e);
    }

    pub(super) fn leave(mut self, book: &mut crate::storage::Notebook) {
        self.doc.running_sources = 0;
        self.prefer_ready();
        // 没有任何译文的在途输入不占最近记录；部分成功的任务仍可从最近记录续译。
        if self.remember && self.doc.editions.iter().any(|e| e.units.iter().any(|u| !u.fixed && !u.pending)) {
            book.publish(&self.doc, true, false);
        } else if book.current.as_ref().is_some_and(|d| d.id == self.doc.id) {
            book.current = None;
        }
    }

    // 没有流式草稿时，已完成组仍按正文可读性决定是否提前展示。
    pub(super) fn readable(&self, e: &Edition, zh: bool, preview: &mut String) -> bool {
        let end = e.units.iter().position(|u| u.pending).unwrap_or(e.units.len());
        let ready = &e.units[..end];
        let reading = text::reading_view(ready, zh);
        if reading.is_none() && e.units.iter().any(|u| u.continues) {
            return false;
        }
        let start = reading.as_ref().map_or(0, |r| r.start);
        if self.partial.is_empty()
            && !ready[start..].iter().any(|u| {
                let s = u.source.trim();
                if u.fixed
                    || s.is_empty()
                    || s.starts_with(['■', '◆', '●', '【'])
                    || s.to_ascii_lowercase().starts_with("chapter ")
                    || u.before.trim_end().ends_with('#')
                    || s.ends_with([':', '：'])
                    || !u.text.chars().any(char::is_alphabetic)
                {
                    return false;
                }
                let punctuation = ['。', '！', '？', '!', '?', '」', '』'];
                s.contains(punctuation)
                    || s.ends_with('.')
                    || s.contains(". ")
                    || (text::len16(s) >= 12 && u.text.contains(punctuation))
                    || (text::len16(s) >= 48 && !s.ends_with([',', '，', '、', ';', '；', '…', '—', '-']))
            })
        {
            return false;
        }
        if let Some(read) = reading {
            *preview = read.preview;
        }
        true
    }
}

impl Plan {
    pub(super) fn sections(&self) -> usize {
        if self.silent || self.sources.len() != 1 || self.input.origin == "ocr" || self.display == "copy" {
            return 0;
        }
        let e = &self.drafts[0];
        if !needs_navigation(e)
            || e.units.iter().any(|u| u.continues)
            || pipeline::waiting_on_qualifier(&e.units)
        {
            return 0;
        }
        e.units.iter().filter(|u| !u.fixed && !u.source.trim().is_empty()).take(12).count()
    }
}

fn progress_row(zh: bool, e: &Edition, source: &str, partial: &str, shot: bool) -> Row {
    let actions = if shot {
        vec![
            Action::new(tr(zh, "收起 · 后台继续", "Hide and continue"), |_, cx, _| {
                WoxApi.hide_app(cx);
                Ok(())
            }),
            Action::go(tr(zh, "取消翻译…", "Cancel…"), "/cancel"),
        ]
    } else {
        Vec::new()
    };
    let title = tr(zh, "正在翻译…", "Translating…");
    let sub = format!("{title} · {}", info(e));
    let heading = if partial.is_empty() { title.into() } else { crate::view::brief(partial, 150) };
    Row::new(heading, sub).loading(source, partial).actions(actions)
}

impl App {
    pub(super) fn ready_sections(&self, batch: &Batch, finished: bool) -> Vec<Row> {
        let d = &batch.doc;
        let e = d.current();
        if batch.sections.is_empty() || pipeline::waiting_on_qualifier(&e.units) {
            return Vec::new();
        }
        let mut updates = Vec::new();
        let mut parts = e.units.iter().enumerate().filter(|(_, u)| !u.fixed && !u.source.trim().is_empty());
        for (id, doc) in &batch.sections {
            let part = parts.next();
            // 较早的在途段可能拆成多句。先保存后面成功的译文，等段号稳定再绑定可操作的行。
            if !finished && part.is_some_and(|(_, u)| u.pending) {
                break;
            }
            if !self.rows.get(id).is_some_and(|r| r.doc == *doc) {
                continue;
            }
            if let Some((i, _)) = part {
                updates.push(self.result_row(d, Focus::new(d, d.active, Some(i))).id(id));
            } else if finished {
                let title =
                    tr(self.settings.zh, "段落已合并 · 打开全文", "Sections merged · Open translation");
                updates.push(
                    Row::new(title, "").id(id).actions(vec![Action::go(title, format!("/entry {}", d.id))]),
                );
            }
        }
        updates
    }

    pub(super) fn watch(&mut self, filters: Vec<QueryRefinement>) -> QueryResponse {
        let Some(b) = &mut self.batches.shot else {
            return QueryResponse::default();
        };
        let mut row = progress_row(self.settings.zh, &b.doc.editions[0], "", &b.partial, true).score(1000);
        if let Surface::Loading(state) = &mut row.surface {
            state.progress = b.progress;
            state.draft = b.draft;
        }
        b.rows = vec![row.id.clone()];
        self.reply(vec![row], 0.0, filters)
    }

    pub(super) fn begin(
        &mut self, c: &Context, plan: Plan, existing: Option<&str>, mut once: Vec<host::Once>,
    ) -> Outcome {
        let zh = self.settings.zh;
        // 手打 /ocr 只改变识别和翻译方向；不能用半句输入替换真正的后台截图。
        let capture = plan.input.origin == "ocr" && !self.typing_ocr;
        let shot = capture && plan.sources.len() == 1;
        let compact = plan.compact() && existing.is_none();
        let copy = plan.display == "copy" && plan.sources.len() == 1;
        let clipboard = if copy { host::clipboard_mark(c, &self.platform) } else { None };
        let completed: HashSet<_> =
            plan.drafts.iter().enumerate().filter_map(|(i, e)| (!e.error.is_empty()).then_some(i)).collect();
        if completed.len() == plan.sources.len()
            || !plan.sources.iter().zip(&plan.drafts)
                .all(|(p, e)| !e.error.is_empty() || e.complete() || self.book.ok(p)
                    || once.iter().any(|grant| grant.covers(p)))
        {
            return Err(tr(zh, "尚未确认发送范围", "Confirm sharing first").into());
        }

        let mut ids = Vec::new();
        let mut sections = Vec::new();
        if !plan.silent {
            let source = if capture { "" } else { plan.input.text.as_str() };
            let mut pending: Vec<_> = plan
                .drafts
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let row = if completed.contains(&i) {
                        query::invalid_row(zh, e, &plan.input.text)
                    } else {
                        progress_row(zh, e, source, "", shot && !copy)
                    };
                    row.score(1000 - i as i64)
                })
                .collect();
            if let Some(id) = existing {
                if !self.replace(pending.remove(0).id(id)) {
                    return Ok(());
                }
                ids.push(id.into());
            }
            ids.extend(pending.iter().map(|r| r.id.clone()));
            if existing.is_none() {
                for n in 0..plan.sections() {
                    let status = tr(zh, "等待本段译文", "Waiting for section");
                    let row = Row::new(format!("§{} · {status}", n + 1), &plan.sources[0].name)
                        .score(990 - n as i64);
                    sections.push((row.id.clone(), row.doc.clone()));
                    pending.push(row);
                }
            }
            if c.is_canceled() {
                let msg = tr(zh, "查询已改变，未发送。", "Query changed. Not sent.");
                if let Some(id) = existing {
                    self.replace(Row::new(msg, "").id(id).body(&plan.input.text));
                }
                return Err(msg.into());
            }
            for row in pending {
                self.rows.insert(row.id.clone(), row);
            }
        }
        // 入场前只建占位行；所有目标都可显示后才能替换仍在后台执行的截图。
        if capture {
            self.cancel_shot(c);
        }
        if let Some(old) = self.batches.foreground.take() {
            self.discard_work(c, |w| !w.belongs_to(&old.doc.id));
            old.leave(&mut self.book);
        }
        let mut doc = self.book.draft(plan.drafts, plan.pid, self.settings.history_limit == 0);
        doc.active = (0..doc.editions.len()).find(|i| !completed.contains(i)).unwrap_or(0);
        let group = doc.id.clone();
        if let Some(screen) = self.capture.as_mut() {
            screen.entry.clone_from(&group);
        }
        let prior = doc.current().link.as_ref().and_then(|link| self.book.prior_translation(link));
        doc.reading_session = if plan.start {
            Some(self.book.open_reading(&doc, &doc.editions[0]))
        } else {
            plan.lane
        };
        let batch = Batch {
            doc,
            rows: ids.clone(),
            sections,
            shot,
            silent: plan.silent,
            suppressed: false,
            partial: String::new(),
            progress: None,
            draft: false,
            requests: 0,
            completed,
            total: plan.sources.len(),
            epoch: self.epoch,
            compact,
            copy,
            clipboard,
            limit: self.settings.history_limit,
            remember: self.settings.remember,
            prior,
            began: now(),
        };
        if !shot {
            // 段落交互需要当前任务，但输入过程中被取代的半句不是一次完成的翻译。
            self.book.current = Some(batch.doc.clone());
        }
        self.batches.put(batch);
        for (index, p) in plan.sources.iter().enumerate() {
            let Some(b) = self.batches.get(&group) else {
                break;
            };
            if b.completed.contains(&index) {
                continue;
            }
            let draft = b.doc.editions[index].clone();
            if draft.complete() {
                self.primary_done(c, &group, index, draft);
                continue;
            }
            let id = ids.get(index).map_or("", String::as_str);
            // 无效行和只需本地处理的行不占用许可。每份临时许可只交给匹配的一个任务。
            let grant = once.iter().position(|grant| grant.covers(p)).map(|i| once.swap_remove(i));
            self.start_passage(
                c,
                id,
                p,
                draft,
                Destination::Primary { group: group.clone(), index },
                shot || plan.silent,
                grant,
            );
        }
        Ok(())
    }

    pub(super) fn primary_done(&mut self, c: &Context, group: &str, n: usize, mut e: Edition) {
        let Some(mut b) = self.batches.take(group) else {
            return;
        };
        if !b.completed.insert(n) {
            self.batches.put(b);
            return;
        }
        if e.ambiguous {
            e.previous_target = b.prior.clone().unwrap_or_default();
        }
        b.advance(n, &e);
        let finished = b.completed.len() == b.total;
        let active_view = b.epoch == self.epoch;
        let row = b.rows.get(n).cloned();
        let visible = row.as_ref().is_some_and(|id| self.rows.contains_key(id));
        let mut saving = self.settings.clone();
        if finished {
            b.doc.running_sources = 0;
            let preferred = b.prefer_ready();
            if let Ok(latest) = self.catalog.load(c) {
                saving.history_limit = b.limit.min(latest.history_limit);
                saving.remember = b.remember && latest.remember;
            } else {
                saving.history_limit = 0;
                saving.remember = false;
            }
            b.doc.memory_only |= saving.history_limit == 0;
            self.book.finish_reading(&mut b.doc);
            self.book.publish(&b.doc, saving.remember, !visible);
            if let Some(index) = preferred.filter(|&i| i != n) {
                if let Some(id) = b.rows.get(index) {
                    // 成功行可能先于故障返回。仅刷新仍指向这份首译的行，不覆盖进行中的修订。
                    let focus = self.rows.get(id).and_then(|r| r.focus.clone());
                    if let Some(f) = focus.filter(|f| self.focused(f)
                        .is_ok_and(|(_, e)| e.instance == b.doc.current().instance)) {
                        if let Err(reason) = self.repaint(id, &f) {
                            host::notice(c, reason);
                        }
                    }
                }
            }
        } else {
            self.book.update(&b.doc);
        }
        let version = if b.total == 1 { b.doc.active } else { n };
        let focus = Focus::new(&b.doc, version, None).parallel(b.total > 1).compact(b.compact);
        let mut updated = false;
        if let Some(id) = row.as_deref().filter(|_| visible) {
            let result = self.result_row(&b.doc, focus).id(id).score(1000 - n as i64);
            updated = self.replace(result);
            if updated {
                for row in self.ready_sections(&b, true) {
                    self.replace(row);
                }
            }
        }
        if !finished {
            self.batches.put(b);
            return;
        }
        if let Err(reason) = self.book.remember(c, &b.doc, &saving) {
            let hint = tr(saving.zh, "历史未保存，当前译文仍可用。", "Current translation kept. History not saved.");
            host::notice(c, format!("{hint} {reason}"));
        }
        if b.shot {
            WoxApi.log(
                c,
                LogLevel::Debug,
                format!(
                    "LuxTranslate OCR requests={} elapsed_ms={} completed={}",
                    b.requests,
                    now().saturating_sub(b.began),
                    b.doc.editions[0].complete()
                ),
            );
        }
        let first = &b.doc.editions[0];
        if b.copy
            && !b.suppressed
            && (active_view || b.shot)
            && (b.silent || b.shot || (updated && WoxApi.is_visible(c)))
        {
            let zh = saving.zh;
            let mut written = false;
            let mut review_later = false;
            let note = if first.complete() {
                let target = first.target();
                let reading = text::reading_view(&first.units, zh);
                let copy = text::copy_target(&target, reading.as_ref(), first.ambiguous);
                let result = host::guarded_copy(c, b.clipboard.as_deref(), copy);
                written = result == CopyIfUnchangedStatus::Written;
                match result {
                    CopyIfUnchangedStatus::Written if first.units.iter().all(|u| u.fixed) => {
                        tr(zh, "已复制原文 · 本地保留，未发送", "Source copied locally · Not sent").into()
                    }
                    CopyIfUnchangedStatus::Written if first.ambiguous => {
                        tr(zh, "已复制独立句 · 接上句时含义可能不同，请对照两种读法",
                            "Standalone reading copied · Check the alternative in context").into()
                    }
                    CopyIfUnchangedStatus::Written => {
                        let raw = first.source();
                        let copied = if reading.is_some() {
                            tr(zh, "已复制本屏新句", "New text copied")
                        } else {
                            tr(zh, "已复制译文", "Translation copied")
                        };
                        let note = text::edition_notes(first, &raw, &target, zh).into_iter().next()
                            .unwrap_or_else(|| text::identity_notice(&raw, &target, &first.from, &first.to, zh));
                        if note.is_empty() { copied.into() } else { format!("{copied} · {note}") }
                    }
                    CopyIfUnchangedStatus::SkippedChanged => {
                        // /last 只读最近或历史。历史可能未写入或因大小限制被跳过，不能只看设置。
                        let last = self.book.recent.first().filter(|_| saving.remember)
                            .or_else(|| self.book.archive.first());
                        review_later = b.silent && last.is_some_and(|d| d.id == b.doc.id);
                        let msg = tr(zh, "剪贴板有新内容，未覆盖", "Clipboard changed · Not overwritten");
                        if review_later {
                            format!("{msg} · {}{} /last", tr(zh, "查看译文：", "View: "), self.trigger)
                        } else {
                            msg.into()
                        }
                    }
                    _ => {
                        tr(zh, "未自动写入，请手动复制译文。", "Auto-copy unavailable. Copy manually.").into()
                    }
                }
            } else {
                first.error.clone()
            };
            if active_view {
                // 默认复制独立句不等于选定了它。两种读法可能意思相反，不收起正在对照的窗口。
                if written && !b.silent && updated && !first.ambiguous {
                    WoxApi.hide_app(c);
                }
                if !written && b.silent && !review_later {
                    self.book.current = Some(b.doc.clone());
                    WoxApi.show_app(c);
                    self.go(c, &format!("/entry {}", b.doc.id));
                }
                host::notice(c, note);
            }
        }
        if b.shot && visible && !updated && self.query.search.trim() == "/last" {
            self.go(c, "/last");
        }
    }
}
