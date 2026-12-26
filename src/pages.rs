use crate::domain::{civil_date, tr, Entry, Input};
use crate::text::{context_window, waiting_on_qualifier};
use crate::ui::{choice, field, value, Action, Row};
use crate::{
    engine, host,
    view::{brief, excerpt},
    App,
};
use wox_plugin::{Context, RefreshQueryParam, WoxApi};

fn refresh(c: &Context) {
    WoxApi.refresh_query(c, RefreshQueryParam::default().preserve_selected_index(true));
}

pub(crate) fn jump(label: &str, range: &str, offset: usize) -> Row {
    Row::new(label, range).actions(vec![Action::new(label, move |app, ctx, _| {
        app.list_offset = offset;
        WoxApi.refresh_query(ctx, RefreshQueryParam::default().preserve_selected_index(false));
        Ok(())
    })])
}

fn commands(zh: bool) -> &'static str {
    tr(zh, "更多功能与快捷键", "More features & shortcuts")
}

fn shortcuts(zh: bool) -> &'static str {
    tr(zh, "回车复制译文 · 在操作菜单中展开预览\nCtrl+J 换源重译 · 配置模型后 Ctrl+G 补说明、Ctrl+J 用模型重译",
        "Enter to copy · Expand the preview in Actions\nCtrl+J to switch providers · With a model: Ctrl+G adds context, Ctrl+J retranslates via model")
}

fn scope(zh: bool) -> &'static str {
    tr(zh, "只发文字。首次使用新来源时先确认。", "Text only. Review each new destination before sending.")
}

fn ranked(rows: Vec<Row>) -> Vec<Row> {
    rows.into_iter().enumerate().map(|(i, row)| row.score(1000 - i as i64)).collect()
}

fn link(title: &str, route: &str, sub: impl Into<String>, body: impl Into<String>, action: &str) -> Row {
    Row::new(title, sub).body(body).actions(vec![Action::go(action, route)])
}

// 仅给命中行截取附近的上下文。大小写折叠可能改变字节数（如 İ），不能把折叠后的下标切回原文。
fn near_match<'a>(text: &'a str, filter: &str, fold: bool) -> Option<&'a str> {
    if filter.is_empty() {
        return None;
    }
    let at = if !fold {
        text.find(filter)?
    } else {
        let pos = text.to_lowercase().find(filter)?;
        if text.is_ascii() {
            pos
        } else {
            let mut end = 0;
            text.char_indices().find_map(|(i, ch)| {
                end += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
                (pos < end).then_some(i)
            })?
        }
    };
    let start = text[..at].char_indices().rev().nth(24).map_or(0, |(i, _)| i);
    Some(&text[start..])
}

fn matched_brief(text: &str, hit: Option<&str>, limit: usize) -> String {
    match hit {
        Some(tail) if tail.len() < text.len() => format!("…{}", brief(tail, limit - 1)),
        _ => brief(text, limit),
    }
}

// WASI 没有宿主的本地时区，须标明 UTC，避免把零时区当成本地时间。
fn timestamp(ms: u64) -> String {
    let (year, month, day) = civil_date(ms);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        ms / 3_600_000 % 24,
        ms / 60_000 % 60,
        ms / 1_000 % 60
    )
}

impl App {
    fn home_link(&self) -> Row {
        let zh = self.settings.zh;
        link(tr(zh, "返回翻译", "Back to translation"), "", &self.trigger, "", tr(zh, "返回", "Back"))
    }

    fn open_page(&self, title: &str, route: &str) -> Row {
        link(title, route, format!("{} {route}", self.trigger), "", tr(self.settings.zh, "打开", "Open"))
    }

    fn last_saved(&self) -> Option<&Entry> {
        self.book.recent.iter().chain(&self.book.archive).find(|d| d.active < d.editions.len())
    }

    fn retention(&self, recent: bool) -> String {
        let zh = self.settings.zh;
        if recent {
            if self.settings.remember {
                tr(zh, "仅在内存保留最近两次", "Keep two recent translations in memory").into()
            } else {
                tr(zh, "未保留最近两次", "Recent translations off").into()
            }
        } else if self.settings.history_limit == 0 {
            tr(zh, "不新增历史记录", "New history is off").into()
        } else {
            format!("{}{}", tr(zh, "历史上限：", "History limit: "), self.settings.history_limit.min(500))
        }
    }

