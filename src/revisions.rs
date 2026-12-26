use crate::domain::{uid, Edition, Entry, Link, Term, Unit};
use crate::storage::Notebook;
use crate::text::{context_window, match_terms};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub fn revision(unit: &mut Unit) -> String {
    if unit.rev.is_empty() {
        unit.rev = uid();
    }
    unit.rev.clone()
}

pub fn anchors(unit: &mut Unit) -> Vec<String> {
    if unit.slots.is_empty() {
        vec![revision(unit)]
    } else {
        unit.slots.clone()
    }
}

// Rust 的克隆没有 JS 对象身份。必须在分出多个编辑快照前建立亲缘，
// 尤其是尚未翻译的段；两个外观相同的独立译本永远不能互相补段。
pub fn identify(edition: &mut Edition) {
    if edition.instance.is_empty() {
        edition.instance = uid();
    }
    for u in &mut edition.units {
        if u.rev.is_empty() {
            u.rev = uid();
        }
    }
}

fn slots(unit: &Unit) -> &[String] {
    if unit.slots.is_empty() {
        std::slice::from_ref(&unit.rev)
    } else {
        &unit.slots
    }
}

// 合译后的段可以覆盖多个槽位。不接受落在合译段中间的区间或多个可能的起点。
pub fn locate(units: &[Unit], keys: &[String]) -> Option<Range<usize>> {
    let first = keys.first()?;
    if keys.iter().any(String::is_empty) {
        return None;
    }
    let mut starts = units.iter().position(|u| slots(u).first() == Some(first))?;
    let start = starts;
    if units[start + 1..].iter().any(|u| slots(u).first() == Some(first)) {
        return None;
    }
    let mut remaining = keys;
    while !remaining.is_empty() {
        remaining = remaining.strip_prefix(slots(units.get(starts)?))?;
        starts += 1;
    }
    Some(start..starts)
}

pub fn scope_snapshot(e: &Edition) -> Box<Edition> {
    Box::new(Edition {
        owner: e.owner.clone(),
        provider_name: e.provider_name.clone(),
        origin: e.origin.clone(),
        from: e.from.clone(),
        to: e.to.clone(),
        task: e.task.clone(),
        tone: e.tone.clone(),
        references: e.references.clone(),
        terms: e.terms.clone(),
        link: e.link.clone(),
        missing_basis: e.missing_basis,
        context_kind: e.context_kind.clone(),
        ..Edition::default()
    })
}

pub fn scope_of(e: &Edition, index: Option<usize>) -> Edition {
    let mut result = e.clone();
    if let Some(unit) = index.and_then(|i| e.units.get(i)) {
        if let Some(scope) = unit.scope.as_deref() {
            result.owner.clone_from(&scope.owner);
            result.provider_name.clone_from(&scope.provider_name);
            result.origin.clone_from(&scope.origin);
            result.from.clone_from(&scope.from);
            result.to.clone_from(&scope.to);
            result.task.clone_from(&scope.task);
            result.tone.clone_from(&scope.tone);
            result.references.clone_from(&scope.references);
            result.terms.clone_from(&scope.terms);
            result.link.clone_from(&scope.link);
            result.missing_basis = scope.missing_basis;
            result.context_kind.clone_from(&scope.context_kind);
        } else if unit.no_context {
            result.references.clear();
            result.link = None;
            result.context_kind.clear();
        }
    }
    result
}

// 全文 owner 属于首译，不一定是中断时的来源。B 补过 A 的缺段后再选 A，
// 也不能跳过 B 的快照去找首译时的参考。
pub fn pending_scope(e: &Edition) -> Edition {
    let Some(cut) = e.units.iter().position(|u| u.pending) else { return e.clone() };
    let mut result = scope_of(e, Some(cut));
    if result.link.is_some() && (e.units[cut].no_context || e.units[..cut].iter().any(|u| !u.fixed)) {
        result.references.clear();
        result.link = None;
        result.context_kind.clear();
    }
    // 并发时未译段不一定连续。只收集这些段在同一来源下命中的旧义项，
    // 不能把两处缺口之间已成功的译文和它用过的词条当成补译依据。
    result.terms.clear();
    for u in e.units[cut..].iter().filter(|u| u.pending) {
        let local = u.scope.as_deref().unwrap_or(e);
        if local.owner != result.owner || local.origin != result.origin {
            continue;
        }
        for term in match_terms(&u.source, &local.terms) {
            if !result.terms.iter().any(|t| {
                t.source == term.source
                    && t.target == term.target
                    && t.note == term.note
                    && t.book == term.book
                    && t.lane == term.lane
            }) {
                result.terms.push(term);
            }
        }
    }
    result
}

