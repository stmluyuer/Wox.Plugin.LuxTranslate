use super::Focus;
use crate::{
    domain::{tr, Edition, Request, Source},
    engine, host, native::Lookup,
    revisions::scope_of,
    runtime::Single,
    text::{byte_at, len16, select_occurrence, word_occurrences, Occurrence},
    ui::{choice, field, value, Action, Outcome, Row, Surface, Values},
    view, App,
};
use serde_json::Value;
use wox_plugin::Context;

pub struct Study {
    focus: Focus,
    service: String,
    context: String,
    word: Option<(String, String)>,
    word_only: bool,
}

fn selected(e: &Edition, section: Option<usize>, zh: bool) -> Result<(String, String), String> {
    if let Some(index) = section {
        let unit =
            e.units.get(index).ok_or(tr(zh, "该段已更改，请重新打开。", "Section changed. Reopen it."))?;
        Ok((unit.source.clone(), unit.text.clone()))
    } else {
        Ok((e.source(), e.target()))
    }
}

fn word_label(hit: &Occurrence) -> String {
    let sentence = &hit.sentence;
    let before = hit.offset.saturating_sub(20);
    let Some(at) = byte_at(sentence, hit.offset) else {
        return hit.word.clone();
    };
    let after = &sentence[at + hit.word.len()..];
    // 只为标签裁剪左右文。落在代理对中间时往词的方向收一个码元。
    let left = byte_at(sentence, before).or_else(|| byte_at(sentence, before + 1)).unwrap_or(at);
    let right = byte_at(after, 24).or_else(|| byte_at(after, 23)).unwrap_or(after.len());
    format!("{} · {}【{}】{}", hit.word, &sentence[left..at], hit.word, &after[..right])
}

fn choose_word(
    source: &str,
    values: &Values,
    words: &[(usize, String)],
    zh: bool,
) -> Result<Occurrence, String> {
    let bad = tr(
        zh,
        "请选择该处原词或同一句内的短语，不含代码和占位符。",
        "Choose the occurrence or a phrase within one sentence, without code or markers.",
    );
    let start = value(values, "word").strip_prefix("at:").and_then(|s| s.parse::<usize>().ok());
    let hit = words.iter().find(|(at, _)| Some(*at) == start);
    let phrase = value(values, "phrase");
    let (at, word) = if phrase.is_empty() {
        let (at, word) = hit.ok_or(tr(zh, "请选择原词。", "Choose a word."))?;
        (*at, word.as_str())
    } else {
        let mut first = source.find(phrase).ok_or(bad)?;
        if Some(first) != source.rfind(phrase) {
            let repeated = tr(
                zh,
                "短语出现多次，请先选中该处的一个词。",
                "Select a word within the intended occurrence.",
            );
            let anchor = hit.and_then(|(at, _)| byte_at(source, *at)).ok_or(repeated)?;
            // 找最后一个不晚于锚点开始的短语，包含重叠匹配；不允许切到附近的另一处。
            let mut end = anchor.saturating_add(phrase.len()).min(source.len());
            while !source.is_char_boundary(end) {
                end -= 1;
            }
            first = source[..end].rfind(phrase).filter(|&i| i + phrase.len() > anchor).ok_or(repeated)?;
        }
        (len16(&source[..first]), phrase)
    };
    select_occurrence(source, at, word).ok_or_else(|| bad.to_owned())
}

// 表单只保存展示过的来源身份，不捕获模型行中的密钥。提交时仍需核对当前配置。
fn recipients(sources: &[&Source], label: &str) -> (Value, Vec<(String, String)>) {
    let labels: Vec<_> = sources.iter().map(|p| (p.id.clone(), p.site.clone())).collect();
    let identities = sources.iter().map(|p| (p.id.clone(), p.origin.clone())).collect();
    (choice("provider", label, &labels, &labels[0].0), identities)
}

// 全文可以由不同方向的局部修订组成。词的起点与 Wox 共用 UTF-16 偏移，
// 每段前的换行和缩进也占位置，不能按字节或先搜索同名词。
fn word_scope<'a>(e: &'a Edition, section: Option<usize>, at: usize) -> &'a Edition {
    let unit = if let Some(i) = section {
        e.units.get(i)
    } else {
        let mut end = 0;
        e.units.iter().find(|u| {
            end += len16(&u.before) + len16(&u.source);
            at < end
        })
    };
    unit.and_then(|u| u.scope.as_deref()).unwrap_or(e)
}

fn word_request(hit: Occurrence, scope: &Edition, model: bool) -> Request {
    let from = if scope.from == "auto"
        && crate::text::re!(r"^\p{Han}+$").is_match(&hit.word)
        && crate::text::re!(r"[\p{Hiragana}\p{Katakana}]").is_match(&hit.sentence)
    {
        // “手紙”单独看像中文，已有原句中的假名足以确定日语读音。
        "ja".into()
    } else {
        scope.from.clone()
    };
    Request {
        text: hit.word,
        from,
        to: scope.to.clone(),
        task: if model { "word" } else { "translate" }.into(),
        purpose: "word".into(),
        references: if model { vec![hit.sentence.to_string()] } else { Vec::new() },
        word_offset: model.then_some(hit.offset),
        ..Request::default()
    }
}

