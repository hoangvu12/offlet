use std::ops::Range;

use zgx::scene::Color;

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token {
    Plain,
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Punctuation,
}

struct Lang {
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    escape: char,
    triple_quotes: bool,
    ignore_case: bool,
    capitalized_types: bool,
    dashed_names: bool,
    sigil: Option<char>,
    key_before: Option<char>,
    lifetimes_and_macros: bool,
}

const C_LIKE: Lang = Lang {
    keywords: &[],
    types: &[],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: "\"'",
    escape: '\\',
    triple_quotes: false,
    ignore_case: false,
    capitalized_types: true,
    dashed_names: false,
    sigil: None,
    key_before: None,
    lifetimes_and_macros: false,
};

const HASH_COMMENTS: Lang = Lang { line_comments: &["#"], block_comment: None, capitalized_types: false, ..C_LIKE };

const RUST: Lang = Lang {
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match",
        "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
    ],
    types: &["bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64"],
    quotes: "\"",
    lifetimes_and_macros: true,
    ..C_LIKE
};

const PYTHON: Lang = Lang {
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def", "del", "elif", "else", "except", "False", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "match", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while", "with", "yield",
    ],
    types: &["bool", "bytes", "dict", "float", "int", "list", "object", "set", "str", "tuple"],
    triple_quotes: true,
    capitalized_types: true,
    ..HASH_COMMENTS
};

const JS_KEYWORDS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "export", "extends", "false", "finally",
    "for", "function", "if", "import", "in", "instanceof", "let", "new", "null", "of", "return", "static", "super", "switch", "this", "throw", "true", "try", "typeof",
    "undefined", "var", "void", "while", "with", "yield",
];

const JAVASCRIPT: Lang = Lang { keywords: JS_KEYWORDS, quotes: "\"'`", ..C_LIKE };

const TYPESCRIPT: Lang = Lang {
    keywords: &[
        "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "declare", "default", "delete", "do", "else", "enum", "export",
        "extends", "false", "finally", "for", "function", "if", "implements", "import", "in", "instanceof", "interface", "keyof", "let", "namespace", "new", "null", "of",
        "private", "protected", "public", "readonly", "return", "static", "super", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined", "var",
        "void", "while", "yield",
    ],
    types: &["any", "bigint", "boolean", "never", "number", "object", "string", "symbol", "unknown"],
    ..JAVASCRIPT
};

const JSON: Lang = Lang { keywords: &["true", "false", "null"], quotes: "\"", capitalized_types: false, ..C_LIKE };

const C_KEYWORDS: &[&str] = &[
    "auto", "break", "case", "const", "continue", "default", "define", "do", "else", "endif", "enum", "extern", "for", "goto", "if", "ifdef", "ifndef", "include", "inline",
    "pragma", "register", "restrict", "return", "sizeof", "static", "struct", "switch", "typedef", "union", "volatile", "while",
];

const C_TYPES: &[&str] = &["bool", "char", "double", "float", "int", "long", "short", "signed", "size_t", "unsigned", "void"];

const C: Lang = Lang { keywords: C_KEYWORDS, types: C_TYPES, capitalized_types: false, ..C_LIKE };

const CPP: Lang = Lang {
    keywords: &[
        "auto", "break", "case", "catch", "class", "const", "const_cast", "constexpr", "continue", "default", "define", "delete", "do", "dynamic_cast", "else", "endif",
        "enum", "explicit", "extern", "false", "for", "friend", "goto", "if", "ifdef", "ifndef", "include", "inline", "namespace", "new", "noexcept", "nullptr",
        "operator", "override", "pragma", "private", "protected", "public", "reinterpret_cast", "return", "sizeof", "static", "static_cast", "struct", "switch",
        "template", "this", "throw", "true", "try", "typedef", "typename", "union", "using", "virtual", "volatile", "while",
    ],
    types: C_TYPES,
    ..C_LIKE
};

