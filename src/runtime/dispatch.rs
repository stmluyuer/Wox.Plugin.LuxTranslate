use super::*;
use crate::{
    desk::{Change, Study},
    engine, host,
    images::ImageJob,
    pipeline::{self, Packet},
    text,
    with_app,
};

pub enum Single {
    Image(ImageJob),
    Lookup(u64),
    Study(Study),
}

pub enum Destination {
    Primary { group: String, index: usize },
    Revision(Box<Change>),
}

enum Payload {
    Passage { edition: Box<Edition>, to: Destination, prior: std::ops::Range<usize> },
    One { request: Request, to: Single },
}

pub struct Work {
    pub(super) detached: bool,
    row: String,
    doc: String,
    source: Source,
    payload: Payload,
}

impl Work {
    pub(super) fn belongs_to(&self, id: &str) -> bool {
        matches!(&self.payload, Payload::Passage { to: Destination::Primary { group, .. }, .. } if group == id)
    }
    fn image(&self) -> bool {
        matches!(self.payload, Payload::One { to: Single::Image(_), .. })
    }
    fn lookup(&self) -> bool {
        matches!(self.payload, Payload::One { to: Single::Lookup(_), .. })
    }
}

// Core 在进入终态回调前归还名额，下一批可以直接复用。
const SLOTS: usize = 16;

enum Reply {
    Login(String),
    Translation(engine::Decoder, Option<Packet>),
}

impl Reply {
    fn receive(&mut self, data: &str, complete: bool) -> Result<Option<String>, String> {
        match self {
            Self::Login(body) => {
                body.push_str(data);
                Ok(complete.then(|| std::mem::take(body)))
            }
            Self::Translation(decoder, _) => {
                decoder.push(data)?;
                complete.then(|| decoder.finish()).transpose()
            }
        }
    }
}

struct Part {
    id: String,
    order: usize,
    reply: Reply,
    last_chunk: u64,
}

// 请求 ID 为「任务键-段号」，同一任务的各段共用一份译本。
pub struct Pending {
    pub(super) work: Work,
    // 只保存已启动且还没结算的请求。成功直接回填译本，失败的段留作显式续译。
    parts: Vec<Part>,
    first_failure: Option<usize>,
    next_paint: u64,
    idle: u64,
}

impl Pending {
    pub(super) fn cancel(&self, c: &Context) {
        for part in &self.parts {
            WoxApi.cancel_http_request(c, CancelHttpRequestOption::new(&part.id));
        }
    }
}

impl App {
    pub fn translating_parts(&self, entry: &str, base: &Edition) -> bool {
        let missing: std::collections::HashSet<_> =
            base.units.iter().filter(|u| u.pending).map(|u| u.rev.as_str()).collect();
        self.pending.values().map(|p| &p.work).chain(&self.queue).any(|w| {
            let Payload::Passage { edition, to, .. } = &w.payload else { return false };
            let same = match to {
                Destination::Primary { group, .. } => group == entry,
                Destination::Revision(job) => job.resumes(entry),
            };
            same && edition.units.iter().any(|u| u.pending && missing.contains(u.rev.as_str()))
        })
    }

    pub fn change_running(&self, key: &str) -> bool {
        self.pending.values().map(|p| &p.work).chain(&self.queue).any(|w| {
            matches!(&w.payload, Payload::Passage { to: Destination::Revision(job), .. } if job.key == key)
        })
    }

    pub fn start_passage(
        &mut self,
        c: &Context,
        id: &str,
        p: &Source,
        mut e: Edition,
        to: Destination,
        detached: bool,
    ) {
        e.error.clear();
        e.fragment.clear();
        for unit in e.units.iter_mut().filter(|u| u.pending) {
            unit.failed = false;
        }
        let doc = self.rows.get(id).map(|r| r.doc.clone()).unwrap_or_default();
        self.schedule(
            c,
            Work {
                row: id.into(),
                doc,
                source: p.clone(),
                detached,
                payload: Payload::Passage { edition: Box::new(e), to, prior: 0..0 },
            },
            None,
        );
    }

