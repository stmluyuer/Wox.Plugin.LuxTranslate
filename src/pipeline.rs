use crate::domain::{
    tr, uid, CodeReading, Edition, Input, Link, ModeNote, Reading, Request, Settings, Source, Term, Unit, Usage,
};
use crate::text::code::{self, Detected};
use crate::text::{
    align_text, byte_at, canonical_markers, context_window, continuation, detect_language, grouped_parts, item_parts, len16,
    passage_context, protect, protect_at, re, split_blocks, strict_weekday, unit_terms, Protected, BLOCK_LIMIT,
    MARKER_ERROR,
};
pub use crate::text::{qualifier_end, waiting_on_qualifier};
use std::ops::Range;

pub fn plan(input: &Input, s: &Settings, p: &Source, terms: &[Term], reading: Option<&Reading>) -> Edition {
    let lang = if s.language.is_empty() { "en" } else { &s.language };
    let reading = reading.filter(|_| !matches!(input.mode.as_str(), "single" | "book"));
    let mut from = if !input.from.is_empty() {
        input.from.as_str()
    } else {
        reading.map_or(s.from.as_str(), |r| r.from.as_str())
    };
    if from.is_empty() {
        from = "auto";
    }
    // 日语连读中的纯汉字短语仅在前文有假名证据时固定源语言。
    if from == "auto"
        && re!(r"^[\u3400-\u9fff\s！？。、…]+$").is_match(&input.text)
        && reading.is_some_and(|r| r.lines.iter().any(|l| !l.removed && detect_language(&l.text) == "ja"))
    {
        from = "ja";
    }
    let pair = match s.pair.as_str() {
        "" | "auto" => {
            if lang == "zh" {
                "en"
            } else {
                "zh"
            }
        }
        explicit => explicit,
    };
    let read = input.origin != "input" || input.mode == "read" || reading.is_some();
    let write = input.mode == "write";
    let context = p.model() && input.mode != "single";
    let prior =
        reading.filter(|_| context).map(|r| context_window(&r.lines, &input.text)).unwrap_or_default();
    let units = prepare(&input.text, prior.at, p.index());
    let to = if !input.to.is_empty() {
        input.to.as_str()
    } else if let Some(r) = reading.filter(|r| !r.to.is_empty()) {
        &r.to
    } else if !s.to.is_empty() && s.to != "auto" {
        &s.to
    } else if write || (!read && (from == lang || from == "auto" && crate::text::document_language(&units) == lang)) {
        pair
    } else {
        lang
    };
    let translatable = units.iter().any(|u| !u.fixed);
    let context = context && translatable;
    let book = input.mode == "book" && translatable;
    let matched = if context || book { unit_terms(&units, terms) } else { Vec::new() };
    let mode_note = if book && terms.is_empty() {
        Some(ModeNote::NoBook)
    } else if book && matched.is_empty() {
        Some(ModeNote::NoMatch)
    } else if book && !context {
        Some(ModeNote::PlainBook)
    } else if write && translatable && !p.model() {
        Some(ModeNote::PlainWrite)
    } else {
        None
    };
    let link = reading
        .filter(|_| context)
        .filter(|_| !prior.used.is_empty())
        .map(|r| Link { session: r.session.clone(), lines: prior.used });
    Edition {
        owner: p.id.clone(),
        provider_name: p.name.clone(),
        origin: p.origin.clone(),
        title: p.name.clone(),
        from_ocr: input.origin == "ocr",
        from: from.into(),
        to: to.into(),
        terms: if context { matched } else { Vec::new() },
        mode_note,
        units,
        isolated: input.mode == "single",
        context_kind: if reading.is_some() { "reading".into() } else { String::new() },
        continuous: reading.is_some() || input.mode == "read",
        task: if write { "write".into() } else { "translate".into() },
        references: if context { prior.references } else { Vec::new() },
        link,
        ..Default::default()
    }
}

