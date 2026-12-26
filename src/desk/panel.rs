use super::*;
use crate::{native, view};

fn joined(parts: Vec<String>) -> String {
    parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("   ·   ")
}

// “重译前”指启动操作的那一行，并不一定是当前采用的来源。局部精译可能
// 合并两段，也可能遇到续译重分段，按原段锚点取对照，不按数组下标猜。
fn previous_translation<'a>(d: &'a Entry, e: &Edition, section: Option<usize>) -> Option<(Focus, &'a str, String)> {
    if e.revised_from.is_empty() || e.revised_from == d.current().instance {
        return None;
    }
    let i = d.editions.iter().position(|v| v.instance == e.revised_from)?;
    let base = &d.editions[i];
    let span = if let Some(index) = section {
        if e.range != Some(index) {
            return None;
        }
        let slots = if e.revised_slots.is_empty() { &e.units.get(index)?.slots } else { &e.revised_slots };
        Some(revisions::locate(&base.units, slots)?)
    } else {
        None
    };
    let back = Focus::new(d, i, span.as_ref().map(|r| r.start));
    let (provider, text) = change::prior_text(base, span)?;
    Some((back, provider, text))
}

impl App {
    pub fn result_row(&self, d: &Entry, f: Focus) -> Row {
        let zh = self.settings.zh;
        let t = |cn: &'static str, en: &'static str| tr(zh, cn, en);
        let Some(index) = f.index(d) else {
            return Row::new(self.expired(), "");
        };
        let e = f.overlay.as_deref().unwrap_or(&d.editions[index]);
        let selected = f.section.and_then(|i| e.units.get(i));
        if let Some(i) = f.section {
            let Some(u) = selected else {
                return Row::new(self.expired(), "");
            };
            if u.pending {
                let label = if u.failed { t("翻译失败", "Failed") } else { t("待续译", "Pending") };
                let mut row =
                    Row::new(format!("§{} · {label}", i + 1), view::brief(&u.source, 68))
                        .body(&u.source)
                        .actions(vec![
                            Action::go(t("回全文续译", "Resume from whole text"), f.entry_route(d)),
                            Action::copy(t("复制原文", "Copy source"), &u.source),
                        ]);
                row.focus = Some(f);
                return row;
            }
        }
        let (raw, target) = pair(e, f.section);
        let scope = if f.section.is_none() && e.units.iter().any(|u| u.pending) {
            revisions::pending_scope(e)
        } else {
            revisions::scope_of(e, f.section)
        };
        let basis = revisions::basis(&self.book, d, e, &scope, f.section);
        let model = self.settings.preferred_model(Some(&scope));
        let candidate = index != d.active;
        let parallel = f.parallel && f.section.is_none() && d.prior.is_empty();
        let placement = f.placement(d, e);
        let waiting = !e.complete() && pipeline::waiting_on_qualifier(&e.units);
        let done = e.complete() || (f.section.is_some() && !waiting);
        let qualifier = pipeline::qualifier_end(&e.units).is_some();
        let reading = if done && f.section.is_none() { text::reading_view(&e.units, zh) } else { None };
        let interpretations =
            if done && f.section.is_none() { text::alternatives(e, &target, zh) } else { String::new() };
        let has_two = !interpretations.is_empty();
        let copy = text::copy_target(&target, reading.as_ref(), has_two);
        let translated = done && selected.map_or_else(|| e.units.iter().any(|u| !u.fixed), |u| !u.fixed);
        let mut notes = match (translated, &e.code) {
            (false, _) => Vec::new(),
            (true, Some(CodeReading::Name { words, .. })) => text::quality_notes(words, &target, zh),
            (true, Some(CodeReading::Direct { words, gap })) => {
                let mut notes = text::quality_notes(words, &target, zh);
                if let Some(gap) = gap {
                    notes.push(match gap {
                        CodeGap::Fields(names) => {
                            let label = t("拼写存疑，未译：", "Unclear spelling, skipped: ");
                            format!("{label}{}", names.join(t("、", ", ")))
                        }
                        CodeGap::Calls => t("仅译可辨名称，另有内容未识别。", "Some names could not be identified.").into(),
                    });
                }
                notes
            }
            (true, Some(CodeReading::Fields { .. })) => Vec::new(),
            _ if f.section.is_none() => text::edition_notes(e, &raw, &target, zh),
            _ => text::quality_notes(&raw, &target, zh),
        };
        let identity = if translated {
            text::identity_notice(&raw, &target, &scope.from, &scope.to, zh)
        } else {
            String::new()
        };
        // 识别错字本身就可能导致译源破坏标记。失败时仍可改稿，但不把“续译”
        // 偷换成重新发送已经译完的段落。
        let spelling = if e.from_ocr && (done || e.units.iter().all(|u| u.fixed || u.pending)) {
            text::code::ocr_spelling(&raw)
        } else {
            None
        };
        if e.unchanged {
            notes.insert(
                0,
                t("重译结果与上版相同", "Translation unchanged from the previous version").into(),
            );
        } else if done && !identity.is_empty() {
            notes.insert(0, identity);
        } else if translated && e.from_ocr && raw.trim() == target.trim() {
            notes.insert(0, t("译文与识别原文相同", "Translation matches the OCR text").into());
        } else if done
            && model.is_some()
            && scope.references.is_empty()
            && scope.terms.is_empty()
            && text::item_parts(&raw).is_some()
            && target.contains(['/', '／'])
        {
            notes.insert(0, t("用途待定 · Ctrl+G 补说明", "Context missing · Ctrl+G to clarify").into());
        }
        if basis.unavailable {
            notes.insert(
                0,
                t("部分参考或词条未保留", "Some context unavailable").into(),
            );
        } else if basis.changed {
            notes.insert(
                0,
                t("参考已更正 · 下次重译用新原文", "Context corrected for the next revision").into(),
            );
        }
        if candidate && f.section.is_some() && placement.is_none() {
            let msg = if f.matches_range(e) {
                t("分段已改变 · 无法单独采用此段", "Sections changed · Cannot adopt this range")
            } else {
                t("旧版选段 · 仅供对照", "Previous section · For comparison only")
            };
            notes.insert(0, msg.into());
        } else if placement.as_ref().is_some_and(|p| p.conflict) {
            notes.insert(
                0,
                t("同一处已有修改 · 采用前对照", "Overlapping changes · Compare before replacing").into(),
            );
        }
        let mut used = scope.references.clone();
        if let Some(usage) = selected.and_then(|u| u.usage.as_ref()).filter(|x| !x.text.is_empty()) {
            used.push(usage.text.clone());
        }
        let mut refs = basis.references.clone();
        if !basis.detail.is_empty() {
            refs.push(basis.detail.clone());
        }
        let mut extras = Vec::new();
        if !used.is_empty() {
            extras.push(format!("{}\n{}", t("当时的参考", "Context used"), used.join("\n\n")));
        }
        if !refs.is_empty() && (basis.changed || basis.unavailable || !basis.detail.is_empty()) {
            extras.push(format!("{}\n{}", t("下次重译参考", "Context for revision"), refs.join("\n\n")));
        }
        if !scope.terms.is_empty() {
            let mut lines = vec![t("词条", "Terms").to_owned()];
            for term in &scope.terms {
                let note = if term.note.is_empty() { String::new() } else { format!(" · {}", term.note) };
                lines.push(format!("{} → {}{note}", term.source, term.target));
            }
            extras.push(lines.join("\n"));
        }

        let mut caption = Vec::new();
        if candidate && done && !parallel {
            caption.push(
                if placement.as_ref().is_some_and(|p| p.applied) {
                    t("已采用此段", "Section in use")
                } else if f.section.is_none() && d.current().units.iter().any(|u| !u.parents.is_empty()) {
                    t("整篇版本", "Whole version")
                } else {
                    t("候选", "Alternative")
                }
                .to_owned(),
            );
        }
        let section = f
            .section
            .map(|i| format!("§{}", placement.as_ref().map_or(i, |p| p.start) + 1))
            .unwrap_or_default();
        caption.push(section.clone());
        let body = if waiting {
            String::new()
        } else if !done {
            pipeline::interrupted_text(e, zh)
        } else if has_two {
            interpretations
        } else {
            target.clone()
        };
        caption.push(if done {
            if has_two {
                body.clone()
            } else {
                copy.to_owned()
            }
        } else if e.error.is_empty() {
            t("翻译未完成", "Translation incomplete").into()
        } else {
            e.error.clone()
        });
        let mode = e.code.as_ref().filter(|_| f.section.is_none()).map(|m| m.label(zh));
        let local = e.units.iter().all(|u| u.fixed);
        let mut meta = vec![section];
        if !local {
            meta.push(info(&scope));
        }
        if !candidate && done && !parallel && d.editions.len() > 1 {
            meta.insert(0, t("当前采用", "Current version").into());
        }
        if d.memory_only && self.settings.history_limit > 0 {
            meta.push(t("此任务不写入历史", "This task stays in memory").into());
        }
        if let Some(label) = mode {
            meta.push(label.into());
        }
        if f.section.is_none() {
            let providers = e.translated_by(None);
            if providers.len() > 1 || providers.first().is_some_and(|p| *p != scope.provider_name.as_str()) {
                meta.push(format!("{}{}", t("已译段：", "Translated by: "), providers.join(" + ")));
            }
        }
        if !done {
            meta.push(e.error.clone());
            if let Some(next) = e.units.iter().find(|u| u.pending) {
                meta.push(format!("{}{}", t("待续：", "Next: "), view::brief(&next.source, 40)));
            }
        }
        if e.paused {
            meta.push(t("连读暂停 · 本次未带前文", "Reading paused · No context").into());
        } else if e.continuous {
            meta.push(t("连读", "Reading").into());
        }
        if selected.is_some_and(|u| u.continues) || reading.is_some() {
            meta.push(t("从这里接读", "Continue here").into());
        }
        if qualifier {
            meta.push(t("含限制条件，请看完整译文", "Conditions apply · Read in full").into());
        }
        if local {
            meta.push(if pipeline::fixed_name(e).is_some() {
                t("本地保留 · 可在操作中翻译名称", "Kept locally · Translate name in actions").into()
            } else {
                t("本地保留 · 未发送", "Kept locally · Nothing sent").into()
            });
        }
        if !used.is_empty() {
            meta.push(format!("{}{}", t("参考 ", "Context "), used.len()));
        }
        if !scope.terms.is_empty() {
            meta.push(format!("{}{}", t("词条 ", "Terms "), scope.terms.len()));
        }
        if let Some(note) = e.mode_note.filter(|_| f.section.is_none() && !local) {
            meta.push(note.label(zh).to_owned());
        }
        let detail = joined(meta);
        let subtitle = if (parallel && !e.unchanged) || (!done && d.editions.len() > 1) {
            match mode {
                Some(label) => format!("{} · {label}", scope.provider_name),
                None => scope.provider_name.clone(),
            }
        } else {
            joined(vec![notes.join(" · "), detail.clone()])
        };
        let mut actions = self.result_actions(
            d,
            &f,
            e,
            &scope,
            &basis,
            &raw,
            &target,
            done,
            copy,
            reading.is_some(),
            has_two,
        );
        let mut row = Row::new(joined(caption), subtitle);
        let compact = f.compact
            && done
            && !candidate
            && !qualifier
            && !e.continuous
            && !e.ambiguous
            && notes.is_empty()
            && !has_two
            && spelling.is_none()
            && used.is_empty()
            && reading.is_none()
            && text::len16(&target) <= 36
            && !target.contains(['\r', '\n']);
        if compact {
            // SDK 0.1.9 没有 DefaultHidden，行上保留复制与明确的展开动作。展开只读已完成结果。
            let opened = f.clone().compact(false);
            actions.insert(
                1.min(actions.len()),
                Action::new(
                    t("展开译文和原文", "Expand translation and source"),
                    move |app, _, id| app.repaint(id, &opened),
                )
                .key("ctrl+space"),
            );
            row.focus = Some(f);
            return row.actions(actions);
        }

        let compare = candidate && done && !parallel;
        let current = d.current();
        let (before, old) = if compare && !pipeline::waiting_on_qualifier(&current.units) {
            if f.section.is_none() {
                if current.complete() {
                    pair(current, None)
                } else {
                    (current.source(), pipeline::interrupted_text(current, zh))
                }
            } else if let Some(at) = placement.as_ref() {
                let span = &current.units[at.start..at.start + at.ids.len()];
                let left: String = span.iter().flat_map(|u| [u.before.as_str(), u.source.as_str()]).collect();
                let right: String = span.iter().flat_map(|u| [u.before.as_str(), u.text.as_str()]).collect();
                (left.trim().into(), right.trim().into())
            } else {
                Default::default()
            }
        } else {
            Default::default()
        };
        let active_provider = placement.as_ref()
            .and_then(|at| current.units[at.start].scope.as_deref())
            .unwrap_or(current);
        let current_label = if !e.revised_from.is_empty() && e.revised_from == current.instance {
            t("重译前 · 当前采用", "Previous · Current version")
        } else {
            t("当前采用", "Current version")
        };
        let old_label = format!("{current_label} · {}", active_provider.provider_name);
        let previous = if compare {
            previous_translation(d, e, f.section).map(|(back, provider, mut text)| {
                actions.push(Action::new(t("回到重译前版本", "Return to previous translation"),
                    move |app, _, id| app.repaint(id, &back)).named("previous"));
                let mut label = format!("{} · {provider}", t("重译前", "Previous translation"));
                // 两个来源可能恰好都原样返回昵称。合并重复正文，但保留各自的入口。
                if text == old {
                    label.push_str(t("（与当前采用的译文相同）", " (same text as current)"));
                    text.clear();
                }
                view::Previous { label, text: text.into() }
            })
        } else {
            None
        };
        let mut outline = Vec::new();
        if f.section.is_none() && !candidate && !waiting && !has_two && needs_navigation(e) {
            for (i, u) in e
                .units
                .iter()
                .enumerate()
                .filter(|(_, u)| !u.pending && !u.fixed && !u.text.trim().is_empty())
            {
                outline.push((i, view::brief(&u.text, 96)));
            }
        }
        let inline = reading.filter(|_| !has_two).map(|read| {
            let old: String =
                e.units[..read.start].iter().flat_map(|u| [u.before.as_str(), u.text.as_str()]).collect();
            (read.fresh, old)
        });
        let has = |name: &str| actions.iter().any(|a| a.name == name);
        let lookup = self.settings.source(&scope.owner).filter(|p| done && !local
            && p.origin == scope.origin && crate::engine::validate(p, &self.settings).is_ok());
        let mut panel = native::Panel {
            id: row.doc.clone(),
            zh,
            detail,
            revised_from: if before != raw && before != old { before } else { String::new() },
            old,
            old_label,
            previous,
            spelling,
            notes,
            outline,
            section: f.section,
            candidates: compare,
            versions: done && has("versions") && (!parallel || e.unchanged),
            return_full: has("full"),
            without: has("without"),
            refine: actions.iter().find(|a| a.name == "refine").map(|a| a.label.clone()),
            adopt: has("adopt"),
            back: has("back"),
            undo: has("undo"),
            retry: has("retry"),
            capture: has("capture"),
            continued: if has_two { e.alternative.clone() } else { String::new() },
            done_text: if !done && !waiting { pipeline::parts_text(e) } else { String::new() },
            interrupted: if !done && !waiting { e.fragment.clone() } else { String::new() },
            withheld: waiting,
            reading: inline,
            show_source: self.settings.details || f.section.is_some() || !done,
            lookup_id: lookup.map(|p| p.id.clone()).unwrap_or_default(),
            lookup_origin: lookup.map(|p| p.origin.clone()).unwrap_or_default(),
            lookup_site: lookup.map(|p| p.site.clone()).unwrap_or_default(),
            lookup_context: lookup.is_some_and(|p| p.model()),
            lookup: match lookup {
                Some(p) => {
                    // 全文可能由多个来源补齐。不能把另一来源的段落当成已发过的正文。
                    let same = selected.map(std::slice::from_ref).unwrap_or(&e.units).iter()
                        .filter(|u| !u.fixed).all(|u| u.scope.as_deref().unwrap_or(e).origin == p.origin);
                    if same && self.book.ok(p) { native::Lookup::Direct } else { native::Lookup::Confirm }
                }
                _ => native::Lookup::Off,
            },
            reference_target: model.map(|p| p.site.clone()).unwrap_or_default(),
            edit_target: scope.provider_name,
            context: refs.join("\n"),
            extras: extras.join("\n\n"),
            raw,
            text: body,
            copy_text: if done { target } else { String::new() },
            ..native::Panel::default()
        };
        panel.bind_units(selected.map(std::slice::from_ref).unwrap_or(&e.units));
        row.surface = Surface::Panel(Box::new(panel), Box::default());
        row.focus = Some(f);
        row.actions(actions)
    }
}
