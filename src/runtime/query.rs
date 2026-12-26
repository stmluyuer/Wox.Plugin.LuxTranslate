use super::*;
use crate::{commands, engine, host, pipeline};
use std::rc::Rc;

#[derive(Clone)]
pub struct Capture {
    key: String,
    session: String,
    trigger: String,
    input: Input,
    pid: i64,
    pub entry: String,
}

enum Approval<'a> {
    Remember,
    Once,
    TextOnly(&'a str),
}

fn follows_reading(input: &Input) -> bool {
    !matches!(input.mode.as_str(), "single" | "book" | "write")
        && input.origin != "selection"
        && (input.provider.is_empty() || input.mode == "read")
        && input.from.is_empty() && input.to.is_empty()
}

impl App {
    // 静默快捷键没有菜单：Wox 会直接执行唯一一行的默认操作。交互页只能转到前台，
    // 否则 /cancel 的“确认取消”、/last 的“复制”或错误页的换源建议会被当作用户决定。
    fn handoff(&self, c: &Context) {
        if self.query.query_type != QueryType::Selection && self.query.search.trim().eq_ignore_ascii_case("/hide") {
            WoxApi.hide_app(c);
            return;
        }
        WoxApi.show_app(c);
        if self.query.query_type == QueryType::Selection {
            // 转交的是原生选区而非手输 /text，仍需确认且不能自动附带连读上下文。
            let text = format!("{} /text {}", self.trigger, self.query.selection.text);
            WoxApi.change_query(c, PlainQuery::input(text)
                .with_context_data([("luxSelection".into(), "1".into())].into()));
        } else {
            self.go(c, &self.query.search);
        }
    }

    fn interactive_page(&mut self) -> QueryResponse {
        let label = tr(self.settings.zh, "在 Wox 中查看", "Open in Wox");
        let action = Action::new(label, |app, cx, _| {
            app.handoff(cx);
            Ok(())
        });
        self.reply(vec![Row::new(label, "").actions(vec![action])], 0.0, Vec::new())
    }

