mod actions;
mod attachment;
mod change;
mod panel;
mod study;

use crate::{domain::*, host, pipeline, revisions, text, ui::*, App};
pub use change::{Candidate, Change, Edit};
use std::borrow::Cow;
use std::rc::Rc;
pub use study::Study;
use wox_plugin::Context;

#[derive(Clone)]
pub struct Focus {
    pub entry: String,
    pub section: Option<usize>,
    version: usize,
    // 候选达到上限会淘汰旧项，不能拿旧数组下标去采用另一版本。
    identity: Rc<str>,
    parallel: bool,
    compact: bool,
    overlay: Option<Rc<Edition>>,
    // 只在从某一份完整译本主动打开逐句对照时建立。旧版本回看绝不按段号猜测替换范围。
    alignment: Option<Rc<[revisions::Anchor]>>,
}

impl Focus {
    pub fn new(d: &Entry, version: usize, section: Option<usize>) -> Self {
        let e = &d.editions[version];
        let section =
            section.or_else(|| (version != d.active).then_some(e.range.or(e.applied_section)).flatten());
        Self {
            entry: d.id.clone(),
            version,
            section,
            identity: Rc::from(e.instance.as_str()),
            parallel: false,
            compact: false,
            overlay: None,
            alignment: None,
        }
    }
    pub fn parallel(mut self, value: bool) -> Self {
        self.parallel = value;
        self
    }
    pub fn compact(mut self, value: bool) -> Self {
        self.compact = value;
        self
    }
    fn index(&self, d: &Entry) -> Option<usize> {
        let same = |e: &Edition| e.instance == self.identity.as_ref();
        if d.editions.get(self.version).is_some_and(same) {
            Some(self.version)
        } else {
            d.editions.iter().position(same)
        }
    }

    // “回到重译前”可以落在旧整篇中的一段。这一段不是整篇候选，也不一定是它曾采用的段。
    fn matches_range(&self, e: &Edition) -> bool {
        self.section == e.range.or(e.applied_section)
            || (e.range.or(e.applied_section).is_none() && self.alignment.is_some())
    }

    fn candidate_unit<'a>(&self, e: &'a Edition) -> Option<Cow<'a, Unit>> {
        let i = self.section?;
        let unit = e.units.get(i)?;
        if e.range.or(e.applied_section) == Some(i) {
            return Some(Cow::Borrowed(unit));
        }
        let anchor = self.alignment.as_ref()?.get(i)?;
        let mut projected = unit.clone();
        projected.slots.clone_from(&anchor.slots);
        projected.parents = vec![anchor.parent.clone()];
        Some(Cow::Owned(projected))
    }

    fn placement(&self, d: &Entry, e: &Edition) -> Option<revisions::Placement> {
        if self.section.is_none() || !self.matches_range(e) || self.index(d) == Some(d.active) {
            return None;
        }
        revisions::placement(d.current(), self.candidate_unit(e)?.as_ref())
    }

    fn entry_route(&self, d: &Entry) -> String {
        if self.index(d) == Some(d.active) {
            format!("/entry {}", d.id)
        } else {
            format!("/entry {} {}", d.id, self.identity)
        }
    }
}

pub fn info(e: &Edition) -> String {
    format!("{} · {}{} → {}", e.provider_name, if e.from_ocr { "OCR · " } else { "" }, e.from, e.to)
}

pub fn needs_navigation(e: &Edition) -> bool {
    let mut chars = 0;
    let mut lines = 0;
    for u in &e.units {
        if u.fixed || u.source.trim().is_empty() {
            continue;
        }
        let value = if u.text.is_empty() { &u.source } else { &u.text };
        for line in value.lines().map(str::trim) {
            if line
                .split_once([':', '：'])
                .is_some_and(|(k, v)| (1..=24).contains(&text::len16(k)) && text::len16(v) <= 60)
            {
                continue;
            }
            let size = text::len16(line);
            chars += size;
            if size >= 16 {
                lines += 1;
            }
        }
    }
    chars >= 480 || (chars >= 240 && lines >= 7)
}

fn pair(e: &Edition, r: Option<usize>) -> (String, String) {
    if let Some(u) = r.and_then(|i| e.units.get(i)) {
        (u.source.clone(), u.text.clone())
    } else {
        (e.source(), e.target())
    }
}

impl App {
    fn expired(&self) -> String {
        tr(
            self.settings.zh,
            "当前选段或版本已改变，请重新打开。",
            "Selection or version changed. Reopen the result.",
        )
        .into()
    }