    pub fn start_single(
        &mut self,
        c: &Context,
        id: &str,
        p: &Source,
        request: Request,
        to: Single,
    ) -> Outcome {
        let Some(doc) = self.rows.get(id).map(|r| r.doc.clone()) else {
            return Ok(());
        };
        if matches!(&to, Single::Lookup(_)) {
            self.discard_work(c, |w| w.row != id || !w.lookup());
        }
        self.schedule(
            c,
            Work {
                row: id.into(),
                doc,
                source: p.clone(),
                detached: false,
                payload: Payload::One { request, to },
            },
            None,
        );
        Ok(())
    }

    fn live(&self, work: &Work) -> bool {
        if work.detached {
            return self.batch.as_ref().is_some_and(|b| work.belongs_to(&b.doc.id));
        }
        self.rows.get(&work.row).is_some_and(|r| r.doc == work.doc)
    }

    fn running(&self) -> usize {
        self.pending.values().map(|p| p.parts.len()).sum()
    }

    fn schedule(&mut self, c: &Context, mut work: Work, fresh_jwt: Option<&str>) {
        if !self.live(&work) {
            return;
        }
        let free = SLOTS.saturating_sub(self.running());
        if free == 0 {
            // 只有当前查询中尚未起步的工作需要排队。后台任务不能借用别的查询续发。
            if !work.detached && self.pending.values().any(|p| !p.work.detached) {
                self.queue.push_back(work);
            } else {
                let busy = tr(self.settings.zh, "请求已满，请稍后重试。", "All requests busy. Try again later.");
                self.deliver(c, work, Err(busy.into()), "");
            }
            return;
        }
        // 多源并列时平分名额，避免先启动的来源占满，后面的来源一段都发不出。
        let share = match (&work.payload, &self.batch) {
            (Payload::Passage { to: Destination::Primary { .. }, .. }, Some(batch)) => SLOTS / batch.total,
            _ => SLOTS,
        };
        let zh = self.settings.zh;
        let checked = (|| -> Result<_, String> {
            let settings = self.catalog.load(c)?;
            let p = settings.source(&work.source.id).filter(|p| p.origin == work.source.origin).ok_or_else(
                || tr(zh, "模型或服务地址已改变，请重新选择。", "Provider changed. Choose again.").to_owned(),
            )?;
            if !work.image() && !self.book.ok(p) {
                return Err(tr(zh, "文字授权已撤销", "Text sharing revoked").into());
            }
            let idle = engine::idle_ms(p, &settings)?;
            let mut requests = Vec::new();
            match &work.payload {
                Payload::Passage { edition, prior, .. } => {
                    // 单源 Index 截图每轮最多两组；等本轮全部校验成功才继续。
                    // 自配付费模型保持串行，避免首组失败后仍发出更多计费请求。
                    let limit = if p.index() && work.detached && edition.from_ocr {
                        2
                    } else if p.model() {
                        1
                    } else {
                        share
                    };
                    let packets = pipeline::next(edition, p, zh, limit.clamp(1, free), prior)?;
                    // 有效期未知的令牌只用在刚登录成功的这一轮，不能反复触发登录。
                    let mut jwt = "";
                    if p.provider == "caiyun" && !packets.is_empty() {
                        let cached = self.caiyun.as_ref().filter(|(_, expires)| *expires > now() + 30_000);
                        let Some(token) = fresh_jwt.or_else(|| cached.map(|(token, _)| token.as_str())) else {
                            requests.push((engine::caiyun_login(idle), Reply::Login(String::new())));
                            return Ok((requests, idle as u64));
                        };
                        jwt = token;
                    }
                    for packet in packets {
                        let (option, decoder) = engine::build(p, &settings, &packet.request, jwt)?;
                        requests.push((option, Reply::Translation(decoder, Some(packet))));
                    }
                }
                Payload::One { request, .. } => {
                    let (option, decoder) = engine::build(p, &settings, request, "")?;
                    requests.push((option, Reply::Translation(decoder, None)));
                }
            }
            Ok((requests, idle as u64))
        })();
        let (requests, idle) = match checked {
            Ok(ready) => ready,
            Err(reason) => {
                self.deliver(c, work, Err(reason), "");
                return;
            }
        };
        if requests.is_empty() {
            self.deliver(c, work, Ok(String::new()), "");
            return;
        }
        if let Payload::One { request, .. } = &mut work.payload {
            // 图片请求已编码；回调只持有收件方及显示状态。
            *request = Request::default();
        }
        let key = uid();
        let mut active = Pending { work, parts: Vec::new(), first_failure: None, next_paint: 0, idle };
        // 闹钟不可用时退回宿主总时限，避免完全无响应时等满五分钟。
        let timed = self.ensure_idle_alarm(now().saturating_add(idle));
        for (n, (mut option, reply)) in requests.into_iter().enumerate() {
            if !timed {
                option.timeout_ms = option.timeout_ms.min(idle as i32);
            }
            let id = format!("{key}-{n}");
            let started = WoxApi.start_http_request(
                c,
                option.id(&id).detached(active.work.detached),
                Some(Box::new(|cx, _, event| with_app(|app| app.receive(cx, event)))),
            );
            if !started.success || started.already_running {
                let message = match started.err_code {
                    HttpFetchErrorCode::PermissionDenied => {
                        tr(zh, "未获联网许可，请从发送范围重新授权。", "Network access denied. Reopen sharing.")
                    }
                    HttpFetchErrorCode::InvalidOption if matches!(reply, Reply::Translation(_, Some(_))) => tr(
                        zh,
                        "宿主未接续下一组，选择继续翻译剩余段落。",
                        "Host could not start the next group. Resume the remainder.",
                    ),
                    _ => tr(
                        zh,
                        "请求未启动，请检查来源及宿主版本。",
                        "Request not started. Check the provider and Wox version.",
                    ),
                };
                if active.parts.is_empty() {
                    self.deliver(c, active.work, Err(message.into()), "");
                    return;
                }
                // 拒绝启动的段和后续段都没发出。已经在途的请求仍须逐个结算。
                active.first_failure = Some(n);
                if let Payload::Passage { edition, .. } = &mut active.work.payload {
                    edition.error = message.into();
                }
                break;
            }
            active.parts.push(Part { id, order: n, reply, last_chunk: now() });
            if let Some(batch) = self.batch.as_mut().filter(|b| active.work.belongs_to(&b.doc.id)) {
                batch.requests += 1;
            }
        }
        self.pending.insert(key, active);
    }