const CSHARP: Lang = Lang {
    keywords: &[
        "abstract", "as", "async", "await", "base", "break", "case", "catch", "class", "const", "continue", "default", "delegate", "do", "else", "enum", "event",
        "explicit", "extern", "false", "finally", "fixed", "for", "foreach", "get", "goto", "if", "implicit", "in", "interface", "internal", "is", "lock", "namespace",
        "new", "null", "operator", "out", "override", "params", "private", "protected", "public", "readonly", "record", "ref", "return", "sealed", "set", "sizeof",
        "static", "struct", "switch", "this", "throw", "true", "try", "typeof", "unchecked", "unsafe", "using", "var", "virtual", "volatile", "while",
    ],
    types: &["bool", "byte", "char", "decimal", "double", "float", "int", "long", "object", "sbyte", "short", "string", "uint", "ulong", "ushort", "void"],
    ..C_LIKE
};

const JAVA: Lang = Lang {
    keywords: &[
        "abstract", "assert", "break", "case", "catch", "class", "const", "continue", "default", "do", "else", "enum", "extends", "false", "final", "finally", "for", "if",
        "implements", "import", "instanceof", "interface", "native", "new", "null", "package", "private", "protected", "public", "record", "return", "static", "super",
        "switch", "synchronized", "this", "throw", "throws", "transient", "true", "try", "var", "volatile", "while",
    ],
    types: &["boolean", "byte", "char", "double", "float", "int", "long", "short", "void"],
    ..C_LIKE
};

const GO: Lang = Lang {
    keywords: &[
        "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "false", "for", "func", "go", "goto", "if", "import", "interface",
        "iota", "map", "nil", "package", "range", "return", "select", "struct", "switch", "true", "type", "var",
    ],
    types: &[
        "any", "bool", "byte", "complex128", "complex64", "error", "float32", "float64", "int", "int16", "int32", "int64", "int8", "rune", "string", "uint", "uint16",
        "uint32", "uint64", "uint8", "uintptr",
    ],
    quotes: "\"'`",
    capitalized_types: false,
    ..C_LIKE
};

const SHELL: Lang = Lang {
    keywords: &[
        "break", "case", "continue", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if", "in", "local", "readonly", "return", "select", "then",
        "time", "until", "while",
    ],
    sigil: Some('$'),
    ..HASH_COMMENTS
};

const POWERSHELL: Lang = Lang {
    keywords: &[
        "begin", "break", "catch", "class", "continue", "data", "do", "dynamicparam", "else", "elseif", "end", "exit", "filter", "finally", "for", "foreach", "function",
        "if", "in", "param", "process", "return", "switch", "throw", "trap", "try", "until", "using", "while",
    ],
    block_comment: Some(("<#", "#>")),
    escape: '`',
    ignore_case: true,
    dashed_names: true,
    sigil: Some('$'),
    ..HASH_COMMENTS
};

const SQL: Lang = Lang {
    keywords: &[
        "all", "alter", "and", "as", "asc", "begin", "between", "by", "case", "commit", "create", "default", "delete", "desc", "distinct", "drop", "else", "end", "exists",
        "foreign", "from", "full", "group", "having", "in", "index", "inner", "insert", "into", "is", "join", "key", "left", "like", "limit", "not", "null", "offset",
        "on", "or", "order", "outer", "primary", "references", "returning", "right", "rollback", "select", "set", "table", "then", "union", "unique", "update",
        "values", "view", "when", "where", "with",
    ],
    types: &[
        "bigint", "blob", "boolean", "char", "date", "decimal", "float", "int", "integer", "numeric", "real", "serial", "smallint", "text", "timestamp", "varchar",
    ],
    line_comments: &["--"],
    quotes: "'\"",
    escape: '\0',
    ignore_case: true,
    capitalized_types: false,
    ..C_LIKE
};