    pub fn pages(&mut self, c: &Context, input: &Input) -> Result<Vec<Row>, String> {
        let zh = self.settings.zh;
        let t = |cn, en| tr(zh, cn, en);
        let text = input.text.as_str();
        let page = input.page.as_str();
        self.book.expire();
        if page == "expired"
            || (!input.attachment_key.is_empty() && self.book.ticket(&input.attachment_key).is_none())
        {
            return Ok(vec![
                Row::new(
                    t("这次补框已过期或取消 · 未发送", "Reference expired or cancelled · Not sent"),
                    t("仍可复制识别文字", "Recognized text can still be copied"),
                )
                .body(text)
                .actions(vec![Action::copy(t("复制参考", "Copy reference"), text)]),
                self.home_link(),
            ]);
        }
        Ok(match page {
            "literal" => vec![
                link(
                    t("未识别指令 · 未发送", "Unknown command · Not sent"),
                    // 只转义未识别的后缀，前面的单次来源、语言、/once 等选择仍然有效。
                    &format!("{}/text {text}", self.query.search.strip_suffix(text).unwrap_or("")),
                    brief(text, 100),
                    text,
                    t("按原文翻译", "Translate literally"),
                ),
                self.open_page(t("查看可用指令", "Show commands"), "/help"),
            ],
            "hide" => {
                let active = self.shot_id().is_some();
                let mut actions = if active || self.last_saved().is_some() {
                    vec![Action::go(t("回看译文", "View translation"), "/last")]
                } else {
                    vec![Action::go(t("返回翻译", "Back to translation"), "")]
                };
                if active {
                    actions.push(Action::go(t("管理本次任务", "Manage request"), "/cancel"));
                }
                let sub = if active {
                    t("截图翻译仍在继续", "Screenshot translation is still running")
                } else {
                    ""
                };
                vec![Row::new(t("已收起译文", "Translation hidden"), sub).body("").actions(actions)]
            }
            "cancel" => {
                let Some(id) = self.shot_id() else {
                    return Ok(vec![
                        Row::new(t("没有正在翻译的截图", "No screenshot translation in progress"), "")
                            .body(""),
                        self.home_link(),
                    ]);
                };
                let cancel = Action::new(t("确认取消", "Confirm cancellation"), move |app, ctx, _| {
                    // 用户确认期间旧截图可能已完成；只能取消打开确认页时那一条。
                    if app.shot_id().as_deref() == Some(id.as_str()) {
                        app.cancel_shot(ctx);
                    }
                    refresh(ctx);
                    Ok(())
                });
                vec![Row::new(
                    t("取消本次截图翻译", "Cancel screenshot translation"),
                    t("回车确认 · 不再交付或保存本次结果", "Enter to discard this request"),
                )
                .body(t(
                    "已经发送的文字无法撤回。只想收起窗口时请按 Esc。",
                    "Text already sent cannot be recalled. Press Esc to hide Wox instead.",
                ))
                .actions(vec![cancel, Action::go(t("继续查看", "Keep watching"), "/last")])]
            }
            "attach" => self.attachment(input),
            "terms" => self.glossary_page(text),
            "entry" | "sections" | "last" => {
                let rows = self.document_rows(input);
                if rows.is_empty() {
                    vec![Row::new(
                        t("没有可用的结果", "No result available"),
                        format!("{} · {}", self.retention(true), self.retention(false)),
                    )
                    .body(t("可在插件设置里调整保留方式。", "Change retention in the plugin settings."))
                    .actions(vec![Action::go(t("返回翻译", "Back to translation"), "")])]
                } else {
                    rows
                }
            }
            "history" | "recent" => self.history_page(page == "recent", text),
            "access" => self.access_page(c),
            "read" | "stop" | "start" => self.reading_page(page),
            "help" => self.help_page(input),
            _ => self.home_page(),
        })
    }

