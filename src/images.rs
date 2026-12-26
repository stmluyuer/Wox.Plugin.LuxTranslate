use crate::{
    commands,
    domain::{tr, Request, Settings, Source},
    engine, host,
    runtime::Single,
    ui::{choice, languages, value, Action, Outcome, Row, Surface, Values},
    view::Previous,
    App,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{collections::HashSet, rc::Rc};
use wox_plugin::{Context, ReadFileOption, StatPathOption, WoxApi};

const MAX_BYTES: i64 = 5 * 1024 * 1024;
const CHUNK: usize = 1024 * 1024;

fn filename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

fn media_type(path: &str) -> Option<&'static str> {
    // WASI 的 Path 不识别宿主 Windows 盘符。原始路径交给 Wox 核对本次选择授权。
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    if !drive && !path.starts_with('/') && !path.starts_with(r"\\") {
        return None;
    }
    let (stem, ext) = filename(path).rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn read_image(c: &Context, path: &str, zh: bool) -> Result<(String, String), String> {
    let unreadable =
        tr(zh, "无法读取图片，请重新选择文件。", "Cannot read the image. Select the file again.");
    let changed =
        tr(zh, "读取时图片发生变化，请重新选择。", "The image changed while being read. Select it again.");
    let mime = media_type(path).ok_or(unreadable)?;
    let info = WoxApi.stat_path(c, StatPathOption::new(path));
    if !info.success || !info.exists || info.is_dir || info.size <= 0 {
        return Err(unreadable.into());
    }
    if info.size > MAX_BYTES {
        return Err(tr(zh, "图片大小不得超过 5 MiB。", "The image must be 5 MiB or smaller.").into());
    }
    let stamp = (info.size, info.mod_time_unix_milli);
    let mut bytes = Vec::with_capacity(info.size as usize + 2);
    loop {
        // 分块读取不提供整文件 Version。每块单独解码，不能拼接中间有填充符的 Base64。
        let offset = bytes.len() as i64;
        let part =
            WoxApi.read_file(c, ReadFileOption::new(path).binary(true).offset(offset).with_max_bytes(CHUNK));
        if !part.success {
            return Err(unreadable.into());
        }
        if (part.size, part.mod_time_unix_milli) != stamp
            || part.next_offset <= offset
            || part.next_offset > info.size
            || part.next_offset - offset > CHUNK as i64
            || part.eof != (part.next_offset == info.size)
        {
            return Err(changed.into());
        }
        STANDARD.decode_vec(&part.data_base64, &mut bytes).map_err(|_| unreadable)?;
        if bytes.len() as i64 != part.next_offset {
            return Err(changed.into());
        }
        if part.eof {
            break;
        }
    }
    let end = WoxApi.stat_path(c, StatPathOption::new(path));
    if !end.success || !end.exists || (end.size, end.mod_time_unix_milli) != stamp {
        return Err(changed.into());
    }
    let valid = match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()),
        _ => false,
    };
    if !valid {
        return Err(
            tr(zh, "图片内容与扩展名不符。", "Image contents do not match the file extension.").into()
        );
    }
    Ok((mime.into(), STANDARD.encode(bytes)))
}

struct Recipient {
    id: String,
    origin: String,
    label: String,
}

fn recipient(p: &Source, settings: &Settings) -> Option<Recipient> {
    if !p.images() || engine::validate(p, settings).is_err() {
        return None;
    }
    let host = engine::host(p).ok()?;
    let key = p.row["apiKey"].as_str().unwrap_or_default().trim();
    let label = if p.name.contains("://") || p.name.contains('@') || !key.is_empty() && p.name.contains(key) {
        host
    } else {
        format!("{host} · {}", p.name)
    };
    Some(Recipient { id: p.id.clone(), origin: p.origin.clone(), label })
}

#[derive(Clone)]
pub struct ImageJob {
    path: String,
    options: Rc<Vec<Recipient>>,
    selected: usize,
    language: String,
    previous: Option<Previous>,
}

impl ImageJob {
    fn label(&self, zh: bool) -> String {
        let language = languages(zh, false)
            .into_iter()
            .find(|(code, _)| code == &self.language)
            .map(|(_, label)| label)
            .unwrap_or_else(|| self.language.clone());
        format!("{} → {language} · {}", self.options[self.selected].label, filename(&self.path))
    }

