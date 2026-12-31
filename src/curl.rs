use crate::{
    model::{Auth, Body, Pair, RequestDefinition, Res},
    query,
};

fn tokenize(command: &str) -> Vec<String> {
    let text = ["\\", "^", "`"].iter().fold(command.replace("\r\n", "\n"), |t, mark| t.replace(&format!("{mark}\n"), " "));
    let c: Vec<char> = text.chars().collect();
    let hex = |from: usize, len: usize| -> Option<u32> {
        let digits: String = c.get(from..from + len)?.iter().collect();
        u32::from_str_radix(&digits, 16).ok()
    };
    let mut tokens = vec![];
    let mut current: Option<String> = None;
    let mut i = 0;
    while i < c.len() {
        if c[i].is_whitespace() {
            tokens.extend(current.take());
            i += 1;
            continue;
        }
        let out = current.get_or_insert_default();
        let ansi = c[i] == '$' && c.get(i + 1) == Some(&'\'');
        if c[i] == '\'' || ansi {
            i += if ansi { 2 } else { 1 };
            while i < c.len() && c[i] != '\'' {
                if !ansi || c[i] != '\\' {
                    out.push(c[i]);
                    i += 1;
                    continue;
                }
                match c.get(i + 1) {
                    Some('u') if hex(i + 2, 4).is_some() => {
                        let mut units = vec![];
                        while c.get(i) == Some(&'\\') && c.get(i + 1) == Some(&'u') {
                            let Some(unit) = hex(i + 2, 4) else { break };
                            units.push(unit as u16);
                            i += 6;
                        }
                        out.push_str(&String::from_utf16_lossy(&units));
                    }
                    Some('x') if hex(i + 2, 2).is_some() => {
                        out.extend(hex(i + 2, 2).and_then(char::from_u32));
                        i += 4;
                    }
                    next => {
                        out.extend(next.map(|n| match n {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            other => *other,
                        }));
                        i += 2;
                    }
                }
            }
            i += 1;
        } else if c[i] == '"' {
            i += 1;
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' && c.get(i + 1).is_some_and(|n| "\"\\$`".contains(*n)) {
                    i += 1;
                }
                out.push(c[i]);
                i += 1;
            }
            i += 1;
        } else {
            if c[i] == '\\' {
                i += 1;
            }
            out.extend(c.get(i));
            i += 1;
        }
    }
    tokens.extend(current);
    tokens
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Method,
    Header,
    Data,
    Raw,
    UrlEncode,
    Json,
    Form,
    FormString,
    User,
    Cookie,
    Agent,
    Referer,
    Url,
    Upload,
    Bearer,
}

fn with_value(flag: &str) -> Option<Kind> {
    Some(match flag {
        "-X" | "--request" => Kind::Method,
        "-H" | "--header" => Kind::Header,
        "-d" | "--data" | "--data-ascii" | "--data-binary" => Kind::Data,
        "--data-raw" => Kind::Raw,
        "--data-urlencode" => Kind::UrlEncode,
        "--json" => Kind::Json,
        "-F" | "--form" => Kind::Form,
        "--form-string" => Kind::FormString,
        "-u" | "--user" => Kind::User,
        "-b" | "--cookie" => Kind::Cookie,
        "-A" | "--user-agent" => Kind::Agent,
        "-e" | "--referer" => Kind::Referer,
        "--url" => Kind::Url,
        "-T" | "--upload-file" => Kind::Upload,
        "--oauth2-bearer" => Kind::Bearer,
        _ => return None,
    })
}

