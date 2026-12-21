use super::*;
use crate::{
    desk::{Change, Study},
    engine, host,
    images::ImageJob,
    pipeline::{self, Packet},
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
    Passage { edition: Box<Edition>, to: Destination },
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

pub struct Pending {
    pub(super) work: Work,
    packet: Option<Packet>,
    decoder: engine::Decoder,
    last_chunk: u64,
    last_paint: u64,
    idle: u64,
}

impl App {
    pub fn translating_tail(&self, entry: &str, first: &str) -> bool {
        self.pending.values().map(|p| &p.work).chain(&self.queue).any(|w| {
            let Payload::Passage { edition, to } = &w.payload else { return false };
            let same = match to {
                Destination::Primary { group, .. } => group == entry,
                Destination::Revision(job) => job.resumes(entry),
            };
            same && edition.units.iter().find(|u| u.pending).is_some_and(|u| u.rev == first)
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
        let doc = self.rows.get(id).map(|r| r.doc.clone()).unwrap_or_default();
        self.schedule(
            c,
            Work {
                row: id.into(),
                doc,
                source: p.clone(),
                detached,
                payload: Payload::Passage { edition: Box::new(e), to },
            },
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
        );
        Ok(())
    }

    fn live(&self, work: &Work) -> bool {
        if work.detached {
            return self.batch.as_ref().is_some_and(|b| work.belongs_to(&b.doc.id));
        }
        self.rows.get(&work.row).is_some_and(|r| r.doc == work.doc)
    }

    fn schedule(&mut self, c: &Context, mut work: Work) {
        if !self.live(&work) {
            return;
        }
        // Core 在终态回调返回后才释放名额。预留一位给当前正在退出的请求。
        if self.pending.len() >= 15 {
            self.queue.push_back(work);
            return;
        }
        let zh = self.settings.zh;
        let checked = (|| -> Result<_, String> {
            let settings = self.catalog.load(c)?;
            let p = settings.source(&work.source.id).filter(|p| p.origin == work.source.origin).ok_or_else(
                || tr(zh, "模型或服务地址已改变，请重新选择。", "Provider changed. Choose again.").to_owned(),
            )?;
            if !work.image() && !self.book.ok(p) {
                return Err(tr(zh, "文字授权已撤销", "Text sharing revoked").into());
            }
            let packet = match &work.payload {
                Payload::Passage { edition, .. } => {
                    let Some(packet) = pipeline::next(edition, p, zh)? else {
                        return Ok(None);
                    };
                    Some(packet)
                }
                Payload::One { .. } => None,
            };
            let request = match (&packet, &work.payload) {
                (Some(group), _) => &group.request,
                (_, Payload::One { request, .. }) => request,
                _ => return Err(tr(zh, "分段不可用", "Section unavailable").into()),
            };
            let (option, decoder) = engine::build(p, &settings, request)?;
            Ok(Some((option, decoder, packet, engine::idle_ms(p, &settings)? as u64)))
        })();
        let (option, decoder, packet, idle) = match checked {
            Ok(Some(parts)) => parts,
            Ok(None) => {
                self.deliver(c, work, Ok(String::new()), "");
                return;
            }
            Err(reason) => {
                self.deliver(c, work, Err(reason), "");
                return;
            }
        };
        if let Payload::One { request, .. } = &mut work.payload {
            // 图片请求已编码；回调只持有收件方及显示状态。
            *request = Request::default();
        }
        let key = uid();
        let started = WoxApi.start_http_request(
            c,
            option.id(&key).detached(work.detached),
            Some(Box::new(|cx, _, event| with_app(|app| app.receive(cx, event)))),
        );
        if !started.success || started.already_running {
            let message = match started.err_code {
                HttpFetchErrorCode::PermissionDenied => {
                    tr(zh, "未获联网许可，请从发送范围重新授权。", "Network access denied. Reopen sharing.")
                }
                HttpFetchErrorCode::InvalidOption if packet.is_some() => tr(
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
            self.deliver(c, work, Err(message.into()), "");
            return;
        }
        if let Some(batch) = self.batch.as_mut().filter(|b| work.belongs_to(&b.doc.id)) {
            batch.requests += 1;
        }
        self.pending.insert(key, Pending { work, packet, decoder, last_chunk: now(), last_paint: 0, idle });
    }

    fn receive(&mut self, c: &Context, event: HttpRequestEvent) -> bool {
        let Some(mut active) = self.pending.remove(&event.id) else {
            return false;
        };
        if !self.live(&active.work) {
            self.fill_slots(c);
            return false;
        }
        let zh = self.settings.zh;
        let now = now();
        let terminal = event.event_type.is_terminal();
        // 0.1.9 仅提供总超时。每次收到回调还要按旧配置核对空闲间隔；静默无事件时由总上限收尾。
        let result = if event.event_type == HttpRequestEventType::Canceled {
            Err(tr(zh, "翻译已取消", "Translation cancelled").into())
        } else if event.status_code != 0 && !(200..300).contains(&event.status_code) {
            Err(pipeline::describe_failure(&format!("HTTP {}", event.status_code), zh))
        } else if now.saturating_sub(active.last_chunk) > active.idle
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
                active.last_chunk = now;
            }
            match active.decoder.push(&event.data) {
                Err(reason) => Err(reason),
                Ok(()) if terminal => active.decoder.finish(),
                Ok(()) => {
                    if now.saturating_sub(active.last_paint) >= 120 && !event.data.is_empty() {
                        active.last_paint = now;
                        self.progress(&active);
                    }
                    self.pending.insert(event.id, active);
                    return true;
                }
            }
        };
        let mut fragment = active.decoder.partial();
        match (active.packet, &mut active.work.payload, result) {
            (Some(packet), Payload::Passage { edition, .. }, Ok(text)) => {
                match packet.apply(edition, &text, zh) {
                    Ok(()) if edition.units.iter().any(|u| u.pending) => {
                        self.checked_progress(&active.work);
                        self.schedule(c, active.work);
                    }
                    Ok(()) => self.deliver(c, active.work, Ok(String::new()), ""),
                    Err(reason) => self.deliver(c, active.work, Err(reason), ""),
                }
            }
            (packet, payload, result) => {
                if let (Some(packet), Payload::Passage { edition, .. }) = (packet, payload) {
                    if packet.preview(edition, &fragment).is_none() {
                        fragment.clear();
                    }
                }
                self.deliver(c, active.work, result, &fragment);
            }
        }
        self.fill_slots(c);
        terminal
    }

    fn fill_slots(&mut self, c: &Context) {
        while self.pending.len() < 15 {
            let Some(work) = self.queue.pop_front() else {
                break;
            };
            self.schedule(c, work);
        }
    }

    fn progress(&mut self, p: &Pending) {
        let draft = p.decoder.partial();
        if draft.trim().is_empty() || draft.contains("[[LX") {
            return;
        }
        let partial = match &p.work.payload {
            Payload::Passage { edition, .. }
                if !edition.from_ocr && !pipeline::waiting_on_qualifier(&edition.units) =>
            {
                p.packet.as_ref().and_then(|packet| packet.preview(edition, &draft))
            }
            Payload::One { to: Single::Image(_), .. } => Some(draft),
            _ => None,
        };
        if let Some(text) = partial {
            self.frame(&p.work.row, &text, true);
        }
    }

    fn checked_progress(&mut self, work: &Work) {
        let Payload::Passage { edition, to } = &work.payload else {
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
        if pipeline::waiting_on_qualifier(&edition.units) {
            return;
        }
        let mut row = work.row.clone();
        let mut checked = pipeline::parts_text(edition);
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
        crate::view::excerpt(text).clone_into(partial);
        let zh = self.settings.zh;
        let status = if draft {
            tr(zh, "翻译中 · 草稿", "Translating · draft")
        } else {
            tr(zh, "已译部分 · 继续中", "Translated so far · working")
        };
        let sub = format!("{} · {}", status, row.sub);
        let preview = row.preview(zh);
        let patch = UpdatableResult::new(id)
            .with_title(crate::view::literal(&crate::view::brief(text, 150)))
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
            Payload::Passage { mut edition, to } => {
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
