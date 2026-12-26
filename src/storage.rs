use crate::domain::{now, tr, uid, Edition, Entry, Link, Reading, ReadingLine, Settings, Source, Term};
use crate::revisions::{identify, scope_snapshot};
use crate::settings::{invalid, read_setting, save_setting};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
use wox_plugin::Context;

const ACCESS: &str = "lux3_text_access";
const TERMS: &str = "lux3_terms";
const HISTORY: &str = "lux3_history";

#[derive(Default, Serialize, Deserialize)]
struct Glossary {
    name: String,
    items: Vec<Term>,
}

fn read<T: DeserializeOwned + Default>(ctx: &Context, key: &str) -> Result<T, String> {
    let raw = read_setting(ctx, key)?;
    if raw.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(&raw).map_err(|_| invalid(key))
}

fn save<T: Serialize + ?Sized>(ctx: &Context, key: &str, data: &T) -> Result<(), String> {
    save_setting(ctx, key, serde_json::to_string(data).map_err(|_| invalid(key))?)
}

fn load_glossary(ctx: &Context) -> Result<Glossary, String> {
    let glossary: Glossary = read(ctx, TERMS)?;
    if glossary
        .items
        .iter()
        .any(|t| !t.lane.is_empty() || t.source.is_empty() || t.target.is_empty() || t.book.is_empty())
    {
        return Err(invalid(TERMS));
    }
    Ok(glossary)
}

fn load_archive(ctx: &Context) -> Result<Vec<Entry>, String> {
    let mut archive: Vec<Entry> = read(ctx, HISTORY)?;
    for d in &mut archive {
        if d.id.is_empty()
            || d.active >= d.editions.len()
            || d.prior.iter().any(|&i| i >= d.editions.len())
            || d.editions.iter().any(|e| e.units.is_empty())
        {
            return Err(invalid(HISTORY));
        }
        project(d);
        for e in &mut d.editions {
            identify(e);
        }
    }
    Ok(archive)
}

#[derive(Clone)]
pub struct Attachment {
    pub entry: Entry,
    pub edition: Edition,
    pub section: Option<usize>,
    pub expires: u64,
    pub token: String,
}

pub(crate) fn same_version(a: &Edition, b: &Edition) -> bool {
    a.origin == b.origin
        && a.owner == b.owner
        && a.range == b.range
        && a.applied_section == b.applied_section
        && a.units.len() == b.units.len()
        && a.units.iter().zip(&b.units).all(|(x, y)| {
            x.rev == y.rev
                && x.pending == y.pending
                && x.before == y.before
                && x.source == y.source
                && x.text == y.text
        })
}

impl Attachment {
    fn valid_for(&self, entry: &Entry) -> bool {
        self.entry.id == entry.id
            && entry.editions.iter().any(|e| same_version(e, &self.edition))
            && self.section.map_or(true, |i| self.edition.units.get(i).is_some_and(|u| !u.pending))
    }
}

#[derive(Default)]
pub struct Notebook {
    pub current: Option<Entry>,
    pub recent: Vec<Entry>,
    pub archive: Vec<Entry>,
    pub books: Vec<Term>,
    pub book: String,
    pub reading: Option<Reading>,
    pub attachment: Option<Attachment>,
    allowed: Vec<String>,
    serial: u64,
    cleared_through: Option<u64>,
    removed_lines: HashSet<String>,
    unreadable: HashMap<&'static str, String>,
}