/// These options change how cURL prints or connects, so dropping them loses nothing from the request.
const HARMLESS: &[&str] = &[
    "-s",
    "--silent",
    "-S",
    "--show-error",
    "-v",
    "--verbose",
    "-i",
    "--include",
    "-L",
    "--location",
    "--compressed",
    "-f",
    "--fail",
    "-#",
    "--progress-bar",
    "-g",
    "--globoff",
    "-N",
    "--no-buffer",
    "-k",
    "--insecure",
    "--http1.1",
    "--http2",
];
const DROPPED_WITH_VALUE: &[&str] = &[
    "-o",
    "--output",
    "-w",
    "--write-out",
    "-m",
    "--max-time",
    "--connect-timeout",
    "--limit-rate",
    "--retry",
    "-x",
    "--proxy",
    "--cacert",
    "--cert",
    "--key",
    "-E",
    "-c",
    "--cookie-jar",
    "--resolve",
    "--max-redirs",
    "-D",
    "--dump-header",
    "-K",
    "--config",
];

fn strip_prompt(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('$').filter(|rest| rest.starts_with(char::is_whitespace)).map_or(text, str::trim_start)
}

fn is_curl(word: &str) -> bool {
    word.eq_ignore_ascii_case("curl") || word.eq_ignore_ascii_case("curl.exe")
}

pub fn looks_like(text: &str) -> bool {
    let mut words = strip_prompt(text).split_whitespace();
    words.next().is_some_and(is_curl) && words.next().is_some()
}

/// Splits joined short options, as in -sSL or -XPOST.
fn split_short(tokens: &[String]) -> Vec<String> {
    let mut args = vec![];
    for token in tokens {
        let mut letters = token.chars();
        let short = letters.next() == Some('-') && letters.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '#');
        if !short || token.len() <= 2 {
            args.push(token.clone());
            continue;
        }
        let mut rest = &token[1..];
        while let Some(letter) = rest.chars().next() {
            let flag = format!("-{letter}");
            rest = &rest[letter.len_utf8()..];
            let takes = with_value(&flag).is_some() || DROPPED_WITH_VALUE.contains(&flag.as_str());
            args.push(flag);
            if takes && !rest.is_empty() {
                args.push(std::mem::take(&mut rest).to_owned());
            }
        }
    }
    args
}

/// Reports whether text is really `a=1&b=2`.
/// Only that becomes a form, because the pairs are encoded again when sent.
fn is_plain_form(text: &str) -> bool {
    !text.contains(char::is_whitespace)
        && !text.split('=').next().unwrap_or("").contains(['{', '[', '<'])
        && text.split('&').all(|pair| pair.find('=').is_some_and(|at| at > 0))
}

