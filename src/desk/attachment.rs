use super::{Edit, Focus};
use crate::domain::{tr, Edition, Entry, Input};
use crate::storage::Attachment;
use crate::ui::{choice, field, value, Action, Outcome, Row};
use crate::view::brief;
use crate::{host, App};
use std::rc::Rc;
use wox_plugin::{Context, PlainQuery};

fn expired(zh: bool) -> String {
    tr(zh, "这次补框已过期或取消，未发送。请重新框选。", "Reference expired or cancelled. Capture it again.")
        .into()
}

fn matches_snapshot(e: &Edition, snapshot: &Edition) -> bool {
    e.owner == snapshot.owner
        && e.origin == snapshot.origin
        && e.range == snapshot.range
        && e.applied_section == snapshot.applied_section
        && e.units.len() == snapshot.units.len()
        && e.units.iter().zip(&snapshot.units).all(|(a, b)| {
            !a.rev.is_empty()
                && a.rev == b.rev
                && a.pending == b.pending
                && a.before == b.before
                && a.source == b.source
                && a.text == b.text
        })
}

// 不能把版本下标存在动作里：候选淘汰会改变下标。每次从票据绑定的文档中
// 按段身份重找唯一版本；关闭最近/历史后仍可使用票据保留的短时副本。
fn resolve<'a>(app: &'a App, key: &str) -> Option<(&'a Attachment, &'a Entry, usize)> {
    let ticket = app.book.ticket(key)?;
    let entry = app
        .book
        .current
        .iter()
        .chain(&app.book.recent)
        .find(|d| d.id == ticket.entry.id)
        .unwrap_or(&ticket.entry);
    let mut candidates =
        entry.editions.iter().enumerate().filter(|(_, e)| matches_snapshot(e, &ticket.edition));
    let (version, edition) = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    if let Some(i) = ticket.section {
        if edition.units.get(i)?.pending {
            return None;
        }
    }
    Some((ticket, entry, version))
}

fn restore(app: &mut App, token: &str) -> Result<Focus, String> {
    let (ticket, entry, version) = resolve(app, token).ok_or_else(|| expired(app.settings.zh))?;
    let focus = Focus::new(entry, version, ticket.section);
    let original = entry.clone();
    app.book.current = Some(original);
    Ok(focus)
}

struct Confirmation {
    token: String,
    models: Vec<(String, String)>,
    text: String,
}

impl Confirmation {
    fn submit(&self, app: &mut App, c: &Context, id: &str, provider: &str, reference: &str) -> Outcome {
        let zh = app.settings.zh;
        let reference = reference.trim();
        if reference.is_empty() {
            return Err(tr(zh, "参考内容不能为空。", "Enter reference text.").into());
        }
        // 表单打开期间配置可能已改；同名来源不是向新地址发送原文和参考的许可。
        let settings = app.catalog.load(c)?;
        let allowed = self.models.iter().any(|(key, origin)| {
            key == provider
                && settings.source(key).is_some_and(|s| s.model() && &s.origin == origin)
                && app.settings.source(key).is_some_and(|s| s.model() && &s.origin == origin)
        });
        if !allowed {
            return Err(tr(zh, "模型已变更，请重新选择。", "Model changed. Choose it again.").into());
        }
        let focus = restore(app, &self.token)?;
        app.revise(
            c,
            id,
            &focus,
            Edit {
                provider: Some(provider.to_owned()),
                references: Some(vec![reference.to_owned()]),
                strip_extras: true,
                ..Edit::default()
            },
        )?;
        // 接收方缺密钥等同步错误仍留在确认页，修正选择即可，无需重新截图。
        app.book.cancel_capture();
        Ok(())
    }
}

impl App {
    pub fn capture_reference(&mut self, c: &Context, f: &Focus) -> Outcome {
        let zh = self.settings.zh;
        let Some((keyword, enhanced)) = host::ocr() else {
            return Err(tr(
                zh,
                "Screenshot OCR 不可用，可按 Ctrl+G 粘贴参考。",
                "Screenshot OCR unavailable. Paste context via Ctrl+G.",
            )
            .into());
        };
        let (entry, edition) = self.focused(f)?;
        if f.section.is_some_and(|i| !edition.units.get(i).is_some_and(|u| !u.pending)) {
            return Err(expired(zh));
        }
        let entry = entry.clone();
        let edition = edition.clone();
        let token = self.book.capture(&entry, &edition, f.section);
        let query = if enhanced {
            // tr 是 ScreenshotOCR 的子命令，不是本插件实际配置的触发词。
            format!("{keyword} tr --lux-ref={token} --run")
        } else {
            let trigger = &self.trigger;
            host::notice(
                c,
                if zh {
                    format!("当前组合需手动补充：复制参考后输入 {trigger} /attach 粘贴。")
                } else {
                    format!("Manual handoff: copy the reference, then paste it in {trigger} /attach.")
                },
            );
            format!("{keyword} capture --run")
        };
        // 高层 change_query 吞掉宿主错误，交接失败时必须作废票据。
        let changed: Result<serde_json::Value, String> =
            wox_plugin::abi::call_wox_api("ChangeQuery", &PlainQuery::input(query));
        if changed.is_err() {
            self.book.cancel_capture();
            return Err(tr(
                zh,
                "无法打开截图，请按 Ctrl+G 粘贴参考。",
                "Could not open capture. Paste context via Ctrl+G.",
            )
            .into());
        }
        Ok(())
    }