pub fn prepare(text: &str, at: Option<usize>, batch: bool) -> Vec<Unit> {
    let mut units: Vec<_> = split_blocks(text, batch)
        .into_iter()
        .map(|part| Unit {
            rev: uid(),
            before: part.before,
            fixed: part.literal,
            pending: !part.literal,
            text: if part.literal { part.text.clone() } else { String::new() },
            source: part.text,
            ..Default::default()
        })
        .collect();
    let Some(at) = at.filter(|v| *v > 0) else {
        return units;
    };
    let mut offset = 0;
    for unit in &mut units {
        let start = offset + len16(&unit.before);
        if offset <= at && at <= start && !unit.fixed {
            unit.continues = true;
            return units;
        }
        offset = start + len16(&unit.source);
    }
    // 同段换屏仅在两部分仍能同一组发出时拆开，不能为书签额外发送一次请求。
    if batch && units.len() == 1 && units[0].pending {
        let Some(byte) = byte_at(text, at) else {
            return units;
        };
        let left = text[..byte].trim_end();
        let mut head = prepare(left, None, false);
        let mut tail = prepare(&text[left.len()..], None, false);
        if !head.is_empty() && !tail.is_empty() {
            tail[0].continues = true;
            head.extend(tail);
            if head.iter().all(|u| u.pending) && plan_group(&head, false, false).0 == head.len() {
                return head;
            }
        }
    }
    units
}

fn code_eligible(e: &Edition) -> bool {
    matches!(e.from.as_str(), "en" | "auto")
        && e.to == "zh"
        && e.task == "translate"
        && !e.continuous
        && !e.paused
        && e.link.is_none()
        && e.references.is_empty()
        && e.terms.is_empty()
        && e.tone.is_empty()
}

// 只取一个完整正文块。尾部空白也可能是独立的 fixed 段；列表前缀和缩进代码不能剥掉后再判。
fn code_unit(e: &Edition) -> Option<usize> {
    let mut body = e.units.iter().enumerate().filter(|(_, u)| !u.source.trim().is_empty());
    let (i, u) = body.next()?;
    let indent = u.before.rsplit(['\r', '\n']).next().unwrap_or_default();
    if body.next().is_some()
        || !u.before.trim().is_empty()
        || indent.contains('\t')
        || indent.starts_with("    ")
        || len16(&u.source) > BLOCK_LIMIT
        || u.source.contains("[[LX")
    {
        return None;
    }
    Some(i)
}

// 同次查询只拆一次名称。只有截图阅读允许把整段声明或调用改译为释义。
pub fn detect_codes(drafts: &mut [Edition], sources: &[Source], allow_blocks: bool) {
    let detected = drafts.iter().find(|e| code_eligible(e)).and_then(|e| {
        let i = code_unit(e)?;
        let unit = &e.units[i];
        let kind = if unit.fixed {
            // 只有独立的下划线名称可以自动送译，完整调用、围栏和路径继续保留。
            Detected::Name(code::snake_name(&unit.source)?)
        } else if e.from_ocr && allow_blocks {
            let kind = code::detect(&unit.source)?;
            // 字段只取已辨明的类型名和字段名；其余模式仍须整块不含受保护材料。
            if !matches!(kind, Detected::Fields { .. }) && protect(&unit.source).text != unit.source {
                return None;
            }
            kind
        } else {
            Detected::Name(code::name(&unit.source, e.from_ocr)?)
        };
        Some((i, kind))
    });
    for (e, p) in drafts.iter_mut().zip(sources) {
        e.code_enabled = code_eligible(e);
        if !e.code_enabled {
            continue;
        }
        let Some((i, kind)) = &detected else { continue };
        e.code = match kind {
            Detected::Name(words) => Some(name_request(&mut e.units[*i], words, false)),
            Detected::Fields { declarations, .. } if p.general() => {
                Some(CodeReading::Fields { declarations: declarations.clone() })
            }
            Detected::Calls(_) if p.general() => Some(CodeReading::Calls),
            Detected::Fields { direct: Some(part), .. } | Detected::Calls(Some(part)) if p.provider == "microsoft" => {
                Some(CodeReading::Direct { words: part.text.clone(), gap: part.gap.clone() })
            }
            _ => None,
        };
    }
}

pub fn detect_code(e: &mut Edition, p: &Source, allow_blocks: bool) {
    detect_codes(std::slice::from_mut(e), std::slice::from_ref(p), allow_blocks);
}