const CSS: Lang = Lang {
    keywords: &["from", "important", "import", "keyframes", "media", "supports", "to"],
    line_comments: &[],
    capitalized_types: false,
    dashed_names: true,
    key_before: Some(':'),
    ..C_LIKE
};

const YAML: Lang = Lang {
    keywords: &["false", "no", "null", "off", "on", "true", "yes"],
    dashed_names: true,
    key_before: Some(':'),
    ..HASH_COMMENTS
};

const TOML: Lang = Lang { keywords: &["false", "true"], triple_quotes: true, dashed_names: true, key_before: Some('='), ..HASH_COMMENTS };

const PUNCTUATION: &str = "{}()[];,.:<>=+-*/&|!?%^~@#";

fn lang(name: &str) -> Option<&'static Lang> {
    Some(match name {
        "rust" | "rs" => &RUST,
        "python" | "py" => &PYTHON,
        "javascript" | "js" | "jsx" | "mjs" | "cjs" => &JAVASCRIPT,
        "typescript" | "ts" | "tsx" => &TYPESCRIPT,
        "json" | "jsonc" => &JSON,
        "c" | "h" => &C,
        "cpp" | "c++" | "cc" | "cxx" | "hpp" => &CPP,
        "csharp" | "cs" | "c#" => &CSHARP,
        "java" => &JAVA,
        "go" | "golang" => &GO,
        "bash" | "sh" | "shell" | "zsh" => &SHELL,
        "powershell" | "ps1" | "pwsh" => &POWERSHELL,
        "sql" => &SQL,
        "css" => &CSS,
        "yaml" | "yml" => &YAML,
        "toml" => &TOML,
        _ => return None,
    })
}

pub fn highlight(language: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    let name = language.split([' ', ',', '{']).next().unwrap_or_default().to_ascii_lowercase();
    if matches!(name.as_str(), "html" | "htm" | "xhtml" | "xml" | "svg") {
        return markup(code);
    }
    lang(&name).map_or_else(Vec::new, |lang| lex(lang, code))
}

pub fn color(token: Token, dark: bool) -> Color {
    let (light, night) = match token {
        Token::Plain => (0x1F2328, 0xE6EDF3),
        Token::Keyword => (0xCF222E, 0xFF7B72),
        Token::String => (0x0A3069, 0xA5D6FF),
        Token::Comment => (0x6E7781, 0x8B949E),
        Token::Number => (0x0550AE, 0x79C0FF),
        Token::Type => (0x953800, 0xFFA657),
        Token::Function => (0x8250DF, 0xD2A8FF),
        Token::Punctuation => (0x57606A, 0x9DA7B3),
    };
    theme::color(if dark { night } else { light })
}

fn push(spans: &mut Vec<(Range<usize>, Token)>, range: Range<usize>, token: Token) {
    match spans.last_mut() {
        Some((last, kind)) if last.end == range.start && *kind == token => last.end = range.end,
        _ if token != Token::Plain => spans.push((range, token)),
        _ => {}
    }
}

fn lex(lang: &Lang, code: &str) -> Vec<(Range<usize>, Token)> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(c) = code[at..].chars().next() {
        let rest = &code[at..];
        let (len, token) = if let Some(len) = comment(lang, rest) {
            (len, Token::Comment)
        } else if lang.quotes.contains(c) {
            (string(lang, rest, c), Token::String)
        } else if c == '\'' && lang.lifetimes_and_macros {
            char_or_lifetime(rest)
        } else if c.is_ascii_digit() {
            (number(rest), Token::Number)
        } else if starts_name(c) || (Some(c) == lang.sigil && rest[1..].starts_with(starts_name)) {
            word(lang, rest)
        } else if PUNCTUATION.contains(c) {
            (1, Token::Punctuation)
        } else {
            (c.len_utf8(), Token::Plain)
        };
        push(&mut spans, at..at + len, token);
        at += len;
    }
    spans
}