    fn history_page(&self, recent: bool, text: &str) -> Vec<Row> {
        const SIZE: usize = 30;
        let zh = self.settings.zh;
        let t = |cn, en| tr(zh, cn, en);
        let docs = if recent { &self.book.recent } else { &self.book.archive };
        let state = self.retention(recent);
        let filter = text.to_lowercase();
        let fold = filter.to_uppercase() != filter;
        let start = if recent { 0 } else { self.list_offset };
        let skip = if filter.is_empty() { start } else { 0 };
        let mut matched = skip;
        let mut more = false;
        let mut rows = Vec::new();
        // 搜索范围仍是全部历史，只为本页创建 WoxView 和持有全文的操作回调。
        for doc in docs.iter().skip(skip) {
            // 每次翻译只列一次：优先当前版，其次是最近的命中版本。局部候选只展示实改的段，
            // 不把它携带的旧整篇快照当作这次检索的结果。
            let matches = |s: &str| s.contains(&filter) || fold && s.to_lowercase().contains(&filter);
            let versions = std::iter::once(doc.active)
                .chain((0..doc.editions.len()).rev().filter(|i| *i != doc.active));
            let hit = versions.filter_map(|i| {
                let e = doc.editions.get(i)?;
                let section = if i == doc.active { None } else { e.range.or(e.applied_section) };
                let waiting = waiting_on_qualifier(&e.units);
                let (raw, translated, done) = if let Some(index) = section {
                    let u = e.units.get(index)?;
                    (u.source.clone(), u.text.clone(), !u.pending && !waiting)
                } else {
                    let done = e.complete() && !waiting;
                    let text = if done { e.target() } else { crate::pipeline::interrupted_text(e, zh) };
                    (e.source(), text, done)
                };
                let translated = if waiting {
                    t("限制条件未译完 · 续译后查看", "Pending conditions · Resume to read").to_owned()
                } else {
                    translated
                };
                let providers = e.translated_by(section);
                let provider = if providers.is_empty() { e.provider_name.clone() } else { providers.join(" + ") };
                (filter.is_empty() || matches(&raw) || matches(&translated) || matches(&provider)
                    || (done && section.is_none() && e.ambiguous && matches(&e.alternative)))
                    .then_some((i, e, section, raw, translated, done, provider))
            }).next();
            let Some((i, e, section, raw, translated, done, provider)) = hit else { continue };
            if matched < start {
                matched += 1;
                continue;
            }
            if rows.len() == SIZE {
                more = true;
                break;
            }
            let from = if e.from_ocr { "OCR · " } else { "" };
            let scope = section.and_then(|n| e.units[n].scope.as_deref()).unwrap_or(e);
            let mut meta =
                format!("{} · {provider} · {from}{} → {}", timestamp(doc.time), scope.from, scope.to);
            if i != doc.active {
                let label = section.map_or_else(|| t("非当前版", "Other version").to_owned(),
                    |n| format!("{} §{}", t("局部候选", "Alternative"), n + 1));
                meta = format!("{label} · {meta}");
            }
            if doc.editions.len() > 1 {
                meta.push_str(&format!(" · {}{}", t("版本数：", "Versions: "), doc.editions.len()));
            }
            let reading = if done && section.is_none() && !e.ambiguous {
                crate::text::reading_view(&e.units, zh)
            } else { None };
            let interpretations = if done && section.is_none() && e.ambiguous {
                Some(crate::text::alternatives(e, &translated, zh))
            } else { None };
            let visible = interpretations.as_ref().unwrap_or_else(|| reading.as_ref().map_or(&translated, |r| &r.preview));
            let target_hit = near_match(visible, &filter, fold);
            let raw_hit = near_match(&raw, &filter, fold);
            let title = if let Some(text) = &interpretations {
                brief(text, 170)
            } else if done {
                let summary = reading.as_ref().map_or(&translated, |r| &r.fresh);
                if target_hit.is_some() && !matches(&brief(summary, 170)) {
                    matched_brief(visible, target_hit, 170)
                } else {
                    brief(summary, 170)
                }
            } else {
                format!("{}{}", t("未完成 · ", "Incomplete · "), matched_brief(&raw, raw_hit, 100))
            };
            let sub = format!("{meta} · {}", matched_brief(&raw, raw_hit, 100));
            let mut actions = vec![if i == doc.active {
                Action::go(t("打开译本", "Open translation"), format!("/entry {}", doc.id))
            } else {
                Action::go(t("打开匹配版本", "Open matching version"), format!("/entry {} {}", doc.id, e.instance))
            }];
            if let Some(read) = &reading {
                actions.push(Action::copy(t("复制本屏新句", "Copy new text"), &read.fresh));
                actions.push(Action::copy(t("复制整屏 · 含重复部分", "Copy full text including overlap"), &translated));
            } else if interpretations.is_some() {
                actions.push(Action::copy(t("复制独立句译文", "Copy standalone reading"), &translated));
                if !e.alternative.is_empty() {
                    actions.push(Action::copy(t("复制接上句的完整译法", "Copy continued reading"), &e.alternative));
                }
            } else if done {
                actions.push(Action::copy(t("复制译文", "Copy translation"), &translated));
            }
            let sample = excerpt(visible);
            let mut shortened = sample.len() < visible.len();
            let mut body = match target_hit {
                Some(tail) if shortened && !matches(sample) => format!("…{}", excerpt(tail)),
                _ => sample.to_owned(),
            };
            if !done || self.settings.details {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(t("原文\n", "Source\n"));
                let sample = excerpt(&raw);
                shortened |= sample.len() < raw.len();
                body.push_str(sample);
            }
            if shortened {
                body.push_str(t("\n\n打开译本查看全文", "\n\nOpen the translation to read the full text"));
            }
            actions.push(Action::copy(t("复制原文", "Copy source"), raw));
            rows.push(
                Row::new(title, sub)
                    .body(body)
                    .actions(actions)
                    .card_buttons(0)
                    .score(2000 - rows.len() as i64),
            );
        }
        let range = format!("{}–{} · {state}", start + 1, start + rows.len());
        if more {
            rows.push(jump(t("下一页 · 更早的译文", "Next page · Older translations"), &range, start + SIZE).score(200));
        }
        if start > 0 {
            rows.push(jump(t("上一页 · 较新的译文", "Previous page · Newer translations"), &range, start.saturating_sub(SIZE)).score(190));
        }
        if !filter.is_empty() {
            let name = if rows.is_empty() {
                t("没有匹配的译文", "No matching translations")
            } else {
                t("清除筛选", "Clear filter")
            };
            rows.push(link(
                name,
                if recent { "/recent" } else { "/history" },
                text,
                &state,
                t("显示全部", "Show all"),
            ));
        } else if rows.is_empty() {
            let name = if recent {
                t("暂无最近译文", "No recent translations")
            } else {
                t("暂无历史记录", "No history yet")
            };
            rows.push(link(
                name,
                "",
                &state,
                t("可在插件设置里调整保留方式。", "Change retention in the plugin settings."),
                t("返回翻译", "Back to translation"),
            ));
            if recent && !self.book.archive.is_empty() {
                rows.push(self.open_page(t("查看历史记录", "View history"), "/history"));
            } else if !recent && !self.book.recent.is_empty() {
                rows.push(self.open_page(t("查看最近两次", "View recent translations"), "/recent"));
            }
        }
        if !recent
            && filter.is_empty()
            && (!docs.is_empty()
                || !self.book.recent.is_empty()
                || self.shot_id().is_some()
                || self.book.attachment.is_some())
        {
            let summary = t("清除本版全部历史和最近两次，取消待补框及进行中的截图翻译。不影响旧版记录、词表或连读前文。",
                "Clear all current history and recent results, cancel pending references and screenshot translation. Earlier records, glossaries and reading context stay intact.");
            let fields = vec![choice(
                "confirm",
                summary,
                &[
                    ("keep".into(), t("保留记录", "Keep records").into()),
                    ("clear".into(), t("确认清除", "Clear all").into()),
                ],
                "keep",
            )];
            let clear = Action::form(t("清除记录…", "Clear records…"), fields, |app, c, _, data| {
                if value(data, "confirm") == "clear" {
                    app.cancel_all(c);
                    app.book.clear(c)?;
                    app.go(c, "");
                }
                Ok(())
            });
            rows.push(
                Row::new(
                    t("管理本版历史", "Manage current history"),
                    format!("{state} · {}", t("回车查看清除选项", "Enter for clearing options")),
                )
                .body(summary)
                .actions(vec![clear, Action::go(t("返回翻译", "Back to translation"), "")])
                .card_buttons(0)
                .score(1),
            );
        }
        rows
    }

