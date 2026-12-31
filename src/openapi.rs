use serde_json::{Map, Value};
use serde_yaml_ng as yaml;

use crate::{
    model::{Auth, Body, ImportPlan, KeyPlace, OffParam, Pair, RequestDefinition, Res, Variables},
    query::encode_part,
};

const METHODS: [&str; 7] = ["get", "post", "put", "patch", "delete", "head", "options"];

/// Converts YAML to JSON. Response codes are often written as numbers, and every JSON key is text.
fn to_json(value: yaml::Value) -> Value {
    match value {
        yaml::Value::Sequence(items) => items.into_iter().map(to_json).collect(),
        yaml::Value::Mapping(map) => map
            .into_iter()
            .map(|(key, value)| (key.as_str().map_or_else(|| plain(&to_json(key.clone())), str::to_owned), to_json(value)))
            .collect::<Map<_, _>>()
            .into(),
        yaml::Value::Tagged(tagged) => to_json(tagged.value),
        other => serde_json::to_value(other).unwrap_or_default(),
    }
}

fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Makes a parameter name usable as a variable name.
fn variable(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c } else { '_' }).collect()
}

/// Replaces each {name} in the text.
fn replace_braces(text: &str, with: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, tail)) = after.split_once('}') else { break };
        out += before;
        out += &with(name);
        rest = tail;
    }
    out + rest
}

struct Reader<'a> {
    document: &'a Value,
    warnings: Vec<String>,
}

impl<'a> Reader<'a> {
    fn warn(&mut self, text: String) {
        if !self.warnings.contains(&text) {
            self.warnings.push(text);
        }
    }

    fn deref(&mut self, mut node: &'a Value) -> &'a Value {
        for _ in 0..20 {
            let Some(target) = node.get("$ref").and_then(Value::as_str) else { return node };
            let decoded = target.strip_prefix('#').map(|p| percent_encoding::percent_decode_str(p).decode_utf8_lossy());
            match decoded.and_then(|pointer| self.document.pointer(&pointer)) {
                Some(found) => node = found,
                None => {
                    self.warn(format!("The reference {target} was not followed."));
                    return &Value::Null;
                }
            }
        }
        &Value::Null
    }

    fn sample(&mut self, source: &'a Value, open: &[*const Value]) -> Value {
        let schema = self.deref(source);
        let here: *const Value = schema;
        if !schema.is_object() || open.contains(&here) || open.len() > 8 {
            return Value::Null;
        }
        let inside = [open, &[here]].concat();
        let given = ["example", "default", "const"].iter().find_map(|key| schema.get(key));
        if let Some(value) = given.or_else(|| schema["examples"].get(0)).or_else(|| schema["enum"].get(0)) {
            return value.clone();
        }
        if let Some(parts) = schema["allOf"].as_array() {
            let mut merged = Map::new();
            for part in parts {
                if let Value::Object(fields) = self.sample(part, &inside) {
                    merged.extend(fields);
                }
            }
            return merged.into();
        }
        if let Some(option) = schema["oneOf"].get(0).or_else(|| schema["anyOf"].get(0)) {
            return self.sample(option, &inside);
        }
        let kind = match &schema["type"] {
            Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).find(|k| *k != "null").unwrap_or(""),
            kind => kind.as_str().unwrap_or(""),
        };
        let properties = schema["properties"].as_object();
        match (kind, schema["format"].as_str()) {
            _ if kind == "object" || properties.is_some() => {
                let fields = properties.into_iter().flatten();
                fields.map(|(key, value)| (key.clone(), self.sample(value, &inside))).collect::<Map<_, _>>().into()
            }
            ("array", _) => vec![self.sample(&schema["items"], &inside)].into(),
            ("integer" | "number", _) => schema.get("minimum").cloned().unwrap_or(0.into()),
            ("boolean", _) => true.into(),
            (_, Some("date-time")) => "2026-01-01T00:00:00Z".into(),
            (_, Some("date")) => "2026-01-01".into(),
            (_, Some("uuid")) => "00000000-0000-0000-0000-000000000000".into(),
            ("string", _) => "".into(),
            _ => Value::Null,
        }
    }

    /// The example given for a parameter or body, or one made from its schema.
    fn example(&mut self, holder: &'a Value) -> Value {
        if let Some(example) = holder.get("example") {
            return example.clone();
        }
        if let Some(first) = holder["examples"].as_object().and_then(|all| all.values().next())
            && let Some(value) = self.deref(first).get("value")
        {
            return value.clone();
        }
        self.sample(&holder["schema"], &[])
    }