    pub fn query(&mut self, c: &Context, mut q: Query) -> Result<QueryResponse, String> {
        if q.session_id.is_empty() {
            q.session_id.clone_from(&c.session_id);
        }
        if q.id.is_empty() {
            q.id.clone_from(&c.query_id);
        }
        let silent = q.session_id.starts_with("core-");
        let selection = q.query_type == QueryType::Selection;
        let key = q
            .context_data
            .get("luxCapture")
            .filter(|_| !selection && q.search.is_empty() && q.command.is_empty());
        let screen = self
            .capture
            .as_ref()
            .filter(|s| Some(&s.key) == key && s.session == q.session_id && s.trigger == q.trigger_keyword)
            .cloned();
        // A 的空查询可能迟于 B，必须在任何取消/清理之前识别它。
        if key.is_some() && screen.is_none() {
            return Ok(QueryResponse::default());
        }
        let mut input = screen.as_ref().map(|s| s.input.clone()).unwrap_or_else(|| commands::parse(&q));
        let selection = selection || q.context_data.contains_key("luxSelection") && q.search.starts_with("/text ");
        if selection {
            input.origin = "selection".into();
        }
        let pid = screen.as_ref().map(|s| s.pid).unwrap_or(i64::from(q.env.active_window_pid));

        let same = q.session_id == self.query.session_id
            && q.trigger_keyword == self.query.trigger_keyword
            && q.query_type == self.query.query_type
            && q.search == self.query.search
            && q.command == self.query.command
            && q.context_data == self.query.context_data
            && q.selection.text == self.query.selection.text
            && q.selection.file_paths == self.query.selection.file_paths;
        // Wox 会在首帧后把筛选默认值写回查询。显式清空或换源不等于默认值。
        let unchanged = same
            && (q.refinements == self.query.refinements
                || q.refinements
                    == self.refinements.iter()
                        .filter(|f| !f.default_value.is_empty())
                        .map(|f| (f.id.clone(), f.default_value.join(",")))
                        .collect());
        if c.is_canceled() {
            return Ok(QueryResponse::default());
        }
        if !same {
            self.list_offset = 0;
        }
        let stable = unchanged && self.timers.input_ready();
        // 多源确认只供同一份输入使用一次。
        let confirmed = self.confirmed.take().filter(|(plan, _)| same && plan.input == input);
        self.unbind(c);
        self.ctx = Context::new(&q.session_id, &q.id);
        if !q.trigger_keyword.is_empty() && q.trigger_keyword != "*" {
            self.trigger.clone_from(&q.trigger_keyword);
        } else if let Some(keyword) =
            WoxApi.get_trigger_keywords(c).trigger_keywords.into_iter().find(|k| !k.is_empty() && k != "*")
        {
            self.trigger = keyword;
        }
        self.book.expire();
        if screen.is_none() {
            self.capture = None;
            self.typing_ocr = input.origin == "ocr"
                && input.attachment_key.is_empty()
                && !silent
                && (input.text.trim().is_empty() || self.typing_ocr && q.session_id == self.query.session_id);
        }
        // Esc 后原截图仍可条件复制；另开查询后即使剪贴板没变，也不再代替当前任务写入。
        if screen.is_none() {
            if let Some(batch) = &mut self.batches.shot {
                batch.suppressed = true;
            }
        }
        if screen.is_none()
            && !silent
            && !self.typing_ocr
            && input.origin == "ocr"
            && !input.text.trim().is_empty()
            && !q.id.is_empty()
            && !q.trigger_keyword.is_empty()
            && q.trigger_keyword != "*"
        {
            let key = uid();
            self.capture = Some(Capture {
                key: key.clone(),
                input,
                pid,
                session: q.session_id,
                trigger: q.trigger_keyword,
                entry: String::new(),
            });
            WoxApi.change_query(
                c,
                PlainQuery::input(format!("{} ", self.trigger))
                    .with_context_data([("luxCapture".into(), key)].into()),
            );
            return Ok(QueryResponse::default());
        }

        let mut s = self.catalog.load(c)?;
        let zh = s.zh;
        if !s.remember {
            self.book.recent.clear();
            if screen.is_none()
                && !matches!(input.page.as_str(), "entry" | "sections")
                && self.book.attachment.is_none()
            {
                self.book.current = None;
            }
        }
        self.prune_candidates();
        let pick =
            input.provider.is_empty() && !silent && !selection && matches!(input.page.as_str(), "" | "home");
        if !silent && q.session_id != self.query.session_id {
            self.catalog.leave_filters();
        }
        let (filters, changed) = if pick {
            let lane = self.book.reading.as_ref().filter(|_| follows_reading(&input));
            let (raw, changed) = self.catalog.refinements(c, &mut s, &q.refinements, lane)?;
            let filters = serde_json::from_value::<Vec<QueryRefinement>>(raw)
                .map_err(|_| tr(zh, "来源筛选不可用", "Filter unavailable").to_owned())?;
            (filters, changed)
        } else {
            (Vec::new(), false)
        };
        self.settings = s;
        self.query = q;
        if c.is_canceled() {
            return Ok(QueryResponse::default());
        }
        if selection && self.query.selection.selection_type == "file" {
            let rows = self.image_rows(&self.query.selection.file_paths);
            return Ok(self.reply(rows, 0.36, filters));
        }

        if let Some(previous) = screen.filter(|s| !s.entry.is_empty() && !changed) {
            if self.shot_id().as_deref() == Some(previous.entry.as_str()) {
                return Ok(self.watch(filters));
            }
            if self.book.find(&previous.entry).is_some() {
                let route = Input { page: "entry".into(), text: previous.entry, ..Input::default() };
                let rows = self.document_rows(&route);
                return Ok(self.reply(rows, 0.32, filters));
            }
            let row = Row::new(tr(zh, "本次截图已结束", "Capture ended"), "")
                .body(&input.text)
                .actions(vec![Action::copy(tr(zh, "复制原文", "Copy source"), &input.text)]);
            return Ok(self.reply(vec![row], 0.0, filters));
        }

        if silent && input.page == "literal" {
            let msg =
                tr(zh, "未识别指令，未发送。请查看 /help。", "Unknown command. Nothing sent. See /help.");
            return Ok(self.reply(
                vec![Row::new(msg, "").actions(vec![Action::new(msg, move |_, c, _| {
                    host::notice(c, msg);
                    Ok(())
                })])],
                0.0,
                filters,
            ));
        }
        if silent && !input.page.is_empty() {
            return Ok(self.interactive_page());
        }
        if input.page == "last" && self.shot_id().is_some() {
            return Ok(self.watch(filters));
        }
        if !input.page.is_empty() {
            let mut rows = self.pages(c, &input)?;
            if matches!(input.page.as_str(), "home" | "history") && !self.settings.settings_warning.is_empty() {
                rows.push(Row::new(tr(zh, "请检查翻译设置", "Check translation settings"),
                    &self.settings.settings_warning).body(&self.settings.settings_warning).score(76));
            }
            if matches!(input.page.as_str(), "access" | "home") {
                if let Some(issue) = &self.settings.model_issue {
                    rows.push(Row::new(tr(zh, "自配模型不可用", "Custom models unavailable"), issue)
                        .body(issue).score(75));
                }
            }
            if input.page == "hide" && !silent {
                WoxApi.hide_app(c);
            }
            if !self.data_notice.is_empty() {
                rows.insert(
                    0,
                    Row::new(
                        tr(zh, "部分设置读取失败，原数据已保留", "Some data could not be read"),
                        &self.data_notice,
                    )
                    .score(10001)
                    .body(&self.data_notice),
                );
            }
            let ratio = if rows.len() == 1 {
                0.0
            } else if input.page == "sections" {
                0.34
            } else {
                0.39
            };
            return Ok(self.reply(rows, ratio, filters));
        }
        // 只有正文全是未展开的快捷键变量时才跳过，文档中的示例也属于待译正文。
        let body = input.text.trim();
        if body.is_empty()
            || body.eq_ignore_ascii_case("{wox:selected_text}")
            || body.eq_ignore_ascii_case("{wox:clipboard_text}")
        {
            return Ok(self.reply(Vec::new(), 0.0, filters));
        }

        // 手打 /ocr 后逐字输入仍需防抖；截图交接、选区、明确换源和确认动作直接执行。
        if !stable
            && !changed
            && confirmed.is_none()
            && (input.origin == "input" || self.typing_ocr)
            && !silent
            && !self.query.session_id.starts_with("api-")
        {
            return Ok(self.defer_typing(c, filters));
        }

        // 换源后可能先刷新、再补全输入或确认。不能在这些步骤中又切回旧连读来源。
        let override_lane = pick && self.catalog.outside_reading();
        let plan = match self.plan(input.clone(), pid, override_lane, silent) {
            Ok(plan) => plan,
            Err(_) if silent => return Ok(self.interactive_page()),
            Err(message) => {
                let mut actions =
                    vec![Action::go(tr(zh, "来源与发送范围", "Providers and sharing"), "/access")];
                if input.mode == "read" {
                    actions.insert(
                        0,
                        Action::go(
                            tr(zh, "用 9B 开始连读", "Read with 9B"),
                            format!(
                                "/9 /read /{} {}",
                                if input.origin == "ocr" { "ocr" } else { "text" },
                                input.text
                            ),
                        ),
                    );
                }
                actions.push(Action::copy(tr(zh, "复制原文", "Copy source"), &input.text));
                let row =
                    Row::new(message, tr(zh, "未发送 · 请重新选择来源", "Not sent · Choose a provider"))
                        .body(input.text)
                        .actions(actions);
                return Ok(self.reply(vec![row], 0.36, filters));
            }
        };
        if plan.drafts.iter().all(|e| !e.error.is_empty()) {
            if silent {
                return Ok(self.interactive_page());
            }
            let rows = plan
                .drafts
                .iter()
                .enumerate()
                .map(|(n, e)| invalid_row(zh, e, &plan.input.text).score(1000 - n as i64))
                .collect();
            return Ok(self.reply(rows, 0.38, filters));
        }
        let recipients = plan.recipients();
        let reviewed = confirmed.is_some();
        let matching = confirmed.filter(|(old, _)| old.matches(&plan));
        let approved = matching.is_some();
        let once = matching.map(|(_, grants)| grants).unwrap_or_default();
        let granted = recipients.iter().all(|p| self.book.ok(p) || once.iter().any(|g| g.covers(p)))
            && host::connected(c, &recipients);
        let multi = plan.sources.len() > 1;
        if silent {
            let title = if !granted {
                tr(zh, "请先确认文字发送范围", "Review text sharing first")
            } else if plan.display == "copy" && host::manual_copy(&self.platform) {
                tr(zh, "翻译后手动复制", "Translate, then copy manually")
            } else {
                tr(zh, "翻译", "Translate")
            };
            let label = plan.targets(zh);
            let action = Action::new(title, move |app, cx, _| {
                if !granted || selection || multi || plan.display != "copy" || plan.start || plan.lane.is_some() {
                    app.handoff(cx);
                    return Ok(());
                }
                app.begin(cx, plan.clone(), None, Vec::new())
            });
            return Ok(self.reply(vec![Row::new(title, label).actions(vec![action])], 0.0, filters));
        }
        if !granted
            || (!approved
                && (reviewed
                    || plan.start
                    || selection
                    || (plan.display == "copy" && (plan.input.origin != "ocr" || self.typing_ocr))))
        {
            // 同一截图改筛选后要重新确认。旧任务仍可从 /last 跟进，
            // 但这次刷新不能再被当成订阅旧条目。
            if let Some(capture) = &mut self.capture {
                capture.entry.clear();
            }
            let row = self.confirm_row(plan, !granted);
            return Ok(self.reply(vec![row], if multi { 0.38 } else { 0.0 }, filters));
        }
        if c.is_canceled() {
            return Ok(QueryResponse::default());
        }
        let ratio = if multi {
            0.32
        } else if plan.sections() > 0 {
            0.34
        } else if plan.compact() {
            0.38
        } else {
            0.0
        };
        self.begin(c, plan, None, once)?;
        // Wox 收尾时只保留 QueryResponse 中的行。请求启动也可能同步失败，按当前行生成首帧。
        let mut rows: Vec<_> = self.rows.drain().map(|(_, row)| row).collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.score));
        Ok(self.reply(rows, ratio, filters))
    }

    fn plan(&self, input: Input, pid: i64, override_lane: bool, silent: bool) -> Result<Plan, String> {
        let s = &self.settings;
        if let Some(issue) = s.filter_issue.as_ref().filter(|_| input.provider.is_empty()) {
            return Err(issue.clone());
        }
        let read = input.mode == "read";
        let lane = self.book.reading.as_ref().filter(|_| !override_lane && follows_reading(&input));
        let ids = if !input.provider.is_empty() {
            vec![input.provider.clone()]
        } else if let Some(r) = lane {
            vec![r.owner.clone()]
        } else if !s.visible.is_empty() {
            s.visible.clone()
        } else if s.default_id == "microsoft" && matches!(input.mode.as_str(), "read" | "book" | "write") {
            // 只有主动请求模型能力时才换接收方，普通正文不因命中词条而转发。
            vec!["index9".into()]
        } else {
            vec![s.default_id.clone()]
        };
        let mut sources = Vec::new();
        let multi = ids.len() > 1;
        for id in ids {
            if let Some(p) = s.source(&id) {
                sources.push(p.clone());
            } else {
                let name = s.missing_label(&id);
                if !multi {
                    return Err(name);
                }
                // 只占所选的这一行，不替用户选择新接收方，也不阻塞其余有效来源。
                sources.push(Source { id, name, ..Source::default() });
            }
        }
        if read && (sources.len() != 1 || !sources[0].model()) {
            return Err(tr(s.zh, "连读需要单一模型来源", "Reading needs a single model").into());
        }
        let paused = lane.is_some_and(|r| r.paused(pid, &sources[0].origin));
        let lane = lane.filter(|_| !paused);
        let terms = if input.mode == "single" { vec![] } else { self.book.terms(lane.is_some()) };
        let mut drafts = Vec::new();
        for p in &sources {
            if self.ctx.is_canceled() {
                return Err(tr(s.zh, "查询已改变", "Query changed").into());
            }
            let mut e = pipeline::plan(&input, s, p, &terms, lane);
            if paused {
                e.paused = true;
                e.continuous = false;
            }
            drafts.push(e);
        }
        let display = if sources.len() > 1 {
            "panel"
        } else if !input.display.is_empty() {
            &input.display
        } else if input.origin != "ocr" {
            &s.display
        } else if s.ocr_display == "auto" {
            "panel"
        } else {
            &s.ocr_display
        };
        // /text 选词快捷键归入 input；原生选区则是 selection。
        if matches!(input.origin.as_str(), "input" | "selection" | "ocr")
            && matches!(input.mode.as_str(), "" | "single")
            && lane.is_none()
            && !paused
        {
            pipeline::detect_codes(&mut drafts, &sources, display != "copy" && !self.typing_ocr);
        }
        // 拆词可将原先无需联网的单名变成待译文字。分段和拆词完成后才知道实际接收方。
        for (e, p) in drafts.iter_mut().zip(&sources) {
            if p.provider.is_empty() {
                e.error = tr(s.zh, "Ctrl+F 可取消选择", "Deselect with Ctrl+F").into();
            } else if !e.complete() {
                if let Err(reason) = engine::validate(p, s) {
                    e.error = reason;
                }
            }
        }
        Ok(Plan {
            display: display.to_owned(),
            input,
            pid,
            sources,
            drafts,
            start: read && lane.is_none() && !paused,
            lane: lane.map(|r| r.session.clone()),
            silent,
        })
    }

    fn confirm_row(&self, plan: Plan, grant: bool) -> Row {
        let zh = self.settings.zh;
        let local = plan.drafts.iter().all(|d| !d.error.is_empty() || d.complete());
        let targets = plan.targets(zh);
        let multi = !local && plan.sources.len() > 1;
        let new_access = grant && plan.recipients().iter().any(|p| !self.book.ok(p));
        let title = if grant {
            tr(zh, "确认文字发送范围", "Review text sharing")
        } else if plan.start {
            tr(zh, "从这句开始连读", "Start reading with this text")
        } else if local && plan.display == "copy" {
            tr(zh, "复制原文", "Copy original")
        } else if local {
            tr(zh, "查看原文", "View original")
        } else if plan.display == "bar" {
            tr(zh, "在 Wox 中展开译文", "Expand translation in Wox")
        } else if plan.display == "copy" && host::manual_copy(&self.platform) {
            tr(zh, "翻译后手动复制", "Translate, then copy manually")
        } else if plan.display == "copy" {
            tr(zh, "翻译并复制", "Translate and copy")
        } else {
            tr(zh, "翻译选中文字", "Translate selection")
        };
        let mut body = vec![targets.clone()];
        if !local {
            body.push(tr(zh, "只发送文字，不发送截图。", "Text only. No screenshots.").into());
        }
        if new_access {
            body.push(tr(zh, "仅本次不会新增文字授权。选择记住后，这些来源以后可以自动接收文字。",
                "Allow once adds no saved text permission. Remembering allows future text requests.").into());
        } else if grant {
            body.push(tr(zh, "文字已授权，还需向 Wox 申请联网许可。", "Text allowed. Network access is still required.").into());
        }
        if plan.display == "copy" && host::manual_copy(&self.platform) {
            body.push(
                tr(zh, "当前平台需手动复制译文。", "Copy the translation manually on this platform.").into(),
            );
        }
        if plan.start {
            body.push(tr(zh,"从下一次起，首组可带本次连读最近两条末尾的完整句，共至多 360 字符。/once 隔离单次，/read 管理前文。",
            "Starting next time, up to 360 characters from the last two reading entries go with the first group. /once skips context; /read manages it.").into());
        }
        let mut has_material = false;
        for d in &plan.drafts {
            if d.complete() {
                continue;
            }
            if !d.error.is_empty() {
                body.push(format!("{} · {} · {}", d.provider_name, tr(zh, "不会发送", "Not sent"), d.error));
                continue;
            }
            if let Some(code) = &d.code {
                if let Some(material) = code.material() {
                    body.push(format!("{} · {}\n{material}", d.provider_name, code.label(zh)));
                    has_material = true;
                }
            }
            if let Some(note) = d.mode_note {
                body.push(format!("{} · {}", d.provider_name, note.label(zh)));
            }
            if !d.references.is_empty() {
                body.push(d.references.join("\n"));
            }
            if !d.terms.is_empty() {
                body.push(
                    d.terms
                        .iter()
                        .map(|t| format!("{} → {} {}", t.source, t.target, t.note))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        }
        if has_material {
            body.push(format!("{}\n{}", tr(zh, "原文", "Source"), plan.input.text));
        } else {
            body.push(plan.input.text.clone());
        }
        let plan = Rc::new(plan);
        let a = plan.clone();
        let primary = if new_access {
            tr(zh, "同意并记住文字来源", "Allow and remember")
        } else if grant {
            tr(zh, "申请联网并翻译", "Request network access and translate")
        } else {
            title
        };
        let mut options = vec![Action::new(primary, move |app, c, id| {
            app.confirm(c, id, &a, Approval::Remember)
        })];
        if new_access {
            let a = plan.clone();
            let once = Action::new(tr(zh, "仅允许本次翻译", "Allow this translation only"),
                move |app, c, id| app.confirm(c, id, &a, Approval::Once));
            options.insert(usize::from(plan.input.mode != "single"), once);
        }
        if multi {
            let a = plan.clone();
            options.push(
                Action::new(
                    tr(zh, "仅发本次原文给 9B", "Only send this text to 9B"),
                    move |app, c, id| app.confirm(c, id, &a, Approval::TextOnly("index9")),
                )
                .key("ctrl+9"),
            );
        }
        if !local {
            let sources: Vec<_> =
                self.settings.sources.iter().map(|p| (p.id.clone(), p.site.clone())).collect();
            let a = plan.clone();
            options.push(Action::form(
                tr(zh, "换源 · 仅发正文", "Choose another · Text only"),
                vec![choice("source", tr(zh, "仅发送原文给", "Send only the text to"), &sources, "index9")],
                move |app, c, id, v| app.confirm(c, id, &a, Approval::TextOnly(value(v, "source"))),
            ));
        }
        if !local || plan.display != "copy" {
            options.push(Action::copy(tr(zh, "只复制原文", "Copy source instead"), &plan.input.text));
        }
        options.push(Action::go(tr(zh, "取消 · 不发送", "Cancel · Do not send"), ""));
        let subtitle = if multi {
            format!("{} · {targets}", tr(zh, "Ctrl+9 仅用 9B", "Ctrl+9 for 9B only"))
        } else {
            targets
        };
        Row::new(title, subtitle).body(body.join("\n\n")).score(1000).actions(options)
            .card_buttons(if multi && new_access { 3 } else { 2 })
    }

    fn confirm(&mut self, c: &Context, id: &str, plan: &Plan, approval: Approval<'_>) -> Outcome {
        if self.confirmed.is_some() {
            return Ok(());
        }
        let mut next = plan.clone();
        if let Approval::TextOnly(key) = approval {
            let p = self.settings.source(key).ok_or_else(|| {
                tr(self.settings.zh, "请选择可用的翻译源", "Choose an available provider").to_owned()
            })?;
            next.lane = None;
            next.start = false;
            // 换接收方只剥离附加材料；/write 或连读算出的目标语言仍是用户选择的方向。
            next.input.from.clone_from(&plan.drafts[0].from);
            next.input.to.clone_from(&plan.drafts[0].to);
            next.input.mode = "single".into();
            next.sources = vec![p.clone()];
            next.drafts = vec![pipeline::plan(&next.input, &self.settings, p, &[], None)];
            if plan.drafts.iter().any(|e| e.code_enabled) {
                pipeline::detect_code(&mut next.drafts[0], p, next.display != "copy" && !self.typing_ocr);
            }
        }
        if next.sources.len() > 1 {
            let latest = self.catalog.load(c)?;
            for (source, draft) in next.sources.iter().zip(&mut next.drafts) {
                if draft.error.is_empty() && !draft.complete() {
                    let current =
                        latest.source(&source.id).filter(|p| p.origin == source.origin).ok_or_else(|| {
                            tr(latest.zh, "来源已改变，请重新选择。", "Provider changed. Choose again.")
                                .to_owned()
                        })?;
                    if let Err(reason) = engine::validate(current, &latest) {
                        draft.error = reason;
                    }
                }
            }
        }
        let recipients = next.recipients();
        let once = if recipients.is_empty() {
            Vec::new()
        } else if matches!(approval, Approval::Remember) {
            self.permit(c, &recipients)?;
            Vec::new()
        } else {
            self.permit_each_once(c, &recipients)?
        };
        if next.sources.len() > 1 {
            if next.drafts.iter().any(|d| d.error.is_empty()) {
                self.confirmed = Some((Box::new(next), once));
            }
            WoxApi.refresh_query(c, RefreshQueryParam::default().preserve_selected_index(true));
            return Ok(());
        }
        self.begin(c, next, Some(id), once)
    }
}

impl Plan {
    fn recipients(&self) -> Vec<Source> {
        self.sources
            .iter()
            .zip(&self.drafts)
            .filter(|(_, d)| d.error.is_empty() && !d.complete())
            .map(|(p, _)| p.clone())
            .collect()
    }
    fn matches(&self, other: &Self) -> bool {
        self.drafts.len() == other.drafts.len()
            && self.drafts.iter().zip(&other.drafts).all(|(a, b)| {
                a.owner == b.owner
                    && a.origin == b.origin
                    && a.error.is_empty() == b.error.is_empty()
                    && a.from == b.from
                    && a.to == b.to
                    && a.code == b.code
                    && a.references == b.references
                    && a.terms == b.terms
            })
    }
    fn targets(&self, zh: bool) -> String {
        let recipients = self.recipients();
        if recipients.is_empty() {
            return tr(zh, "本地保留 · 不发送", "Kept locally · Nothing sent").into();
        }
        recipients.iter().map(|p| p.site.as_str()).collect::<Vec<_>>().join(" + ")
    }
    pub(super) fn compact(&self) -> bool {
        self.sources.len() == 1
            && self.input.origin != "ocr"
            && self.display != "bar"
            && !self.input.text.contains(['\r', '\n'])
            && self.input.text.encode_utf16().count() <= 30
    }
}

pub(super) fn invalid_row(zh: bool, e: &Edition, text: &str) -> Row {
    let title = if e.error.starts_with(&e.provider_name) {
        e.error.clone()
    } else {
        format!("{} · {}", e.provider_name, e.error)
    };
    Row::new(title, tr(zh, "未发送", "Not sent")).body(text).actions(vec![
        Action::go(tr(zh, "来源与发送范围", "Providers and sharing"), "/access"),
        Action::copy(tr(zh, "复制原文", "Copy source"), text),
    ])
}