    fn form(&self, zh: bool) -> Action {
        let recipients: Vec<_> = self.options.iter().map(|p| (p.id.clone(), p.label.clone())).collect();
        let fields = vec![
            choice(
                "source",
                tr(zh, "仅本次 · 提交后发送整张图片给", "This request only · Submit the full image to"),
                &recipients,
                &self.options[self.selected].id,
            ),
            choice(
                "targetLanguage",
                tr(zh, "目标语言", "Translate into"),
                &languages(zh, false),
                &self.language,
            ),
        ];
        let job = self.clone();
        Action::form(
            tr(zh, "选择接收方并确认上传…", "Choose recipient and confirm upload…"),
            fields,
            move |app, c, id, values| app.submit_image(c, id, job.clone(), values),
        )
    }
}

// 切换预览只重建本地结果；下一次上传必须重新提交表单、重新读取文件。
struct ImageResult {
    path: String,
    title: String,
    subtitle: String,
    body: Rc<str>,
    actions: Vec<Action>,
}

impl ImageResult {
    fn show(self: &Rc<Self>, app: &mut App, id: &str, original: bool, page: usize) {
        let zh = app.settings.zh;
        let toggle = if original {
            tr(zh, "查看译文", "View translation")
        } else {
            tr(zh, "查看原图", "View image")
        };
        let next = self.clone();
        let mut actions = self.actions.clone();
        actions.push(Action::new(toggle, move |app, _, id| {
            let at = match app.rows.get(id).map(|row| &row.surface) {
                Some(Surface::Card { page, .. }) => *page,
                _ => page,
            };
            next.show(app, id, !original, at);
            Ok(())
        }));
        let mut row = Row::new(&self.title, &self.subtitle).id(id).actions(actions).card_buttons(3);
        row.surface =
            if original { Surface::Image(self.path.clone()) } else { Surface::Card { text: self.body.clone(), page } };
        app.replace(row);
    }
}

impl App {
    pub fn image_rows(&self, paths: &[String]) -> Vec<Row> {
        let s = &self.settings;
        let options = Rc::new(s.sources.iter().filter_map(|p| recipient(p, s)).collect::<Vec<_>>());
        let selected = options
            .iter()
            .position(|p| s.visible.contains(&p.id))
            .or_else(|| options.iter().position(|p| p.id == s.default_id))
            .unwrap_or_default();
        let language = if s.to == "auto" { &s.language } else { &s.to };
        let mut seen = HashSet::new();
        paths
            .iter()
            .filter(|path| media_type(path).is_some() && seen.insert(path.as_str()))
            .enumerate()
            .map(|(index, path)| {
                let mut row = Row::new(filename(path), "").score(100 - index as i64);
                row.surface = Surface::Image(path.clone());
                if options.is_empty() {
                    row.sub = tr(
                        s.zh,
                        "未发送 · 请在设置中选择支持图片输入的模型",
                        "Not sent · Select an image model in Settings",
                    )
                    .into();
                } else {
                    let job = ImageJob {
                        path: path.clone(),
                        options: options.clone(),
                        selected,
                        language: language.clone(),
                        previous: None,
                    };
                    row.sub = format!(
                        "{} · {}",
                        tr(
                            s.zh,
                            "未上传 · 回车确认整张图片的接收方",
                            "Not sent · Enter to review full image upload"
                        ),
                        job.label(s.zh)
                    );
                    row.actions.push(job.form(s.zh));
                }
                row
            })
            .collect()
    }

