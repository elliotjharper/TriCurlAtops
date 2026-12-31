use url::Url;

use crate::model::Res;

fn has_scheme(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    })
}

fn is_local(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .filter_map(|host| text.strip_prefix(host))
        .any(|rest| rest.is_empty() || rest.starts_with([':', '/', '?', '#']))
}

/// Turns what the user typed into a full HTTP address.
/// A missing scheme becomes http for this machine and https for everything else.
pub fn to_http_url(typed: &str) -> Res<Url> {
    let text = typed.trim();
    let full = match (has_scheme(text), is_local(text)) {
        (true, _) => text.to_owned(),
        (_, true) => format!("http://{text}"),
        _ => format!("https://{text}"),
    };
    let url = Url::parse(&full).map_err(|_| format!("\"{text}\" is not a valid URL."))?;
    match url.scheme() {
        "http" | "https" => Ok(url),
        other => Err(format!("TriCurlAtops can only send to http and https, not {other}.")),
    }
}

/// The host with its port, when the port is not the usual one for the scheme.
pub fn host_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_addresses() {
        for (typed, want) in [
            ("https://api.example.com/v1", "https://api.example.com/v1"),
            ("api.example.com/v1", "https://api.example.com/v1"),
            ("localhost:3000/health", "http://localhost:3000/health"),
            ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
            ("localhost.example.com", "https://localhost.example.com/"),
        ] {
            assert_eq!(to_http_url(typed).unwrap().as_str(), want);
        }
    }
    #[test]
    fn refuses_other_text() {
        for typed in ["file:///etc/passwd", "ftp://example.com", "https://", "not a url"] {
            assert!(to_http_url(typed).is_err(), "{typed}");
        }
    }
}