    fn receive(&mut self, c: &Context, event: HttpRequestEvent) -> bool {
        let key = event.id.split('-').next().unwrap_or_default().to_owned();
        let Some(mut active) = self.pending.remove(&key) else {
            return false;
        };
        if !self.live(&active.work) {
            active.cancel(c);
            self.advance_queue(c, false);
            return false;
        }
        let Some(at) = active.parts.iter().position(|p| p.id == event.id) else {
            // 重复终态或已失败请求的迟到取消通知，不能参与第二次结算。
            self.pending.insert(key, active);
            return false;
        };
        let part = &mut active.parts[at];
        let zh = self.settings.zh;
        let now = now();
        let terminal = event.event_type.is_terminal();
        // 定时器与网络回调走同一个 WASM 入口。过期数据先到时也不能让它重置期限。
        let result = if event.event_type == HttpRequestEventType::Canceled {
            Err(tr(zh, "翻译已取消", "Translation cancelled").into())
        } else if event.status_code != 0 && !(200..300).contains(&event.status_code) {
            Err(pipeline::describe_failure(&format!("HTTP {}", event.status_code), zh))
        } else if now.saturating_sub(part.last_chunk) >= active.idle
            || event.err_code == HttpFetchErrorCode::Timeout
        {
            Err(pipeline::describe_failure("timeout", zh))
        } else if event.event_type == HttpRequestEventType::Failed {
            Err(tr(
                zh,
                "服务未完成响应，请检查网络和来源。",
                "Response interrupted. Check the network or provider.",
            )
            .into())
        } else {
            if !event.data.is_empty() || event.event_type == HttpRequestEventType::Headers {
                part.last_chunk = now;
            }
            match part.reply.receive(&event.data, terminal) {
                Err(reason) => Err(reason),
                Ok(Some(text)) => Ok(text),
                Ok(None) => {
                    if at == 0 && !event.data.is_empty() && now >= active.next_paint {
                        self.progress(&mut active, now);
                    }
                    self.pending.insert(key, active);
                    return true;
                }
            }
        };
        if result.is_err() && active.work.source.provider == "caiyun" {
            // 令牌可能已提前失效，下次翻译重新登录。
            self.caiyun = None;
        }
        let part = active.parts.remove(at);
        let query_slot = !active.work.detached && terminal && event.event_type != HttpRequestEventType::Canceled;
        self.settle(c, key, active, part, result);
        self.advance_queue(c, query_slot);
        terminal
    }