/// Turns a cURL command into a request, listing every option that has no equivalent.
pub fn parse(command: &str) -> Res<(RequestDefinition, Vec<String>)> {
    let tokens = tokenize(strip_prompt(command));
    if !tokens.first().is_some_and(|t| is_curl(t)) {
        return Err("This does not start with curl.".into());
    }
    let mut request = RequestDefinition { method: String::new(), auth: Auth::None, ..Default::default() };
    let mut warnings = vec![];
    let mut form = vec![];
    let mut data: Vec<String> = vec![];
    let mut file = String::new();
    let (mut as_query, mut is_json) = (false, false);

    let mut args = split_short(&tokens[1..]).into_iter();
    while let Some(whole) = args.next() {
        let (arg, joined) = match whole.split_once('=') {
            Some((flag, value)) if whole.starts_with("--") => (flag.to_owned(), Some(value.to_owned())),
            _ => (whole, None),
        };
        let Some(kind) = with_value(&arg) else {
            match arg.as_str() {
                "-I" | "--head" if request.method.is_empty() => request.method = "HEAD".into(),
                "-I" | "--head" => {}
                "-G" | "--get" => as_query = true,
                a if DROPPED_WITH_VALUE.contains(&a) => {
                    let value = joined.or_else(|| args.next()).unwrap_or_default();
                    warnings.push(format!("{a} {value}").trim().to_owned());
                }
                a if HARMLESS.contains(&a) => {}
                a if a.starts_with('-') && a != "-" => warnings.push(arg),
                _ if !request.url.is_empty() => warnings.push(format!("Extra URL: {arg}")),
                _ => request.url = arg,
            }
            continue;
        };
        let value = joined.or_else(|| args.next()).ok_or_else(|| format!("{arg} needs a value."))?;
        match kind {
            Kind::Method => request.method = value.to_uppercase(),
            Kind::Url => request.url = value,
            Kind::Header => match value.split_once(':') {
                Some((name, rest)) if !name.is_empty() => request.headers.push(Pair::new(name.trim(), rest.trim())),
                _ => warnings.push(format!("{arg} {value}")),
            },
            Kind::User => {
                let (username, password) = value.split_once(':').unwrap_or((&value, ""));
                request.auth = Auth::Basic { username: username.into(), password: password.into() };
            }
            Kind::Bearer => request.auth = Auth::Bearer { token: value },
            Kind::Cookie if value.contains('=') => request.headers.push(Pair::new("Cookie", value)),
            Kind::Cookie => warnings.push(format!("{arg} {value}")),
            Kind::Agent => request.headers.push(Pair::new("User-Agent", value)),
            Kind::Referer => request.headers.push(Pair::new("Referer", value)),
            Kind::Upload => {
                file = value;
                if request.method.is_empty() {
                    request.method = "PUT".into();
                }
            }
            Kind::Form | Kind::FormString => {
                let (name, text) = value.split_once('=').unwrap_or(("", &value));
                let path = text.strip_prefix('@').filter(|_| kind == Kind::Form);
                let text = path.map_or(text, |p| p.split(";type=").next().unwrap_or(p));
                form.push(Pair { file: path.is_some(), ..Pair::new(name, text) });
            }
            Kind::UrlEncode => data.push(match value.split_once('=') {
                None => query::encode(&value),
                Some(("", rest)) => query::encode(rest),
                Some((name, rest)) => format!("{name}={}", query::encode(rest)),
            }),
            Kind::Data | Kind::Json if value.starts_with('@') => {
                is_json |= kind == Kind::Json;
                file = value[1..].to_owned();
            }
            Kind::Data | Kind::Json | Kind::Raw => {
                is_json |= kind == Kind::Json;
                data.push(value);
            }
        }
    }
    if request.url.is_empty() {
        return Err("This command has no URL.".into());
    }

    if as_query && !data.is_empty() {
        request.url += if request.url.contains('?') { "&" } else { "?" };
        request.url += &data.join("&");
        data.clear();
    }
    let content_type = request.headers.iter().find(|h| h.name.eq_ignore_ascii_case("content-type"));
    let content_type = content_type.map(|h| h.value.to_lowercase()).unwrap_or_default();
    if !form.is_empty() {
        request.body = Body::Multipart { fields: form };
    } else if !file.is_empty() {
        if is_json && content_type.is_empty() {
            request.headers.push(Pair::new("Content-Type", "application/json"));
        }
        request.body = Body::File { path: file };
    } else if !data.is_empty() {
        let text = data.join(if is_json { "" } else { "&" });
        let form_type = content_type.is_empty() || content_type.contains("x-www-form-urlencoded");
        request.body = if is_json || content_type.contains("json") {
            Body::Json { text }
        } else if form_type && is_plain_form(&text) {
            let fields = url::form_urlencoded::parse(text.as_bytes()).map(|(name, value)| Pair::new(name, value)).collect();
            Body::Form { fields }
        } else {
            if content_type.is_empty() {
                request.headers.push(Pair::new("Content-Type", "application/x-www-form-urlencoded"));
            }
            Body::Text { text }
        };
    }
    if request.auth == Auth::None {
        let is_bearer =
            |h: &Pair| h.name.eq_ignore_ascii_case("authorization") && h.value.get(..7).is_some_and(|v| v.eq_ignore_ascii_case("bearer "));
        if let Some(at) = request.headers.iter().position(is_bearer) {
            request.auth = Auth::Bearer { token: request.headers.remove(at).value[7..].trim().to_owned() };
        }
    }
    if request.method.is_empty() {
        request.method = if request.body == Body::None { "GET" } else { "POST" }.into();
    }
    if !crate::model::is_token(&request.method) {
        return Err(format!("{} is not a valid HTTP method.", request.method));
    }
    Ok((request, warnings))
}

