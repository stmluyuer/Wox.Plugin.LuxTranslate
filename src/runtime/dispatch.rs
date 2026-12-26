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
    Passage { edition: Box<Edition>, to: Destination, prior: std::ops::Range<usize>, total: usize },
    One { request: Request, to: Single },
}

pub struct Work {
    pub(super) detached: bool,
    row: String,
    doc: String,
    source: Source,
    once: Option<host::Once>,
    payload: Payload,
}

impl Work {
    fn progress(&self) -> Option<(usize, usize)> {
        let Payload::Passage { edition, total, .. } = &self.payload else { return None };
        if *total < 2 { return None; }
        // 已完成的段落会再按句拆开，不能拿此时的 units.len() 当总数。
        let pending = edition.units.iter().filter(|u| u.pending && u.split_from.is_empty()).count();
        Some((total.saturating_sub(pending), *total))
    }

    fn primary(&self) -> Option<&str> {
        match &self.payload {
            Payload::Passage { to: Destination::Primary { group, .. }, .. } => Some(group),
            _ => None,
        }
    }

    pub(super) fn belongs_to(&self, id: &str) -> bool {
        self.primary() == Some(id)
    }
    fn revision(&self, key: &str) -> Option<&Change> {
        match &self.payload {
            Payload::Passage { to: Destination::Revision(job), .. } if job.key == key => Some(job),
            _ => None,
        }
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

// 只按状态码分类，绝不将服务回显的原文、密钥或完整 URL 写进预览和历史。
fn http_failure(status: i32, custom: bool, zh: bool) -> String {
    let hint = match status {
        401 | 403 if custom => tr(zh, "请检查密钥和模型访问权限。", "Check the key and model access."),
        401 | 403 => tr(zh, "服务拒绝访问，请检查来源。", "Access refused. Check the provider."),
        404 if custom => tr(zh, "请核对接口地址、协议和模型名。", "Check the base URL, protocol and model name."),
        413 => tr(zh, "请求内容过长。", "Request too large."),
        429 => tr(zh, "请求过于频繁或额度不足，请稍后重试。", "Rate or quota limit reached. Retry later."),
        500..=599 => tr(zh, "服务暂时不可用，稍后可重试。", "Provider unavailable. Try again later."),
        _ => tr(zh, "服务未能完成翻译。", "Provider could not complete the request."),
    };
    format!("HTTP {status} · {hint}")
}

fn host_failure(code: &HttpFetchErrorCode, zh: bool) -> Option<&'static str> {
    match code {
        HttpFetchErrorCode::PermissionDenied => Some(tr(zh, "未获联网许可，请从发送范围重新授权。",
            "Network access denied. Reopen sharing.")),
        HttpFetchErrorCode::Offline => Some(tr(zh, "当前离线，联网后可重试。", "Offline. Retry when connected.")),
        HttpFetchErrorCode::InvalidUrl => Some(tr(zh, "请检查服务地址。", "Check the service URL.")),
        HttpFetchErrorCode::ResponseTooLarge => Some(tr(zh, "响应超过大小上限。", "Response size limit exceeded.")),
        HttpFetchErrorCode::Timeout => Some(tr(zh, "请求超时，稍后可重试。", "Timed out. Retry later.")),
        _ => None,
    }
}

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

enum Paint {
    Draft,
    Checked,
}

// 请求 ID 为「任务键-段号」，同一任务的各段共用一份译本。
pub struct Pending {
    pub(super) work: Work,
    // 只保存已启动且还没结算的请求。成功直接回填译本，失败的段留作显式续译。
    parts: Vec<Part>,
    first_failure: Option<usize>,
    next_paint: u64,
    deferred: Option<Paint>,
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

    pub fn running_change(&self, key: &str) -> Option<&Change> {
        self.pending.values().map(|p| &p.work).chain(&self.queue).find_map(|work| work.revision(key))
    }

    pub fn stop_change(&mut self, c: &Context, key: &str) {
        self.discard_work(c, |work| work.revision(key).is_none());
        // 已摘除任务的取消通知不会再结算。若它独占全部名额，其他行将永远等不到网络回调。
        // 当前操作仍属于原查询，可以直接启动这些已提交、尚未发出的请求。
        self.advance_queue(c, true);
    }