    fn source_name(&self, id: &str) -> String {
        self.settings.source(id).map_or_else(|| self.settings.missing_label(id), |src| src.site.clone())
    }

    fn target_names(&self) -> Vec<String> {
        if let Some(issue) = &self.settings.filter_issue {
            vec![issue.clone()]
        } else if self.settings.visible.is_empty() {
            vec![self.source_name(&self.settings.default_id)]
        } else {
            self.settings.visible.iter().map(|id| self.source_name(id)).collect()
        }
    }

    fn access_page(&self, c: &Context) -> Vec<Row> {
        let zh = self.settings.zh;
        let t = |cn, en| tr(zh, cn, en);
        let granted = self
            .settings
            .sources
            .iter()
            .filter(|s| self.book.ok(s))
            .map(|s| s.site.as_str())
            .collect::<Vec<_>>();
        let names = if granted.is_empty() {
            t("当前来源中暂无授权", "None of the current providers are authorized").to_owned()
        } else {
            granted.join("\n")
        };
        let summary = [
            names.as_str(),
            t("文字授权按来源分别管理。截图联动只发识别文字；直接翻译原图要逐张确认。",
              "Text sharing is separate for each provider. OCR sends only recognized text. Full images need individual confirmation."),
            t("撤回会结束连读、取消待补框和进行中的截图翻译。已经发出的内容无法撤回。",
              "Revoking ends reading and cancels pending references and screenshot translation. Sent content cannot be recalled."),
        ].join("\n\n");
        let revoke = Action::new(t("撤回全部文字授权…", "Revoke text permissions…"), {
            let summary = summary.clone();
            move |app, _, id| {
                let keep = Action::go(tr(zh, "保留授权", "Keep permissions"), "/access");
                let confirm = Action::new(tr(zh, "确认撤回", "Confirm revoke"), move |app, ctx, _| {
                    app.cancel_all(ctx);
                    app.book.revoke(ctx).map_err(|reason| format!("{} {reason}", tr(zh,
                        "已在本次运行中停止授权，撤回未能保存。", "Revoked in this session only. Could not save.")))?;
                    host::notice(ctx, tr(zh, "已撤回 · 下次发送前会询问", "Revoked. The next request will ask again."));
                    refresh(ctx);
                    Ok(())
                }).key("ctrl+enter");
                app.replace(Row::new(tr(zh, "撤回全部文字授权？", "Revoke all text permissions?"),
                    tr(zh, "回车保留 · Ctrl+Enter 撤回", "Enter keeps · Ctrl+Enter revokes"))
                    .body(&summary).actions(vec![keep, confirm]).id(id));
                Ok(())
            }
        });
        let reset = Action::new(t("恢复默认", "Reset"), |app, ctx, _| {
            app.catalog.use_default(ctx)?;
            app.go(ctx, "");
            Ok(())
        });
        let mut rows = vec![
            Row::new(
                t("文字发送授权", "Text sharing"),
                format!(
                    "{}{}",
                    t("回车管理授权 · 已授权来源：", "Enter to manage · Authorized providers: "),
                    granted.len()
                ),
            )
            .body(summary)
            .actions(vec![revoke])
            .card_buttons(1)
            .score(300),
            Row::new(
                t("恢复单一默认来源", "Reset provider filter"),
                self.source_name(&self.settings.default_id),
            )
            .body(format!(
                "{}{}",
                t(
                    "仅清空筛选，不改模型配置或授权。\n当前选择：\n",
                    "Clears filters only. Models and permissions are unchanged.\nCurrent selection:\n"
                ),
                self.target_names().join("\n")
            ))
            .actions(vec![reset])
            .score(if self.settings.filter_issue.is_some() { 325 } else { 200 }),
            link(
                t("选择来源", "Select providers"),
                "",
                t("返回翻译后按 Ctrl+F", "Return to translation and press Ctrl+F"),
                t(
                    "多选会把文字交给所选的每一家，选择会保留。",
                    "Selecting multiple providers sends the text to each. The selection is remembered.",
                ),
                t("返回翻译", "Back to translation"),
            ),
        ];
        // 查看授权只读取状态。按下某个服务的动作才请求 Wox 联网许可，并记下该服务的文字许可。
        let network_hosts = host::network_hosts(c, &self.settings.sources);
        for src in &self.settings.sources {
            let label = self.source_name(&src.id);
            if let Err(reason) = engine::validate(src, &self.settings) {
                rows.push(
                    link(
                        &label,
                        "",
                        t("来源不可用", "Unavailable provider"),
                        reason,
                        t("返回选择来源", "Return to provider selection"),
                    )
                    .score(80),
                );
                continue;
            }
            let allowed = self.book.ok(src);
            let connected = !src.model() || network_hosts.as_ref().is_some_and(|hosts|
                engine::host(src).is_ok_and(|h| hosts.contains(&h)));
            let network = if connected {
                t("主机联网：已允许", "Network: allowed")
            } else if network_hosts.is_none() {
                t("主机联网：无法读取许可", "Network: cannot read permissions")
            } else {
                t("主机联网：需向 Wox 申请", "Network: Wox permission required")
            };
            let sending = if allowed {
                t("文字：已允许", "Text: allowed")
            } else {
                t("文字：未允许", "Text: not allowed")
            };
            let sub = format!("{sending} · {network}");
            let body = t("仅授权此服务接收文字。不会发送当前内容，也不改变默认来源。图片仍须逐张确认。",
                "Allow this service to receive text. No content is sent now and the default stays unchanged. Each image still requires confirmation.");
            if allowed && connected {
                rows.push(link(&label, "", sub, body, t("返回翻译", "Back to translation")).score(90));
            } else {
                let source = src.clone();
                let name = if allowed {
                    t("申请主机联网权限", "Request network access")
                } else {
                    t("允许此来源接收文字", "Allow this provider to receive text")
                };
                let grant = Action::new(name, move |app, ctx, _| {
                    app.permit(ctx, std::slice::from_ref(&source))?;
                    refresh(ctx);
                    Ok(())
                });
                rows.push(Row::new(label, sub).body(body).actions(vec![grant]).card_buttons(1).score(90));
            }
        }
        rows
    }