fn splice(active: &Edition, range: Range<usize>, replacements: &[Unit], title: &str) -> Edition {
    let mut result = active.clone();
    result.units.splice(range, replacements.iter().cloned());
    result.title = title.to_owned();
    result.range = None;
    result.applied_section = None;
    result.code = None;
    result.code_enabled = false;
    result.alternative.clear();
    result.previous_target.clear();
    result.ambiguous = false;
    result.unchanged = false;
    result.revised_from.clear();
    result
}

#[derive(Clone)]
pub struct Placement {
    pub start: usize,
    pub ids: Vec<String>,
    pub applied: bool,
    pub conflict: bool,
    candidate_rev: String,
}

pub fn placement(active: &Edition, candidate: &Edition) -> Option<Placement> {
    let unit = candidate.units.get(candidate.range.or(candidate.applied_section)?)?;
    if unit.parents.is_empty() || unit.rev.is_empty() {
        return None;
    }
    let at = locate(&active.units, &unit.slots)?;
    let ids: Vec<_> = active.units[at.clone()].iter().map(|u| u.rev.clone()).collect();
    if ids.iter().any(String::is_empty) {
        return None;
    }
    let applied = ids.len() == 1 && ids[0] == unit.rev;
    let conflict = !applied && ids != unit.parents;
    Some(Placement { start: at.start, ids, applied, conflict, candidate_rev: unit.rev.clone() })
}

impl Placement {
    pub fn apply(&self, active: &Edition, candidate: &Edition) -> Option<Edition> {
        if self.conflict {
            return None;
        }
        self.apply_confirmed(active, candidate, &self.ids)
    }

    // 覆盖冲突必须传入用户上次看见的全部修订 ID；确认期间又被改过就重新对照。
    pub fn apply_confirmed(
        &self,
        active: &Edition,
        candidate: &Edition,
        confirmed_ids: &[String],
    ) -> Option<Edition> {
        let at = placement(active, candidate)?;
        if at.applied
            || at.ids != confirmed_ids
            || at.ids != self.ids
            || at.candidate_rev != self.candidate_rev
            || at.conflict != self.conflict
        {
            return None;
        }
        let mut unit = candidate.units.get(candidate.range.or(candidate.applied_section)?)?.clone();
        let end = at.start + at.ids.len();
        if at.conflict {
            unit.parents = at.ids;
            unit.rev = uid();
        }
        let mut result = splice(active, at.start..end, &[unit], &candidate.title);
        result.applied_section = Some(at.start);
        Some(result)
    }
}

pub fn prior_section(d: &Entry, index: usize, title: &str) -> Option<Edition> {
    let active = d.editions.get(d.active)?;
    let unit = active.units.get(index)?;
    if unit.parents.is_empty() {
        return None;
    }
    for &previous in d.prior.iter().rev() {
        let Some(old) = d.editions.get(previous) else { continue };
        let Some(range) = locate(&old.units, &unit.slots) else { continue };
        let span = &old.units[range];
        if span.iter().map(|u| &u.rev).eq(unit.parents.iter()) {
            return Some(splice(active, index..index + 1, span, title));
        }
    }
    None
}