    pub fn attachment(&self, input: &Input) -> Vec<Row> {
        let zh = self.settings.zh;
        let t = |cn, en| tr(zh, cn, en);
        let text = input.text.as_str();
        let Some((ticket, entry, version)) = resolve(self, &input.attachment_key) else {
            let mut actions = vec![Action::go(t("上一次翻译", "Last translation"), "/last")];
            if !text.is_empty() {
                actions.push(Action::copy(t("复制参考", "Copy reference"), text));
            }
            return vec![Row::new(
                t("没有等待接收的原文", "No pending reference"),
                t("从译文的更多操作中发起框选", "Capture a reference from a translation"),
            )
            .body(text)
            .actions(actions)];
        };
        let edition = &entry.editions[version];
        let section = ticket.section.and_then(|i| edition.units.get(i));
        let raw = section.map_or_else(|| edition.source(), |u| u.source.clone());
        let scope = section.and_then(|u| u.scope.as_deref()).unwrap_or(edition);
        let model = self
            .settings
            .source(&scope.owner)
            .filter(|p| p.model() && p.origin == scope.origin)
            .or_else(|| self.settings.source("index9"));
        let Some(model) = model else {
            return vec![Row::new(
                t("没有可用的模型", "No model available"),
                t("未发送，请重新选择来源", "Not sent. Choose another provider."),
            )
            .actions(vec![Action::go(t("来源与发送范围", "Providers and sharing"), "/access")])];
        };
        let models = self.settings.sources.iter().filter(|p| p.model());
        let choices: Vec<_> = models.clone().map(|p| (p.id.clone(), p.site.clone())).collect();
        let pending = Rc::new(Confirmation {
            token: ticket.token.clone(),
            text: text.to_owned(),
            models: models.map(|p| (p.id.clone(), p.origin.clone())).collect(),
        });
        let mut actions = Vec::new();
        if !text.trim().is_empty() {
            let item = pending.clone();
            let provider = model.id.clone();
            actions.push(Action::new(
                t("以此为参考重译", "Revise with this reference"),
                move |app, c, id| item.submit(app, c, id, &provider, &item.text),
            ));
            if model.id != "index35" {
                let item = pending.clone();
                actions.push(
                    Action::new(
                        t("仅发原文及参考给哔哩哔哩 35B 精译", "Refine with reference via Bilibili 35B"),
                        move |app, c, id| item.submit(app, c, id, "index35", &item.text),
                    )
                    .key("ctrl+j"),
                );
            }
        }
        let fields = vec![
            field("reference", t("只作参考，不翻进正文", "Reference only"), text, 4),
            choice("source", t("仅发送原文和参考给", "Send source and reference to"), &choices, &model.id),
        ];
        let item = pending.clone();
        actions.push(Action::form(
            t("编辑参考 / 选择模型", "Edit reference / select model"),
            fields,
            move |app, c, id, values| {
                item.submit(app, c, id, value(values, "source"), value(values, "reference"))
            },
        ));
        let token = ticket.token.clone();
        actions.push(Action::new(
            t("取消，回到原译", "Cancel · back to original"),
            move |app, c, _| {
                let focus = restore(app, &token)?;
                app.book.cancel_capture();
                app.go(c, &format!("/entry {}", focus.entry));
                Ok(())
            },
        ));
        let title = format!("{}{}", t("补给原文：", "Reference for: "), brief(&raw, 62));
        let subtitle = format!("{} · {}", model.site, t("确认后才发送", "Confirm to send"));
        let preview = format!(
            "{}\n{raw}\n\n{}\n{text}\n\n{}",
            t("原文", "Original"),
            t("仅作参考", "Reference only"),
            model.site
        );
        let mut rows = vec![Row::new(title, subtitle).body(preview).actions(actions).score(1000)];
        if !text.trim().is_empty() {
            let action = Action::new(t("只翻译这条", "Translate just this"), move |app, c, _| {
                if resolve(app, &pending.token).is_none() {
                    return Err(expired(zh));
                }
                app.book.cancel_capture();
                app.go(c, &format!("/once /text {}", pending.text));
                Ok(())
            });
            rows.push(
                Row::new(t("单独翻译新文字，不补上下文", "Translate new text separately"), brief(text, 100))
                    .body(text)
                    .actions(vec![action])
                    .score(900),
            );
        }
        rows
    }
}