fn fixed_material(e: &Edition) -> Option<(usize, String)> {
    let i = code_unit(e)?;
    let unit = &e.units[i];
    unit.fixed.then(|| code::fixed_name(&unit.source))?.map(|words| (i, words))
}

pub fn fixed_name(e: &Edition) -> Option<String> {
    if !e.code_enabled {
        return None;
    }
    fixed_material(e).map(|(_, words)| words)
}

fn name_request(unit: &mut Unit, words: &str, manual: bool) -> CodeReading {
    unit.fixed = false;
    unit.pending = true;
    unit.text.clear();
    CodeReading::Name { words: words.to_owned(), manual }
}

// 完整调用等仍由用户主动选择，只修改候选，不改原版本和原始拼写。
pub fn enable_fixed_name(e: &mut Edition) -> Option<String> {
    if !code_eligible(e) {
        return None;
    }
    let (index, words) = fixed_material(e)?;
    e.code_enabled = true;
    e.code = Some(name_request(&mut e.units[index], &words, true));
    Some(words)
}

pub fn parts_text(e: &Edition) -> String {
    if !e.units.iter().any(|u| !u.fixed && !u.pending) {
        return String::new();
    }
    let mut parts = String::new();
    let mut gap = false;
    for u in &e.units {
        if u.pending {
            gap = true;
            continue;
        }
        // 并发时缺口右边也可能已有译文。复制不能把两半拼成一句，也不夹带预览标记。
        if gap && !parts.is_empty() {
            let breaks = u.before.chars().filter(|&ch| ch == '\n').count();
            for _ in breaks..2 {
                parts.push('\n');
            }
        }
        gap = false;
        parts.push_str(&u.before);
        parts.push_str(&u.text);
    }
    parts
}

// 缺段两侧的译文不能看起来像一句完整的话。缺口标记只用于预览，不进入译文、复制或请求。
pub fn interrupted_text(e: &Edition, zh: bool) -> String {
    let Some(last) = e.units.iter().rposition(|u| !u.pending && !u.fixed) else {
        return String::new();
    };
    let mut text = String::new();
    for (i, u) in e.units.iter().enumerate() {
        if u.pending && i > last {
            break;
        }
        text.push_str(&u.before);
        if u.pending {
            let label = if u.failed { tr(zh, "翻译失败", "Failed") } else { tr(zh, "待译", "Pending") };
            text.push_str(&format!("〔§{} · {label}〕", i + 1));
        } else {
            text.push_str(&u.text);
        }
    }
    text
}

