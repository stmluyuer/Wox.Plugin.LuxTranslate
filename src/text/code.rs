use crate::domain::CodeGap;

pub(crate) enum Detected {
    Name(String),
    Fields { declarations: String, direct: Option<Direct> },
    Calls(Option<Direct>),
}

pub(crate) struct Direct {
    pub text: String,
    pub gap: Option<CodeGap>,
}

// 只切 ASCII 名称。HTTPServer 在 S 前断开，Player2、Vector3 保留编号。
fn words(name: &str) -> String {
    let mut result = String::new();
    for part in name.split('_').filter(|s| !s.is_empty()) {
        if !result.is_empty() {
            result.push(' ');
        }
        let bytes = part.as_bytes();
        for (i, b) in bytes.iter().copied().enumerate() {
            if i > 0 && b.is_ascii_uppercase()
                && (!bytes[i - 1].is_ascii_uppercase()
                    || bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase))
            {
                result.push(' ');
            }
            result.push(char::from(if i == 0 { b.to_ascii_uppercase() } else { b }));
        }
    }
    result
}

fn uncertain(name: &str) -> bool {
    re!(r"^[0-9]|[0-9][a-z]").is_match(name)
}

/// 只用于 OCR 核对。数字夹在英文拼写中也可能是有意的昵称，不能直接替换送译材料。
#[derive(Clone)]
pub(crate) struct OcrSpelling {
    pub examples: String,
    positions: Vec<usize>,
}

impl OcrSpelling {
    pub fn count(&self) -> usize {
        self.positions.len()
    }

    pub fn draft(&self, source: &str) -> String {
        let mut draft = source.to_owned();
        for &at in &self.positions {
            draft.replace_range(at..at + 1, "l");
        }
        draft
    }
}

pub(crate) fn ocr_spelling(source: &str) -> Option<OcrSpelling> {
    if !source.contains('1') {
        return None;
    }
    let mut examples = Vec::new();
    let mut positions = Vec::new();
    // C# 的单类型参数也会被当成标签。只放行类型名后的 <Type>，不把
    // 紧挨正文的 HTML 标签（特别是属性中的链接、账号）放进更正稿。
    let mut protected = super::tokens::spans(source, false).filter(|r| {
        let part = &source[r.clone()];
        if !part.contains('1') || !re!(r"^<[A-Z][A-Za-z0-9_]*>$").is_match(part) {
            return true;
        }
        let before = source[..r.start].trim_end_matches([' ', '\t']);
        let ty = before.rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or("");
        !ty.starts_with(|c: char| c.is_ascii_uppercase())
    }).peekable();
    for token in re!(r"[A-Za-z0-9]+").find_iter(source) {
        let word = token.as_str();
        let Some((left, right)) = word.split_once('1') else { continue };
        // 数字后还要有小写字母；尽量排除版本号、编号和十六进制串。
        if word.len() < 4 || left.is_empty() || !right.starts_with(|c: char| c.is_ascii_lowercase())
            || !left.bytes().chain(right.bytes()).all(|c| c.is_ascii_alphabetic())
            || (left.len() == 1 && (right.len() < 3 || left.eq_ignore_ascii_case("v")))
            || (left.len() > 1 && left.bytes().all(|c| c.is_ascii_uppercase()))
            || left.eq_ignore_ascii_case("sha")
            || right.eq_ignore_ascii_case("st")
            || (word.len() >= 8 && word.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            continue;
        }
        while protected.peek().is_some_and(|r| r.end <= token.start()) {
            protected.next();
        }
        if protected.peek().is_some_and(|r| r.start < token.end()) {
            continue;
        }
        positions.push(token.start() + left.len());
        if examples.len() < 2 {
            let around = &word[left.len().saturating_sub(18)..word.len().min(left.len() + 19)];
            let sample = format!("{around} → {}", around.replace('1', "l"));
            if !examples.contains(&sample) {
                examples.push(sample);
            }
        }
    }
    (!positions.is_empty()).then(|| OcrSpelling { examples: examples.join(" · "), positions })
}

fn split_name(name: &str) -> Option<String> {
    if !re!(r"^_?[A-Za-z][A-Za-z0-9]*(?:_[A-Za-z0-9]+)*$").is_match(name) {
        return None;
    }
    let phrase = words(name);
    phrase.contains(' ').then_some(phrase)
}

// 只给原样保留的单名提供主动操作；不从成员访问、参数或代码块里捞名称。
pub(crate) fn fixed_name(source: &str) -> Option<String> {
    let name = source.strip_suffix("()").unwrap_or(source);
    if name == source && !name.contains('_') {
        return None;
    }
    split_name(name)
}