    fn reading_page(&self, page: &str) -> Vec<Row> {
        let zh = self.settings.zh;
        let t = |cn, en| tr(zh, cn, en);
        let Some(lane) = &self.book.reading else {
            if page == "stop" {
                return vec![Row::new(t("当前没有连读", "Reading is off"), "").body(""), self.home_link()];
            }
            if self.settings.preferred_model(None).is_none() {
                return vec![Row::new(t("连读需要语言模型", "Reading needs a language model"),
                    t("请先在 LuxTranslate 设置中配置大模型", "Configure a model in LuxTranslate settings"))
                    .actions(vec![Action::go(t("查看来源", "View providers"), "/access")]), self.home_link()];
            }
            let begin = t("输入连读的第一句", "Enter the first sentence");
            let start = Action::form(
                begin,
                vec![field("line", t("第一句", "First sentence"), "", 3)],
                |app, c, _, data| {
                    if let Some(line) = data.get("line").filter(|s| !s.trim().is_empty()) {
                        app.go(c, &format!("/read /text {line}"));
                    }
                    Ok(())
                },
            );
            let first = Row::new(begin, format!("{} /read …", self.trigger))
                .body(t("回车输入原文，确认范围后开始。之后只向同一来源附上最近两条末尾的完整句，共至多 360 字符。",
                    "Press Enter to type and review sharing before starting. Up to 360 characters of complete sentences from the previous two texts go to the same provider."))
                .actions(vec![start]).score(300);
            let next = if self.last_saved().is_some() {
                link(
                    t("从上次结果开始", "Start from last translation"),
                    "/last",
                    t("打开译文，在操作菜单中开始连读", "Open the translation and start reading in Actions"),
                    "",
                    t("打开", "Open"),
                )
            } else {
                self.home_link()
            };
            return vec![first, next];
        };
        let session = lane.session.clone();
        let end = Action::new(t("结束连读", "End reading"), move |app, c, _| {
            if app.book.reading.as_ref().is_some_and(|r| r.session == session) {
                app.book.reading = None;
                app.go(c, "");
            } else {
                refresh(c);
            }
            Ok(())
        });
        let session = lane.session.clone();
        let reset = Action::new(t("另起一段", "New passage"), move |app, c, _| {
            if app.book.reading.as_ref().is_some_and(|r| r.session == session) {
                app.book.reset_reading();
            }
            refresh(c);
            Ok(())
        });
        let context = context_window(&lane.lines, "").references.join("\n\n");
        let info = [
            format!(
                "{}{}",
                t(
                    "只附在第一组 · 最多 360 字符 · 最近原文条数上限：",
                    "First group only · Up to 360 characters · Source limit: "
                ),
                lane.limit
            ),
            t(
                "结束会清除前文和临时词条；另起一段只清前文。",
                "Ending clears context and temporary terms. A new passage keeps the terms.",
            )
            .to_owned(),
            t(
                "可用前文（与下次原文重合的开头可能省略）",
                "Available context (overlap with the next text may be omitted)",
            )
            .to_owned(),
            if context.is_empty() {
                t("暂无完整句", "No complete sentences").to_owned()
            } else {
                context
            },
        ]
        .join("\n\n");
        let mut rows = vec![Row::new(
            t("连读中 · 回车结束", "Reading · Enter to end"),
            format!("{} · {} → {}", lane.label, lane.from, lane.to),
        )
        .body(info)
        .actions(vec![end, reset])
        .score(300)];
        for (i, line) in lane.lines.iter().enumerate() {
            let session = lane.session.clone();
            let id = line.id.clone();
            let remove = Action::new(t("移出前文", "Remove from context"), move |app, c, _| {
                if app
                    .book
                    .reading
                    .as_ref()
                    .is_some_and(|r| r.session == session && r.lines.iter().any(|v| v.id == id))
                {
                    app.book.remove_line(&id);
                }
                refresh(c);
                Ok(())
            });
            rows.push(
                Row::new(brief(&line.text, 170), t("移出前文，不删除译文", "Remove from context only"))
                    .body(&line.text)
                    .actions(vec![remove, Action::copy(t("复制原文", "Copy source"), &line.text)])
                    .score(200 + i as i64),
            );
        }
        rows.push(
            self.open_page(
                t("仅翻正文 · 不用词表或前文", "Just this text · No glossary or context"),
                "/once ",
            ),
        );
        rows.push(
            self.open_page(
                t("仅沿用作品词表 · 不带前文", "Work glossary only · No reading context"),
                "/book ",
            ),
        );
        rows.push(link(
            t("管理词表", "Glossary"),
            "/terms",
            format!("{}{}", t("本段临时词条：", "Temporary terms: "), lane.terms.len()),
            "",
            t("打开", "Open"),
        ));
        rows
    }