pub fn describe_failure(message: &str, zh: bool) -> String {
    if message == "Section alignment unavailable" {
        tr(
            zh,
            "段落边界未对齐。选择继续可分开翻译余下段落。",
            "Paragraph boundaries changed. Resume to translate the remaining passages separately.",
        )
    } else if message.starts_with("Word ") {
        tr(zh, "未能在译句中定位这个词，可改选短语。", "Could not align this word. Try selecting a phrase.")
    } else if message == "Unseparated readings" {
        tr(
            zh,
            "两种读法未能分开。可重试，或不带前文单译本句。",
            "Readings not separated. Retry or translate without context.",
        )
    } else if message.contains("protected markers") {
        tr(zh, "这段的格式或占位符有变化，已保留原文。", "Formatting or placeholders changed. Source kept.")
    } else if message.starts_with("Translation incomplete") {
        tr(zh, "响应中断，保留已完成的部分。", "Response interrupted. Finished sections are safe.")
    } else if re!(r"(?i)timeout|timed out|超时").is_match(message) {
        tr(zh, "请求超时，稍后可重试。", "Timed out. Retry later.")
    } else {
        tr(
            zh,
            "未收到完整译文，请检查网络或翻译源。",
            "No complete result. Check your connection or provider.",
        )
    }
    .to_owned()
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

fn has_description(work: &[Unit]) -> bool {
    work.get(1).is_some_and(|next| {
        next.pending
            && !next.before.is_empty()
            && next.before.trim().is_empty()
            && item_parts(first_line(&next.source)).is_none()
            && !next.source.contains(['|', '\t'])
            && len16(&work[0].source) + len16(&next.source) <= BLOCK_LIMIT
    })
}

// 覆盖的原文范围包括中间的固定块，真正发给模型的段落不包括它们。
fn plan_group(work: &[Unit], long_form: bool, names: bool) -> (usize, Vec<Protected>) {
    let (budget, separator) = if long_form { (9_600, 32) } else { (BLOCK_LIMIT, 16) };
    let mut sections = Vec::new();
    let (mut count, mut size, mut offset) = (1, 0, 0);
    for (i, unit) in work.iter().enumerate() {
        if long_form && unit.fixed && !names {
            continue;
        }
        if !unit.pending || (!long_form && sections.len() == 8) || unit.source.contains("[[LX") {
            break;
        }
        let source = if names {
            let Some((name, _)) = item_parts(&unit.source) else { break };
            if has_description(&work[i..]) { break; }
            name
        } else {
            if item_parts(first_line(&unit.source)).is_some() { break; }
            unit.source.as_str()
        };
        // 段落标记和行内标记分别编号。按替换后的实际请求估算预算，长链接不占原文长度。
        let section = protect_at(source, offset);
        if !long_form && section.text != source {
            break;
        }
        if !sections.is_empty() {
            size += separator;
        }
        size += if long_form { section.text.len() } else { len16(source) };
        if size > budget {
            break;
        }
        offset = section.next_offset();
        sections.push(section);
        count = i + 1;
    }
    (count, sections)
}

#[derive(Clone)]
enum Body {
    Group(Vec<Protected>),
    Single { packet: Protected, paired: bool, suffix: Option<String>, description: Option<Protected> },
}

#[derive(Clone)]
pub struct Packet {
    pub request: Request,
    revs: Vec<String>,
    body: Body,
    omit_reading: bool,
    show_fragment: bool,
    zh: bool,
}

// 按请求组而不是原文行数计并发；每个组独立保留原段身份和参考范围。
// 一轮在途请求全部结束后才重新选段。成功段可能在缺口两侧，不能从某个游标重发整个尾部。
pub fn next(
    e: &Edition,
    p: &Source,
    zh: bool,
    limit: usize,
    prior: &Range<usize>,
) -> Result<Vec<Packet>, String> {
    if e.origin != p.origin {
        return Err(tr(zh, "服务地址或配置已变化，请重新选择。", "Provider changed. Choose it again.").into());
    }
    if !p.model() && (!e.references.is_empty() || !e.terms.is_empty() || !e.tone.is_empty()) {
        return Err(tr(
            zh,
            "此来源不支持参考信息，请选择模型翻译。",
            "Choose a model to use references or terminology.",
        )
        .into());
    }
    let long_form = p.provider == "index9" && !e.from_ocr;
    let mut packets = Vec::new();
    let mut at = 0;
    while packets.len() < limit {
        let Some(offset) = e.units[at..].iter().position(|u| u.pending) else { break };
        at += offset;
        let mut group = packet(e, p, at, long_form, zh);
        // 手动续译、换源和跨过已完成的缺口都不能顺带重发范围外的旧段。
        if long_form && !e.separate && !e.isolated && !prior.is_empty() && prior.end == at {
            group.request.preceding = passage_context(&e.units[prior.clone()], &group.request.text);
        }
        at += group.revs.len();
        packets.push(group);
    }
    if packets.is_empty() && e.units.iter().all(|u| u.source.trim().is_empty()) {
        return Err(tr(zh, "没有可译文字", "No text").into());
    }
    Ok(packets)
}

fn packet(e: &Edition, p: &Source, index: usize, long_form: bool, zh: bool) -> Packet {
    let work = &e.units[index..];
    let source = work[0].source.as_str();
    let line = first_line(source);
    let item = if p.index() && e.task == "translate" && (!e.separate || source == line) {
        item_parts(line)
    } else { None };
    let batch = p.index() && !e.separate;
    let separate_title = batch && item.is_some() && line == source && has_description(work);
    let (count, sections) = if separate_title {
        (2, Vec::new())
    } else if batch && (item.is_none() || line == source) {
        plan_group(work, long_form, item.is_some())
    } else {
        (1, Vec::new())
    };
    let group = &work[..count];
    // 只有本篇首个实译组带上屏原文。手工添加的参考不受此限制。
    let omit_reading = e.link.is_some() && e.units[..index].iter().any(|u| !u.fixed);
    let mut references = if omit_reading { Vec::new() } else { e.references.clone() };
    let mut purpose = if item.is_some() {
        "item"
    } else if !references.is_empty() && e.context_kind.is_empty() {
        "context"
    } else if !references.is_empty() {
        &e.context_kind
    } else {
        ""
    };
    let (text, body, can_preview) = if let Some(reading) = &e.code {
        // 名称只送拆词后的材料。字段和调用的释义需要原文，但不把完整代码交给独立解读入口。
        purpose = match reading {
            CodeReading::Name { .. } => "code_name",
            CodeReading::Fields { .. } => "code_fields",
            CodeReading::Calls => "code_calls",
            CodeReading::Direct { .. } => "code_terms",
        };
        let packet = protect(reading.material().unwrap_or(source));
        let text = packet.text.clone();
        let body = Body::Single { packet, paired: false, suffix: None, description: None };
        (text, body, true)
    } else if sections.len() > 1 {
        let mut text = String::new();
        for (i, part) in sections.iter().enumerate() {
            if i != 0 {
                text.push_str(&format!("\n[[LXB{i}]]\n"));
            }
            text.push_str(&part.text);
        }
        (text, Body::Group(sections), long_form)
    } else {
        let packet = sections
            .into_iter()
            .next()
            .unwrap_or_else(|| protect(item.map_or(source, |(name, _)| name)));
        let explanation = if separate_title {
            work[1].source.trim()
        } else if item.is_some() {
            source[line.len()..].trim()
        } else { "" };
        let description = (!explanation.is_empty()).then(|| protect(explanation));
        let combined =
            if p.index() && e.units.len() == 1 && e.context_kind == "reading" && packet.text == source {
                references.last().and_then(|s| continuation(s, source))
            } else {
                None
            };
        let paired = combined.is_some();
        let text = if let Some(both) = combined {
            references.clear();
            purpose = "continuation";
            format!("{source}\n[[LXPAIR]]\n{both}")
        } else if let Some(detail) = &description {
            format!("{}\n[[LXTITLE]]\n{}", packet.text, detail.text)
        } else {
            packet.text.clone()
        };
        let preview = !paired
            && item.is_none()
            && !source.contains("[[LX")
            && (long_form || packet.text == source);
        let body =
            Body::Single { packet, paired, suffix: item.map(|(_, suffix)| suffix.to_owned()), description };
        (text, body, preview)
    };
    let show_fragment = if e.from_ocr {
        // 仅屏蔽覆盖限定句及之前的包。并发前组是否已回填，由 preview 按当前段落身份判断。
        group.iter().all(|u| !u.source.contains("[[LX"))
            && qualifier_end(&e.units).is_none_or(|end| end < index)
    } else {
        can_preview && !waiting_on_qualifier(&e.units)
    };
    Packet {
        request: Request {
            text,
            from: e.from.clone(),
            to: e.to.clone(),
            task: e.task.clone(),
            purpose: purpose.into(),
            references,
            terms: unit_terms(group, &e.terms),
            tone: e.tone.clone(),
            ..Default::default()
        },
        revs: group.iter().map(|u| u.rev.clone()).collect(),
        body,
        omit_reading,
        show_fragment,
        zh,
    }
}

fn split_pair<'a>(text: &'a str, marker: &str) -> Option<(&'a str, &'a str)> {
    let (first, second) = text.split_once(marker)?;
    let (first, second) = (first.trim(), second.trim());
    (!first.is_empty() && !second.is_empty() && !second.contains(marker)).then_some((first, second))
}