fn action(phrase: &str) -> bool {
    re!(r"^(?:Get|Set|Is|Has|Can|Should|Try|Find|Read|Write|Load|Save|Create|Build|Add|Remove|Delete|Clear|Reset|Update|Check|Show|Hide|Enable|Disable|Start|Stop|Run|Move|Draw|Render|Calculate|Compute|Convert|Parse|Format|Send|Receive|Handle|On) ").is_match(phrase)
}

// OCR 可能把一侧引号读成圆点。手输和选词不移除这些字符。
fn trim_ocr(source: &str) -> &str {
    source.trim_matches([
        ' ', '　', '"', '\'', '“', '”', '‘', '’', '＂', '＇', '「', '」', '『', '』',
        '•', '·', '●', '∙', '‧', '▪', '。', '，', ',', ';', '；',
    ])
}

pub(crate) fn snake_name(source: &str) -> Option<String> {
    // 完整的 get_value() 仍是调用，不能借拆词解除原样保护。
    if !source.contains('_') || source.contains('(') {
        return None;
    }
    let key = trim_ocr(source);
    if uncertain(key) {
        return None;
    }
    fixed_name(key)
}

pub(crate) fn name(source: &str, ocr: bool) -> Option<String> {
    let key = if ocr {
        let body = trim_ocr(source);
        re!(r" *[(（][ )）,，;；。]*$").find(body).map_or(body, |m| &body[..m.start()])
    } else {
        source
    };
    // 有些专名与普通类型名的词界完全相同，只排除独立出现的常见误判。
    if uncertain(key) || matches!(key, "OpenAI" | "GitHub" | "iPhone" | "NewGamePlus" | "PlayStation") {
        return None;
    }
    split_name(key)
}

fn fields(lines: &[&str]) -> Option<Detected> {
    let mut phrases = Vec::new();
    let mut skipped = Vec::new();
    let mut declarations = Vec::new();
    let mut clear_types = 0;
    for line in lines {
        // 只认完整声明。类型参数、属性访问器、初始值不参与名称解读，尤其不能
        // 把形似 HTML 标签的 <Type> 当成要求模型原样输出的占位符。
        let row = re!(concat!(
            r"^(?:([a-z \t]+)[ \t]+)?(?:[A-Za-z_][A-Za-z0-9_]*\.)*([A-Za-z][A-Za-z0-9_]*)",
            r"(<[ \t]*[A-Za-z][A-Za-z0-9_.]*(?:\[\])?\??(?:[ \t]*,[ \t]*[A-Za-z][A-Za-z0-9_.]*(?:\[\])?\??)*[ \t]*>)?",
            r"((?:\[\])*\??)[ \t]+(_?[A-Za-z][A-Za-z0-9_]*)[ \t]*(\{\})?",
            r"(?:[ \t]*=[ \t]*(?:true|false|null!?|default!?|\[\]|[-+]?[0-9]+(?:\.[0-9]+)?[fd]?))?[ \t]*[;；,，]?$",
        )).captures(line)?;
        // OCR 可能拆开修饰词；仅在判断声明结构时合并，不改动待译名称。
        let modifiers = row.get(1).map_or("", |m| m.as_str()).replace([' ', '\t'], "");
        if !re!(r"^(?:private|public|protected|internal|static|readonly|required|const|final|volatile|virtual|override)*$")
            .is_match(&modifiers)
        {
            return None;
        }
        let ty = &row[2];
        let field = row.get(5)?.as_str();
        let phrase = words(field);
        let builtin = re!(r"^(?:bool|boolean|byte|char|short|int|long|uint|float|double|decimal|string|object|var|let)$");
        let generic = row.get(3).is_some();
        if let Some(args) = row.get(3) {
            for arg in args.as_str().trim_matches(['<', '>']).split(',') {
                let arg = arg.trim().trim_end_matches(['?', '[', ']']);
                if !builtin.is_match(arg) && !arg.starts_with(|c: char| c.is_ascii_uppercase()) {
                    return None;
                }
            }
        }
        let typed = generic || !row[4].is_empty() || row.get(6).is_some();
        let builtin = builtin.is_match(ty);
        // 单行里「大写词 + 驼峰词」也可能是操作文案，不能单凭词形推断自定义类型。
        if modifiers.is_empty() && !typed && !line.ends_with([';', '；'])
            && (!phrase.contains(' ') || (!builtin && lines.len() == 1 && !line.contains('=')))
        {
            return None;
        }
        if builtin || (ty.starts_with(|c: char| c.is_ascii_uppercase())
            && (typed || !modifiers.is_empty() || phrase.contains(' ')))
        {
            clear_types += 1;
        } else if modifiers.is_empty() || !ty.contains(|c: char| c.is_ascii_digit()) {
            return None;
        }
        declarations.push(format!("{ty} {field};"));
        if uncertain(field) {
            skipped.push(field.to_owned());
        } else {
            phrases.push(phrase);
        }
    }
    if clear_types == 0 {
        return None;
    }
    let direct = (!phrases.is_empty()).then(|| Direct {
        text: phrases.join("; "),
        gap: (!skipped.is_empty()).then_some(CodeGap::Fields(skipped)),
    });
    Some(Detected::Fields { declarations: declarations.join("\n"), direct })
}

