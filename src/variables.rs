use crate::model::Variables;

pub const GENERATED: [&str; 3] = ["$uuid", "$timestamp", "$isoDate"];

fn generate(name: &str) -> Option<String> {
    let now = jiff::Timestamp::now();
    match name {
        "$uuid" => Some(uuid::Uuid::new_v4().to_string()),
        "$timestamp" => Some(now.as_second().to_string()),
        "$isoDate" => Some(format!("{now:.3}")),
        _ => None,
    }
}

pub fn is_name(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

/// Finds the first {{name}} in the text, as its start, its end and the name.
fn find(text: &str) -> Option<(usize, usize, &str)> {
    let mut from = 0;
    while let Some(at) = text[from..].find("{{") {
        let start = from + at;
        let inside = &text[start + 2..];
        let end = inside.find("}}")?;
        let name = inside[..end].trim();
        if is_name(name.strip_prefix('$').unwrap_or(name)) {
            return Some((start, start + 2 + end + 2, name));
        }
        from = start + 1;
    }
    None
}

/// Replaces each {{name}} in the text, including names used inside other variables' values.
/// Unknown names stay in the text and are added to `missing`.
/// A variable that refers to itself counts as missing.
pub fn resolve(text: &str, variables: &Variables, missing: &mut Vec<String>) -> String {
    fill(text, variables, missing, &mut vec![])
}

fn fill<'a>(mut text: &'a str, variables: &'a Variables, missing: &mut Vec<String>, open: &mut Vec<&'a str>) -> String {
    let mut out = String::with_capacity(text.len());
    while let Some((start, end, name)) = find(text) {
        out.push_str(&text[..start]);
        if let Some(value) = generate(name) {
            out.push_str(&value);
        } else if let Some(value) = variables.get(name).filter(|_| !open.contains(&name)) {
            open.push(name);
            out.push_str(&fill(value, variables, missing, open));
            open.pop();
        } else {
            if !missing.iter().any(|m| m == name) {
                missing.push(name.into());
            }
            out.push_str(&text[start..end]);
        }
        text = &text[end..];
    }
    out + text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, variables: &[(&str, &str)]) -> (String, Vec<String>) {
        let variables = variables.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut missing = vec![];
        (resolve(text, &variables, &mut missing), missing)
    }

    #[test]
    fn fills_nested_variables() {
        let (text, missing) = run("{{base}}/{{ v }}", &[("base", "https://{{host}}"), ("host", "a.test"), ("v", "1")]);
        assert_eq!((text.as_str(), missing.len()), ("https://a.test/1", 0));
    }
    #[test]
    fn reports_unknown_names_and_loops() {
        assert_eq!(run("{{a}} {{x}} {{x}}", &[("a", "{{b}}"), ("b", "{{a}}")]).1, ["a", "x"]);
    }
    #[test]
    fn leaves_other_braces_alone() {
        assert_eq!(run("{{{a}}} {{b c}} {{ é", &[("a", "1")]).0, "{1} {{b c}} {{ é");
    }
    #[test]
    fn generates_values() {
        assert_eq!(run("{{$uuid}}", &[]).0.len(), 36);
        let date = run("{{$isoDate}}", &[]).0;
        assert!(date.len() == 24 && date.ends_with('Z'), "{date}");
    }
}
