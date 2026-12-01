use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

pub const MAX_REQUEST: u64 = 64 * 1024;
const MAX_REPLY: usize = 1024 * 1024;

pub type Result<T> = std::result::Result<T, Fault>;

#[derive(Debug, Serialize)]
pub struct Fault {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_revision: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_asset: Option<looment_projects::AssetKey>,
}

impl Fault {
    pub fn new(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            current_revision: None,
            current_asset: None,
        }
    }
}

impl From<looment_projects::Error> for Fault {
    fn from(error: looment_projects::Error) -> Self {
        let mut fault = Self::new(error.to_string());
        match error {
            looment_projects::Error::ProjectChanged { current } => {
                fault.current_revision = Some(current.0);
            }
            looment_projects::Error::AssetChanged { current } => {
                fault.current_asset = Some(current);
            }
            _ => (),
        }
        fault
    }
}

impl From<looment_catalog::CatalogError> for Fault {
    fn from(error: looment_catalog::CatalogError) -> Self {
        Self::new(error.to_string())
    }
}

impl From<rusqlite::Error> for Fault {
    fn from(_: rusqlite::Error) -> Self {
        Self::new("host_database_error")
    }
}

impl From<serde_json::Error> for Fault {
    fn from(_: serde_json::Error) -> Self {
        Self::new("invalid_request")
    }
}

impl From<std::io::Error> for Fault {
    fn from(_: std::io::Error) -> Self {
        Self::new("host_io_error")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub v: u32,
    pub id: u32,
    pub op: String,
    pub args: Value,
}

impl Request {
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T> {
        Ok(serde_json::from_value(self.args.clone())?)
    }
}

pub fn schema() -> Value {
    serde_json::from_str(include_str!("../../../desktop/protocol/v1.schema.json"))
        .expect("the embedded v1 schema must be valid JSON")
}

pub fn validate(schema: &Value, request: &Request) -> Result<()> {
    if request.id == 0 {
        return Err(Fault::new("invalid_request"));
    }
    if request.v != 1 {
        return Err(Fault::new("protocol_version_unsupported"));
    }
    let args = &schema["x-operations"][&request.op]["args"];
    if args.is_null() {
        return Err(Fault::new("unknown_operation"));
    }
    if !matches_schema(schema, args, &request.args) {
        return Err(Fault::new("invalid_request"));
    }
    Ok(())
}

// The frozen v1 request argument schemas use these JSON Schema keywords. The
// application parser provides integer widths and semantic date/ID validation.
fn matches_schema(root: &Value, schema: &Value, value: &Value) -> bool {
    if let Some(reference) = schema["$ref"].as_str() {
        return reference
            .strip_prefix('#')
            .and_then(|path| root.pointer(path))
            .is_some_and(|target| matches_schema(root, target, value));
    }
    if let Some(pattern) = schema["pattern"].as_str() {
        // v1 patterns constrain replies only. Fail closed if one reaches an arg.
        let _ = pattern;
        return false;
    }
    if let Some(variants) = schema["anyOf"].as_array()
        && !variants
            .iter()
            .any(|variant| matches_schema(root, variant, value))
    {
        return false;
    }
    if let Some(variants) = schema["oneOf"].as_array()
        && variants
            .iter()
            .filter(|variant| matches_schema(root, variant, value))
            .count()
            != 1
    {
        return false;
    }
    if let Some(fixed) = schema.get("const")
        && fixed != value
    {
        return false;
    }
    if let Some(choices) = schema["enum"].as_array()
        && !choices.contains(value)
    {
        return false;
    }
    match schema["type"].as_str() {
        Some("null") => value.is_null(),
        Some("boolean") => value.is_boolean(),
        Some("integer") => value.as_number().is_some_and(|number| {
            (number.is_i64() || number.is_u64())
                && schema["minimum"]
                    .as_f64()
                    .is_none_or(|min| number.as_f64().unwrap() >= min)
                && schema["maximum"]
                    .as_f64()
                    .is_none_or(|max| number.as_f64().unwrap() <= max)
        }),
        Some("string") => value.as_str().is_some_and(|s| {
            !s.contains('\0') && bounded(s.chars().count(), schema, "minLength", "maxLength")
        }),
        Some("array") => value.as_array().is_some_and(|items| {
            bounded(items.len(), schema, "minItems", "maxItems")
                && items
                    .iter()
                    .all(|item| matches_schema(root, &schema["items"], item))
        }),
        Some("object") => value.as_object().is_some_and(|object| {
            schema["required"].as_array().is_none_or(|required| {
                required
                    .iter()
                    .all(|name| name.as_str().is_some_and(|key| object.contains_key(key)))
            }) && object.iter().all(|(key, item)| {
                schema["properties"].get(key).map_or_else(
                    || schema["additionalProperties"].as_bool() != Some(false),
                    |property| matches_schema(root, property, item),
                )
            })
        }),
        None => true,
        _ => false,
    }
}

fn bounded(count: usize, schema: &Value, lower: &str, upper: &str) -> bool {
    schema[lower].as_u64().is_none_or(|min| count as u64 >= min)
        && schema[upper].as_u64().is_none_or(|max| count as u64 <= max)
}

// A framing error without a reliable request ID closes the local pipe. We can
// answer a well-framed invalid request that still carries a valid ID.
pub fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut dispatch: impl FnMut(Request) -> Result<Value>,
) -> io::Result<()> {
    let schema = schema();
    let mut frame = Vec::new();
    loop {
        frame.clear();
        let count = (&mut input)
            .take(MAX_REQUEST + 2)
            .read_until(b'\n', &mut frame)?;
        if count == 0 {
            return Ok(());
        }
        let Some(body) = frame.strip_suffix(b"\n") else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "incomplete request frame",
            ));
        };
        let body = body.strip_suffix(b"\r").unwrap_or(body);
        if body.len() as u64 > MAX_REQUEST {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid request frame",
            ));
        }
        let value: Value = serde_json::from_slice(body).map_err(io::Error::other)?;
        if value.get("v").is_some_and(|version| version != 1) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected protocol version",
            ));
        }
        let id = value["id"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .filter(|id| *id != 0)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid request ID"))?;
        let result =
            serde_json::from_slice(body)
                .map_err(Fault::from)
                .and_then(|request: Request| {
                    validate(&schema, &request)?;
                    dispatch(request)
                });
        let reply = match result {
            Ok(data) => json!({"v":1,"id":id,"ok":true,"data":data}),
            Err(error) => json!({"v":1,"id":id,"ok":false,"error":error}),
        };
        let mut buffer = serde_json::to_vec(&reply).map_err(io::Error::other)?;
        let limit = if value["op"] == "preview_frame" && value["args"]["view"] == "detail" {
            6 * MAX_REPLY
        } else {
            MAX_REPLY
        };
        if buffer.len() > limit {
            buffer = serde_json::to_vec(&json!({
                "v":1,"id":id,"ok":false,"error":{"code":"response_too_large"}
            }))
            .map_err(io::Error::other)?;
        }
        buffer.push(b'\n');
        output.write_all(&buffer)?;
        output.flush()?;
    }
}