// 折行的数值可能属于上一个调用，也可能是 OCR 错序；不拼接数值。
fn numeric_tail(line: &str) -> bool {
    let tail = re!(r"^new +[A-Za-z0-9_]+ *[(（]").find(line).map_or(line, |m| &line[m.end()..]);
    tail.contains(|c: char| c.is_ascii_digit())
        && !re!(r"[A-Za-z]{3}").is_match(tail)
        && re!(r"^[-+.,，()（） @A-Za-z0-9]*\p{Han}?$").is_match(tail)
}

fn calls(lines: &[&str]) -> Option<Detected> {
    let mut phrases = Vec::new();
    let mut count = 0;
    let mut partial = false;
    for line in lines {
        let body = line.trim_end_matches([';', '；']).trim_end();
        if numeric_tail(body) {
            partial = true;
            continue;
        }
        let (head, tail) = body.split_once(['(', '（'])?;
        let (member, method) = match head.rsplit_once('.') {
            Some((receiver, method))
                if re!(r"^[A-Za-z0-9_.]+(?: +[0-9\p{S}]+)*$").is_match(receiver.trim()) =>
            {
                (true, method.trim())
            }
            None => (false, head.trim()),
            _ => return None,
        };
        let clean = re!(r"^[A-Za-z][A-Za-z0-9_]*$").is_match(method) && !uncertain(method);
        if !clean && !(member && method.contains(|c: char| c.is_ascii_digit())) {
            return None;
        }
        let method_words = if clean { words(method) } else { String::new() };
        if !member && !action(&method_words) {
            return None;
        }
        let mut args = tail.trim();
        let mut phrase = None;
        if let Some(pair) = re!(r#"^["“]([^"”]+)["”] *[,，] *(.*)$"#).captures(args) {
            let key = pair.get(1)?.as_str().trim();
            args = pair.get(2)?.as_str();
            // 引号不等于参数键。只收结构明确的下划线键，或与方法词组吻合的键。
            if re!(r"^[a-z][a-z0-9]*(?:_[a-z0-9]+)+$").is_match(key) && !uncertain(key) {
                phrase = Some(words(key));
            } else if re!(r"^[a-z]+(?: +[a-z]+)*$").is_match(key)
                && format!(" {} ", method_words.to_ascii_lowercase()).contains(&format!(" {key} "))
            {
                phrase = Some(words(&key.replace(' ', "_")));
            } else if uncertain(key) && key.contains('_') {
                partial = true;
            } else {
                return None;
            }
        } else if !clean && uncertain(args)
            && re!(r#"^["“][A-Za-z0-9_ ()（）.,，、]*["”]$"#).is_match(args)
            && !re!(r"[A-Za-z]{2,} +[A-Za-z]{2,}").is_match(args)
        {
            // 方法名和引号内的标识符都有错字，不能据此补造参数键。
            partial = true;
            continue;
        } else if clean && method_words.contains(' ') {
            phrase = Some(method_words);
        }
        if !re!(r"^[-+.,，()（） @A-Za-z0-9_]*$").is_match(args)
            || re!(r"[a-zA-Z]{2,} +[a-zA-Z]{2,}").is_match(args.trim_start_matches("new "))
        {
            return None;
        }
        partial |= !clean || !args.ends_with([')', '）']) || args.contains('@');
        if clean {
            count += 1;
        }
        if let Some(phrase) = phrase {
            if !phrases.contains(&phrase) {
                phrases.push(phrase);
            }
        } else {
            partial = true;
        }
    }
    if count < 2 {
        return None;
    }
    let direct = (phrases.len() > 1).then(|| Direct {
        text: phrases.join("; "),
        gap: partial.then_some(CodeGap::Calls),
    });
    Some(Detected::Calls(direct))
}

pub(crate) fn detect(source: &str) -> Option<Detected> {
    if let Some(phrase) = name(source, true) {
        return Some(Detected::Name(phrase));
    }
    // 先收拢自动属性的 get; set;，分号才不会把同一条声明切成三行。
    let source = re!(r"\{\s*(?:(?:(?:private|protected|internal|public)\s+)?(?:get|set|init)\s*[;；]\s*){1,2}\}")
        .replace_all(source, "{}");
    let lines: Vec<_> = source.split_inclusive(['\r', '\n', ';', '；'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if source.contains(['(', '（']) {
        calls(&lines)
    } else {
        fields(&lines)
    }
}