    fn settle(
        &mut self,
        c: &Context,
        key: String,
        mut active: Pending,
        part: Part,
        result: Result<String, String>,
    ) {
        let (decoder, packet) = match part.reply {
            Reply::Login(_) => {
                // 登录响应不进入译文、草稿和历史。重新调度时仍要核对来源和文字授权。
                let token = result.and_then(|body| {
                    engine::caiyun_token(&body).ok_or_else(|| {
                        tr(self.settings.zh, "彩云未返回登录令牌。", "Caiyun returned no sign-in token.").into()
                    })
                });
                match token {
                    Ok((jwt, expires)) => {
                        self.caiyun = Some((jwt.clone(), expires));
                        self.schedule(c, active.work, Some(&jwt));
                    }
                    Err(reason) => self.deliver(c, active.work, Err(reason), ""),
                }
                return;
            }
            Reply::Translation(decoder, packet) => (decoder, packet),
        };
        let (Some(packet), Payload::Passage { edition, prior, .. }) = (packet, &mut active.work.payload) else {
            self.deliver(c, active.work, result, &decoder.partial());
            return;
        };
        // 先按原段 rev 校验并立即落位，不等左边的缺段。失败只阻止下一轮，
        // 不取消已发出的同批请求，也不把解码器中的片段当成已译内容。
        let mut fragment = String::new();
        let outcome = match result {
            Ok(text) => packet.apply(edition, &text, self.settings.zh, prior),
            Err(reason) => {
                // 估算的整篇译文仍可能超出模型输出上限。用户续译时按小块发送，不自动重试。
                if decoder.output_limited && packet.grouped() && active.work.source.provider == "index9"
                    && !edition.from_ocr
                {
                    edition.separate = true;
                }
                let draft = decoder.partial();
                if !draft.is_empty() && packet.preview(edition, &draft).is_some() {
                    fragment = draft;
                }
                Err(reason)
            }
        };
        if let Err(reason) = outcome {
            packet.mark_failed(edition);
            // 多个错误按请求的原文顺序取首个，片段始终与同一段错误配对。
            if active.first_failure.is_none_or(|first| part.order < first) {
                active.first_failure = Some(part.order);
                edition.error = reason;
                edition.fragment = fragment;
            }
        }
        if let Some(next) = active.parts.first() {
            // 并发截图按原文顺序预读。后组先结束只存快照；前组结束时立即接上
            // 后组已缓存的正文，不能让较短的已校验前缀覆盖正在阅读的草稿。
            let paint_checked = !edition.from_ocr
                || (next.order > part.order && !self.progress(&mut active, now()));
            self.checked_progress(&active.work, paint_checked);
            self.pending.insert(key, active);
            return;
        }
        if active.first_failure.is_some() {
            let reason = std::mem::take(&mut edition.error);
            let fragment = std::mem::take(&mut edition.fragment);
            self.deliver(c, active.work, Err(reason), &fragment);
        } else if edition.units.iter().any(|u| u.pending) {
            self.checked_progress(&active.work, true);
            // 续发权只在本次 HTTP 回调里有效。直接沿用原任务，不能转交定时器或刷新查询。
            self.schedule(c, active.work, None);
        } else {
            self.deliver(c, active.work, Ok(String::new()), "");
        }
    }

