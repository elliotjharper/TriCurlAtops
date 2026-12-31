use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

use crate::model::{OffParam, Pair};

/// The characters that JavaScript's encodeURIComponent changes.
const COMPONENT: &AsciiSet =
    &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');

pub fn encode(text: &str) -> String {
    utf8_percent_encode(text, COMPONENT).to_string()
}

/// Encodes text for a query string and leaves {{variables}} readable.
pub fn encode_part(mut text: &str) -> String {
    let mut out = String::new();
    while let Some(start) = text.find("{{") {
        let inside = &text[start + 2..];
        match inside.find(['{', '}']) {
            Some(end) if inside[end..].starts_with("}}") => {
                out += &encode(&text[..start]);
                out += &text[start..start + end + 4];
                text = &text[start + end + 4..];
            }
            _ => {
                out += &encode(&text[..start + 2]);
                text = &text[start + 2..];
            }
        }
    }
    out + &encode(text)
}

/// Decodes a query part. Text that is not validly encoded is returned as written.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let valid = bytes
        .iter()
        .enumerate()
        .all(|(i, b)| *b != b'%' || bytes.get(i + 1..i + 3).is_some_and(|two| two.iter().all(u8::is_ascii_hexdigit)));
    let spaced = text.replace('+', " ");
    match percent_decode_str(&spaced).decode_utf8() {
        Ok(decoded) if valid => decoded.into_owned(),
        _ => text.into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueryRow {
    pub name: String,
    pub value: String,
    /// The original spelling. None once the row has been edited.
    pub raw: Option<String>,
}

fn split(url: &str) -> (&str, Option<&str>, &str) {
    let (rest, hash) = url.find('#').map_or((url, ""), |at| url.split_at(at));
    match rest.split_once('?') {
        Some((before, query)) => (before, Some(query), hash),
        None => (rest, None, hash),
    }
}

pub fn read(url: &str) -> Vec<QueryRow> {
    let Some(query) = split(url).1.filter(|q| !q.is_empty()) else { return vec![] };
    query
        .split('&')
        .map(|raw| {
            let (name, value) = raw.split_once('=').unwrap_or((raw, ""));
            QueryRow { name: decode(name), value: decode(value), raw: Some(raw.into()) }
        })
        .collect()
}

/// Puts the rows back into the URL. Rows with `raw` keep their original spelling.
pub fn write(url: &str, rows: &[QueryRow]) -> String {
    let (before, _, hash) = split(url);
    let parts: Vec<String> = rows
        .iter()
        .map(|row| match &row.raw {
            Some(raw) => raw.clone(),
            None if row.name.is_empty() && row.value.is_empty() => String::new(),
            None => format!("{}={}", encode_part(&row.name), encode_part(&row.value)),
        })
        .collect();
    let query = parts.join("&");
    let mark = if query.is_empty() { "" } else { "?" };
    format!("{before}{mark}{query}{hash}")
}

/// Lists every parameter in its own place, switched on or off.
pub fn rows(url: &str, off: &[OffParam]) -> Vec<Pair> {
    let mut rows: Vec<Pair> = read(url).into_iter().map(|row| Pair::new(row.name, row.value)).collect();
    let mut off: Vec<_> = off.iter().collect();
    // Each position counts the rows before it, so the lowest must go in first.
    off.sort_by_key(|p| p.position.unwrap_or(usize::MAX));
    for param in off {
        let at = param.position.unwrap_or(usize::MAX).min(rows.len());
        rows.insert(at, Pair { enabled: false, ..Pair::new(&param.name, &param.value) });
    }
    rows
}

/// Turns edited rows into a new URL and the list of parameters that are switched off.
pub fn apply(url: &str, rows: &[Pair]) -> (String, Vec<OffParam>) {
    let old = read(url);
    let mut from = 0;
    let on: Vec<QueryRow> = rows
        .iter()
        .filter(|row| row.enabled)
        .map(|row| {
            // An unchanged row keeps its spelling. Searching onwards from the last match keeps repeated rows apart.
            let same = old[from..].iter().position(|o| o.name == row.name && o.value == row.value);
            let raw = same.and_then(|at| {
                from += at + 1;
                old[from - 1].raw.clone()
            });
            QueryRow { name: row.name.clone(), value: row.value.clone(), raw }
        })
        .collect();
    let off = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !row.enabled)
        .map(|(at, row)| OffParam { name: row.name.clone(), value: row.value.clone(), position: Some(at) })
        .collect();
    (write(url, &on), off)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_untouched_parameters_as_written() {
        let url = "https://a.test/x?q=a+b&flag&bad=%zz&t={{token}}#top";
        let rows = read(url);
        let seen: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.value.as_str())).collect();
        assert_eq!(seen, [("q", "a b"), ("flag", ""), ("bad", "%zz"), ("t", "{{token}}")]);
        assert_eq!(write(url, &rows), url);
    }
    #[test]
    fn edits_one_row_and_keeps_the_rest() {
        let (url, off) = apply(
            "/x?q=a+b&flag#h",
            &[Pair::new("q", "a b"), Pair::new("flag", "a&b {{c d}}"), Pair { enabled: false, ..Pair::new("z", "1") }],
        );
        assert_eq!(url, "/x?q=a+b&flag=a%26b%20{{c d}}#h");
        assert_eq!(off, [OffParam { name: "z".into(), value: "1".into(), position: Some(2) }]);
        assert_eq!(apply("/x?a=1#h", &[]).0, "/x#h");
    }
    #[test]
    fn keeps_every_parameter_in_its_place() {
        let mut url = "/x?a=1&b=2&c=3&d=4".to_owned();
        let mut off = vec![];
        let start = rows(&url, &off);
        for at in [1, 0, 3, 2, 0, 2, 3, 1] {
            let mut want = rows(&url, &off);
            want[at].enabled = !want[at].enabled;
            (url, off) = apply(&url, &want);
            assert_eq!(rows(&url, &off), want);
        }
        assert_eq!((rows(&url, &off), url.as_str()), (start, "/x?a=1&b=2&c=3&d=4"));

        let unplaced = OffParam { name: "z".into(), ..Default::default() };
        let far = OffParam { name: "y".into(), position: Some(9), ..Default::default() };
        let names: Vec<_> = rows("/x?a=1", &[unplaced, far]).into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["a", "y", "z"]);
    }
}