    fn auth(&mut self, security: &'a Value) -> Auth {
        let Some(name) = security.get(0).and_then(Value::as_object).and_then(|s| s.keys().next()) else { return Auth::None };
        let scheme = self.deref(&self.document["components"]["securitySchemes"][name.as_str()]);
        let kind = scheme["scheme"].as_str().unwrap_or("").to_lowercase();
        let var = |name: &str| format!("{{{{{name}}}}}");
        match (scheme["type"].as_str().unwrap_or(""), kind.as_str()) {
            ("http", "basic") => Auth::Basic { username: var("username"), password: var("password") },
            ("http", "bearer") => Auth::Bearer { token: var("token") },
            ("oauth2" | "openIdConnect", _) => {
                self.warn(format!("{name}: TriCurlAtops cannot fetch an OAuth token. Paste one into the variable called token."));
                Auth::Bearer { token: var("token") }
            }
            ("apiKey", _) if scheme["in"] != "cookie" => Auth::ApiKey {
                name: plain(&scheme["name"]),
                value: var("apiKey"),
                place: if scheme["in"] == "query" { KeyPlace::Query } else { KeyPlace::Header },
            },
            _ => {
                self.warn(format!("{name}: this kind of sign-in was not converted."));
                Auth::None
            }
        }
    }

    fn body(&mut self, operation: &'a Value, headers: &mut Vec<Pair>) -> Body {
        let content = self.deref(&operation["requestBody"]).get("content").and_then(Value::as_object);
        let Some(content) = content else { return Body::None };
        let json = content.iter().find(|(kind, _)| kind.to_lowercase().contains("json"));
        let Some((kind, media)) = json.or_else(|| content.iter().next()) else { return Body::None };
        let example = self.example(media);
        let lower = kind.to_lowercase();
        let usual = ["application/json", "application/x-www-form-urlencoded", "multipart/form-data", "text/plain"];
        if !usual.contains(&lower.as_str()) {
            headers.push(Pair::new("Content-Type", kind));
        }
        let fields = || example.as_object().into_iter().flatten().map(|(name, value)| Pair::new(name, plain(value))).collect();
        match lower {
            _ if json.is_some() => Body::Json { text: serde_json::to_string_pretty(&example).unwrap_or_default() },
            k if k.contains("x-www-form-urlencoded") => Body::Form { fields: fields() },
            k if k.contains("multipart") => Body::Multipart { fields: fields() },
            _ => Body::Text { text: plain(&example) },
        }
    }
}