    fn submit_image(&mut self, c: &Context, id: &str, mut job: ImageJob, values: &Values) -> Outcome {
        let zh = self.settings.zh;
        let invalid =
            tr(zh, "请重新选择图片接收方和目标语言。", "Choose the recipient and target language again.");
        let source = values.get("source").ok_or(invalid)?;
        job.selected = job.options.iter().position(|p| &p.id == source).ok_or(invalid)?;
        let language = value(values, "targetLanguage");
        if !commands::language(language) {
            return Err(invalid.into());
        }
        job.language = language.into();

        // 行换代同时使旧表单失效。推送失败意味着已失去本次交互，不读取、不发送。
        let row = Row::new(tr(zh, "正在翻译图片…", "Translating image…"), job.label(zh)).id(id);
        let loading = if let Some(mut previous) = job.previous.clone() {
            previous.label = format!("{} · {}", tr(zh, "重译前", "Previous translation"), previous.label);
            row.revising(zh, previous, "")
        } else {
            row.loading("", "")
        };
        if !self.replace(loading) {
            return Ok(());
        }
        let result = self.send_image(c, id, &job);
        if let Err(error) = result {
            self.image_done(c, id, job, Err(error), "");
        }
        Ok(())
    }

    fn send_image(&mut self, c: &Context, id: &str, job: &ImageJob) -> Outcome {
        let selected = &job.options[job.selected];
        self.catalog.invalidate();
        let settings = self.catalog.load(c)?;
        let provider = settings
            .source(&selected.id)
            .filter(|p| p.origin == selected.origin && p.images())
            .ok_or_else(|| {
                tr(
                    settings.zh,
                    "图片接收方配置已更改，请重新选择图片。",
                    "The recipient configuration changed. Select the image again.",
                )
            })?;
        engine::validate(provider, &settings)?;
        host::authorize(c, std::slice::from_ref(provider), settings.zh)?;
        let request = Request {
            from: settings.from.clone(),
            to: job.language.clone(),
            task: "translate".into(),
            image: Some(read_image(c, &job.path, settings.zh)?),
            ..Request::default()
        };
        self.start_single(c, id, provider, request, Single::Image(job.clone()), None)
    }

    pub fn image_done(
        &mut self,
        _c: &Context,
        id: &str,
        mut job: ImageJob,
        result: Result<String, String>,
        partial: &str,
    ) {
        let zh = self.settings.zh;
        let subtitle = job.label(zh);
        let mut actions = Vec::new();
        let (title, body) = match result {
            Ok(text) if !text.trim().is_empty() => {
                let title = crate::view::brief(&text, 170);
                let mut body = text.clone();
                actions.push(Action::copy(tr(zh, "复制译文", "Copy translation"), &text));
                if let Some(old) = job.previous.take() {
                    if old.text.as_ref() == text {
                        body.push_str(tr(zh, "\n\n与上次译文相同", "\n\nSame as the previous translation"));
                    } else {
                        let label = tr(zh, "重译前", "Previous translation");
                        body.push_str(&format!("\n\n{label} · {}\n{}", old.label, old.text));
                        actions.push(Action::copy(tr(zh, "复制上次译文", "Copy previous translation"), &*old.text));
                    }
                }
                job.previous = Some(Previous { label: subtitle.clone(), text: text.into() });
                actions.push(job.form(zh));
                (title, body)
            }
            other => {
                let mut lines = vec![other
                    .err()
                    .unwrap_or_else(|| tr(zh, "未返回译文。", "No translation returned.").into())];
                lines.push(
                    tr(zh, "回车可重新选择接收方并确认上传。", "Press Enter to review the upload again.")
                        .into(),
                );
                actions.push(job.form(zh));
                if !partial.is_empty() {
                    lines.push(format!(
                        "{}\n{}",
                        tr(zh, "本次未完成", "Incomplete"),
                        partial
                    ));
                    actions.push(Action::copy(tr(zh, "复制已译部分", "Copy partial translation"), partial));
                }
                if let Some(previous) = &job.previous {
                    lines.push(format!(
                        "{} · {}\n{}",
                        tr(zh, "上次译文", "Previous translation"),
                        previous.label,
                        previous.text
                    ));
                    actions.push(Action::copy(
                        tr(zh, "复制上次译文", "Copy previous translation"),
                        &*previous.text,
                    ));
                }
                let title = if partial.is_empty() {
                    tr(zh, "图片未译出", "No image translation")
                } else {
                    tr(zh, "图片翻译中断", "Image translation interrupted")
                };
                (title.to_owned(), lines.join("\n\n"))
            }
        };
        Rc::new(ImageResult { path: job.path, title, subtitle, body: body.into(), actions }).show(self, id, false, 0);
    }
}
