//! Microsoft、有道和彩云的免密钥接口。签名参数须与各自官方客户端一致，改动任何一项都可能被拒。
use crate::domain::{civil_date, now, Request, Source};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use md5::Md5;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::form_urlencoded;
use uuid::Uuid;
use wox_plugin::StartHttpRequestOption;

pub(super) const MICROSOFT: &str = "https://api.cognitive.microsofttranslator.com/translate";
pub(super) const YOUDAO: &str = "https://dict.youdao.com/dicttranslate";
pub(super) const CAIYUN: &str = "https://api.interpreter.caiyunai.com/v1/translator";
const CAIYUN_LOGIN: &str = "https://api.interpreter.caiyunai.com/v1/user/jwt/generate";

const MICROSOFT_KEY: [u8; 64] = [
    0xa2, 0x29, 0x3a, 0x3d, 0xd0, 0xdd, 0x32, 0x73, 0x97, 0x7a, 0x64, 0xdb, 0xc2, 0xf3, 0x27, 0xf5, 0xd7,
    0xbf, 0x87, 0xd9, 0x45, 0x9d, 0xf0, 0x5a, 0x09, 0x66, 0xc6, 0x30, 0xc6, 0x6a, 0xaa, 0x84, 0x9a, 0x41,
    0xaa, 0x94, 0x3a, 0xa8, 0xd5, 0x1a, 0x6e, 0x4d, 0xaa, 0xc9, 0xa3, 0x70, 0x12, 0x35, 0xc7, 0xeb, 0x12,
    0xf6, 0xe8, 0x23, 0x07, 0x9e, 0x47, 0x10, 0x95, 0x91, 0x88, 0x55, 0xd8, 0x17,
];
const CAIYUN_BROWSER: &str = "beba19f9d7f10c74c98334c9e8afcd34";
const CAIYUN_HEADERS: &[(&str, &str)] = &[
    ("accept", "application/json, text/plain, */*"),
    ("accept-language", "zh-CN,zh;q=0.9,en;q=0.8,en-GB;q=0.7,en-US;q=0.6"),
    ("app-name", "xy"),
    ("cache-control", "no-cache"),
    ("content-type", "application/json"),
    ("device-id", ""),
    ("origin", "https://fanyi.caiyunapp.com"),
    ("os-type", "web"),
    ("os-version", ""),
    ("pragma", "no-cache"),
    ("referer", "https://fanyi.caiyunapp.com/"),
    ("sec-ch-ua", r#""Chromium";v="106", "Microsoft Edge";v="106", "Not;A=Brand";v="99""#),
    ("sec-ch-ua-mobile", "?0"),
    ("sec-ch-ua-platform", r#""Windows""#),
    ("sec-fetch-dest", "empty"),
    ("sec-fetch-mode", "cors"),
    ("sec-fetch-site", "cross-site"),
    ("x-authorization", "token:qgemv4jr1y38jyq6vhvi"),
];

// 三家只有中文的代码与本插件不同，其余语言和 auto 原样传递。
fn code<'a>(lang: &'a str, chinese: &'a str) -> &'a str {
    if lang == "zh" {
        chinese
    } else {
        lang
    }
}

pub(super) fn request(p: &Source, r: &Request, jwt: &str) -> StartHttpRequestOption {
    match p.provider.as_str() {
        "microsoft" => microsoft(r),
        "youdao" => youdao(r),
        _ => caiyun(r, jwt),
    }
}

fn microsoft(r: &Request) -> StartHttpRequestOption {
    // 签名覆盖去掉协议头的完整地址，发送的地址必须与它逐字相同。
    let mut address =
        format!("{}?api-version=3.0&to={}", &MICROSOFT["https://".len()..], code(&r.to, "zh-CN"));
    if r.from != "auto" {
        address.push_str("&from=");
        address.push_str(code(&r.from, "zh-CN"));
    }
    StartHttpRequestOption::new(format!("https://{address}"))
        .header("Content-Type", "application/json")
        .header("X-MT-Signature", microsoft_signature(&address))
        .body(json!([{"Text": r.text}]).to_string())
}

fn microsoft_signature(address: &str) -> String {
    let ms = now();
    let (year, month, day) = civil_date(ms);
    // 1970-01-01 是星期四。
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(ms / 86_400_000 % 7) as usize];
    let month =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][month - 1];
    let date = format!(
        "{weekday}, {day:02} {month} {year} {:02}:{:02}:{:02} GMT",
        ms / 3_600_000 % 24,
        ms / 60_000 % 60,
        ms / 1_000 % 60
    );
    let guid = Uuid::new_v4().simple().to_string();
    let escaped: String = form_urlencoded::byte_serialize(address.as_bytes()).collect();
    let message = format!("MSTranslatorAndroidApp{escaped}{date}{guid}").to_lowercase();
    // 密钥恰好是 SHA-256 的一个分组，HMAC 无需先压缩或补零。
    let inner =
        Sha256::new().chain_update(MICROSOFT_KEY.map(|b| b ^ 0x36)).chain_update(message).finalize();
    let mac = Sha256::new().chain_update(MICROSOFT_KEY.map(|b| b ^ 0x5c)).chain_update(inner).finalize();
    format!("MSTranslatorAndroidApp::{}::{date}::{guid}", STANDARD.encode(mac))
}