fn restore_quantity(title: &str, suffix: &str) -> Result<String, &'static str> {
    let name = re!(r"\s*[×✕]\s*[0-9]+\s*$").replace(title, "");
    if name.trim().is_empty() {
        return Err("Empty translation");
    }
    Ok(format!("{name}{suffix}"))
}

// 名称和独立读法都只有一行。看见完整分隔符前，不把下一行归到第一段。
fn preview_pair<'a>(text: &'a str, marker: &str) -> (&'a str, Option<&'a str>) {
    if let Some((first, rest)) = text.split_once(marker) {
        return (first.trim(), Some(rest.trim()));
    }
    let first = first_line(text.trim());
    let first = match first.rfind("[[LX") {
        Some(at) if marker.starts_with(&first[at..]) => &first[..at],
        _ => first,
    };
    (first, None)
}

fn append(out: &mut Vec<Unit>, unit: &Unit, result: &str, strict: bool, omit_reading: bool) {
    let corrected;
    let translation = if strict {
        corrected = strict_weekday(&unit.source, result);
        &corrected
    } else {
        result
    };
    for (i, (source, text)) in align_text(&unit.source, translation).into_iter().enumerate() {
        // 首句沿用原段身份。后续句以及单个块内拆出的用途说明归同一原段。
        out.push(Unit {
            rev: if i == 0 && !unit.rev.is_empty() { unit.rev.clone() } else { uid() },
            split_from: if i == 0 || !unit.split_from.is_empty() {
                unit.split_from.clone()
            } else {
                unit.rev.clone()
            },
            before: if i == 0 { unit.before.clone() } else { String::new() },
            source: source.to_owned(),
            text: text.to_owned(),
            continues: i == 0 && unit.continues,
            no_context: omit_reading,
            ..Default::default()
        });
    }
}