impl Notebook {
    pub fn init(&mut self, ctx: &Context) -> Result<(), String> {
        // 三份设置互不依赖；损坏的键单独锁住，不能因另一份数据可用而写回空默认值。
        self.unreadable.clear();
        match read(ctx, ACCESS) {
            Ok(allowed) => self.allowed = allowed,
            Err(reason) => {
                self.allowed.clear();
                self.unreadable.insert(ACCESS, reason);
            }
        }
        match load_glossary(ctx) {
            Ok(data) => {
                self.book = data.name;
                self.books = data.items;
            }
            Err(reason) => {
                self.book.clear();
                self.books.clear();
                self.unreadable.insert(TERMS, reason);
            }
        }
        match load_archive(ctx) {
            Ok(archive) => {
                self.serial = archive.iter().map(|d| d.order).max().unwrap_or_default();
                self.archive = archive;
            }
            Err(reason) => {
                self.archive.clear();
                self.unreadable.insert(HISTORY, reason);
            }
        }
        if self.unreadable.is_empty() {
            return Ok(());
        }
        Err([ACCESS, TERMS, HISTORY]
            .iter()
            .filter_map(|key| self.unreadable.get(*key))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn writable(&self, key: &str) -> Result<(), String> {
        if let Some(reason) = self.unreadable.get(key) {
            Err(reason.clone())
        } else {
            Ok(())
        }
    }

    pub fn ok(&self, source: &Source) -> bool {
        !source.origin.is_empty() && self.allowed.contains(&source.origin)
    }

    pub fn allow(&mut self, ctx: &Context, sources: &[Source]) -> Result<(), String> {
        self.writable(ACCESS)?;
        let mut allowed = self.allowed.clone();
        for source in sources {
            if !source.origin.is_empty() && !allowed.contains(&source.origin) {
                allowed.push(source.origin.clone());
            }
        }
        save(ctx, ACCESS, &allowed)?;
        self.allowed = allowed;
        Ok(())
    }

    pub fn revoke(&mut self, ctx: &Context) -> Result<(), String> {
        // 即使宿主写入失败，也不能让本实例继续用已撤回的许可发排队任务。
        self.allowed.clear();
        self.cancel_capture();
        self.reading = None;
        self.removed_lines.clear();
        self.writable(ACCESS)?;
        save(ctx, ACCESS, &self.allowed)
    }

    pub fn glossary(&mut self, ctx: &Context, name: &str, items: Vec<Term>) -> Result<(), String> {
        self.writable(TERMS)?;
        let data = Glossary { name: name.into(), items };
        if data
            .items
            .iter()
            .any(|t| !t.lane.is_empty() || t.book.is_empty() || t.source.is_empty() || t.target.is_empty())
        {
            return Err(invalid(TERMS));
        }
        save(ctx, TERMS, &data)?;
        self.book = data.name;
        self.books = data.items;
        Ok(())
    }

    pub fn terms(&self, include_reading: bool) -> Vec<Term> {
        let mut terms = Vec::new();
        if let Some(r) = self.reading.as_ref().filter(|_| include_reading) {
            for t in &r.terms {
                terms.push(Term { lane: r.session.clone(), ..t.clone() });
            }
        }
        if !self.book.is_empty() {
            // 临时词条按原词遮盖作品里的全部义项；同一本内的多义项仍然并存。
            let local: HashSet<_> = terms.iter().map(|t| crate::text::term_key(&t.source)).collect();
            for term in &self.books {
                if term.book == self.book && (local.is_empty() || !local.contains(&crate::text::term_key(&term.source))) {
                    terms.push(term.clone());
                }
            }
        }
        terms
    }

    pub fn open_reading(&mut self, entry: &Entry, e: &Edition) -> String {
        self.removed_lines.clear();
        let session = uid();
        self.reading = Some(Reading {
            session: session.clone(),
            limit: 2,
            owner: e.owner.clone(),
            origin: e.origin.clone(),
            label: e.provider_name.clone(),
            pid: entry.source_pid,
            at: now(),
            last_order: 0,
            from: e.from.clone(),
            to: e.to.clone(),
            lines: vec![],
            terms: vec![],
        });
        session
    }

    pub fn start(&mut self, entry: &Entry, e: &Edition) {
        self.open_reading(entry, e);
        self.append_from(entry, e, entry.source_pid);
    }

    pub fn finish_reading(&mut self, d: &mut Entry) {
        if d.reading_session.is_none() || !d.current().complete() {
            return;
        }
        // 结束、另起一段、或已读过更新的内容后，旧截图和迟到的续译都不能接管前文。
        let session = d.reading_session.take();
        // 纯链接、代码块等只在本地保留的内容不是一屏译文，不挤掉前文。
        if d.current().units.iter().any(|u| !u.fixed)
            && self.reading.as_ref().is_some_and(|r| Some(&r.session) == session.as_ref()
            && r.origin == d.current().origin && d.order > r.last_order)
        {
            self.append_from(d, d.current(), d.source_pid);
        }
    }

    pub fn prior_translation(&self, link: &Link) -> Option<String> {
        let lane = self.reading.as_ref().filter(|r| r.session == link.session)?;
        let line = link.lines.last().filter(|l| !l.removed && !self.line_removed(&l.id))?;
        let e = self.find(&line.id)?.current();
        (e.complete() && e.origin == lane.origin && e.source() == line.text).then(|| e.target())
    }

    pub fn append_from(&mut self, d: &Entry, e: &Edition, pid: i64) {
        let Some(r) = &mut self.reading else { return };
        if self.removed_lines.contains(&d.id) {
            return;
        }
        r.pid = pid;
        r.at = now();
        r.last_order = d.order;
        r.lines.retain(|l| l.id != d.id);
        let source = e.source();
        if r.lines.last().is_some_and(|line| !line.removed && crate::text::repeated_screen(&line.text, &source)) {
            // 仍指向最新一次任务，采用纠错后才能同步新的前文。
            r.lines.pop();
        }
        r.lines.push(ReadingLine::new(&d.id, source));
        let excess = r.lines.len().saturating_sub(r.limit);
        r.lines.drain(..excess);
    }

    pub fn reset_reading(&mut self) {
        if let Some(lane) = &mut self.reading {
            // 换会话使旧引用及在途任务失效，保留原应用绑定，避免临时词跟到别的应用。
            lane.session = uid();
            lane.lines.clear();
            lane.at = now();
            self.removed_lines.clear();
        }
    }

    pub fn remove_line(&mut self, id: &str) {
        let Some(lane) = &mut self.reading else { return };
        lane.lines.retain(|l| l.id != id);
        self.removed_lines.insert(id.to_owned());
        self.refresh_links(id, None);
    }

    pub(crate) fn line_removed(&self, id: &str) -> bool {
        self.removed_lines.contains(id)
    }

    pub fn capture(&mut self, entry: &Entry, edition: &Edition, section: Option<usize>) -> String {
        let token = Uuid::new_v4().simple().to_string();
        self.attachment = Some(Attachment {
            entry: entry.clone(),
            edition: edition.clone(),
            section,
            expires: now() + 90_000,
            token: token.clone(),
        });
        token
    }

    pub fn cancel_capture(&mut self) {
        self.attachment = None;
    }

    pub fn expire(&mut self) {
        if self.attachment.as_ref().is_some_and(|a| a.expires <= now()) {
            self.cancel_capture();
        }
    }

    // /attach 可手工输入；OCR 提交和确认动作都带票据。只看被绑定的入口，
    // 即使最近与历史都关闭也能短暂使用它，绝不把前一次的票据改投当前文档。
    pub fn ticket(&self, token: &str) -> Option<&Attachment> {
        let a = self.attachment.as_ref()?;
        if a.expires <= now() || (!token.is_empty() && token != a.token) {
            return None;
        }
        let latest = self.current.iter().chain(&self.recent).find(|d| d.id == a.entry.id);
        a.valid_for(latest.unwrap_or(&a.entry)).then_some(a)
    }

    pub fn find(&self, id: &str) -> Option<&Entry> {
        self.current.iter().chain(&self.recent).chain(&self.archive).find(|d| d.id == id)
    }

    pub fn draft(&mut self, mut editions: Vec<Edition>, source_pid: i64, memory_only: bool) -> Entry {
        for e in &mut editions {
            identify(e);
        }
        self.serial = self.serial.saturating_add(1);
        Entry {
            id: uid(),
            source_pid,
            memory_only,
            reading_session: None,
            time: now(),
            order: self.serial,
            running_sources: editions.len(),
            editions,
            active: 0,
            prior: vec![],
        }
    }

    pub fn publish(&mut self, d: &Entry, remember: bool, detached: bool) {
        if self.cleared_through.is_some_and(|n| d.order <= n) {
            return;
        }
        // 后台截图可以挤出“最近两次”，不能挤掉用户此刻仍在操作的另一份译本。
        if !detached || self.current.as_ref().is_some_and(|current| current.id == d.id) {
            self.current = Some(d.clone());
        }
        if remember {
            self.recent.retain(|v| v.id != d.id);
            // 截图和后输入的短句可能倒序完成，按用户发起顺序回看。
            let at = self.recent.partition_point(|other| other.order > d.order);
            self.recent.insert(at, d.clone());
            self.recent.truncate(2);
        }
    }

    pub fn update(&mut self, d: &Entry) {
        for old in self.current.iter_mut().chain(&mut self.recent) {
            if old.id == d.id {
                old.clone_from(d);
            }
        }
        if let Some(a) = self.attachment.as_mut().filter(|a| a.entry.id == d.id) {
            if a.valid_for(d) {
                a.entry.clone_from(d);
            } else {
                self.cancel_capture();
            }
        }
    }

    pub fn choose(&mut self, d: &mut Entry, index: usize) {
        if index == d.active || index >= d.editions.len() {
            return;
        }
        d.prior.push(d.active);
        let excess = d.prior.len().saturating_sub(8);
        d.prior.drain(..excess);
        self.activate(d, index);
    }

    pub fn undo(&mut self, d: &mut Entry) {
        if let Some(index) = d.prior.pop() {
            self.activate(d, index);
        }
    }

    fn activate(&mut self, d: &mut Entry, index: usize) {
        let previous = d.current().source();
        d.active = index;
        self.update(d);
        let Some(lane) = &mut self.reading else { return };
        let source = d.current().source();
        if previous == source || self.removed_lines.contains(&d.id) {
            return;
        }
        let replacement = ReadingLine::new(&d.id, source);
        if let Some(line) = lane.lines.iter_mut().find(|v| v.id == d.id && !v.removed) {
            line.clone_from(&replacement);
        }
        self.refresh_links(&d.id, Some(&replacement));
    }

    fn refresh_links(&mut self, id: &str, replacement: Option<&ReadingLine>) {
        let Some(lane) = &self.reading else { return };
        // 随条数滚动离开的原文可保留在旧快照里；主动移除则所有副本同时失效。
        let refresh = |link: &mut Option<Link>| {
            let Some(link) = link.as_mut().filter(|l| l.session == lane.session) else { return };
            for line in link.lines.iter_mut().filter(|v| !v.removed && v.id == id) {
                if let Some(new) = replacement {
                    line.clone_from(new);
                } else {
                    line.removed = true;
                }
            }
        };
        let refresh_edition = |e: &mut Edition| {
            refresh(&mut e.link);
            for u in &mut e.units {
                if let Some(scope) = &mut u.scope {
                    refresh(&mut scope.link);
                }
            }
        };
        for entry in self.current.iter_mut().chain(&mut self.recent) {
            for e in &mut entry.editions {
                refresh_edition(e);
            }
        }
        if let Some(a) = &mut self.attachment {
            refresh_edition(&mut a.edition);
            for e in &mut a.entry.editions {
                refresh_edition(e);
            }
        }
    }

    pub fn remember(&mut self, ctx: &Context, d: &Entry, settings: &Settings) -> Result<(), String> {
        let limit = settings.history_limit.min(500);
        if d.memory_only || limit == 0 || d.editions.is_empty()
            || self.cleared_through.is_some_and(|n| d.order <= n)
        {
            return Ok(());
        }
        self.writable(HISTORY)?;
        let mut updated = d.clone();
        project(&mut updated);
        let mut ordered = vec![&updated];
        ordered.extend(self.archive.iter().filter(|v| v.id != d.id));
        ordered.sort_by_key(|v| std::cmp::Reverse((v.time, v.order)));
        let mut budget = 1_500_000 - 2;
        let mut payload = String::from("[");
        let mut saved = Vec::new();
        for entry in ordered {
            if saved.len() == limit {
                break;
            }
            // 旧条目在入库时已去除参考资料。只编码一次，按含分隔符的实际 UTF-16 长度计费。
            let json = serde_json::to_string(entry).map_err(|_| invalid(HISTORY))?;
            let size = json.encode_utf16().count() + usize::from(!saved.is_empty());
            if size > budget {
                continue;
            }
            budget -= size;
            if !saved.is_empty() {
                payload.push(',');
            }
            payload.push_str(&json);
            saved.push(entry);
        }
        if !saved.iter().any(|entry| entry.id == d.id) {
            // 更新的是旧译本时，写入一个不含它的列表就等于删掉原记录。
            return Err(tr(settings.zh, "超过历史容量或条数上限，原记录未改动。",
                "History size or count limit exceeded. Existing records are unchanged.").into());
        }
        payload.push(']');
        save_setting(ctx, HISTORY, payload)?;
        self.archive = saved.into_iter().cloned().collect();
        Ok(())
    }

    pub fn clear(&mut self, ctx: &Context) -> Result<(), String> {
        self.writable(HISTORY)?;
        save(ctx, HISTORY, &[] as &[Entry])?;
        self.cleared_through = Some(self.serial);
        self.archive.clear();
        self.cancel_capture();
        self.current = None;
        self.recent.clear();
        Ok(())
    }
}

fn strip_basis(e: &mut Edition) {
    e.missing_basis |=
        !e.references.is_empty() || !e.terms.is_empty() || !e.tone.is_empty() || e.link.is_some();
    e.link = None;
    e.references.clear();
    e.terms.clear();
    e.tone.clear();
}

// 历史与当前译本使用独立副本。只保留撤销、补译和对照需要的状态；
// 分段 scope 也要单独投影，不能从这里把临时参考、语气和词表带到磁盘。
fn project(d: &mut Entry) {
    let excess = d.prior.len().saturating_sub(8);
    d.prior.drain(..excess);
    for e in &mut d.editions {
        strip_basis(e);
        e.fragment.clear();
        e.alternative.clear();
        e.previous_target.clear();
        // 联读译文含上屏内容，不能落盘。保留歧义标记，避免回看时将独立读法当作唯一结论。
        for u in &mut e.units {
            if let Some(usage) = &mut u.usage {
                usage.text.clear();
            }
            if let Some(scope) = &mut u.scope {
                strip_basis(scope);
                *scope = scope_snapshot(scope);
            }
        }
    }
}