    pub fn focused<'a>(&'a self, f: &'a Focus) -> Result<(&'a Entry, &'a Edition), String> {
        let d = self.book.find(&f.entry).ok_or_else(|| self.expired())?;
        let i = f.index(d).ok_or_else(|| self.expired())?;
        let e = f.overlay.as_deref().unwrap_or(&d.editions[i]);
        if f.section.is_some_and(|at| at >= e.units.len()) {
            return Err(self.expired());
        }
        Ok((d, e))
    }

    fn save_doc(&mut self, c: &Context, d: &mut Entry) {
        let settings = self.catalog.load(c);
        d.memory_only |= settings.as_ref().map_or(true, |s| s.history_limit == 0);
        self.book.update(d);
        if let Some(batch) = self.batches.get_mut(&d.id) {
            batch.doc.clone_from(d);
            // 慢源尚未完成，待全组结算再写一次，不能让慢源覆盖已采用的改动。
            return;
        }
        let saved = settings.and_then(|s| self.book.remember(c, d, &s));
        if let Err(reason) = saved {
            let hint = tr(self.settings.zh, "历史未保存，当前结果仍可用。", "Current result kept. History not saved.");
            host::notice(c, format!("{hint} {reason}"));
        }
    }

    pub fn document_rows(&mut self, input: &Input) -> Vec<Row> {
        let mut fields = input.text.split_whitespace();
        let d = if input.page == "last" {
            self.book.recent.first().or_else(|| self.book.archive.first())
        } else {
            self.book.find(fields.next().unwrap_or(""))
        };
        let Some(d) = d.cloned().filter(|d| d.active < d.editions.len()) else {
            return Vec::new();
        };
        self.book.current = Some(d.clone());
        let zh = self.settings.zh;
        let start = if input.page == "sections" {
            fields.next().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0)
        } else {
            0
        };
        let preferred = matches!(input.page.as_str(), "entry" | "sections").then(|| fields.next()).flatten();
        let version = if let Some(wanted) = preferred {
            let Some(index) = d.editions.iter().position(|e| e.instance == wanted) else {
                let label = tr(zh, "打开当前采用的版本", "Open current version");
                return vec![Row::new(self.expired(), label)
                    .actions(vec![Action::go(label, format!("/entry {}", d.id))])];
            };
            index
        } else {
            d.active
        };
        let e = &d.editions[version];
        if input.page == "sections" && !pipeline::waiting_on_qualifier(&e.units) {
            let alignment = (version != d.active).then(|| revisions::align(d.current(), e)).flatten();
            let suffix = if version == d.active { String::new() } else { format!(" {}", e.instance) };
            let parts: Vec<_> =
                e.units.iter().enumerate().filter(|(_, u)| !u.source.trim().is_empty()).collect();
            const SIZE: usize = 20;
            let start = start.min(parts.len().saturating_sub(1) / SIZE * SIZE);
            let mut rows = Vec::new();
            for (pos, (i, u)) in parts.iter().skip(start).take(SIZE).enumerate() {
                let row = if u.fixed {
                    Row::new(&u.source, tr(zh, "原样保留", "Kept as written"))
                        .body(&u.source)
                        .actions(vec![Action::copy(tr(zh, "复制", "Copy"), &u.source)])
                } else {
                    let mut focus = Focus::new(&d, version, Some(*i));
                    focus.alignment.clone_from(&alignment);
                    self.result_row(&d, focus)
                };
                rows.push(row.score(10000 - pos as i64));
            }
            let jump = |label: &str, at: usize| {
                Row::new(label, format!("{}–{} / {}", at + 1, (at + SIZE).min(parts.len()), parts.len()))
                    .actions(vec![Action::go(label, format!("/sections {} {at}{suffix}", d.id))])
            };
            if start + SIZE < parts.len() {
                rows.push(jump(tr(zh, "下一页", "Next page"), start + SIZE));
            }
            if start > 0 {
                rows.push(jump(tr(zh, "上一页", "Previous page"), start.saturating_sub(SIZE)));
            }
            let label = tr(zh, "返回全文", "Full text");
            rows.push(
                Row::new(label, "").actions(vec![Action::go(label, format!("/entry {}{suffix}", d.id))]).score(1),
            );
            return rows;
        }
        // 从历史搜索打开旧版时只把命中行排在前面，不替用户更改当前采用的译本。
        let e = d.current();
        let mut rows = vec![self.result_row(&d, Focus::new(&d, d.active, None)).score(1000)];
        for pending in self.candidates.iter().rev().filter(|v| v.belongs_to(&d)) {
            rows.push(self.candidate_row(pending.clone()).score(990));
        }
        for i in (0..d.editions.len()).rev().filter(|i| *i != d.active) {
            let row = self.result_row(&d, Focus::new(&d, i, None));
            if preferred == Some(d.editions[i].instance.as_str()) {
                rows.insert(0, row.score(1010));
            } else {
                rows.push(row.score(980 - rows.len() as i64));
            }
        }
        if rows.len() == 1
            && !e.ambiguous
            && !e.units.iter().any(|u| u.continues)
            && !pipeline::waiting_on_qualifier(&e.units)
            && needs_navigation(e)
        {
            rows.extend(self.section_rows(&d, d.active, 12));
        }
        rows
    }

    pub fn section_rows(&self, d: &Entry, version: usize, limit: usize) -> Vec<Row> {
        d.editions[version]
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| !u.fixed && !u.source.trim().is_empty())
            .take(limit)
            .enumerate()
            .map(|(n, (i, _))| self.result_row(d, Focus::new(d, version, Some(i))).score(990 - n as i64))
            .collect()
    }

    pub fn repaint(&mut self, id: &str, f: &Focus) -> Outcome {
        let (d, _) = self.focused(f)?;
        let mut row = self.result_row(d, f.clone().compact(false)).id(id);
        if let (Some(Row { doc, focus: Some(before), surface: Surface::Panel(p, old), .. }),
            Surface::Panel(q, next)) = (self.rows.get_mut(id), &mut row.surface)
        {
            // 只刷新采用状态时沿用原文档，保住编辑草稿、划词请求和滚动位置。
            if before.identity == f.identity && before.section == f.section && p.candidates == q.candidates
                && p.raw == q.raw && p.text == q.text && p.retry == q.retry
            {
                row.doc.clone_from(doc);
                q.id.clone_from(&p.id);
                std::mem::swap(next, old);
            } else if before.identity == f.identity && before.section != f.section {
                // 只在同一译本的全文和分段之间共享阅读位置，不传给另一份译文。
                std::mem::swap(next, old);
            }
        }
        self.replace(row);
        Ok(())
    }

    fn show_active(&mut self, id: &str, entry: &str, section: Option<usize>) -> Outcome {
        let d = self.book.find(entry).ok_or_else(|| self.expired())?;
        let f = Focus::new(d, d.active, section.filter(|i| *i < d.current().units.len()));
        self.repaint(id, &f)
    }

    fn sync_after_edit(
        &mut self,
        _c: &Context,
        id: &str,
        d: &Entry,
        old: &Edition,
        section: Option<usize>,
    ) -> Outcome {
        let reflow = old.units.len() != d.current().units.len();
        let old_index = d.editions.iter().position(|v| v.instance == old.instance);
        let mut updates = Vec::new();
        for (rid, row) in &self.rows {
            let Some(f) = &row.focus else { continue };
            if rid == id || f.entry != d.id {
                continue;
            }
            // 整篇切换要保留列表里其余版本，且更新它们的采用按钮与对照。
            // 撤回时目标版本可能已在另一行，把刚撤下的版本换到那一行，避免两行都变成同一译文。
            if let Some(i) = f.index(d) {
                if f.identity.as_ref() != old.instance || (f.section.is_none() && section.is_none()) {
                    let next = if i == d.active && section.is_none() && f.section.is_none() {
                        Focus::new(d, old_index.unwrap_or(i), None)
                    } else {
                        f.clone().parallel(false)
                    };
                    updates.push((rid.clone(), next));
                    continue;
                }
            } else {
                continue;
            }
            // 续译可能把一个待译块重新切成多句。保留能定位的原段，失去锚点时转到
            // 全文；不要切换整个查询，打断其他正在进行的修订。
            let section = if reflow {
                f.section
                    .and_then(|i| old.units.get(i))
                    .and_then(|u| d.current().units.iter().position(|v| v.rev == u.rev))
            } else {
                f.section
            };
            updates.push((rid.clone(), Focus::new(d, d.active, section)));
        }
        for (rid, focus) in updates {
            self.repaint(&rid, &focus)?;
        }
        self.show_active(id, &d.id, section)
    }

    fn undo(&mut self, c: &Context, id: &str, f: &Focus) -> Outcome {
        let (doc, original) = self.focused(f)?;
        if f.index(doc) != Some(doc.active) {
            return self.show_active(id, &f.entry, f.section);
        }
        let mut d = doc.clone();
        let before = original.clone();
        if let Some(at) = f.section {
            let Some(recovered) =
                revisions::prior_section(&d, at, tr(self.settings.zh, "撤回本段", "Section restored"))
            else {
                return self.show_active(id, &f.entry, f.section);
            };
            let next = revisions::save_splice(&mut d, recovered, None);
            if d.prior.last() == Some(&next) {
                self.book.undo(&mut d);
            } else {
                self.book.choose(&mut d, next);
            }
        } else {
            self.book.undo(&mut d);
        }
        self.save_doc(c, &mut d);
        self.sync_after_edit(c, id, &d, &before, f.section)
    }

    fn adopt(
        &mut self,
        c: &Context,
        id: &str,
        f: &Focus,
        confirm: Option<&[String]>,
        whole: bool,
    ) -> Outcome {
        let (doc, e) = self.focused(f)?;
        let mut index = f.index(doc).ok_or_else(|| self.expired())?;
        if index == doc.active {
            return self.show_active(id, &f.entry, f.section);
        }
        if !f.matches_range(e)
            || (whole && e.applied_section.is_none())
            || ((whole || f.section.is_none()) && !e.complete())
        {
            return Err(self.expired());
        }
        let zh = self.settings.zh;
        let mut d = doc.clone();
        let current = doc.current().clone();
        let mut section = None;
        if let Some(range) = f.section.filter(|_| !whole) {
            let mut unit = f.candidate_unit(e).filter(|u| !u.pending).ok_or_else(|| self.expired())?;
            if f.alignment.is_some() && unit.scope.is_none() {
                unit.to_mut().scope = Some(Box::new(revisions::scope_of(e, Some(range))));
            }
            let entry = d.id.clone();
            let back = Action::new(tr(zh, "保留当前版本", "Keep current"), move |app, _, id| {
                app.show_active(id, &entry, None)
            });
            let copy = Action::copy(tr(zh, "复制候选", "Copy candidate"), &unit.text);
            let Some(at) = revisions::placement(&current, &unit) else {
                self.replace(
                    Row::new(
                        tr(
                            zh,
                            "分段已改变，无法只替换原范围",
                            "Sections changed · Cannot replace this range",
                        ),
                        tr(zh, "未改动当前译文", "Current translation unchanged"),
                    )
                    .body(&unit.text)
                    .id(id)
                    .actions(vec![back, copy]),
                );
                return Ok(());
            };
            if at.applied {
                return self.show_active(id, &f.entry, Some(at.start));
            }
            if at.conflict && confirm != Some(at.ids.as_slice()) {
                let span = &current.units[at.start..at.start + at.ids.len()];
                let original: String =
                    span.iter().flat_map(|u| [u.before.as_str(), u.source.as_str()]).collect();
                let text: String = span.iter().flat_map(|u| [u.before.as_str(), u.text.as_str()]).collect();
                let body = format!(
                    "{}\n{}\n{}\n\n{}\n{}\n{}",
                    tr(zh, "当前", "Current"),
                    original,
                    text,
                    tr(zh, "候选", "Candidate"),
                    unit.source,
                    unit.text
                );
                let f = f.clone();
                let change =
                    Action::new(tr(zh, "仍采用此处", "Replace this section"), move |app, c, id| {
                        app.adopt(c, id, &f, Some(&at.ids), false)
                    })
                    .key("ctrl+enter");
                self.replace(
                    Row::new(
                        tr(zh, "这部分已经改过，是否替换？", "This part changed. Replace it?"),
                        tr(
                            zh,
                            "回车保留当前 · Ctrl+Enter 只替换这里",
                            "Enter keeps current · Ctrl+Enter replaces just this range",
                        ),
                    )
                    .id(id)
                    .body(body)
                    .actions(vec![back, change, copy]),
                );
                return Ok(());
            }
            let mut merged = if let Some(ids) = confirm.filter(|_| at.conflict) {
                at.apply_confirmed(&current, &unit, &e.title, ids)
            } else {
                at.apply(&current, &unit, &e.title)
            }
            .ok_or_else(|| self.expired())?;
            section = Some(at.start);
            if e.applied_section.is_some() || f.alignment.is_some() {
                index = revisions::save_splice(&mut d, merged, Some(index));
            } else {
                merged.instance.clone_from(&d.editions[index].instance);
                d.editions[index] = merged;
            }
        }
        self.book.choose(&mut d, index);
        self.save_doc(c, &mut d);
        self.sync_after_edit(c, id, &d, &current, section)
    }
}