fn comment(lang: &Lang, rest: &str) -> Option<usize> {
    if let Some((open, close)) = lang.block_comment
        && rest.starts_with(open)
    {
        return Some(rest[open.len()..].find(close).map_or(rest.len(), |end| open.len() + end + close.len()));
    }
    lang.line_comments.iter().any(|start| rest.starts_with(start)).then(|| rest.find('\n').unwrap_or(rest.len()))
}

fn string(lang: &Lang, rest: &str, quote: char) -> usize {
    let triple = [quote as u8; 3];
    if lang.triple_quotes && rest.as_bytes().starts_with(&triple) {
        let close = std::str::from_utf8(&triple).unwrap_or_default();
        return rest[3..].find(close).map_or(rest.len(), |end| end + 6);
    }
    let mut chars = rest.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        if c == lang.escape {
            chars.next();
        } else if c == quote {
            return at + 1;
        } else if c == '\n' && quote != '`' {
            return at;
        }
    }
    rest.len()
}

fn char_or_lifetime(rest: &str) -> (usize, Token) {
    let body = &rest[1..];
    let close = if body.starts_with('\\') {
        body.get(2..).and_then(|tail| tail.find('\'')).map(|end| end + 4)
    } else {
        body.chars().next().filter(|c| body[c.len_utf8()..].starts_with('\'')).map(|c| c.len_utf8() + 2)
    };
    match close {
        Some(len) => (len, Token::String),
        None => (1 + name_len(body, false), Token::Type),
    }
}

fn number(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut len = 0;
    while len < bytes.len() {
        let b = bytes[len];
        let decimal_point = b == b'.' && bytes.get(len + 1).is_some_and(u8::is_ascii_digit);
        if !(b.is_ascii_alphanumeric() || b == b'_' || decimal_point) {
            break;
        }
        len += 1;
    }
    len
}

fn starts_name(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn name_len(text: &str, dashed: bool) -> usize {
    text.find(|c: char| !(c.is_alphanumeric() || c == '_' || (dashed && c == '-'))).unwrap_or(text.len())
}

fn word(lang: &Lang, rest: &str) -> (usize, Token) {
    let sigil = lang.sigil.filter(|&s| rest.starts_with(s)).map_or(0, char::len_utf8);
    let len = sigil + name_len(&rest[sigil..], lang.dashed_names);
    let word = &rest[..len];
    let after = rest[len..].trim_start_matches([' ', '\t']);
    let listed = |list: &[&str]| list.iter().any(|w| if lang.ignore_case { w.eq_ignore_ascii_case(word) } else { *w == word });
    let token = if sigil > 0 {
        Token::Type
    } else if listed(lang.keywords) {
        Token::Keyword
    } else if listed(lang.types) {
        Token::Type
    } else if after.starts_with('(') || (lang.lifetimes_and_macros && after.starts_with('!') && !after.starts_with("!=")) {
        Token::Function
    } else if lang.key_before.is_some_and(|key| after.starts_with(key)) || (lang.capitalized_types && word.starts_with(char::is_uppercase)) {
        Token::Type
    } else {
        Token::Plain
    };
    (len, token)
}

fn markup(code: &str) -> Vec<(Range<usize>, Token)> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(open) = code[at..].find('<') {
        let start = at + open;
        let rest = &code[start..];
        if rest.starts_with("<!--") {
            let len = rest.find("-->").map_or(rest.len(), |end| end + 3);
            push(&mut spans, start..start + len, Token::Comment);
            at = start + len;
            continue;
        }
        let end = rest.find('>').map_or(code.len(), |end| start + end + 1);
        tag(&code[start..end], start, &mut spans);
        at = end;
    }
    spans
}

