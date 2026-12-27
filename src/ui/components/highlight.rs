//! A small, language-agnostic-enough highlighter for fenced code: comments, strings, numbers and
//! keywords. It colours, it does not parse.

use std::ops::Range;

use gpui::HighlightStyle;

use crate::ui::theme;

const MAX_BYTES: usize = 40_000;

const KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "bool",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "def",
    "default",
    "defer",
    "do",
    "done",
    "elif",
    "else",
    "enum",
    "esac",
    "export",
    "extends",
    "false",
    "fi",
    "final",
    "finally",
    "fn",
    "for",
    "from",
    "func",
    "function",
    "go",
    "if",
    "impl",
    "import",
    "in",
    "int",
    "interface",
    "is",
    "lambda",
    "let",
    "loop",
    "match",
    "mod",
    "mut",
    "new",
    "nil",
    "none",
    "not",
    "null",
    "or",
    "and",
    "package",
    "pub",
    "raise",
    "return",
    "self",
    "static",
    "str",
    "struct",
    "super",
    "switch",
    "then",
    "this",
    "throw",
    "trait",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "use",
    "var",
    "void",
    "where",
    "while",
    "with",
    "yield",
    "None",
    "True",
    "False",
    "Self",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Comment,
    Text,
    Number,
    Keyword,
}

fn hash_comments(lang: &str) -> bool {
    matches!(
        lang,
        "py" | "python"
            | "sh"
            | "bash"
            | "shell"
            | "zsh"
            | "toml"
            | "yaml"
            | "yml"
            | "ruby"
            | "rb"
            | "powershell"
            | "ps1"
            | "dockerfile"
            | "makefile"
    )
}

fn spans(code: &str, lang: &str) -> Vec<(Range<usize>, Kind)> {
    let mut out = Vec::new();
    if code.len() > MAX_BYTES || matches!(lang, "" | "text" | "txt" | "md" | "markdown" | "diff") {
        return out;
    }
    let line_comment = if hash_comments(lang) {
        "#"
    } else if matches!(lang, "sql" | "lua") {
        "--"
    } else {
        "//"
    };
    // In Rust a lone `'` is a lifetime, not the start of a string.
    let quotes: &[char] = if matches!(lang, "rs" | "rust") {
        &['"']
    } else {
        &['"', '\'', '`']
    };
    let mut at = 0;
    while let Some(c) = code[at..].chars().next() {
        let rest = &code[at..];
        let (len, kind) = if rest.starts_with(line_comment) {
            (rest.find('\n').unwrap_or(rest.len()), Some(Kind::Comment))
        } else if line_comment == "//" && rest.starts_with("/*") {
            let end = rest[2..].find("*/").map_or(rest.len(), |i| i + 4);
            (end, Some(Kind::Comment))
        } else if quotes.contains(&c) {
            (string_len(rest, c), Some(Kind::Text))
        } else if c.is_alphanumeric() || c == '_' {
            let len = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let kind = if c.is_ascii_digit() {
                Some(Kind::Number)
            } else {
                KEYWORDS.contains(&&rest[..len]).then_some(Kind::Keyword)
            };
            (len, kind)
        } else {
            (c.len_utf8(), None)
        };
        if let Some(kind) = kind {
            out.push((at..at + len, kind));
        }
        at += len;
    }
    out
}

fn string_len(rest: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return i + c.len_utf8();
        } else if c == '\n' && quote != '`' {
            return i;
        }
    }
    rest.len()
}

pub fn highlight(code: &str, lang: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    spans(code, &lang.to_lowercase())
        .into_iter()
        .map(|(range, kind)| {
            let color = match kind {
                Kind::Comment => theme::text_muted(),
                Kind::Text => theme::success(),
                Kind::Number => theme::warning(),
                Kind::Keyword => theme::accent(),
            };
            let style = HighlightStyle {
                color: Some(gpui::rgb_to_hsla(color)),
                ..HighlightStyle::default()
            };
            (range, style)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(code: &str, lang: &str) -> Vec<(String, Kind)> {
        spans(code, lang)
            .into_iter()
            .map(|(r, k)| (code[r].to_string(), k))
            .collect()
    }

    #[test]
    fn marks_the_four_kinds() {
        let got = found("let a = \"é\\\"\"; // x\n12", "rs");
        assert_eq!(
            got,
            [
                ("let".into(), Kind::Keyword),
                ("\"é\\\"\"".into(), Kind::Text),
                ("// x".into(), Kind::Comment),
                ("12".into(), Kind::Number),
            ]
        );
        assert_eq!(found("# c", "py"), [("# c".into(), Kind::Comment)]);
        assert!(found("fn f<'a>()", "rust").len() == 1);
    }

    #[test]
    fn plain_text_and_unterminated_strings() {
        assert!(found("if 1", "").is_empty());
        assert_eq!(found("'é\nx", "js"), [("'é".into(), Kind::Text)]);
    }
}