impl App {
    pub fn study_actions(&self, f: &Focus, raw: &str) -> Vec<Action> {
        let zh = self.settings.zh;
        let mut available: Vec<_> = self.settings.sources.iter()
            .filter(|p| engine::validate(p, &self.settings).is_ok())
            .collect();
        if let Ok((_, e)) = self.focused(f) {
            let scope = scope_of(e, f.section);
            available.sort_by_key(|p| p.origin != scope.origin);
        }
        let models: Vec<_> = available.iter().copied().filter(|p| p.model()).collect();
        let mut actions = Vec::new();
        let words: Vec<_> = word_occurrences(raw).into_iter().take(160).collect();
        if !words.is_empty() && !available.is_empty() {
            let labels: Vec<_> =
                words.iter().map(|hit| (format!("at:{}", hit.start), word_label(hit))).collect();
            let anchors = words.into_iter().map(|hit| (hit.start, hit.word)).collect::<Vec<_>>();
            let (provider, allowed) = recipients(
                &available,
                tr(
                    zh,
                    "普通源只收所选词，模型另收所在句",
                    "Word only · Models also receive the sentence",
                ),
            );
            let fields = vec![
                choice("word", tr(zh, "选择原词所在位置", "Select an occurrence"), &labels, &labels[0].0),
                field("phrase", tr(zh, "或输入原文短语", "Or type a phrase from the source"), "", 1),
                provider,
            ];
            let focus = f.clone();
            actions.push(Action::form(
                tr(zh, "查词 · 选择词语和来源", "Look up · Choose word and provider"),
                fields,
                move |app, c, id, values| app.analyze(c, id, &focus, values, &allowed, Some(&anchors)),
            ));
        }
        if models.is_empty() {
            actions.push(Action::new(tr(zh, "核对 / 解读 · 需配置通用语言模型", "Review / explain · General LLM needed"),
                move |_, c, _| {
                    host::notice(c, tr(zh, "在 LuxTranslate 设置的大模型表格中添加通用语言模型。精译不等于独立核对。",
                        "Add a general LLM in LuxTranslate settings. A second translation is not a review."));
                    Ok(())
                }));
        } else {
            let (provider, allowed) = recipients(&models, tr(zh, "在线解读服务", "Analysis service"));
            let tasks = [
                (
                    "review".to_owned(),
                    tr(zh, "核对：所选原文 + 候选译文", "Review: selected source + translation").to_owned(),
                ),
                ("explain".to_owned(), tr(zh, "解读：只发所选原文", "Explain: selected source").to_owned()),
            ];
            let fields = vec![
                provider,
                choice("task", tr(zh, "发送范围", "Send"), &tasks, "review"),
                field("ref", tr(zh, "另附参考文字（可留空）", "Optional additional context"), "", 3),
            ];
            let focus = f.clone();
            actions.push(Action::form(
                tr(zh, "语义核对 / 解读 · 选择发送内容", "Review / explain · Choose what to send"),
                fields,
                move |app, c, id, values| app.analyze(c, id, &focus, values, &allowed, None),
            ));
        }
        actions
    }

    fn analyze(
        &mut self,
        c: &Context,
        id: &str,
        f: &Focus,
        values: &Values,
        allowed: &[(String, String)],
        words: Option<&[(usize, String)]>,
    ) -> Outcome {
        let zh = self.settings.zh;
        let unavailable = tr(zh, "接收方已失效，请重新选择。", "Recipient unavailable. Choose again.");
        let provider_id = values.get("provider").ok_or(unavailable)?;
        let settings = self.catalog.load(c)?;
        let provider = settings
            .source(provider_id)
            .filter(|p| allowed.iter().any(|(key, origin)| key == provider_id && *origin == p.origin))
            .ok_or(unavailable)?;
        let (_, edition) = self.focused(f)?;
        let (source, translation) = selected(edition, f.section, zh)?;
        let request = if let Some(choices) = words {
            let hit = choose_word(&source, values, choices, zh)?;
            let scope = word_scope(edition, f.section, hit.start);
            word_request(hit, scope, provider.model())
        } else {
            let scope = scope_of(edition, f.section);
            let task = value(values, "task");
            if !provider.model() || !matches!(task, "review" | "explain") {
                return Err(
                    tr(zh, "请选择解读服务和发送范围。", "Choose an analysis service and scope.").into()
                );
            }
            if task == "review" && translation.trim().is_empty() {
                return Err(tr(zh, "暂无可核对的译文。", "No translation to review.").into());
            }
            // 审阅不继承术语表、前文或旧参考；只附表单明确填写的材料。
            let reference = value(values, "ref");
            Request {
                text: source,
                from: scope.from,
                to: scope.to,
                task: task.into(),
                references: if reference.is_empty() { Vec::new() } else { vec![reference.into()] },
                candidate: if task == "review" { translation } else { String::new() },
                ..Request::default()
            }
        };
        let once = self.permit_once(c, provider)?;
        let study = Study {
            focus: f.clone(),
            service: provider.site.clone(),
            word_only: words.is_some() && !provider.model(),
            context: request.references.first().filter(|_| words.is_some()).unwrap_or(&request.text).clone(),
            word: words.is_some().then(|| (request.text.clone(), request.from.clone())),
        };
        let loading = Row::new(tr(zh, "结合所选内容查询…", "Looking up the selected text…"), &study.service)
            .id(id)
            .loading(&request.text, "");
        if !self.replace(loading) {
            return Ok(());
        }
        self.start_single(c, id, provider, request, Single::Study(study), Some(once))
    }

