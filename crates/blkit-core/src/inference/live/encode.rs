//! Only data ports, the declaration and the selected service enter the wire body.
use super::{Endpoint, Protocol, Reason, Request};
use crate::inference::{MAX_REQUEST, MAX_TOKENS, valid_media};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

impl Endpoint {
    pub(super) fn encode(&self, req: Request) -> Result<Vec<u8>, Reason> {
        self.binding.check_files(&req.files)?;
        if req.max_tokens == 0 || req.max_tokens > self.binding.max_tokens.min(MAX_TOKENS) {
            return Err(Reason::InvalidInput);
        }
        let schema: Value = serde_json::from_str(req.schema).map_err(|_| Reason::InvalidInput)?;
        if schema["type"] != "object"
            || !self
                .protocol
                .supports(&schema, 1, &mut SchemaSize::default())
        {
            return Err(Reason::InvalidInput);
        }
        let mut parts = vec![self.protocol.text(req.values.to_string())];
        for (index, file) in req.files.into_iter().enumerate() {
            let mime = file.media.as_str();
            if !valid_media(mime, &file.bytes) {
                return Err(Reason::UnsupportedMedia);
            }
            let pdf = mime == "application/pdf";
            if !pdf && !mime.starts_with("image/") {
                let text = String::from_utf8(file.bytes).map_err(|_| Reason::InvalidInput)?;
                parts.push(self.protocol.text(json!({(file.port):text}).to_string()));
                continue;
            }
            if (pdf && !self.pdf) || (!pdf && !self.images) {
                return Err(Reason::UnsupportedMedia);
            }
            // A preceding port label associates each inline document with its binding.
            parts.push(self.protocol.text(json!({(file.port):mime}).to_string()));
            let data = STANDARD.encode(file.bytes);
            parts.push(self.protocol.binary(index, mime, data, pdf)?);
        }
        let model = &self.binding.model;
        let tokens = req.max_tokens;
        let prompt = req.prompt;
        let body = match self.protocol {
            Protocol::Responses | Protocol::Grok => {
                let mut body = json!({"model":model,"store":false,"max_output_tokens":tokens,
                    "text":{"format":{"type":"json_schema","name":"answer","strict":true,"schema":schema}}});
                let mut message = json!({"role":"user"});
                message["content"] = Value::Array(parts);
                if self.protocol == Protocol::Grok {
                    body["input"] =
                        Value::Array(vec![json!({"role":"system","content":prompt}), message]);
                } else {
                    body["instructions"] = json!(prompt);
                    body["input"] = Value::Array(vec![message]);
                }
                body
            }
            Protocol::Chat => {
                let mut body = json!({"model":model,"store":false,"stream":false,"max_completion_tokens":tokens,
                "messages":[{"role":"system","content":prompt},{"role":"user"}],
                "response_format":{"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":schema}}});
                body["messages"][1]["content"] = Value::Array(parts);
                body
            }
            Protocol::Messages => {
                let mut body = json!({"model":model,"max_tokens":tokens,"system":prompt,
                "messages":[{"role":"user"}],
                "output_config":{"format":{"type":"json_schema","schema":schema}}});
                body["messages"][0]["content"] = Value::Array(parts);
                body
            }
            Protocol::Gemini => {
                let mut body = json!({"systemInstruction":{"parts":[{"text":prompt}]},
                "contents":[{"role":"user"}],
                "generationConfig":{"maxOutputTokens":tokens,"responseMimeType":"application/json","responseJsonSchema":schema}});
                body["contents"][0]["parts"] = Value::Array(parts);
                body
            }
        };
        let mut output = Buffer {
            bytes: Vec::new(),
            limit: self.binding.max_request.min(MAX_REQUEST),
        };
        serde_json::to_writer(&mut output, &body).map_err(|_| Reason::RequestLimit)?;
        Ok(output.bytes)
    }
}

#[derive(Default)]
struct SchemaSize {
    properties: usize,
    name_chars: usize,
}

struct Buffer {
    bytes: Vec<u8>,
    limit: usize,
}
impl std::io::Write for Buffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.limit - self.bytes.len() {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Protocol {
    fn text(self, value: String) -> Value {
        match self {
            Self::Responses | Self::Grok => json!({"type":"input_text","text":value}),
            Self::Chat | Self::Messages => json!({"type":"text","text":value}),
            Self::Gemini => json!({"text":value}),
        }
    }
    fn binary(self, index: usize, mime: &str, data: String, pdf: bool) -> Result<Value, Reason> {
        let uri = || format!("data:{mime};base64,{data}");
        Ok(match self {
            Self::Responses if pdf => {
                json!({"type":"input_file","filename":format!("file-{index}.pdf"),"file_data":uri()})
            }
            Self::Responses | Self::Grok if !pdf => json!({"type":"input_image","image_url":uri()}),
            Self::Chat if !pdf => json!({"type":"image_url","image_url":{"url":uri()}}),
            Self::Messages => {
                json!({"type":if pdf{"document"}else{"image"},"source":{"type":"base64","media_type":mime,"data":data}})
            }
            Self::Gemini => json!({"inlineData":{"mimeType":mime,"data":data}}),
            _ => return Err(Reason::UnsupportedMedia),
        })
    }

    // Accept only the compiler's closed-record schema subset. Never remove a constraint.
    fn supports(self, node: &Value, depth: usize, count: &mut SchemaSize) -> bool {
        let Some(fields) = node.as_object() else {
            return false;
        };
        if depth > 10 {
            return false;
        }
        if let Some(items) = node.get("anyOf").and_then(Value::as_array) {
            return fields.len() == 1
                && items.len() == 2
                && items[1] == json!({"type":"null"})
                && self.supports(&items[0], depth, count);
        }
        match node["type"].as_str() {
            Some("boolean") => fields.len() == 1,
            Some("string") => {
                fields.len() == 1
                    || (fields.len() == 2
                        && self != Self::Gemini
                        && node["pattern"] == r"^-?(0|[1-9][0-9]*)(\.[0-9]+)?$")
            }
            Some("array") => fields.len() == 2 && self.supports(&node["items"], depth + 1, count),
            Some("object") => {
                let (Some(props), Some(required)) =
                    (node["properties"].as_object(), node["required"].as_array())
                else {
                    return false;
                };
                count.properties += props.len();
                if matches!(self, Self::Responses | Self::Chat) {
                    count.name_chars += props.keys().map(|key| key.chars().count()).sum::<usize>();
                }
                fields.len() == 4
                    && count.properties <= 5000
                    && count.name_chars <= 120_000
                    && node["additionalProperties"] == false
                    && props.len() == required.len()
                    && props.iter().all(|(name, child)| {
                        required.iter().any(|key| key == name)
                            && self.supports(child, depth + 1, count)
                    })
            }
            _ => false,
        }
    }
}