fn tag(text: &str, offset: usize, spans: &mut Vec<(Range<usize>, Token)>) {
    let mut named = false;
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let (len, token) = if c == '"' || c == '\'' {
            (rest[1..].find(c).map_or(rest.len(), |end| end + 2), Token::String)
        } else if starts_name(c) {
            let len = rest.find(|c: char| !(c.is_alphanumeric() || "_-:.".contains(c))).unwrap_or(rest.len());
            let token = if named { Token::Type } else { Token::Keyword };
            named = true;
            (len, token)
        } else if "<>/=?!".contains(c) {
            (1, Token::Punctuation)
        } else {
            (c.len_utf8(), Token::Plain)
        };
        push(spans, offset + at..offset + at + len, token);
        at += len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens<'a>(language: &str, code: &'a str) -> Vec<(&'a str, Token)> {
        highlight(language, code).into_iter().map(|(range, token)| (&code[range], token)).collect()
    }

    use Token::*;

    #[test]
    fn rust() {
        assert_eq!(
            tokens("rust", "fn main<'a>(x: &'a str) -> u32 { let c = '\\n'; println!(\"hi {x}\"); Vec::new(); 0x1F // done\n}"),
            [
                ("fn", Keyword),
                ("<", Punctuation),
                ("'a", Type),
                (">(", Punctuation),
                (":", Punctuation),
                ("&", Punctuation),
                ("'a", Type),
                ("str", Type),
                (")", Punctuation),
                ("->", Punctuation),
                ("u32", Type),
                ("{", Punctuation),
                ("let", Keyword),
                ("=", Punctuation),
                ("'\\n'", String),
                (";", Punctuation),
                ("println", Function),
                ("!(", Punctuation),
                ("\"hi {x}\"", String),
                (");", Punctuation),
                ("Vec", Type),
                ("::", Punctuation),
                ("new", Function),
                ("();", Punctuation),
                ("0x1F", Number),
                ("// done", Comment),
                ("}", Punctuation),
            ]
        );
    }

    #[test]
    fn python_triple_quotes_and_hash_comments() {
        assert_eq!(
            tokens("py", "def f(n=3.5):\n    \"\"\"doc \"quoted\"\n    \"\"\"\n    return None  # end"),
            [
                ("def", Keyword),
                ("f", Function),
                ("(", Punctuation),
                ("=", Punctuation),
                ("3.5", Number),
                ("):", Punctuation),
                ("\"\"\"doc \"quoted\"\n    \"\"\"", String),
                ("return", Keyword),
                ("None", Keyword),
                ("# end", Comment),
            ]
        );
    }

    #[test]
    fn javascript_template_strings_span_lines() {
        assert_eq!(
            tokens("js", "const s = `a\nb`; /* x\ny */ s.trim()"),
            [
                ("const", Keyword),
                ("=", Punctuation),
                ("`a\nb`", String),
                (";", Punctuation),
                ("/* x\ny */", Comment),
                (".", Punctuation),
                ("trim", Function),
                ("()", Punctuation),
            ]
        );
    }

    #[test]
    fn unclosed_strings_stop_at_the_line_end() {
        assert_eq!(tokens("ts", "let a = \"open\nlet"), [("let", Keyword), ("=", Punctuation), ("\"open", String), ("let", Keyword)]);
    }

    #[test]
    fn sql_keywords_ignore_case() {
        assert_eq!(
            tokens("SQL", "SELECT name FROM t WHERE id = 'it''s' -- note"),
            [
                ("SELECT", Keyword),
                ("FROM", Keyword),
                ("WHERE", Keyword),
                ("=", Punctuation),
                ("'it''s'", String),
                ("-- note", Comment),
            ]
        );
    }

    #[test]
    fn shell_and_powershell_variables() {
        assert_eq!(tokens("bash", "if [ \"$x\" ]; then echo $HOME; fi # c"), [
            ("if", Keyword),
            ("[", Punctuation),
            ("\"$x\"", String),
            ("];", Punctuation),
            ("then", Keyword),
            ("$HOME", Type),
            (";", Punctuation),
            ("fi", Keyword),
            ("# c", Comment),
        ]);
        assert_eq!(tokens("powershell", "<# c #>\nForEach ($f in Get-ChildItem) { 'C:\\' }"), [
            ("<# c #>", Comment),
            ("ForEach", Keyword),
            ("(", Punctuation),
            ("$f", Type),
            ("in", Keyword),
            (")", Punctuation),
            ("{", Punctuation),
            ("'C:\\'", String),
            ("}", Punctuation),
        ]);
    }

    #[test]
    fn config_keys_are_types() {
        assert_eq!(tokens("yaml", "build-dir: out # x\nok: yes"), [
            ("build-dir", Type),
            (":", Punctuation),
            ("# x", Comment),
            ("ok", Type),
            (":", Punctuation),
            ("yes", Keyword),
        ]);
        assert_eq!(tokens("toml", "[deps]\nzgx = \"0.2\""), [("[", Punctuation), ("]", Punctuation), ("zgx", Type), ("=", Punctuation), ("\"0.2\"", String)]);
        assert_eq!(tokens("css", "a { margin-top: 4px; }"), [("{", Punctuation), ("margin-top", Type), (":", Punctuation), ("4px", Number), (";", Punctuation), ("}", Punctuation)]);
        assert_eq!(tokens("json", "{\"a\": [1, true]}"), [("{", Punctuation), ("\"a\"", String), (":", Punctuation), ("[", Punctuation), ("1", Number), (",", Punctuation), ("true", Keyword), ("]}", Punctuation)]);
    }

    #[test]
    fn markup_tags_attributes_and_comments() {
        assert_eq!(
            tokens("html", "<!-- hi --><a href=\"x\">link</a>"),
            [
                ("<!-- hi -->", Comment),
                ("<", Punctuation),
                ("a", Keyword),
                ("href", Type),
                ("=", Punctuation),
                ("\"x\"", String),
                (">", Punctuation),
                ("</", Punctuation),
                ("a", Keyword),
                (">", Punctuation),
            ]
        );
    }

    #[test]
    fn info_string_extras_and_case_pick_the_language() {
        assert_eq!(tokens("Rust,ignore", "let"), [("let", Keyword)]);
        assert_eq!(tokens("python title=\"a.py\"", "pass"), [("pass", Keyword)]);
        assert_eq!(tokens("go", "func"), [("func", Keyword)]);
        assert_eq!(tokens("c", "int"), [("int", Type)]);
        assert_eq!(tokens("cpp", "nullptr"), [("nullptr", Keyword)]);
        assert_eq!(tokens("cs", "foreach"), [("foreach", Keyword)]);
        assert_eq!(tokens("java", "extends"), [("extends", Keyword)]);
    }

    #[test]
    fn unknown_languages_and_odd_text_get_no_colours_and_never_panic() {
        assert!(highlight("brainfuck", "fn main() {}").is_empty());
        assert!(highlight("", "fn").is_empty());
        for language in ["rust", "py", "js", "ts", "json", "c", "cpp", "cs", "java", "go", "sh", "ps1", "sql", "css", "yaml", "toml", "html"] {
            for code in ["'", "'\\", "\"", "\"\"\"", "/*", "<#", "<", "<!--", "$", "1.", "'é", "tên = 'ư'", "`", "\u{1F600}'", "<a b='"] {
                let spans = highlight(language, code);
                assert!(spans.iter().all(|(range, _)| code.get(range.clone()).is_some()), "{language} {code:?}");
            }
        }
    }

    #[test]
    fn light_and_dark_colours_differ() {
        for token in [Plain, Keyword, String, Comment, Number, Type, Function, Punctuation] {
            assert_ne!(color(token, false), color(token, true));
        }
        assert_eq!(color(Keyword, false), theme::color(0xCF222E));
        assert_eq!(color(Keyword, true), theme::color(0xFF7B72));
    }
}