    pub fn study_done(&mut self, id: &str, study: Study, result: Result<String, String>) {
        let zh = self.settings.zh;
        let focus = study.focus;
        let back = Action::new(tr(zh, "返回译文", "Back to translation"), move |app, _, id| {
            app.repaint(id, &focus)
        });
        let row = match result {
            Ok(answer) => {
                let mut actions = vec![Action::copy(tr(zh, "复制查询结果", "Copy answer"), &answer), back];
                if let Some((word, lang)) = study.word.filter(|_| self.settings.speech) {
                    actions.push(Action::new(tr(zh, "朗读原词", "Read word aloud"), move |app, c, _| {
                        app.speak(c, &word, &lang)
                    }));
                }
                let task = if study.word_only {
                    tr(zh, "单词直译", "Word only")
                } else {
                    tr(zh, "按需解读", "Analysis")
                };
                Row::new(view::brief(&answer, 170), format!("{} · {task}", study.service))
                    .body(format!("{answer}\n\n{}", study.context))
                    .actions(actions)
            }
            Err(reason) => Row::new(reason, study.service).body(study.context).actions(vec![back]),
        };
        self.replace(row.id(id));
    }

    pub fn lookup(&mut self, c: &Context, id: &str, f: &Focus, hit: Occurrence) -> Outcome {
        let Some(Surface::Panel(panel, state)) = self.rows.get(id).map(|r| &r.surface) else {
            return Ok(());
        };
        let ticket = state.lookup_id();
        let unavailable = tr(self.settings.zh, "当前无法查词。", "Lookup unavailable.");
        let prepared = (|| -> Result<_, String> {
            if panel.lookup == Lookup::Off {
                return Err(unavailable.into());
            }
            let (_, edition) = self.focused(f)?;
            let (source, _) = selected(edition, f.section, self.settings.zh)?;
            if source != panel.raw {
                return Err(unavailable.into());
            }
            let scope = word_scope(edition, f.section, hit.start);
            // 直接点词仅适用于同站且已授权的正文；其他来源必须在选词后单独确认。
            let provider = self
                .settings
                .source(&panel.lookup_id)
                .filter(|p| p.origin == panel.lookup_origin)
                .filter(|p| panel.lookup == Lookup::Confirm || p.origin == scope.origin && self.book.ok(p))
                .ok_or(unavailable)?;
            let current = select_occurrence(&source, hit.start, &hit.word)
                .filter(|h| h.offset == hit.offset && h.sentence == hit.sentence)
                .ok_or(unavailable)?;
            let mut request = word_request(current, scope, provider.model());
            request.purpose = "inline_word".into();
            Ok((provider.clone(), request, panel.lookup))
        })();
        match prepared {
            Ok((provider, request, mode)) => {
                let once = if mode == Lookup::Confirm {
                    match self.permit_once(c, &provider) {
                        Ok(permit) => Some(permit),
                        Err(reason) => {
                            self.lookup_done(id, ticket, Err(reason));
                            return Ok(());
                        }
                    }
                } else {
                    None
                };
                self.redraw(id);
                self.start_single(c, id, &provider, request, Single::Lookup(ticket), once)
            }
            Err(reason) => {
                self.lookup_done(id, ticket, Err(reason));
                Ok(())
            }
        }
    }

    pub fn lookup_done(&mut self, id: &str, ticket: u64, result: Result<String, String>) {
        let Some(Surface::Panel(_, state)) = self.rows.get_mut(id).map(|r| &mut r.surface) else {
            return;
        };
        let (text, error) = match result {
            Ok(text) => (text, String::new()),
            Err(error) => (String::new(), error),
        };
        // 调度器校验行与文档；同一文档内用户还可能已改选另一个词。
        if state.finish_lookup(ticket, text, error) {
            self.redraw(id);
        }
    }
}