    pub fn start_passage(
        &mut self,
        c: &Context,
        id: &str,
        p: &Source,
        mut e: Edition,
        to: Destination,
        detached: bool,
        once: Option<host::Once>,
    ) {
        e.error.clear();
        e.fragment.clear();
        let mut total = 0;
        for unit in e.units.iter_mut().filter(|u| u.pending) {
            total += 1;
            unit.failed = false;
            // 上一轮拆出的待译子段现在有自己的身份。
            unit.split_from.clear();
        }
        let doc = self.rows.get(id).map(|r| r.doc.clone()).unwrap_or_default();
        self.schedule(
            c,
            Work {
                row: id.into(),
                doc,
                source: p.clone(),
                detached,
                once,
                payload: Payload::Passage { edition: Box::new(e), to, prior: 0..0, total },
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
        once: Option<host::Once>,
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
                once,
                payload: Payload::One { request, to },
            },
            None,
        );
        Ok(())
    }

    fn live(&self, work: &Work) -> bool {
        if work.detached {
            return work.primary().is_some_and(|id| self.batches.get(id).is_some());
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
                self.queue_status(&work.row, &work.doc, true);
                self.queue.push_back(work);
            } else {
                let busy = tr(self.settings.zh, "请求已满，请稍后重试。", "All requests busy. Try again later.");
                self.deliver(c, work, Err(busy.into()), "");
            }
            return;
        }
        // 多源并列时平分名额，避免先启动的来源占满，后面的来源一段都发不出。
        let share = match work.primary().and_then(|id| self.batches.get(id)) {
            // 长截图离开后仍能发下一轮。保留一半名额，不能让它堵住新查询。
            Some(batch) if batch.shot => SLOTS / 2,
            Some(batch) => SLOTS / batch.total,
            None => SLOTS,
        };
        let zh = self.settings.zh;
        let checked = (|| -> Result<_, String> {
            let settings = self.catalog.load(c)?;
            let p = settings.source(&work.source.id).filter(|p| p.origin == work.source.origin).ok_or_else(
                || tr(zh, "模型或服务地址已改变，请重新选择。", "Provider changed. Choose again.").to_owned(),
            )?;
            if !work.image() && !self.book.ok(p) && !work.once.as_ref().is_some_and(|grant| grant.covers(p)) {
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
        let mut active = Pending { work, parts: Vec::new(), first_failure: None, next_paint: 0, deferred: None, idle };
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
                let message = host_failure(&started.err_code, zh).unwrap_or_else(|| match started.err_code {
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
                });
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
            if let Some(batch) = active.work.primary().and_then(|id| self.batches.get_mut(id)) {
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
        if event.status_code == 413 || event.err_code == HttpFetchErrorCode::ResponseTooLarge {
            if let Reply::Translation(decoder, _) = &mut part.reply {
                decoder.limit_reached = true;
            }
        }
        // 定时器与网络回调走同一个 WASM 入口。过期数据先到时也不能让它重置期限。
        let result = if event.event_type == HttpRequestEventType::Canceled {
            Err(tr(zh, "翻译已取消", "Translation cancelled").into())
        } else if event.status_code != 0 && !(200..300).contains(&event.status_code) {
            Err(http_failure(event.status_code,
                active.work.source.general() || active.work.source.provider == "deepl", zh))
        } else if now.saturating_sub(part.last_chunk) >= active.idle
            || event.err_code == HttpFetchErrorCode::Timeout
        {
            Err(pipeline::describe_failure("timeout", zh))
        } else if event.event_type == HttpRequestEventType::Failed {
            Err(host_failure(&event.err_code, zh).unwrap_or_else(|| tr(
                zh,
                "服务未完成响应，请检查网络和来源。",
                "Response interrupted. Check the network or provider.",
            ))
            .into())
        } else {
            if !event.data.is_empty() || event.event_type == HttpRequestEventType::Headers {
                part.last_chunk = now;
            }
            match part.reply.receive(&event.data, terminal) {
                Err(reason) => Err(reason),
                Ok(Some(text)) => Ok(text),
                Ok(None) => {
                    if at == 0 && !event.data.is_empty() {
                        if now >= active.next_paint {
                            self.progress(&mut active, now);
                        } else if active.deferred.is_none() {
                            active.deferred = Some(Paint::Draft);
                            self.defer_frame(active.next_paint);
                        }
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
            Err(mut reason) => {
                fragment = packet.fragment(edition, decoder.visible()).unwrap_or_default();
                // 估算的整篇译文仍可能超出模型输出上限。用户续译时按小块发送，不自动重试。
                if decoder.limit_reached && packet.reduce_on_retry(edition) {
                    let hint = tr(self.settings.zh, "继续时将分段翻译。", "Resume to translate separately.");
                    reason.push(' ');
                    reason.push_str(hint);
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
            let at = now();
            if next.order > part.order {
                active.deferred = None;
            }
            let ocr = edition.from_ocr;
            let paint_checked = if ocr {
                next.order > part.order && !self.progress(&mut active, at)
            } else {
                // 同批只剩慢尾段时先交出已完成的正文，不把它压到慢请求结束。
                active.parts.len() == 1 || at >= active.next_paint
            };
            if !ocr && !paint_checked {
                if active.deferred.is_none() {
                    self.defer_frame(active.next_paint);
                }
                active.deferred = Some(Paint::Checked);
            }
            if self.checked_progress(&active.work, paint_checked) {
                active.deferred = None;
                active.next_paint = at.saturating_add(60);
            }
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
                self.queue_status(&work.row, &work.doc, false);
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

    pub(super) fn flush_frames(&mut self) {
        // 只留一位待画状态，回调时再读取最新版。终态、取消或换行后旧帧自动失效。
        let keys: Vec<_> = self.pending.iter().filter(|(_, p)| p.deferred.is_some())
            .map(|(k, _)| k.clone()).collect();
        let at = now();
        for key in keys {
            let Some(mut active) = self.pending.remove(&key) else { continue };
            if self.live(&active.work) {
                match active.deferred.take() {
                    Some(Paint::Draft) => { self.progress(&mut active, at); }
                    Some(Paint::Checked) if self.paint_checked(&active.work) => {
                        active.next_paint = at.saturating_add(60);
                    }
                    _ => {}
                }
            }
            self.pending.insert(key, active);
        }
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
        // 首字立即画；短时间内连续到达的 token 只累积到解码器。逐字重建、序列化整页
        // 会挤占 Wox 的事件队列。短暂断流时补画末帧，最终结算不等定时器。
        let interval = if text::len16(&draft) > text::BLOCK_LIMIT { 120 } else { 50 };
        p.next_paint = now.saturating_add(interval);
        p.deferred = None;
        let progress = p.work.progress();
        let current;
        let row = match &p.work.payload {
            Payload::Passage { edition, to: Destination::Primary { group, index }, .. }
                if edition.from_ocr && p.work.detached =>
            {
                // /last 重新绑定的是新行。离开预览后只更新本次截图的内存草稿，
                // 不触碰旧行、正式译本、历史记录或剪贴板。
                let Some(batch) = self.batches.get_mut(group).filter(|b| b.shot) else {
                    return false;
                };
                batch.partial.clone_from(&draft);
                batch.progress = progress;
                batch.draft = true;
                let Some(id) = batch.rows.get(*index) else { return true };
                current = id.clone();
                &current
            }
            _ => &p.work.row,
        };
        self.frame(row, &draft, true, progress);
        true
    }

    fn checked_progress(&mut self, work: &Work, paint: bool) -> bool {
        let Payload::Passage { edition, to, .. } = &work.payload else {
            return false;
        };
        // 确认完整的一组立即同步到仍存在的内存副本。隐藏限定句是显示约束，
        // 不应使切换查询后丢掉已付费的段落；截图仍等整个任务结束才发布。
        if let Destination::Primary { group, index } = to {
            let Some(b) = self.batches.get_mut(group) else {
                return false;
            };
            b.advance(*index, edition);
            if !b.shot {
                self.book.update(&b.doc);
            }
        } else if let Destination::Revision(job) = to {
            self.checkpoint_change(job, edition);
        }
        paint && self.paint_checked(work)
    }

    fn paint_checked(&mut self, work: &Work) -> bool {
        let Payload::Passage { edition, to, .. } = &work.payload else { return false };
        if pipeline::waiting_on_qualifier(&edition.units) {
            return false;
        }
        let progress = work.progress();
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
            return false;
        }
        if let Destination::Primary { group, index } = to {
            if let Some(b) = self.batches.get_mut(group) {
                if b.shot {
                    if !b.readable(edition, self.settings.zh, &mut checked) {
                        return false;
                    }
                    b.partial.clone_from(&checked);
                    b.progress = progress;
                    b.draft = false;
                }
                let Some(id) = b.rows.get(*index) else {
                    return false;
                };
                row.clone_from(id);
            }
        }
        if let Destination::Primary { group, .. } = to {
            if let Some(b) = self.batches.get(group) {
                for part in self.ready_sections(b, false) {
                    self.replace(part);
                }
            }
        }
        self.frame(&row, &checked, false, progress);
        true
    }

    fn frame(&mut self, id: &str, text: &str, draft: bool, progress: Option<(usize, usize)>) {
        let Some(row) = self.rows.get_mut(id) else {
            return;
        };
        let Surface::Loading(state) = &mut row.surface else {
            return;
        };
        // SSE 事件可能跨包，分隔符也可能还没收全，不重复提交相同草稿。
        if state.partial == text && state.progress == progress && state.draft == draft {
            return;
        }
        text.clone_into(&mut state.partial);
        state.progress = progress;
        state.draft = draft;
        let zh = self.settings.zh;
        let sub = state.status(zh, &row.sub);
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