/// Turns an OpenAPI 3 document into requests, listing everything that could not be converted.
pub fn plan(text: &str) -> Res<ImportPlan> {
    let document = yaml::from_str::<yaml::Value>(text).map(to_json).map_err(|e| format!("This file could not be read. {e}"))?;
    if document.get("swagger").is_some() {
        return Err("This is a Swagger 2 file. TriCurlAtops reads OpenAPI 3.".into());
    }
    if !plain(&document["openapi"]).starts_with("3.") {
        return Err("This file is not an OpenAPI 3 document.".into());
    }
    let mut reader = Reader { document: &document, warnings: vec![] };
    let mut variables = Variables::new();

    let server = &document["servers"][0];
    let address = server["url"].as_str().unwrap_or("http://localhost");
    let address = replace_braces(address, |name| match &server["variables"][name]["default"] {
        Value::Null => name.into(),
        default => plain(default),
    });
    let mut base = address.trim_end_matches('/').to_owned();
    if base.is_empty() || base.starts_with('/') {
        reader.warn("The document gives no host, so baseUrl starts with http://localhost.".into());
        base.insert_str(0, "http://localhost");
    }
    variables.insert("baseUrl".into(), base);

    let mut requests = vec![];
    for (route, item) in document["paths"].as_object().into_iter().flatten() {
        let item = reader.deref(item);
        for method in METHODS {
            let Some(operation) = item.get(method) else { continue };
            let mut parameters: Vec<&Value> = vec![];
            for list in [&item["parameters"], &operation["parameters"]] {
                for raw in list.as_array().into_iter().flatten() {
                    let parameter = reader.deref(raw);
                    // An operation's own parameter replaces the one its path shares.
                    parameters.retain(|p| p["in"] != parameter["in"] || p["name"] != parameter["name"]);
                    parameters.push(parameter);
                }
            }
            let mut query = vec![];
            let mut request = RequestDefinition { method: method.to_uppercase(), ..Default::default() };
            for parameter in parameters {
                let name = plain(&parameter["name"]);
                let value = plain(&reader.example(parameter));
                let required = parameter["required"] == true;
                match parameter["in"].as_str() {
                    Some("path") if !value.is_empty() => {
                        variables.entry(variable(&name)).or_insert(value);
                    }
                    Some("query") if required => query.push(format!("{}={}", encode_part(&name), encode_part(&value))),
                    Some("query") => request.disabled_params.push(OffParam { name, value, position: None }),
                    Some("header") => request.headers.push(Pair { enabled: required, ..Pair::new(name, value) }),
                    Some("cookie") => {
                        reader.warn(format!("{} {route}: the cookie {name} was not converted.", request.method));
                    }
                    _ => {}
                }
            }
            request.body = reader.body(operation, &mut request.headers);
            let security = operation.get("security").unwrap_or(&document["security"]);
            request.auth = reader.auth(security);
            request.name = ["summary", "operationId"].iter().map(|key| plain(&operation[key])).find(|n| !n.is_empty()).unwrap_or_default();
            let path = replace_braces(route, |name| format!("{{{{{}}}}}", variable(name)));
            let mark = if query.is_empty() { "" } else { "?" };
            request.url = format!("{{{{baseUrl}}}}{path}{mark}{}", query.join("&"));
            requests.push((plain(&operation["tags"][0]), request));
        }
    }
    if requests.is_empty() {
        return Err("This document describes no requests.".into());
    }
    let title = Some(plain(&document["info"]["title"])).filter(|t| !t.is_empty());
    let warnings = reader.warnings;
    Ok(ImportPlan { title: title.unwrap_or_else(|| "OpenAPI document".into()), requests, variables, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: &str = "
openapi: 3.0.3
info: { title: Shop }
servers: [{ url: 'https://{region}.a.test/v1/', variables: { region: { default: eu } } }]
security: [{ key: [] }]
components:
  securitySchemes: { key: { type: http, scheme: bearer } }
  schemas:
    Node: { type: object, properties: { id: { type: integer }, child: { $ref: '#/components/schemas/Node' } } }
paths:
  /items/{itemId}:
    parameters: [{ name: itemId, in: path, required: true, schema: { type: string }, example: i1 }]
    get:
      tags: [Items]
      summary: Get item
      security: []
      parameters: [{ name: q, in: query, schema: { type: string } }, { name: v, in: query, required: true, example: a b }]
      responses: { 200: { description: ok } }
    put: { requestBody: { content: { application/json: { schema: { $ref: '#/components/schemas/Node' } } } } }
";

    #[test]
    fn plans_requests_variables_and_auth() {
        let plan = plan(DOCUMENT).unwrap();
        assert_eq!((plan.title.as_str(), plan.warnings.len()), ("Shop", 0));
        assert_eq!(plan.variables["baseUrl"], "https://eu.a.test/v1");
        assert_eq!(plan.variables["itemId"], "i1");
        let (folder, get) = &plan.requests[0];
        assert_eq!((folder.as_str(), get.name.as_str()), ("Items", "Get item"));
        assert_eq!(get.url, "{{baseUrl}}/items/{{itemId}}?v=a%20b");
        assert_eq!((&get.disabled_params, &get.auth), (&vec![OffParam { name: "q".into(), ..Default::default() }], &Auth::None));
        let put = &plan.requests[1].1;
        assert_eq!((put.method.as_str(), &put.auth), ("PUT", &Auth::Bearer { token: "{{token}}".into() }));
        assert_eq!(put.body, Body::Json { text: "{\n  \"id\": 0,\n  \"child\": null\n}".into() });
    }
    #[test]
    fn refuses_other_documents() {
        for (text, message) in [
            ("swagger: \"2.0\"", "Swagger 2"),
            ("a: 1", "not an OpenAPI 3"),
            ("openapi: 3.1.0\npaths: {}", "no requests"),
            ("a: [", "could not be read"),
        ] {
            assert!(plan(text).unwrap_err().contains(message), "{text}");
        }
    }
}
