use super::{compare, spoken_number, tr, Measure};
use std::borrow::Cow;
use std::ops::Range;

struct Mark {
    range: Range<usize>,
    value: String,
}

fn number(s: &str) -> Option<u32> {
    s.parse().ok().or_else(|| spoken_number(s))
}

fn dates(s: &str) -> Vec<Mark> {
    const MONTH: &str = r"(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?";
    let months = ["jan","feb","mar","apr","may","jun","jul","aug","sep","oct","nov","dec"];
    let pat = re!(&format!(concat!(
        r"(?i)(?:([12][0-9]{{3}})[-/]([01]?[0-9])[-/]([0-3]?[0-9])",
        r"|(?:([12][0-9]{{3}})年\s*)?([0-9一二三四五六七八九十]{{1,2}})\s*月\s*([0-9一二三四五六七八九十]{{1,3}})\s*[日号]",
        r"|(?-u:\b){0}\s+([0-3]?[0-9])(?:st|nd|rd|th)?(?:,?\s+([12][0-9]{{3}}))?(?-u:\b)",
        r"|(?-u:\b)([0-3]?[0-9])(?:st|nd|rd|th)?\s+{0}(?:,?\s+([12][0-9]{{3}}))?(?-u:\b))",
    ), MONTH));
    pat.captures_iter(s).filter_map(|c| {
        let m = c.get(0)?;
        if s[..m.start()].ends_with(|ch: char| ch.is_ascii_digit())
            || s[m.end()..].starts_with(|ch: char| ch.is_ascii_digit()) { return None; }
        let (year, month, day) = if c.get(1).is_some() {
            (1, 2, 3)
        } else if c.get(5).is_some() {
            (4, 5, 6)
        } else if c.get(7).is_some() {
            (9, 7, 8)
        } else {
            (12, 11, 10)
        };
        let month = number(&c[month]).or_else(|| {
            let name = c[month].get(..3)?;
            months.iter().position(|v| name.eq_ignore_ascii_case(v)).map(|i| i as u32 + 1)
        })?;
        let day = number(&c[day])?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) { return None; }
        let year = c.get(year).map_or("", |n| n.as_str());
        Some(Mark { range: m.range(), value: format!("{year}-{month}-{day}") })
    }).collect()
}

fn clocks(s: &str) -> Vec<Mark> {
    let pat = re!(concat!(
        r"(?i)(凌晨|早上|上午|中午|下午|傍晚|晚上)?[ \t]*",
        r"([0-9]{1,2}|[一二三四五六七八九十两]{1,3})",
        r"(?::([0-5][0-9])(?::([0-5][0-9]))?(?:[ \t]*([ap])\.?m\.?(?-u:\b))?",
        r"|[ \t]*([ap])\.?m\.?(?-u:\b)|[点點时時](?:([0-9]{1,2}|[一二三四五六七八九十零]{1,3})分|(半)|整|钟)?)"
    ));
    pat.captures_iter(s).filter_map(|c| {
        let m = c.get(0)?;
        if s[..m.start()].ends_with(|ch: char| ch.is_ascii_digit())
            || s[m.end()..].starts_with(|ch: char| ch.is_ascii_digit()) { return None; }
        let mut hour = number(&c[2])?;
        let minute = match c.get(3).or_else(|| c.get(7)) {
            Some(n) => number(n.as_str())?,
            None if c.get(8).is_some() => 30,
            None => 0,
        };
        let period = c.get(1).or_else(|| c.get(5)).or_else(|| c.get(6)).map(|m| m.as_str());
        match period {
            Some("p" | "P" | "下午" | "晚上" | "傍晚") if hour < 12 => hour += 12,
            Some("a" | "A" | "凌晨") if hour == 12 => hour = 0,
            Some("中午") if (1..=3).contains(&hour) => hour += 12,
            _ => {}
        }
        if hour > 23 || minute > 59 { return None; }
        let sec = c.get(4).map_or("00", |m| m.as_str());
        Some(Mark { range: m.range(), value: format!("{hour}:{minute}:{sec}") })
    }).collect()
}

fn weekday(s: &str) -> Option<(&str, usize)> {
    let mut days = re!(concat!(
        r"(?i)(?-u:\b)(monday|tuesday|wednesday|thursday|friday|saturday|sunday)(?-u:\b)",
        r"|(?:星期|礼拜|週|周)([一二三四五六日天])|([月火水木金土日])曜日"
    )).captures_iter(s);
    let c = days.next()?;
    if days.next().is_some() { return None; }
    let index = if let Some(day) = c.get(1) {
        ["mon","tue","wed","thu","fri","sat","sun"].iter()
            .position(|name| day.as_str()[..3].eq_ignore_ascii_case(name))?
    } else if let Some(day) = c.get(2) {
        "一二三四五六日天".chars().position(|v| day.as_str().starts_with(v))?.min(6)
    } else {
        "月火水木金土日".chars().position(|v| c[3].starts_with(v))?
    };
    Some((c.get(0)?.as_str(), index))
}

fn mask<'a>(text: &'a str, marks: &mut [Mark]) -> Cow<'a, str> {
    if marks.is_empty() { return Cow::Borrowed(text); }
    marks.sort_unstable_by_key(|m| m.range.start);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for m in marks {
        if cursor > m.range.start { continue; }
        out.push_str(&text[cursor..m.range.start]);
        out.push(' ');
        cursor = m.range.end;
    }
    out.push_str(&text[cursor..]);
    Cow::Owned(out)
}

fn values(text: &str, marks: &[Mark]) -> Vec<Measure> {
    marks.iter().map(|m| Measure {
        key: m.value.clone(), label: text[m.range.clone()].trim().into(), ..Default::default()
    }).collect()
}

// 只在双方都能认出日期或时刻时做对应比较。不因为出现 18:30 或 2026/03/09
// 就跳过同一篇中票数、价格等其它数字。月日在前还是在后不明确的 3/4 不猜。
pub(super) fn check<'a>(a: &'a str, b: &'a str, zh: bool, notes: &mut Vec<String>) -> (Cow<'a, str>, Cow<'a, str>) {
    if let (Some((x, i)), Some((y, j))) = (weekday(a), weekday(b)) {
        if i != j {
            notes.push(format!("{}{x} → {y}", tr(zh, "请核对星期：", "Check weekday: ")));
        }
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (name, read) in [
        (tr(zh, "日期", "date"), dates as fn(&str) -> Vec<Mark>),
        (tr(zh, "时刻", "time"), clocks),
    ] {
        let x = read(a);
        if x.is_empty() { continue; }
        let y = read(b);
        if y.is_empty() { continue; }
        compare(notes, name, &values(a, &x), &values(b, &y), zh);
        left.extend(x);
        right.extend(y);
    }
    (mask(a, &mut left), mask(b, &mut right))
}