const MISALIGNED: &str = "Section alignment unavailable";

impl Packet {
    // 并发的前一段合入后可能拆成多句，后面各段的下标随之移动，只能按身份查找。
    fn locate(&self, e: &Edition) -> Option<usize> {
        let first = self.revs.first().filter(|id| !id.is_empty())?;
        let index = e.units.iter().position(|u| u.pending && u.rev == *first)?;
        let units = e.units.get(index..index + self.revs.len())?;
        units.iter().zip(&self.revs).all(|(u, rev)| (u.pending || u.fixed) && u.rev == *rev).then_some(index)
    }

    pub fn mark_failed(&self, e: &mut Edition) {
        if let Some(at) = self.locate(e) {
            for unit in &mut e.units[at..at + self.revs.len()] {
                if unit.pending {
                    unit.failed = true;
                }
            }
        }
    }

    // 只有服务已明确报超长才细分，仍由用户选择是否续译。保留原段身份，以便其它
    // 版本中的同一缺段也能随续译落位。双读法、表格和代码等不能任意拆开。
    pub fn reduce_on_retry(&self, e: &mut Edition) -> bool {
        if self.revs.len() > 1 || matches!(self.body, Body::Single { description: Some(_), .. }) {
            e.separate = true;
            return true;
        }
        let Some(at) = self.locate(e) else { return false };
        if e.code.is_some() || matches!(self.body, Body::Single { paired: true, .. } | Body::Single { suffix: Some(_), .. }) {
            return false;
        }
        let unit = &mut e.units[at];
        let Some((left, gap, right)) = crate::text::retry_halves(&unit.source) else { return false };
        if !e.terms.is_empty() && crate::text::match_terms(&unit.source, &e.terms).iter().any(|term| {
            crate::text::match_terms(left, std::slice::from_ref(term)).is_empty()
                && crate::text::match_terms(right, std::slice::from_ref(term)).is_empty()
        }) {
            return false;
        }
        let tail = Unit {
            rev: uid(),
            split_from: unit.rev.clone(),
            source: right.to_owned(),
            before: gap.to_owned(),
            pending: true,
            failed: true,
            no_context: e.link.is_some(),
            ..Default::default()
        };
        unit.source.truncate(left.len());
        unit.qualifier.take();
        e.units.insert(at + 1, tail);
        e.separate = true;
        true
    }

    pub fn preview(&self, e: &Edition, partial: &str) -> Option<String> {
        self.render_draft(e, partial, true)
    }

    pub fn fragment(&self, e: &Edition, partial: &str) -> Option<String> {
        // 已完成的包由正文单独展示。错误页只取中断这一包，同样必须先还原格式和段落。
        self.render_draft(e, partial, false)
    }