fn youdao(r: &Request) -> StartHttpRequestOption {
    let time = now().to_string();
    let sign = format!(
        "{:x}",
        Md5::digest(format!("client=deskdict&mysticTime={time}&product=deskdict&key=cybibtzhdwayqjmrncst"))
    );
    // 请求 ID 的末位是前 16 位字符编码之和的校验码。
    let mut id = Uuid::new_v4().simple().to_string()[..16].to_owned();
    let sum: usize = id.bytes().map(usize::from).sum();
    id.push(char::from(b"0123456789abcdef"[sum % 16]));
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("keyfrom", "deskdict.main"),
            ("client", "deskdict"),
            ("from", code(&r.from, "zh-CHS")),
            ("to", code(&r.to, "zh-CHS")),
            ("keyid", "deskdict"),
            ("mysticTime", time.as_str()),
            ("pointParam", "client,product,mysticTime"),
            ("sign", sign.as_str()),
            ("domain", "0"),
            ("useTerm", "false"),
            ("noCheckPrivate", "false"),
            ("recTerms", "[]"),
            ("id", id.as_str()),
            ("vendor", "fanyiweb_navigation"),
            ("in", "YoudaoDict_fanyiweb_navigation"),
            ("appVer", "11.2.0.0"),
            ("appZengqiang", "0"),
            ("abTest", "0"),
            ("model", "LENOVO"),
            ("screen", "1920*1080"),
            ("OsVersion", "10.0.19045"),
            ("network", "none"),
            ("mid", "windows10.0.19045"),
            ("appVersion", "11.2.0.0"),
            ("product", "deskdict"),
            ("source", "mine_transtab_realtime"),
        ])
        .finish();
    let body = form_urlencoded::Serializer::new(String::new()).append_pair("i", &r.text).finish();
    StartHttpRequestOption::new(format!("{YOUDAO}?{query}"))
        .header("Accept", "*/*")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("User-Agent", "Youdao Desktop Dict (Windows NT 10.0)")
        .header("Cookie", "DESKDICT_VENDOR=unknown")
        .body(body)
}

fn caiyun(r: &Request, jwt: &str) -> StartHttpRequestOption {
    let body = json!({
        "source": r.text, "trans_type": format!("{}2{}", r.from, r.to), "request_id": "web_fanyi",
        "media": "text", "os_type": "web", "dict": true, "cached": true, "replaced": true,
        "detect": true, "browser_id": CAIYUN_BROWSER
    });
    CAIYUN_HEADERS
        .iter()
        .fold(StartHttpRequestOption::new(CAIYUN), |option, &(key, value)| option.header(key, value))
        .header("t-authorization", jwt)
        .body(body.to_string())
}

pub fn caiyun_login(idle: i32) -> StartHttpRequestOption {
    CAIYUN_HEADERS
        .iter()
        .fold(StartHttpRequestOption::new(CAIYUN_LOGIN), |option, &(key, value)| option.header(key, value))
        .method("POST")
        .follow_redirects(false)
        .max_response_bytes(64 * 1024)
        .timeout_ms(idle.min(3_000))
        .body(json!({"browser_id": CAIYUN_BROWSER}).to_string())
}

/// 返回 JWT 及其到期的毫秒时间戳。令牌未写明到期时间时记为 0，下次翻译重新登录。
pub fn caiyun_token(body: &str) -> Option<(String, u64)> {
    let doc: Value = serde_json::from_str(body).ok()?;
    let jwt = doc["jwt"].as_str()?.trim();
    if jwt.is_empty() {
        return None;
    }
    let expires = jwt
        .split('.')
        .nth(1)
        .and_then(|part| URL_SAFE_NO_PAD.decode(part).ok())
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|claims| claims["exp"].as_u64())
        .unwrap_or(0);
    Some((jwt.to_owned(), expires.saturating_mul(1_000)))
}

pub(super) fn microsoft_text(doc: &Value) -> Option<String> {
    doc[0]["translations"][0]["text"].as_str().map(str::to_owned)
}

pub(super) fn line_breaks(text: &str) -> Vec<String> {
    crate::text::re!(r"[ \t]*(?:\r\n?|\n)[ \t]*")
        .find_iter(text)
        .map(|m| m.as_str().to_owned())
        .collect()
}

pub(super) fn youdao_text(doc: &Value, breaks: &[String]) -> Option<String> {
    let rows = doc["translateResult"].as_array()?;
    // 内层是句片段，外层不一定按行。只有和原文逐行对应时才还原换行与缩进。
    let aligned = rows.len() == breaks.len() + 1;
    let mut text = String::new();
    for (index, row) in rows.iter().enumerate() {
        let mut line = String::new();
        for part in row.as_array()? {
            line.push_str(part["tgt"].as_str()?);
        }
        if line.trim().is_empty() {
            return None;
        }
        if aligned {
            if index > 0 {
                text.push_str(&breaks[index - 1]);
            }
            text.push_str(line.trim());
        } else {
            text.push_str(&line);
        }
    }
    Some(text)
}

pub(super) fn caiyun_text(doc: &Value) -> Option<String> {
    // 译文先做 Base64，再把字母按 ROT13 替换。
    let encoded: Vec<u8> = doc["target"]
        .as_str()?
        .bytes()
        .map(|b| match b {
            b'a'..=b'm' | b'A'..=b'M' => b + 13,
            b'n'..=b'z' | b'N'..=b'Z' => b - 13,
            _ => b,
        })
        .collect();
    String::from_utf8(STANDARD.decode(encoded).ok()?).ok()
}