fn quote(text: &str) -> String {
    let plain = !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./:@%+=,-".contains(&b));
    if plain { text.into() } else { format!("'{}'", text.replace('\'', "'\\''")) }
}

/// A request body with every variable filled in.
#[derive(Clone, Debug, PartialEq)]
pub enum WireBody {
    None,
    Text(String),
    File(String),
    Multipart(Vec<Pair>),
}

pub fn write(method: &str, url: &str, headers: &[(String, String)], body: &WireBody) -> String {
    let verb = if method == "HEAD" { "--head".into() } else { format!("-X {method}") };
    let mut parts = vec![format!("curl {verb} {}", quote(url))];
    parts.extend(headers.iter().map(|(name, value)| format!("-H {}", quote(&format!("{name}: {value}")))));
    match body {
        WireBody::None => {}
        WireBody::Text(text) => parts.push(format!("--data-raw {}", quote(text))),
        WireBody::File(path) => parts.push(format!("--data-binary {}", quote(&format!("@{path}")))),
        WireBody::Multipart(fields) => parts.extend(fields.iter().map(|f| match f.file {
            true => format!("-F {}", quote(&format!("{}=@{}", f.name, f.value))),
            false => format!("--form-string {}", quote(&format!("{}={}", f.name, f.value))),
        })),
    }
    parts.join(" \\\n  ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_command_copied_from_a_browser() {
        let (request, warnings) = parse(
            r#"curl 'https://a.test/v1' \
      -H 'accept: application/json' -H 'content-type: application/json' \
      -H 'authorization: Bearer abc' --data-raw $'{"n":"it\'s \u0021 \ud83d\ude00"}' --compressed --limit-rate 100k"#,
        )
        .unwrap();
        assert_eq!((request.method.as_str(), request.url.as_str()), ("POST", "https://a.test/v1"));
        assert_eq!(request.auth, Auth::Bearer { token: "abc".into() });
        assert_eq!(request.body, Body::Json { text: "{\"n\":\"it's ! 😀\"}".into() });
        assert_eq!(request.headers.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(), ["accept", "content-type"]);
        assert_eq!(warnings, ["--limit-rate 100k"]);
    }
    #[test]
    fn reads_joined_options_basic_auth_and_forms() {
        let (request, _) = parse("curl -sSXPUT -u me:p:w -d a=1 -d b=x%20y a.test").unwrap();
        assert_eq!((request.method.as_str(), request.url.as_str()), ("PUT", "a.test"));
        assert_eq!(request.auth, Auth::Basic { username: "me".into(), password: "p:w".into() });
        assert_eq!(request.body, Body::Form { fields: vec![Pair::new("a", "1"), Pair::new("b", "x y")] });
        let (request, _) = parse("curl a.test -F doc=@/tmp/a.pdf -F n=1").unwrap();
        let file = Pair { file: true, ..Pair::new("doc", "/tmp/a.pdf") };
        assert_eq!(request.body, Body::Multipart { fields: vec![file, Pair::new("n", "1")] });
    }
    #[test]
    fn moves_data_into_the_url() {
        let (request, _) = parse("curl -G a.test?x=1 -d y=2").unwrap();
        assert_eq!((request.url.as_str(), request.body), ("a.test?x=1&y=2", Body::None));
    }
    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(parse("curl -v").unwrap_err().contains("no URL"));
        assert!(parse("curl a.test -X").unwrap_err().contains("needs a value"));
        assert!(!looks_like("curling is fun") && !looks_like("curl") && looks_like("$ curl a.test"));
    }
    #[test]
    fn reads_back_what_it_writes() {
        let body = WireBody::Text("@not a file".into());
        let command = write("PATCH", "https://a.test/?q=1", &[("X-A".into(), "it's".into())], &body);
        let (request, warnings) = parse(&command).unwrap();
        assert_eq!(request.method, "PATCH");
        assert_eq!(request.headers[0], Pair::new("X-A", "it's"));
        assert_eq!(request.body, Body::Text { text: "@not a file".into() });
        assert!(warnings.is_empty());
    }
}