    fn help_page(&self, input: &Input) -> Vec<Row> {
        let zh = self.settings.zh;
        let t = |cn, en| tr(zh, cn, en);
        let trigger = &self.trigger;
        let mut mode = vec![];
        if !input.provider.is_empty() {
            mode.push(self.source_name(&input.provider));
        }
        if !input.to.is_empty() {
            let from = if input.from.is_empty() { "auto" } else { input.from.as_str() };
            mode.push(format!("{from} → {}", input.to));
        }
        let task = match input.mode.as_str() {
            "single" => t("仅发正文", "Text only"),
            "book" => t("只带作品词表", "Work glossary only"),
            "write" => t("对外表达", "Writing"),
            _ => "",
        };
        let manual = host::manual_copy(&self.platform);
        let copy_mode =
            if manual { t("手动复制", "Manual copy") } else { t("条件复制", "Conditional copy") };
        let copy_help = if manual {
            t(
                "/copy 在当前平台不自动写入，译完后按 Enter 手动复制。",
                "/copy does not write automatically on this platform. Press Enter to copy the result.",
            )
        } else {
            t("/copy 仅在平台支持条件写入、单源翻译完成且剪贴板未变时自动复制，否则请手动复制。",
              "/copy requires platform support for conditional writes, a finished single-provider translation and an unchanged clipboard. Otherwise, copy manually.")
        };
        let display = match input.display.as_str() {
            "bar" => t("展开预览", "Expanded preview"),
            "panel" => t("自适应预览", "Adaptive preview"),
            "copy" => copy_mode,
            _ => "",
        };
        if !task.is_empty() {
            mode.push(task.to_owned());
        }
        if !display.is_empty() {
            mode.push(display.to_owned());
        }
        if input.origin == "ocr" {
            mode.push(t("识别文字", "OCR text").to_owned());
        }
        let example = format!("{trigger} /pro /ja:zh 手紙");
        let (title, sub) = if mode.is_empty() {
            (format!("LuxTranslate {} · {}", env!("CARGO_PKG_VERSION"), commands(zh)), example.clone())
        } else {
            (t("继续输入原文", "Continue typing").to_owned(), mode.join(" · "))
        };
        let open = t("打开", "Open");
        let sharing = t("发送范围", "Sharing");
        let recent = t("最近两次", "Recent translations");
        let glossary = if self.book.book.is_empty() { t("未启用", "Off") } else { &self.book.book };
        let quick = format!("{}\n{trigger} /bar /text {{wox:selected_text}}\n\n{}\n{trigger} /bar /ocr\n\n{}",
            t("快捷查询示例", "Quick query example"), t("Screenshot OCR 交接前缀", "Screenshot OCR prefix"),
            t("两个前缀之后都是原文，不解析为命令。直接选图片则需另行确认整张上传。",
              "Both prefixes take literal text. File selections require separate consent to send the full image."));
        let mut overview = format!("{}\n\n{}", shortcuts(zh), scope(zh));
        if input.display == "copy" {
            overview.push_str(&format!("\n\n{copy_help}"));
        }
        ranked(vec![
            Row::new(title, sub).body(overview).actions(vec![
                Action::go(t("返回翻译", "Back to translation"), ""), Action::go(sharing, "/access")]),
            link(t("选来源或语言", "Provider or language"), "/microsoft ", "/microsoft · /youdao · /caiyun · /ja:zh",
                format!("{}\n\n{example}", t("Ctrl+F 选择来源。/microsoft /ja:zh 用微软日译中，不改变默认设置。",
                    "Choose providers with Ctrl+F. /microsoft /ja:zh uses Microsoft for Japanese to Chinese without changing defaults.")),
                t("用微软翻译", "Use Microsoft")),
            link(t("连读与词表", "Reading & glossary"), "/read", "/read · /once · /book · /terms",
                t("/read 管理前文，后接原文开始连读。/book 只带命中的作品词条。请用 Ctrl+F 选择一个已配置的模型。/once 只发正文；/terms 管理词表。",
                  "/read manages context; add text to start reading. /book includes matching work terms only. Select a configured model with Ctrl+F. /once sends text alone. /terms manages glossaries."), open),
            link(t("表达与显示", "Writing & display"), "/write ", "/write · /panel · /bar · /copy",
                format!("{}\n\n{copy_help}", t("/write 配合模型保留语气和承诺，普通来源只翻正文。/panel 自动适应内容，/bar 在 Wox 中展开。",
                  "/write uses a model to preserve tone and commitments. Other providers translate text only. /panel adapts to content and /bar expands in Wox.")),
                t("开始表达", "Start writing")),
            link(t("选词与截图", "Selection & screenshots"), "/access", "/text · /ocr", quick, sharing),
            link(t("回看与取消", "Review & cancel"), "/recent", "/last · /recent · /history · /hide · /cancel",
                t("/last 回看或跟进进度。/recent 看最近两次。/history 后可按原文、译文或来源筛选。Esc 或 /hide 收起窗口；/cancel 确认取消本次截图翻译。",
                  "/last reopens a result or shows progress. /recent lists the last two. Filter /history by source text, translation or provider. Esc or /hide hides Wox. /cancel asks before stopping a screenshot translation."), recent),
            link(t("展开译文", "Expanded translation"), "/bar ", t("在 Wox 内展开预览", "Expand the preview in Wox"), "", open),
            link(recent, "/recent", self.retention(true), "", open),
            link(t("翻译历史", "Translation history"), "/history", self.retention(false),
                t("在 /history 后输入原文、译文或来源名筛选。", "Filter after /history by source text, translation or provider."), open),
            link(t("作品词表", "Glossaries"), "/terms", glossary, "", open),
            link(t("来源与发送范围", "Providers & sharing"), "/access", scope(zh), "", open),
        ])
    }