    fn advance_queue(&mut self, c: &Context, query_slot: bool) {
        if self.queue.is_empty() {
            return;
        }
        // unbind 会清空前台队列。只在同一查询归还名额时启动排队的首批请求。
        if query_slot && c.session_id == self.ctx.session_id && c.query_id == self.ctx.query_id {
            while self.running() < SLOTS {
                let Some(work) = self.queue.pop_front() else { break };
                self.schedule(c, work, None);
            }
        } else if !self.pending.values().any(|p| !p.work.detached) {
            // 最后一个可续发的请求被取消或超时，不能让尚未启动的来源一直显示翻译中。
            let reason = tr(self.settings.zh, "请求未启动，请重试。", "Request not started. Retry.");
            for work in std::mem::take(&mut self.queue) {
                self.deliver(c, work, Err(reason.into()), "");
            }
        }
    }

    pub(super) fn next_deadline(&self) -> Option<u64> {
        self.pending
            .values()
            .flat_map(|p| p.parts.iter().map(|part| part.last_chunk.saturating_add(p.idle)))
            .min()
    }

    pub(super) fn expire_idle(&mut self, c: &Context) {
        let at = now();
        // 先摘掉过期段再结算。宿主随后发来的 Canceled 不能覆盖超时原因或误伤同批成功段。
        let expired: Vec<_> = self
            .pending
            .iter()
            .flat_map(|(key, p)| {
                p.parts
                    .iter()
                    .filter(move |part| at.saturating_sub(part.last_chunk) >= p.idle)
                    .map(move |part| (key.clone(), part.id.clone()))
            })
            .collect();
        for (key, id) in expired {
            let Some(mut active) = self.pending.remove(&key) else { continue };
            let Some(index) = active.parts.iter().position(|part| part.id == id) else {
                self.pending.insert(key, active);
                continue;
            };
            let part = active.parts.remove(index);
            WoxApi.cancel_http_request(c, CancelHttpRequestOption::new(id));
            let reason = pipeline::describe_failure("timeout", self.settings.zh);
            self.settle(c, key, active, part, Err(reason));
        }
        self.advance_queue(c, false);
    }

    fn progress(&mut self, p: &mut Pending, now: u64) -> bool {
        let Some(part) = p.parts.first() else {
            return false;
        };
        let Reply::Translation(decoder, packet) = &part.reply else { return false };
        let partial = match &p.work.payload {
            Payload::Passage { edition, .. } => {
                // 只有 Packet 掌握段落和格式的映射。单段也必须先还原再展示，不能直接输出模型片段。
                packet.as_ref().and_then(|packet| packet.preview(edition, decoder.visible()))
            }
            Payload::One { to: Single::Image(_), .. } => Some(decoder.partial()),
            _ => None,
        };
        let Some(draft) = partial.filter(|text| !text.trim().is_empty()) else { return false };
        // 只按实际译文计量，空事件和分隔符不占首字的刷新机会。
        let immediate = matches!(&p.work.payload, Payload::Passage { edition, .. }
            if edition.from_ocr || p.work.source.provider == "index9");
        if !immediate || text::len16(&draft) > text::BLOCK_LIMIT {
            p.next_paint = now.saturating_add(120);
        }
        let current;
        let row = match &p.work.payload {
            Payload::Passage { edition, to: Destination::Primary { group, index }, .. }
                if edition.from_ocr && p.work.detached =>
            {
                // /last 重新绑定的是新行。离开预览后只更新本次截图的内存草稿，
                // 不触碰旧行、正式译本、历史记录或剪贴板。
                let Some(batch) = self.batch.as_mut().filter(|b| b.shot && b.doc.id == *group) else {
                    return false;
                };
                crate::view::excerpt(&draft).clone_into(&mut batch.partial);
                let Some(id) = batch.rows.get(*index) else { return true };
                current = id.clone();
                &current
            }
            _ => &p.work.row,
        };
        self.frame(row, &draft, true);
        true
    }

