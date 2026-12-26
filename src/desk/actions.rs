use super::change::refs;
use super::*;
use crate::{commands, view};

fn edit_action(label: &str, f: &Focus, edit: Edit) -> Action {
    let focus = f.clone();
    Action::new(label, move |app, c, id| app.revise(c, id, &focus, edit.clone()))
}

impl App {
    pub(super) fn primary_model(&self, scope: &Edition) -> String {
        self.settings
            .source(&scope.owner)
            .filter(|p| p.model())
            .map_or_else(|| "index9".to_owned(), |p| p.id.clone())
    }
    pub(super) fn note_provider(&self, scope: &Edition) -> String {
        if self.settings.source("index35").is_some_and(|p| p.origin == scope.origin) {
            "index35".into()
        } else {
            self.primary_model(scope)
        }
    }

    pub(super) fn result_actions(
        &self,
        d: &Entry,
        f: &Focus,
        e: &Edition,
        scope: &Edition,
        basis: &revisions::Basis,
        raw: &str,
        target: &str,
        done: bool,
        copy: &str,
        with_reading: bool,
        interpretation: bool,
    ) -> Vec<Action> {
        let zh = self.settings.zh;
        let t = |cn: &'static str, en: &'static str| tr(zh, cn, en);
        let section = f.section;
        let candidate = f.index(d) != Some(d.active);
        let automatic = section.is_none() && e.code.as_ref().is_some_and(|m| !m.manual());
        let mut out = Vec::new();
        let route = |label: &str, page: &str| Action::go(label, format!("/{page} {}", d.id));
        let at = f.placement(d, e);
        let active_at = at.as_ref().map(|p| p.start);
        let entry = d.id.clone();
        let back = Action::new(t("回到采用的版本", "Back to active version"), move |app, _, id| {
            app.show_active(id, &entry, active_at)
        })
        .named("back");
        if !done {
            out.push(
                edit_action(
                    t("继续 · 只翻未完成的部分", "Resume unfinished parts"),
                    f,
                    Edit { retry: true, ..Edit::default() },
                )
                .named("retry"),
            );
            if section.is_none() && scope.context_kind == "reading" && !basis.references.is_empty() {
                out.push(edit_action(
                    t("不带前文续译 · 保持连读", "Resume without context · Keep reading"),
                    f,
                    Edit { retry: true, references: Some(vec![]), ..Edit::default() },
                ).named("without"));
            }
            let completed = pipeline::parts_text(e);
            if !pipeline::waiting_on_qualifier(&e.units) && !completed.trim().is_empty() {
                out.push(Action::copy(t("仅复制已完成部分", "Copy completed parts only"), completed));
            }
        } else {
            let copy_label = if interpretation {
                t("复制独立句译文", "Copy standalone reading")
            } else if with_reading {
                t("复制本屏新句", "Copy new text")
            } else if section.is_some() {
                t("复制此段", "Copy section")
            } else {
                t("复制译文", "Copy translation")
            };
            out.push(Action::copy(copy_label, copy));
            if with_reading && !interpretation {
                out.push(Action::copy(
                    t("复制整屏 · 含重复部分", "Copy full text including overlap"),
                    target,
                ));
            }
            if interpretation && !e.alternative.is_empty() {
                out.push(Action::copy(t("复制接上句的完整译法", "Copy continued reading"), &e.alternative));
            }
            if !candidate
                && section.is_none()
                && scope.context_kind == "reading"
                && !scope.references.is_empty()
            {
                out.push(
                    edit_action(
                        t("不带前文重译 · 不退出连读", "Translate without context · Keep reading"),
                        f,
                        Edit { references: Some(vec![]), ..Edit::default() },
                    )
                    .named("without"),
                );
            }
            if candidate {
                if f.matches_range(e) && (section.is_none() || at.as_ref().is_some_and(|a| !a.applied)) {
                    let focus = f.clone();
                    let label = if section.is_some() {
                        t("采用此版 · 仅改选段", "Adopt this section")
                    } else {
                        t("采用此版 · 整篇", "Adopt whole version")
                    };
                    out.push(
                        Action::new(label, move |app, c, id| app.adopt(c, id, &focus, None, false))
                            .key("ctrl+enter")
                            .named("adopt"),
                    );
                }
                out.push(back.clone());
                if e.applied_section.is_some() && e.complete() && f.matches_range(e) {
                    let focus = f.clone();
                    out.push(Action::new(
                        t("查看当时的整篇版本", "View whole snapshot"),
                        move |app, _, id| {
                            let (_, snapshot) = app.focused(&focus)?;
                            if !snapshot.complete() || !focus.matches_range(snapshot) {
                                return Err(app.expired());
                            }
                            let whole = snapshot.target();
                            let pick = focus.clone();
                            let restore = Action::new(
                                tr(zh, "恢复当时整篇", "Restore entire snapshot"),
                                move |app, c, id| app.adopt(c, id, &pick, None, true),
                            );
                            let row = Row::new(
                                tr(zh, "采用将替换全文", "Restore replaces the whole translation"),
                                info(snapshot),
                            )
                            .body(&whole)
                            .id(id)
                            .actions(vec![
                                back.clone(),
                                Action::copy(tr(zh, "复制整篇", "Copy snapshot"), whole),
                                restore,
                            ]);
                            app.replace(row);
                            Ok(())
                        },
                    ));
                }
            } else if e.unchanged {
                out.push(back);
            } else if !d.prior.is_empty()
                && section.is_none_or(|i| revisions::prior_section(d, i, "").is_some())
            {
                let focus = f.clone();
                let label = if section.is_some() {
                    t("撤回本段采用", "Undo this section")
                } else {
                    t("撤回上次采用", "Undo adoption")
                };
                out.push(Action::new(label, move |app, c, id| app.undo(c, id, &focus)).named("undo"));
            }
            if let Some(note @ (ModeNote::PlainBook | ModeNote::PlainWrite)) = e.mode_note.filter(|_| section.is_none()) {
                let use_book = note == ModeNote::PlainBook;
                let label = if use_book {
                    t("使用当前作品词条重译 · 9B", "Use active glossary · 9B")
                } else {
                    t("按对外表达重译 · 9B", "Rewrite for sending · 9B")
                };
                out.push(edit_action(label, f, Edit {
                    provider: Some("index9".into()), use_book, ..Edit::default()
                }));
            }
            if automatic {
                out.push(edit_action(
                    t("按普通文本重译", "Retranslate as plain text"),
                    f,
                    Edit { plain: true, ..Edit::default() },
                ));
            } else if section.is_none() {
                if let Some(words) = pipeline::fixed_name(e) {
                    let label = format!("{} → {}", t("翻译名称", "Translate name"), scope.provider_name);
                    out.push(edit_action(
                        &label,
                        f,
                        Edit {
                            provider: Some(scope.owner.clone()),
                            fixed_name: Some(words),
                            strip_extras: true,
                            ..Edit::default()
                        },
                    ));
                }
            }
            let label = if !basis.detail.is_empty() {
                t("附本条用途精译 · 35B", "Refine with item description · 35B")
            } else if !basis.references.is_empty()
                && self.settings.source("index35").is_some_and(|p| p.origin == scope.origin)
            {
                t("带参考精译 · 35B", "Refine with context · 35B")
            } else if basis.unavailable {
                t("缺少原参考 · 精译此处 · 35B", "Missing context · Refine · 35B")
            } else {
                t("精译此处 · 哔哩哔哩 35B", "Refine · Bilibili 35B")
            };
            out.push(
                edit_action(label, f, Edit { provider: Some("index35".into()), ..Edit::default() })
                    .key("ctrl+j")
                    .named("refine"),
            );
        }
        if section.is_none()
            && !pipeline::waiting_on_qualifier(&e.units)
            && e.units.iter().filter(|u| !u.source.trim().is_empty()).count() > 1
        {
            let label = t("逐句对照 / 局部精译", "Compare and refine sections");
            out.push(if candidate {
                Action::go(label, format!("/sections {} 0 {}", d.id, f.identity))
            } else {
                route(label, "sections")
            });
        }
        let models: Vec<_> = self
            .settings
            .sources
            .iter()
            .filter(|s| s.model())
            .map(|s| (s.id.clone(), s.site.clone()))
            .collect();
        let all: Vec<_> =
            self.settings.sources.iter().map(|s| (s.id.clone(), s.site.clone())).collect();
        let primary = self.primary_model(scope);
        let mut next = basis.references.clone();
        if !basis.detail.is_empty() {
            next.push(basis.detail.clone());
        }
        let reference = next.join("\n");
        let short = view::brief(raw, 28);
        let note = if zh {
            format!("补给「{short}」· 留空移除")
        } else {
            format!("Reference for “{short}” · clear to remove")
        };
        // 历史不落盘 PID。显式开启或接回时才用唤起 Wox 前的快照，不在重译回调里重新取值。
        let reading_pid = if d.source_pid > 0 {
            d.source_pid
        } else if self.query.context_data.contains_key("luxCapture") {
            0
        } else {
            i64::from(self.query.env.active_window_pid)
        };
        if e.paused && section.is_none() {
            if let Some(lane) = self.book.reading.as_ref().filter(|r| r.origin == e.origin) {
                let window = text::context_window(&lane.lines, raw);
                let references = window.references.join("\n");
                let session = lane.session.clone();
                let focus = f.clone();
                let owner = lane.owner.clone();
                let source = lane.from.clone();
                let target = lane.to.clone();
                out.push(Action::form(
                    t("接回上段 · 带前文重译", "Resume reading with context"),
                    vec![
                        field(
                            "lines",
                            t("引用这些原文，恢复连读", "Resume with these references"),
                            &references,
                            4,
                        ),
                        choice(
                            "service",
                            t("发送给", "Send to"),
                            &[(owner.clone(), lane.label.clone())],
                            &owner,
                        ),
                    ],
                    move |app, c, id, v| {
                        // 未改动的前文仍属于原会话，不能让表单把它变成永久手填参考。
                        let input = value(v, "lines");
                        let (references, lines) = if input.trim() == references.trim() {
                            (window.references.clone(), window.used.clone())
                        } else {
                            (refs(input), Vec::new())
                        };
                        app.revise(
                            c,
                            id,
                            &focus,
                            Edit {
                                resume: Some((Link { session: session.clone(), lines }, reading_pid)),
                                provider: Some(owner.clone()),
                                from: Some(source.clone()),
                                to: Some(target.clone()),
                                references: Some(references),
                                ..Edit::default()
                            },
                        )
                    },
                ));
            }
        }
        let focus = f.clone();
        out.push(
            Action::form(
                t("补上下文 · 只重译此处", "Add context · Revise selection"),
                vec![
                    field("reference", &note, &reference, 4),
                    choice(
                        "destination",
                        t("原文和参考发给", "Send source and reference to"),
                        &models,
                        &primary,
                    ),
                ],
                move |app, c, id, v| {
                    app.revise(
                        c,
                        id,
                        &focus,
                        Edit {
                            provider: Some(value(v, "destination").into()),
                            references: Some(refs(value(v, "reference"))),
                            ..Edit::default()
                        },
                    )
                },
            )
            .key("ctrl+g"),
        );
        if primary != "index35" {
            let focus = f.clone();
            out.push(
                Action::form(
                    t("带说明精译 · 仅请求 35B", "Refine with a note · Only 35B"),
                    vec![field("reference", &note, &reference, 4)],
                    move |app, c, id, v| {
                        app.revise(
                            c,
                            id,
                            &focus,
                            Edit {
                                provider: Some("index35".into()),
                                references: Some(refs(value(v, "reference"))),
                                ..Edit::default()
                            },
                        )
                    },
                )
                .key("ctrl+shift+g"),
            );
        }
        let focus = f.clone();
        out.push(
            Action::new(
                t("再框一条作参考 · Screenshot OCR", "Capture reference · Screenshot OCR"),
                move |app, c, _| app.capture_reference(c, &focus),
            )
            .named("capture"),
        );
        if let Some(previous) = self.book.recent.iter().find(|other| other.id != d.id) {
            let other = previous.current().source();
            let other_focus = Focus::new(previous, previous.active, None);
            let focus = f.clone();
            let here = raw.to_owned();
            out.push(Action::form(
                t("引用另一条 · 不改动它", "Use another result as context"),
                vec![
                    choice(
                        "where",
                        t("哪一条是待译原文？", "Which source to translate?"),
                        &[
                            ("this".into(), format!("{}{}", t("本条：", "This: "), view::brief(raw, 50))),
                            (
                                "other".into(),
                                format!("{}{}", t("另一条：", "Other: "), view::brief(&other, 50)),
                            ),
                        ],
                        "this",
                    ),
                    choice(
                        "destination",
                        t("只发这两处原文给", "Send only these two texts to"),
                        &models,
                        &primary,
                    ),
                    field("reference", t("另一条原文 · 可删减", "Other source · edit as needed"), &other, 4),
                ],
                move |app, c, id, v| {
                    let swapped = value(v, "where") == "other";
                    let body = value(v, "reference");
                    app.revise(
                        c,
                        id,
                        if swapped { &other_focus } else { &focus },
                        Edit {
                            text: swapped.then(|| body.to_owned()),
                            references: Some(refs(if swapped { &here } else { body })),
                            provider: Some(value(v, "destination").into()),
                            strip_extras: true,
                            ..Edit::default()
                        },
                    )
                },
            ));
        }
        let focus = f.clone();
        let base = self.settings.source(&scope.owner).map_or(primary.as_str(), |p| p.id.as_str());
        out.push(Action::form(
            t("纠正原文 / 调整语气", "Edit source / tone"),
            vec![
                field("source", t("只改译本，不覆盖 OCR 记录", "Does not change the OCR record"), raw, 4),
                field("tone", t("语气（可选）", "Tone (optional)"), &scope.tone, 1),
                choice("destination", t("在线来源", "Provider"), &all, base),
            ],
            move |app, c, id, v| {
                app.revise(
                    c,
                    id,
                    &focus,
                    Edit {
                        text: Some(v.get("source").cloned().unwrap_or_default()),
                        provider: Some(value(v, "destination").into()),
                        tone: Some(value(v, "tone").into()),
                        ..Edit::default()
                    },
                )
            },
        ));
        if let Some(next) =
            section.and_then(|i| e.units.get(i + 1)).filter(|u| done && !u.fixed && !u.pending)
        {
            let focus = f.clone();
            out.push(Action::form(
                t("与下一句合译 · 查看范围", "Combine with next sentence"),
                vec![
                    field(
                        "combined",
                        t("仅合译这两句", "Both sentences"),
                        &format!("{raw}{}{}", next.before, next.source),
                        5,
                    ),
                    choice("destination", t("在线来源", "Provider"), &models, &primary),
                ],
                move |app, c, id, v| {
                    app.revise(
                        c,
                        id,
                        &focus,
                        Edit {
                            provider: Some(value(v, "destination").into()),
                            text: Some(value(v, "combined").into()),
                            merge_next: true,
                            ..Edit::default()
                        },
                    )
                },
            ));
        }
        let mut direction = vec![
            choice("from", t("原文", "From"), &languages(zh, true), &scope.from),
            choice("to", t("译为", "To"), &languages(zh, false), &scope.to),
        ];
        if self.book.reading.is_some() {
            direction.push(choice(
                "keep",
                t("作用范围", "Apply to"),
                &[
                    ("this".into(), t("仅这次", "Once").into()),
                    ("read".into(), t("当前连读", "Reading session").into()),
                ],
                "this",
            ));
        }
        let focus = f.clone();
        out.push(Action::form(
            t("调整翻译方向", "Change direction"),
            direction,
            move |app, c, id, v| {
                let (from, to) = (value(v, "from"), value(v, "to"));
                if !commands::LANGUAGES.contains(&from) || !commands::language(to) {
                    return Err(tr(zh, "请选择语言", "Select language").into());
                }
                app.revise(
                    c,
                    id,
                    &focus,
                    Edit {
                        from: Some(from.into()),
                        to: Some(to.into()),
                        use_new_scope: value(v, "keep") == "read",
                        ..Edit::default()
                    },
                )
            },
        ));
        out.push(Action::copy(t("复制原文", "Copy source"), raw));
        let paths = text::copyable_locations(raw);
        if let [path] = paths.as_slice() {
            out.push(Action::copy(t("复制路径或链接", "Copy path or link"), path));
        } else if !paths.is_empty() {
            let items: Vec<_> = paths.iter().map(|p| (p.clone(), p.clone())).collect();
            out.push(Action::form(
                t("复制路径或链接", "Copy path or link"),
                vec![choice("path", t("选择路径或链接", "Choose path or link"), &items, &paths[0])],
                move |_, c, _, v| {
                    let path = v.get("path").filter(|p| paths.contains(*p))
                        .ok_or(tr(zh, "请选择路径或链接", "Choose a path or link"))?;
                    host::copy(c, path);
                    Ok(())
                },
            ));
        }
        if done {
            out.push(Action::copy(t("复制双语对照", "Copy bilingual text"), format!("{raw}\n\n{target}")));
            if self.settings.speech {
                for (label, value, lang) in [
                    (t("朗读译文", "Read translation"), target, &scope.to),
                    (t("朗读原文", "Read source"), raw, &scope.from),
                ] {
                    let (value, lang) = (value.to_owned(), lang.clone());
                    out.push(Action::new(label, move |app, c, _| app.speak(c, &value, &lang)));
                }
                out.push(Action::new(t("停止朗读", "Stop reading aloud"), |app, c, _| {
                    app.stop_voice(c);
                    Ok(())
                }));
            }
            out.extend(self.study_actions(f, raw));
            let model = self.settings.source(&primary);
            out.extend(self.term_actions(f, raw, target, model.filter(|p| p.origin != scope.origin)));
            out.push(Action::go(t("管理作品词表", "Manage glossary"), "/terms"));
            let plain = self.settings.source(&scope.owner).is_some_and(|p| !p.model());
            if let Some(p) = model.filter(|p| section.is_none() && (p.origin == scope.origin || plain)) {
                let focus = f.clone();
                let owner = p.id.clone();
                let origin = p.origin.clone();
                let label = p.name.clone();
                out.push(Action::form(
                    if p.origin == scope.origin {
                        t("从这里连读", "Start continuous reading")
                    } else {
                        t("从这里连读 · 哔哩哔哩 9B", "Start continuous reading · Bilibili 9B")
                    },
                    vec![
                        choice(
                            "scope",
                            t("此后同一入口附带", "Include for subsequent inputs"),
                            &[
                                (
                                    "2".into(),
                                    t("前两条末尾 · 共至多 360 字符", "Last two · up to 360 characters")
                                        .into(),
                                ),
                                (
                                    "1".into(),
                                    t("前一条末尾 · 至多 360 字符", "Last one · up to 360 characters").into(),
                                ),
                            ],
                            "2",
                        ),
                        choice(
                            "service",
                            t("仅发送到", "Only send to"),
                            &[(p.id.clone(), p.site.clone())],
                            &p.id,
                        ),
                        choice(
                            "direction",
                            t("连读目标", "Reading language"),
                            &languages(zh, false),
                            &scope.to,
                        ),
                    ],
                    move |app, c, _, v| {
                        let lang = value(v, "direction");
                        if !commands::language(lang) {
                            return Err(tr(zh, "请选择语言", "Select language").into());
                        }
                        let (doc, e) = app.focused(&focus)?;
                        let (d, chosen) = (doc.clone(), e.clone());
                        app.book.start(&d, &chosen);
                        if let Some(lane) = app.book.reading.as_mut() {
                            // 普通翻译源只提供首条原文；后续请求及授权按表单中的模型处理。
                            lane.owner.clone_from(&owner);
                            lane.origin.clone_from(&origin);
                            lane.label.clone_from(&label);
                            lane.to = lang.into();
                            lane.pid = reading_pid;
                            lane.limit = if value(v, "scope") == "1" { 1 } else { 2 };
                        }
                        host::notice(
                            c,
                            if reading_pid > 0 {
                                tr(
                                    zh,
                                    "已开启连读 · /read 管理，/once 仅发正文",
                                    "Reading on · /read manages, /once sends text alone",
                                )
                            } else {
                                tr(
                                    zh,
                                    "来源应用不明 · 下一条请在操作中选择「接回上段」",
                                    "Unknown app · Choose Resume reading on the next translation",
                                )
                            },
                        );
                        Ok(())
                    },
                ));
            }
            if self.book.reading.is_some() {
                out.push(Action::go(t("管理前文 / 结束连读", "Manage / stop reading"), "/read"));
            }
        }
        let focus = f.clone();
        out.push(Action::form(
            if done {
                t("换在线来源 · 不带旧前文", "Switch providers · no context")
            } else {
                t("换来源 · 只补未完成段", "Switch and resume unfinished parts")
            },
            vec![choice("provider", t("只发送正文给", "Send only the text to"), &all, "index9")],
            move |app, c, id, v| {
                app.revise(
                    c,
                    id,
                    &focus,
                    Edit {
                        provider: Some(value(v, "provider").into()),
                        references: Some(vec![]),
                        strip_extras: true,
                        tone: Some(String::new()),
                        retry: !done,
                        ..Edit::default()
                    },
                )
            },
        ));
        if done && (section.is_some() || e.code.is_none()) && e.units.iter().any(|u| !u.fixed) {
            out.push(edit_action(t("重新翻译", "Translate again"), f, Edit::default()));
        }
        if d.editions.len() > 1 {
            out.push(route(t("对照此任务的版本", "Compare versions"), "entry").named("versions"));
        }
        if section.is_some() {
            let entry = d.id.clone();
            let full = f.entry_route(d);
            out.push(
                Action::new(t("回到全文", "Full text"), move |app, c, id| {
                    if app.query.search.starts_with("/sections")
                        || app
                            .query
                            .context_data
                            .get("luxDocument")
                            .is_some_and(|s| s.starts_with("/sections"))
                    {
                        app.go(c, &full);
                        Ok(())
                    } else {
                        app.show_active(id, &entry, None)
                    }
                })
                .named("full"),
            );
        }
        out.push(Action::go(t("最近两次", "Recent translations"), "/recent"));
        out
    }
}