    fn home_page(&self) -> Vec<Row> {
        let zh = self.settings.zh;
        let t = |cn, en| tr(zh, cn, en);
        let targets = self.target_names();
        let multi = targets.len() > 1;
        let has_shot = self.shot_id().is_some();
        let mut rows = vec![];
        if has_shot {
            rows.push(self.open_page(t("查看正在翻译的截图", "View ongoing translation"), "/last"));
        }
        // 即使用户只看结果行，也要提前知道会将同一段原文发给多家服务。
        let following = self.book.reading.as_ref().filter(|_| !self.catalog.outside_reading()
            && self.settings.filter_issue.is_none());
        let prompt = if let Some(reading) = following {
            format!("{}{}", t("连读中 · ", "Reading · "), reading.label)
        } else if multi {
            format!(
                "{}{}{}",
                t("原文将分别发送给 ", "Text goes to "),
                targets.len(),
                t(" 个来源 · Ctrl+F 调整", " providers · Ctrl+F to change")
            )
        } else {
            targets[0].clone()
        };
        let mut tools = vec![Action::go(t("仅翻正文", "Text only"), "/once ")];
        tools.extend([
            Action::go(t("开始连读", "Start reading"), "/read"),
            Action::go(t("对外表达", "Writing"), "/write "),
            Action::go(t("展开译文", "Expanded translation"), "/bar "),
            Action::go(t("发送范围", "Sharing"), "/access"),
            Action::go(commands(zh), "/help"),
        ]);
        let mut detail = Vec::new();
        if self.settings.filter_issue.is_some() {
            detail.push(targets[0].clone());
        } else if self.book.reading.is_some() && following.is_none() {
            detail.push(t("已切换来源，不附连读前文。退出本次查询后恢复连读。",
                "Provider changed. No reading context until you leave this query.").to_owned());
        }
        if multi {
            detail.push(targets.join("\n"));
            if following.is_some() {
                detail.push(
                    t(
                        "退出连读后，文字会分别发给以上来源。",
                        "Outside reading, each provider above receives the text.",
                    )
                    .to_owned(),
                );
            }
        }
        detail.push(scope(zh).to_owned());
        detail.push(t("Ctrl+F 选择来源", "Ctrl+F to choose providers").to_owned());
        rows.push(
            Row::new(t("输入文字，立即翻译", "Type to translate"), prompt)
                .body(detail.join("\n\n"))
                .actions(tools)
                .card_buttons(0),
        );
        if self.book.attachment.is_some() {
            rows.push(
                self.open_page(
                    t("待补上下文 · 查看或取消", "Pending reference · Review or cancel"),
                    "/attach",
                ),
            );
        }
        let open = t("打开", "Open");
        if has_shot {
            rows.push(self.open_page(t("取消本次截图翻译", "Cancel screenshot translation"), "/cancel"));
        } else if let Some(last) = self.last_saved() {
            rows.push(link(
                t("上一次翻译", "Last translation"),
                "/last",
                brief(&last.current().source(), 100),
                "",
                open,
            ));
        }
        if let Some(lane) = &self.book.reading {
            rows.push(link(
                t("连读中 · 管理前文与结束", "Reading · Context & stop"),
                "/read",
                &lane.label,
                "",
                open,
            ));
        }
        if !self.book.book.is_empty() {
            rows.push(link(t("作品词表", "Glossary"), "/terms", &self.book.book, "", open));
        }
        rows.push(link(commands(zh), "/help", format!("{} /help", self.trigger), shortcuts(zh), open));
        ranked(rows)
    }
}