    fn checked_progress(&mut self, work: &Work, paint: bool) {
        let Payload::Passage { edition, to, .. } = &work.payload else {
            return;
        };
        // 确认完整的一组立即同步到仍存在的内存副本。隐藏限定句是显示约束，
        // 不应使切换查询后丢掉已付费的段落；截图仍等整个任务结束才发布。
        if let Destination::Primary { group, index } = to {
            let Some(b) = self.batch.as_mut().filter(|b| b.doc.id == *group) else {
                return;
            };
            b.advance(*index, edition);
            if !b.shot {
                self.book.update(&b.doc);
            }
        } else if let Destination::Revision(job) = to {
            self.checkpoint_change(job, edition);
        }
        if !paint || pipeline::waiting_on_qualifier(&edition.units) {
            return;
        }
        let mut row = work.row.clone();
        // 截图在任务内只预读连续的正文。后面先成功的段仍已写入上面的完整快照。
        let mut checked = if edition.from_ocr {
            edition
                .units
                .iter()
                .take_while(|u| !u.pending)
                .flat_map(|u| [u.before.as_str(), u.text.as_str()])
                .collect()
        } else {
            pipeline::interrupted_text(edition, self.settings.zh)
        };
        if checked.trim().is_empty() {
            return;
        }
        if let Destination::Primary { group, index } = to {
            if let Some(b) = self.batch.as_mut().filter(|b| b.doc.id == *group) {
                if b.shot {
                    if !b.readable(edition, self.settings.zh, &mut checked) {
                        return;
                    }
                    b.partial.clone_from(&checked);
                }
                let Some(id) = b.rows.get(*index) else {
                    return;
                };
                row.clone_from(id);
            }
        }
        if let Destination::Primary { group, .. } = to {
            if let Some(b) = self.batch.as_ref().filter(|b| b.doc.id == *group) {
                for part in self.ready_sections(b, false) {
                    self.replace(part);
                }
            }
        }
        self.frame(&row, &checked, false);
    }

    fn frame(&mut self, id: &str, text: &str, draft: bool) {
        let Some(row) = self.rows.get_mut(id) else {
            return;
        };
        let Surface::Loading { partial, .. } = &mut row.surface else {
            return;
        };
        let shown = crate::view::excerpt(text);
        // SSE 事件可能跨包，分隔符也可能还没收全，不重复提交相同草稿。
        if draft && partial.as_str() == shown {
            return;
        }
        shown.clone_into(partial);
        let zh = self.settings.zh;
        let status = if draft {
            tr(zh, "翻译中 · 草稿", "Translating · draft")
        } else {
            tr(zh, "已译部分 · 继续中", "Translated so far · working")
        };
        let sub = format!("{} · {}", status, row.sub);
        let preview = row.preview(zh);
        row.title = crate::view::brief(text, 150);
        let patch = UpdatableResult::new(id)
            .with_title(crate::view::literal(&row.title))
            .with_subtitle(sub)
            .with_preview(preview);
        if !WoxApi.update_result(&self.ctx, patch) {
            wox_plugin::callback::release_wox_view_event(&row.doc);
        }
    }

    fn deliver(&mut self, c: &Context, work: Work, result: Result<String, String>, fragment: &str) {
        if !self.live(&work) {
            return;
        }
        let id = &work.row;
        match work.payload {
            Payload::One { to: Single::Image(job), .. } => self.image_done(c, id, job, result, fragment),
            Payload::One { to: Single::Lookup(ticket), .. } => self.lookup_done(id, ticket, result),
            Payload::One { to: Single::Study(study), .. } => self.study_done(id, study, result),
            Payload::Passage { mut edition, to, .. } => {
                if let Err(reason) = result {
                    if pipeline::waiting_on_qualifier(&edition.units) {
                        edition.error = format!(
                            "{} {}",
                            tr(
                                self.settings.zh,
                                "限制条件未译完，先别操作。",
                                "Wait for the remaining conditions."
                            ),
                            reason
                        );
                    } else {
                        edition.error = reason;
                        edition.fragment = fragment.into();
                    }
                }
                match to {
                    Destination::Primary { group, index } => self.primary_done(c, &group, index, *edition),
                    Destination::Revision(change) => {
                        if let Err(err) = self.changed(c, id, *change, *edition) {
                            host::notice(c, err);
                        }
                    }
                }
            }
        }
    }
}