    fn render_draft(&self, e: &Edition, partial: &str, include_prior: bool) -> Option<String> {
        if !self.show_fragment || partial.trim().is_empty() {
            return None;
        }
        let index = self.locate(e)?;
        if e.units[..index].iter().any(|u| u.pending) {
            return None;
        }
        let formatted;
        let partial = if self.request.text.contains("[[LX") {
            formatted = canonical_markers(partial, true);
            formatted.as_ref()
        } else {
            partial
        };
        let mut text = String::new();
        let mut seam = None;
        let mut push = |unit: &Unit, value: &str| {
            if unit.continues {
                seam = Some(text.len());
            }
            text.push_str(&unit.before);
            text.push_str(value);
        };
        if include_prior {
            for unit in &e.units[..index] {
                push(unit, &unit.text);
            }
        }
        let work = &e.units[index..index + self.revs.len()];
        match &self.body {
            Body::Group(sections) => {
                let mut parts = grouped_parts(partial, sections, true)?.into_iter();
                for unit in work {
                    // 未看到后一段正文前，不能把其前面的代码块接到仍在生成的句子中间。
                    if parts.len() == 0 {
                        break;
                    }
                    if unit.fixed {
                        push(unit, &unit.text);
                    } else {
                        let part = parts.next()?;
                        if self.request.purpose == "item" && parts.len() > 0 {
                            let (_, suffix) = item_parts(&unit.source)?;
                            push(unit, &restore_quantity(&part, suffix).ok()?);
                        } else {
                            push(unit, &part);
                        }
                    }
                }
            }
            Body::Single { packet, paired: true, .. } => {
                let (first, rest) = preview_pair(partial, "[[LXPAIR]]");
                let standalone = packet.preview(first)?;
                let mut readings = format!("{}{standalone}", tr(self.zh, "若独立说：", "If separate: "));
                if let Some(joined) = rest.and_then(|s| packet.preview(s)) {
                    readings.push('\n');
                    readings.push_str(tr(self.zh, "若接上句：", "If continued: "));
                    readings.push_str(&joined);
                }
                push(&work[0], &readings);
            }
            Body::Single { packet, suffix: Some(suffix), description, .. } => {
                let (name, rest) = if description.is_some() {
                    preview_pair(partial, "[[LXTITLE]]")
                } else {
                    (partial, None)
                };
                let mut title = packet.preview(name)?;
                // 只在名称已收齐时补上原始数量，不把正在生成的数量重复拼接。
                if let Some(quantity) = re!(r"\s*[×✕]\s*[0-9]*\s*$").find(&title) {
                    title.truncate(quantity.start());
                }
                if title.trim().is_empty() {
                    return None;
                }
                if rest.is_some() {
                    title.push_str(suffix);
                }
                push(&work[0], &title);
                if let Some(detail) = description.as_ref().zip(rest).and_then(|(d, s)| d.preview(s)) {
                    if let Some(unit) = work.get(1) {
                        push(unit, &detail);
                    } else {
                        let source = &work[0].source;
                        let tail = &source[first_line(source).len()..];
                        text.push_str(&tail[..tail.len() - tail.trim_start().len()]);
                        text.push_str(&detail);
                    }
                }
            }
            Body::Single { packet, .. } => push(&work[0], &packet.preview(partial)?),
        }
        if e.from_ocr && e.units.iter().skip(1).any(|u| u.continues) {
            if !include_prior && e.units[..index].iter().any(|u| u.continues) {
                return Some(text.trim_start().to_owned());
            }
            // 书签可能就在当前流式组内。没有越过书签时，只收到了上屏重合的内容。
            let (old, fresh) = text.split_at(seam?);
            let label = tr(self.zh, "从这里接读", "Continue here");
            return Some(format!("{}\n\n── {label} ──\n{}", old.trim_end(), fresh.trim_start()));
        }
        Some(text.trim_start().to_owned())
    }

    pub fn apply(
        &self,
        e: &mut Edition,
        translation: &str,
        zh: bool,
        prior: &mut Range<usize>,
    ) -> Result<(), String> {
        let index = self.locate(e).ok_or_else(|| {
            tr(zh, "待译段落已变化，请重新选择。", "Pending passages changed. Choose them again.").to_owned()
        })?;
        // 先在局部缓冲区恢复整组、检查标记和读法，全部成立后才能替换待译块。
        let (built, alternative) = self.restore(e, index, translation.trim()).map_err(|message| {
            if message == MISALIGNED {
                e.separate = true;
            }
            describe_failure(message, zh)
        })?;
        if let Some(variant) = alternative {
            e.ambiguous = true;
            e.alternative = variant;
        }
        // 回填会把原段拆成多句。只从本轮连续完成的原段中取前文，范围按回填后的下标记。
        if prior.end != index {
            prior.start = index;
        }
        prior.end = index + built.len();
        e.units.splice(index..index + self.revs.len(), built);
        Ok(())
    }

