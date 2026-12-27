//! Parse the provider envelope only. The generated decoder owns the unmodified
//! answer text, including duplicate fields and noncanonical decimal spelling.
use super::{Protocol, Reason, Reply};
use crate::inference::Usage;
use Reason::{InvalidResponse as Invalid, Refused, Truncated};
use serde::{Deserialize, de::IgnoredAny};

type Answer = Result<String, Reason>;

impl Protocol {
    pub(super) fn decode(self, wire: Reply) -> Reply {
        if wire.reason.is_some() {
            return wire;
        }
        let mut usage = Usage::default();
        let result = match self {
            Self::Responses | Self::Grok => responses(&wire.body, &mut usage),
            Self::Converse => converse(&wire.body, &mut usage),
            Self::Chat => chat(&wire.body, &mut usage),
            Self::Messages => messages(&wire.body, &mut usage),
            Self::Gemini => gemini(&wire.body, &mut usage),
        };
        let mut reply = match result {
            Ok(text) if !text.trim().is_empty() => Reply::completed(text.into_bytes()),
            Ok(_) => Reply::error(Invalid, None),
            Err(reason) => Reply::error(reason, None),
        };
        reply.usage = usage;
        reply.status = wire.status;
        reply
    }
}

pub(super) fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, Reason> {
    let text = std::str::from_utf8(bytes).map_err(|_| Invalid)?;
    serde_json::from_str::<Object<T>>(text)
        .map(|Object(value)| value)
        .map_err(|_| Invalid)
}

