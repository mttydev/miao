//! Estimated composition of one provider request, for the `/context` view.
//!
//! This is an estimate, not a bill: providers tokenize differently and an image
//! has no text equivalent. It exists to show which part of the request grew, so
//! an operator can tell a large tool result from durable history.

use crate::protocol::ModelRequest;
use serde_json::{json, Value};

/// Three characters per token, the same conservative estimate the compaction
/// trigger uses when the endpoint reports no tokenizer.
fn tokens(chars: usize) -> u64 {
    crate::context_trigger::estimate_tokens(chars)
}

/// The request's text split into the buckets the context panel shows. Images
/// are counted, not estimated: their base64 payload is not what the provider
/// bills, and a visual token count is provider-specific.
pub fn parts(request: &ModelRequest) -> Value {
    let system = request.system.chars().count();
    let tools = if request.tools.is_empty() {
        0
    } else {
        serde_json::to_string(&request.tools)
            .map(|schema| schema.chars().count())
            .unwrap_or(0)
    };
    let mut user = 0usize;
    let mut assistant = 0usize;
    let mut tool = 0usize;
    let mut other = 0usize;
    let mut images = 0u64;
    for message in &request.messages {
        let Some(blocks) = message.content.as_array() else {
            let chars = message.content.to_string().chars().count();
            match message.role.as_str() {
                "assistant" => assistant += chars,
                "tool" => tool += chars,
                _ => user += chars,
            }
            continue;
        };
        for block in blocks {
            match block["type"].as_str() {
                Some("image") => images += 1,
                Some("tool_result") | Some("tool_use") => {
                    tool += block.to_string().chars().count();
                }
                Some("text") | Some("reasoning") => {
                    let chars = block["text"]
                        .as_str()
                        .map(|text| text.chars().count())
                        .unwrap_or_else(|| block.to_string().chars().count());
                    match message.role.as_str() {
                        "assistant" => assistant += chars,
                        "tool" => tool += chars,
                        _ => user += chars,
                    }
                }
                _ => other += block.to_string().chars().count(),
            }
        }
    }
    let mut parts = Vec::new();
    let mut estimated = 0u64;
    for (kind, chars) in [
        ("system", system),
        ("tools", tools),
        ("user", user),
        ("assistant", assistant),
        ("tool", tool),
        ("other", other),
    ] {
        if chars == 0 {
            continue;
        }
        let count = tokens(chars);
        estimated = estimated.saturating_add(count);
        parts.push(json!({"kind": kind, "tokens": count}));
    }
    json!({"parts": parts, "images": images, "estimated": estimated})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Message;

    fn message(role: &str, content: Value) -> Message {
        Message {
            role: role.into(),
            content,
            checkpoint: None,
            recorded_at_ms: None,
        }
    }

    #[test]
    fn composition_splits_text_by_source_and_counts_images() {
        let request = ModelRequest {
            system: "abcdef".into(),
            messages: vec![
                message("user", json!([{"type": "text", "text": "hello"}])),
                message("assistant", json!([{"type": "text", "text": "world!"}])),
                message(
                    "user",
                    json!([{"type": "tool_result", "tool_use_id": "call_1", "content": "ok"}]),
                ),
                message(
                    "user",
                    json!([{"type": "image", "source": {"data": "AAAA"}}]),
                ),
            ],
            tools: Vec::new(),
        };
        let report = parts(&request);
        assert_eq!(report["images"], json!(1));
        let kinds: Vec<&str> = report["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|part| part["kind"].as_str())
            .collect();
        assert_eq!(kinds, vec!["system", "user", "assistant", "tool"]);
        let total: u64 = report["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|part| part["tokens"].as_u64())
            .sum();
        assert_eq!(report["estimated"], json!(total));
    }

    #[test]
    fn an_empty_request_has_no_parts() {
        let report = parts(&ModelRequest {
            system: String::new(),
            messages: Vec::new(),
            tools: Vec::new(),
        });
        assert_eq!(report["parts"], json!([]));
        assert_eq!(report["images"], json!(0));
    }
}