pub fn add_version(d: &mut Entry, mut edition: Edition, base: Option<usize>) -> usize {
    // 只淘汰不在撤销链上、也不是本次基线的候选。首译永远保留。
    if d.editions.len() >= 24 {
        if let Some(drop) = (d.running_sources.max(1)..d.editions.len())
            .find(|i| *i != d.active && Some(*i) != base && !d.prior.contains(i))
        {
            d.editions.remove(drop);
            if d.active > drop {
                d.active -= 1;
            }
            for i in &mut d.prior {
                if *i > drop {
                    *i -= 1;
                }
            }
        }
    }
    // 新版本可能来自基线克隆，但跳转目标必须独立。原地续译则保持版本身份。
    edition.instance = uid();
    identify(&mut edition);
    d.editions.push(edition);
    d.editions.len() - 1
}

enum BlockUpdate {
    Pending { scope: Box<Edition>, no_context: bool, failed: bool },
    Completed(Vec<Unit>),
}

fn block_scope(next: &Edition, u: &Unit, no_context: bool) -> Box<Edition> {
    let mut scope = scope_snapshot(next);
    if no_context {
        scope.references.clear();
        scope.link = None;
        scope.context_kind.clear();
    }
    scope.terms = match_terms(&u.source, &scope.terms);
    scope
}

// 首句沿用原块 rev，其余新句用 split_from 指回同一块。绝不能把下一个
// 已经成功的独立段，或另一个并发请求的占位，推断成这一块的后半句。
fn block_updates<'a>(base: &Edition, next: &'a Edition) -> HashMap<&'a str, BlockUpdate> {
    let wanted: HashSet<_> = base.units.iter()
        .filter(|u| u.pending && !u.rev.is_empty())
        .map(|u| u.rev.as_str())
        .collect();
    let mut updates = HashMap::new();
    let first = next.units.iter().position(|u| !u.fixed);
    for (i, head) in next.units.iter().enumerate() {
        if head.fixed || !head.split_from.is_empty() || !wanted.contains(head.rev.as_str()) {
            continue;
        }
        let update = if head.pending {
            // 占位来自旧版本的克隆。即使本次尚无回包，已确认的换源也必须生效。
            let no_context = next.link.is_some() && first != Some(i);
            BlockUpdate::Pending { scope: block_scope(next, head, no_context), no_context, failed: head.failed }
        } else {
            let extra = next.units[i + 1..].iter()
                .take_while(|u| !u.pending && u.split_from == head.rev);
            let mut completed = Vec::new();
            for u in std::iter::once(head).chain(extra) {
                let mut part = u.clone();
                if part.rev.is_empty() {
                    part.rev = uid();
                }
                part.scope = Some(block_scope(next, u, u.no_context));
                completed.push(part);
            }
            BlockUpdate::Completed(completed)
        };
        updates.insert(head.rev.as_str(), update);
    }
    updates
}

// 每版按自身仍未译的 rev 回填。当前版、候选和撤回快照可能各自合并过
// 不同的段，既不能沿用 next 下标，也不能拿早期快照覆盖后来采用的修订。
pub fn resume(d: &mut Entry, base: &Edition, next: &Edition) -> bool {
    let updates = block_updates(base, next);
    let mut matched = false;
    for version in &mut d.editions {
        if !version.units.iter().any(|u| u.pending && updates.contains_key(u.rev.as_str())) {
            continue;
        }
        matched = true;
        // 释义只适用于单一正文块。换源补译若走普通翻译，不能沿用原来源的材料及标签。
        if version.code_enabled {
            version.code.clone_from(&next.code);
            version.code_enabled = next.code_enabled;
        }
        let (range, applied) = (version.range, version.applied_section);
        let mut units = Vec::with_capacity(version.units.len());
        let mut waiting_here = false;
        for (i, mut u) in std::mem::take(&mut version.units).into_iter().enumerate() {
            // 只移动位置，不重建版本或改动 instance；用原索引比较，避免重复位移。
            if range == Some(i) {
                version.range = Some(units.len());
            }
            if applied == Some(i) {
                version.applied_section = Some(units.len());
            }
            if u.pending {
                match updates.get(u.rev.as_str()) {
                    Some(BlockUpdate::Completed(parts)) => {
                        units.extend_from_slice(parts);
                        continue;
                    }
                    Some(BlockUpdate::Pending { scope, no_context, failed }) => {
                        u.scope = Some(scope.clone());
                        u.no_context = *no_context;
                        u.failed = *failed;
                        waiting_here = true;
                    }
                    None => {}
                }
            }
            units.push(u);
        }
        version.units = units;
        // 最后一条通知可能只带失败状态；不让其他版本独有的缺段继承本次错误。
        if waiting_here {
            version.error.clone_from(&next.error);
            version.fragment.clone_from(&next.fragment);
            version.separate = next.separate;
        } else if !version.units.iter().any(|u| u.pending) {
            version.error.clear();
            version.fragment.clear();
            version.separate = next.separate;
        }
    }
    // 最后一块成功时可能已存过快照。终态通知仍应允许同一版本保存和重绘，
    // 但不能再写一次已成功的块或把同样文本的其他译本认成它。
    matched || (!base.instance.is_empty() && next.complete()
        && d.editions.iter().any(|e| e.instance == base.instance && e.complete()))
}

