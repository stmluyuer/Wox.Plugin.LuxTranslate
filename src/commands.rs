use crate::domain::Input;
use wox_plugin::{Query, QueryType};

pub const LANGUAGES: [&str; 9] = ["auto", "zh", "en", "ja", "ko", "ru", "ar", "fr", "de"];

pub fn language(code: &str) -> bool {
    code != "auto" && LANGUAGES.contains(&code)
}

pub fn hex(value: &str, n: usize) -> bool {
    value.len() == n && value.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

pub fn document_route(route: &str) -> bool {
    let mut it = route.split(' ');
    matches!(it.next(), Some("/entry" | "/sections"))
        && it.next().is_some_and(|id| hex(id, 12))
        && it.next().is_none_or(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && it.next().is_none()
}

pub fn parse(q: &Query) -> Input {
    if q.query_type == QueryType::Selection {
        return Input { origin: "selection".into(), text: q.selection.text.clone(), ..Input::default() };
    }
    let mut input = Input { origin: "input".into(), ..Input::default() };
    let mut raw = q.search.as_str();
    if let Some(route) = q.context_data.get("luxDocument").filter(|_| raw.is_empty()) {
        if !document_route(route) {
            input.page = "entry".into();
            return input;
        }
        raw = route;
    }
    let legacy = raw.split_once(' ');
    if legacy.is_some_and(|(prefix, n)| {
        (prefix == "/截图" || prefix.eq_ignore_ascii_case("/screen"))
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    }) {
        input.page = "home".into();
        return input;
    }
    if matches!(
        raw.split(|c: char| c.is_whitespace() || c == '=').next().unwrap_or("").to_ascii_lowercase().as_str(),
        "--refresh" | "--config"
    ) {
        input.page = "literal".into();
        input.text = raw.into();
        return input;
    }

    // 仅剥离一个命令分隔符，字面模式下不能吃掉用户的缩进或把下一行当作命令。
    let mut literal = false;
    while let Some(after) = raw.strip_prefix('/') {
        let n = after.find(char::is_whitespace).unwrap_or(after.len());
        let token = &after[..n];
        let rest = &after[n..];
        let rest = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix([' ', '\t', '\n'])).unwrap_or(rest);
        let cmd = token.to_ascii_lowercase();
        input.explicit = true;
        match cmd.as_str() {
            "help" | "last" | "history" | "recent" | "terms" | "access" | "sections" | "entry" | "start"
            | "stop" | "attach" | "hide" | "cancel" => {
                input.page = cmd;
                input.text = rest.trim().into();
                return input;
            }
            prefix if prefix.starts_with("ref:") => {
                input.attachment_key = prefix[4..].to_owned();
                input.page = if hex(&input.attachment_key, 32) { "attach" } else { "expired" }.into();
                input.origin = "ocr".into();
                input.text = rest.into();
                return input;
            }
            _ if cmd == "text" || cmd == "ocr" || cmd.starts_with("ocr:") => {
                if cmd != "text" {
                    input.origin = "ocr".into();
                }
                raw = rest;
                literal = true;
                break;
            }
            "9" => input.provider = "index9".into(),
            "35" | "pro" => input.provider = "index35".into(),
            "microsoft" | "youdao" | "deepl" | "caiyun" => input.provider = cmd,
            "bing" => input.provider = "microsoft".into(),
            "read" | "book" | "write" => {
                if input.mode != "single" {
                    input.mode = cmd;
                }
            }
            "once" => input.mode = "single".into(),
            "bar" | "panel" | "copy" => input.display = cmd,
            _ if cmd.starts_with("via:") && cmd.len() > 4 => input.provider = token[4..].into(),
            _ => {
                let (from, to) = cmd.split_once(':').unwrap_or(("", &cmd));
                if !(from.is_empty() || LANGUAGES.contains(&from)) || !language(to) {
                    input.page = "literal".into();
                    input.text = raw.into();
                    return input;
                }
                input.from = from.into();
                input.to = to.into();
            }
        }
        raw = rest.trim_start();
    }
    input.text = if literal {
        raw
    } else {
        raw.strip_prefix("-- ").or_else(|| raw.strip_prefix("--\t")).unwrap_or(raw)
    }
    .into();
    if input.text.trim().is_empty() {
        input.page = if input.mode == "read" {
            "read"
        } else if input.explicit {
            "help"
        } else {
            "home"
        }
        .into();
    }
    input
}