    fn restore(
        &self,
        e: &Edition,
        index: usize,
        translated: &str,
    ) -> Result<(Vec<Unit>, Option<String>), &'static str> {
        let work = &e.units[index..index + self.revs.len()];
        let formatted;
        let translated = if self.request.text.contains("[[LX") {
            formatted = canonical_markers(translated, false);
            formatted.as_ref()
        } else {
            translated
        };
        let strict = e.to == "en" && e.task == "write";
        let mut built = Vec::new();
        let add =
            |out: &mut Vec<Unit>, unit: &Unit, text: &str| append(out, unit, text, strict, self.omit_reading);
        let (packet, paired, suffix, description) = match &self.body {
            Body::Group(sections) => {
                let mut parts = grouped_parts(translated, sections, false).ok_or(MISALIGNED)?.into_iter();
                for unit in work {
                    if unit.fixed {
                        built.push(unit.clone());
                    } else {
                        let mut part = parts.next().ok_or(MISALIGNED)?;
                        if self.request.purpose == "item" {
                            let (_, suffix) = item_parts(&unit.source).ok_or(MISALIGNED)?;
                            part = restore_quantity(&part, suffix)?;
                        }
                        add(&mut built, unit, &part);
                    }
                }
                return Ok((built, None));
            }
            Body::Single { packet, paired, suffix, description } => (packet, paired, suffix, description),
        };

        let (primary, alternative) = if *paired {
            let (a, b) = split_pair(translated, "[[LXPAIR]]").ok_or("Unseparated readings")?;
            (a, Some(b.to_owned()))
        } else {
            (translated, None)
        };
        let (name, detail) = if let Some(description) = description {
            let (name, part) = split_pair(primary, "[[LXTITLE]]").ok_or(MISALIGNED)?;
            (name, description.restore(part)?)
        } else {
            (primary, String::new())
        };
        let mut result = packet.restore(name)?;
        if result.is_empty() {
            return Err("Empty translation");
        }
        if let Some(suffix) = suffix {
            result = restore_quantity(&result, suffix)?;
        }
        if !work.iter().any(|u| u.source.contains("[[LX"))
            && (result.contains("[[LX")
                || detail.contains("[[LX")
                || alternative.as_ref().is_some_and(|s| s.contains("[[LX")))
        {
            return Err(MARKER_ERROR);
        }
        let first = &work[0];
        if e.code.is_some() {
            // 释义不是逐句翻译。整块沿用原段身份，缺项说明由预览单独显示。
            built.push(Unit {
                rev: first.rev.clone(),
                before: first.before.clone(),
                source: first.source.clone(),
                text: result,
                ..Unit::default()
            });
        } else if detail.is_empty() {
            add(&mut built, first, &result);
        } else {
            // 物品名独立复制；说明句的修订身份用于以后核对用途，不能改取任意相邻段。
            let line = first_line(&first.source);
            let mut title = first.clone();
            title.source = line.to_owned();
            add(&mut built, &title, &result);
            let begin = built.len();
            let inline;
            let explanation = if let Some(unit) = work.get(1) {
                unit
            } else {
                let rest = &first.source[line.len()..];
                let offset = rest.len() - rest.trim_start().len();
                inline = Unit {
                    split_from: first.rev.clone(),
                    source: rest.trim().to_owned(),
                    before: rest[..offset].to_owned(),
                    ..Default::default()
                };
                &inline
            };
            add(&mut built, explanation, &detail);
            if !e.isolated {
                let keys = built[begin..].iter().map(|u| u.rev.clone()).collect();
                built[begin - 1].usage = Some(Usage { keys, text: crate::text::usage_context(&explanation.source) });
            }
        }
        Ok((built, alternative))
    }
}