#[derive(Clone, Default)]
pub struct Basis {
    pub references: Vec<String>,
    pub link: Option<Link>,
    pub terms: Vec<Term>,
    pub detail: String,
    pub unavailable: bool,
    pub changed: bool,
}

pub fn basis(book: &Notebook, doc: &Entry, edition: &Edition, index: Option<usize>) -> Basis {
    let part = index.and_then(|i| edition.units.get(i));
    if index.is_some() && part.is_none() {
        return Basis { unavailable: true, ..Basis::default() };
    }
    let previous = part.and_then(|u| u.scope.as_deref()).unwrap_or(edition);
    let omit = part.is_some_and(|u| u.no_context && u.scope.is_none());
    let original_refs = if omit { &[][..] } else { previous.references.as_slice() };
    let source = edition.source();
    let mut references = original_refs.to_vec();
    let mut link = None;
    if let Some(saved) = previous.link.as_ref().filter(|_| !omit) {
        references.clear();
        if let Some(lane) = book.reading.as_ref().filter(|r| r.session == saved.session) {
            let mut lines = saved.lines.clone();
            for line in &mut lines {
                if let Some(latest) = lane.lines.iter().find(|l| l.id == line.id) {
                    line.removed |= latest.removed;
                    line.text.clone_from(&latest.text);
                }
                if book.line_removed(&line.id) {
                    line.removed = true;
                }
            }
            let window = context_window(&lines, &source);
            references = window.references;
            if !window.used.is_empty() {
                link = Some(Link { session: saved.session.clone(), lines: window.used });
            }
        }
    }
    // 只重用生成时实际命中的词义；现在启用的新作品、临时词条都不能倒灌。
    let mut terms = match_terms(part.map_or(source.as_str(), |u| u.source.as_str()), &previous.terms);
    let original_count = terms.len();
    terms.retain(|term| {
        let matches = |v: &Term| v.source == term.source && v.target == term.target && v.note == term.note;
        if !term.lane.is_empty() {
            return book
                .reading
                .as_ref()
                .is_some_and(|r| r.session == term.lane && r.terms.iter().any(matches));
        }
        term.book.is_empty()
            || (term.book == book.book && book.books.iter().any(|v| v.book == term.book && matches(v)))
    });
    // 用途必须是首译记录的确切范围。合并越界、被移除或换站后都不取邻段替代。
    let usage = part.and_then(|u| u.usage.as_ref());
    let mut detail = String::new();
    if let (Some(usage), Some(active)) = (usage.filter(|_| !edition.isolated), doc.editions.get(doc.active)) {
        if let Some(at) = locate(&active.units, &usage.keys) {
            let span = &active.units[at];
            if span.iter().all(|u| u.scope.as_deref().unwrap_or(active).origin == previous.origin) {
                let raw: String = span.iter().flat_map(|u| [u.before.as_str(), u.source.as_str()]).collect();
                detail = raw.trim().to_owned();
            }
        }
    }
    let unavailable = previous.missing_basis
        || terms.len() < original_count
        || references.len() < original_refs.len()
        || (usage.is_some() && detail.is_empty());
    let changed = !unavailable
        && (references != original_refs || usage.is_some_and(|v| !v.text.is_empty() && v.text != detail));
    Basis { references, link, terms, detail, unavailable, changed }
}