pub fn page<T: Serialize, K: Serialize>(
    mut items: Vec<T>,
    limit: u32,
    key: impl FnOnce(&T) -> K,
) -> Value {
    let next = (items.len() > limit as usize).then(|| {
        items.truncate(limit as usize);
        key(items.last().expect("the schema requires a positive limit"))
    });
    json!({"items":items,"next_after":next})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_v1_requests_use_supported_schema_keywords() {
        let schema = schema();
        let fixtures: Vec<Value> =
            serde_json::from_str(include_str!("../../../desktop/protocol/v1.fixtures.json"))
                .unwrap();
        for example in fixtures {
            let request = serde_json::from_value(example["request"].clone()).unwrap();
            validate(&schema, &request).unwrap_or_else(|error| {
                panic!("{}: {error:?}", example["name"]);
            });
        }
    }

    #[test]
    fn rejects_a_bounded_frame_and_schema_errors() {
        let mut out = Vec::new();
        serve(
            &b"{\"v\":1,\"id\":1,\"op\":\"hello\",\"args\":{\"path\":\"secret.jpg\"}}\n"[..],
            &mut out,
            |_| panic!("invalid operation was dispatched"),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&out).unwrap()["error"]["code"],
            "invalid_request"
        );
        assert!(
            serve(
                io::Cursor::new(vec![b' '; MAX_REQUEST as usize + 1]),
                &mut out,
                |_| panic!("oversized operation was dispatched")
            )
            .is_err()
        );
    }
}