// Serde derives also accept positional arrays. Require named fields at every
// record boundary, without collecting into Value and losing duplicate fields.
pub(super) struct Object<T>(pub(super) T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Record<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Record<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }
        deserializer.deserialize_map(Record(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct Tokens {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}
fn counts(usage: &mut Usage, tokens: Option<Object<Tokens>>) {
    if let Some(Object(t)) = tokens {
        usage.input = t.input_tokens;
        usage.output = t.output_tokens;
    }
}

#[derive(Deserialize)]
struct Response {
    object: String,
    status: String,
    error: Option<IgnoredAny>,
    incomplete_details: Option<Object<Incomplete>>,
    output: Option<Vec<Object<Output>>>,
    usage: Option<Object<Tokens>>,
}
#[derive(Deserialize)]
struct Incomplete {
    reason: String,
}
#[derive(Deserialize)]
struct Output {
    #[serde(rename = "type")]
    kind: String,
    role: Option<String>,
    status: Option<String>,
    phase: Option<String>,
    content: Option<Vec<Object<Block>>>,
}
#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
    refusal: Option<String>,
}
fn responses(bytes: &[u8], usage: &mut Usage) -> Answer {
    let r: Response = parse(bytes)?;
    if r.object != "response" || r.error.is_some() {
        return Err(Invalid);
    }
    counts(usage, r.usage);
    match r.status.as_str() {
        "incomplete" => {
            return Err(
                match r.incomplete_details.map(|Object(d)| d.reason).as_deref() {
                    Some("content_filter") => Refused,
                    Some("max_output_tokens") => Truncated,
                    _ => Invalid,
                },
            );
        }
        "completed" if r.incomplete_details.is_none() => (),
        _ => return Err(Invalid),
    }
    let mut answer = None;
    for Object(item) in r.output.ok_or(Invalid)? {
        match item.kind.as_str() {
            "reasoning" if item.status.as_deref().is_none_or(|s| s == "completed") => continue,
            "message"
                if item.role.as_deref() == Some("assistant")
                    && item.status.as_deref() == Some("completed")
                    && answer.is_none() => {}
            _ => return Err(Invalid),
        }
        let mut parts = item.content.ok_or(Invalid)?;
        if parts.len() != 1 {
            return Err(Invalid);
        }
        let Object(part) = parts.pop().ok_or(Invalid)?;
        match item.phase.as_deref() {
            Some("commentary")
                if part.kind == "output_text" && part.text.is_some() && part.refusal.is_none() =>
            {
                continue;
            }
            None | Some("final_answer") => (),
            _ => return Err(Invalid),
        }
        answer = Some(match part.kind.as_str() {
            "refusal" if part.refusal.is_some() => Err(Refused),
            "output_text" if part.refusal.is_none() => part.text.ok_or(Invalid),
            _ => Err(Invalid),
        })
    }
    answer.ok_or(Invalid)?
}

#[derive(Deserialize)]
struct Chat {
    choices: Vec<Object<Choice>>,
    usage: Option<Object<ChatTokens>>,
    error: Option<IgnoredAny>,
}
#[derive(Deserialize)]
struct ChatTokens {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}
#[derive(Deserialize)]
struct Choice {
    finish_reason: String,
    message: Option<Object<Message>>,
}
#[derive(Deserialize)]
struct Message {
    role: String,
    content: Option<String>,
    refusal: Option<String>,
    tool_calls: Option<Vec<IgnoredAny>>,
    function_call: Option<IgnoredAny>,
}
fn chat(bytes: &[u8], usage: &mut Usage) -> Answer {
    let mut r: Chat = parse(bytes)?;
    if r.error.is_some() || r.choices.len() != 1 {
        return Err(Invalid);
    }
    if let Some(Object(t)) = r.usage {
        usage.input = t.prompt_tokens;
        usage.output = t.completion_tokens
    }
    let Object(c) = r.choices.pop().ok_or(Invalid)?;
    match c.finish_reason.as_str() {
        "length" => return Err(Truncated),
        "content_filter" => return Err(Refused),
        "stop" => (),
        _ => return Err(Invalid),
    }
    let Object(m) = c.message.ok_or(Invalid)?;
    if m.role != "assistant"
        || m.function_call.is_some()
        || m.tool_calls.is_some_and(|c| !c.is_empty())
    {
        return Err(Invalid);
    }
    if m.refusal.is_some() {
        return Err(Refused);
    }
    m.content.ok_or(Invalid)
}

#[derive(Deserialize)]
struct Claude {
    #[serde(rename = "type")]
    kind: String,
    role: String,
    stop_reason: String,
    content: Vec<Object<Block>>,
    usage: Option<Object<Tokens>>,
    error: Option<IgnoredAny>,
}
fn messages(bytes: &[u8], usage: &mut Usage) -> Answer {
    let r: Claude = parse(bytes)?;
    if r.error.is_some() || r.kind != "message" || r.role != "assistant" {
        return Err(Invalid);
    }
    counts(usage, r.usage);
    match r.stop_reason.as_str() {
        "max_tokens" | "model_context_window_exceeded" => return Err(Truncated),
        "refusal" => return Err(Refused),
        "end_turn" => (),
        _ => return Err(Invalid),
    }
    let mut answer = None;
    for Object(part) in r.content {
        match part.kind.as_str() {
            "thinking" | "redacted_thinking" => (),
            "text" if answer.is_none() && part.refusal.is_none() => {
                answer = Some(part.text.ok_or(Invalid)?)
            }
            _ => return Err(Invalid),
        }
    }
    answer.ok_or(Invalid)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Gemini {
    error: Option<IgnoredAny>,
    prompt_feedback: Option<Object<Feedback>>,
    candidates: Option<Vec<Object<Candidate>>>,
    usage_metadata: Option<Object<GeminiTokens>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiTokens {
    prompt_token_count: Option<u64>,
    candidates_token_count: Option<u64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Feedback {
    block_reason: Option<String>,
    #[serde(default)]
    safety_ratings: Vec<Object<Rating>>,
}
#[derive(Deserialize)]
struct Rating {
    #[serde(default)]
    blocked: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    finish_reason: String,
    #[serde(default)]
    safety_ratings: Vec<Object<Rating>>,
    content: Option<Object<Content>>,
}
#[derive(Deserialize)]
struct Content {
    role: String,
    parts: Vec<Object<Part>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    text: String,
    #[serde(default)]
    thought: bool,
    #[serde(rename = "thoughtSignature")]
    _signature: Option<IgnoredAny>,
}
fn gemini(bytes: &[u8], usage: &mut Usage) -> Answer {
    let r: Gemini = parse(bytes)?;
    if r.error.is_some() {
        return Err(Invalid);
    }
    if let Some(Object(t)) = r.usage_metadata {
        usage.input = t.prompt_token_count;
        usage.output = t.candidates_token_count
    }
    if let Some(Object(feedback)) = r.prompt_feedback
        && (feedback
            .block_reason
            .is_some_and(|code| code != "BLOCK_REASON_UNSPECIFIED")
            || feedback
                .safety_ratings
                .iter()
                .any(|Object(rating)| rating.blocked))
    {
        return Err(Refused);
    }
    let mut candidates = r.candidates.ok_or(Invalid)?;
    if candidates.len() != 1 {
        return Err(Invalid);
    }
    let Object(c) = candidates.pop().ok_or(Invalid)?;
    if c.safety_ratings.iter().any(|Object(rating)| rating.blocked) {
        return Err(Refused);
    }
    match c.finish_reason.as_str() {
        "MAX_TOKENS" | "CONTINUATION" => return Err(Truncated),
        "SAFETY"
        | "RECITATION"
        | "BLOCKLIST"
        | "PROHIBITED_CONTENT"
        | "SPII"
        | "IMAGE_SAFETY"
        | "ESCALATION"
        | "IMAGE_PROHIBITED_CONTENT"
        | "IMAGE_RECITATION" => {
            return Err(Refused);
        }
        "STOP" => (),
        _ => return Err(Invalid),
    }
    let Object(content) = c.content.ok_or(Invalid)?;
    if content.role != "model" {
        return Err(Invalid);
    }
    let mut parts = content.parts.into_iter().filter(|Object(p)| !p.thought);
    let Object(part) = parts.next().ok_or(Invalid)?;
    if parts.next().is_some() {
        return Err(Invalid);
    }
    Ok(part.text)
}

// Non-streaming Converse. Reject tools and multiple output parts even if
// another part appears to contain a complete business answer.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Converse {
    error: Option<IgnoredAny>,
    stop_reason: String,
    usage: Option<Object<ConverseTokens>>,
}
#[derive(Deserialize)]
struct FinalAnswer {
    output: Object<ConverseOutput>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConverseOutput {
    message: Object<ConverseMessage>,
}
#[derive(Deserialize)]
struct ConverseMessage {
    role: String,
    content: Vec<Object<ConverseText>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConverseText {
    text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConverseTokens {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}
fn converse(bytes: &[u8], usage: &mut Usage) -> Answer {
    let response: Converse = parse(bytes)?;
    if response.error.is_some() {
        return Err(Invalid);
    }
    if let Some(Object(tokens)) = response.usage {
        usage.input = tokens.input_tokens;
        usage.output = tokens.output_tokens;
    }
    match response.stop_reason.as_str() {
        "content_filtered" | "guardrail_intervened" => return Err(Refused),
        "max_tokens" | "model_context_window_exceeded" => return Err(Truncated),
        "end_turn" => (),
        _ => return Err(Invalid),
    }
    // Refusals and interrupted generations can carry partial, non-text blocks.
    // Only a completed turn must satisfy the strict single-answer contract.
    let FinalAnswer {
        output: Object(output),
    } = parse(bytes)?;
    let Object(mut message) = output.message;
    if message.role != "assistant" || message.content.len() != 1 {
        return Err(Invalid);
    }
    let Object(block) = message.content.pop().ok_or(Invalid)?;
    Ok(block.text)
}
