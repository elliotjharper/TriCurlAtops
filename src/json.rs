use serde::de::IgnoredAny;

pub fn is_json(text: &str) -> bool {
    serde_json::from_str::<IgnoredAny>(text).is_ok()
}

/// Finds the end of the JSON string that starts at `at`. An unfinished string ends with the text.
pub fn string_end(bytes: &[u8], at: usize) -> usize {
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Indents JSON without changing any value, or returns None when the text is not JSON.
/// It works on the text itself, because parsing would round large numbers and drop repeated keys.
pub fn format(text: &str) -> Option<String> {
    if !is_json(text) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0;
    let mut just_opened = false;
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
                continue;
            }
            b'}' | b']' => {
                depth -= 1;
                if !just_opened {
                    line(&mut out, depth);
                }
                out.push(bytes[i] as char);
                just_opened = false;
                i += 1;
                continue;
            }
            b'"' => i = string_end(bytes, i),
            b'{' | b'[' | b',' | b':' => i += 1,
            _ => {
                while i < bytes.len() && !b" \t\r\n{}[],:\"".contains(&bytes[i]) {
                    i += 1;
                }
            }
        }
        if just_opened {
            line(&mut out, depth);
        }
        just_opened = false;
        out.push_str(&text[start..i]);
        match bytes[start] {
            b'{' | b'[' => {
                depth += 1;
                just_opened = true;
            }
            b',' => line(&mut out, depth),
            b':' => out.push(' '),
            _ => {}
        }
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token {
    Key,
    Text,
    Value,
    Other,
}

/// Splits one piece of JSON into coloured parts. It also accepts text that is not finished yet.
pub fn tokens(text: &str) -> Vec<(usize, usize, Token)> {
    let bytes = text.as_bytes();
    let mut out: Vec<(usize, usize, Token)> = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let kind = match bytes[i] {
            b'"' => {
                i = string_end(bytes, i);
                let next = bytes[i..].iter().find(|b| !b.is_ascii_whitespace());
                if next == Some(&b':') { Token::Key } else { Token::Text }
            }
            b if b.is_ascii_alphanumeric() || b == b'-' => {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || b"+-.".contains(&bytes[i])) {
                    i += 1;
                }
                Token::Value
            }
            _ => {
                while i < bytes.len() && bytes[i] != b'"' && bytes[i] != b'-' && !bytes[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                Token::Other
            }
        };
        out.push((start, i, kind));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_large_numbers_repeated_keys_and_escapes() {
        let text = r#"{"id":12345678901234567890,"id":1.0,"s":"a\"{,","e":{},"l":[ ],"n":[1,[2]]}"#;
        let want = "{\n  \"id\": 12345678901234567890,\n  \"id\": 1.0,\n  \"s\": \"a\\\"{,\",\n  \"e\": {},\n  \"l\": [],\n  \"n\": [\n    1,\n    [\n      2\n    ]\n  ]\n}";
        assert_eq!(format(text).as_deref(), Some(want));
    }
    #[test]
    fn refuses_other_text_and_survives_deep_nesting() {
        assert_eq!(format("<p>"), None);
        assert_eq!(format("{\"a\":1"), None);
        assert!(format(&format!("{}{}", "[".repeat(5000), "]".repeat(5000))).is_some());
    }
    #[test]
    fn tokens_cover_unfinished_text() {
        for text in ["{\"a\": \"é", "\"a\\", "é1,\"b\" :true"] {
            let parts = tokens(text);
            assert_eq!(parts.iter().map(|(a, b, _)| &text[*a..*b]).collect::<String>(), text);
        }
        assert_eq!(tokens("\"b\" :true").iter().map(|t| t.2).collect::<Vec<_>>(), [Token::Key, Token::Other, Token::Value]);
    }
}
