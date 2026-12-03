//! Bounded Code Mode composition for MCP and extension tools.
//!
//! Instead of exposing dozens of extension/MCP tool schemas at top level and
//! spending one model turn per call, Code Mode exposes a single `codemode_execute`
//! composition tool alongside `tool_search`. Each step runs an extension tool
//! with full permission/hook enforcement and optional RFC 6901 JSON-pointer
//! projection, and later steps can reference earlier step outputs via
//! `{"$ref": "<step_id>/json/pointer"}`.

use crate::{protocol::ToolDefinition, tools::ToolError};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const MAX_STEPS: usize = 16;
pub const MAX_OUTPUT_BYTES: usize = 32_768;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub steps: Vec<Step>,
    #[serde(default)]
    pub stop_on_error: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub tool: String,
    pub arguments: Value,
    #[serde(default)]
    pub select: Option<Vec<String>>,
}

impl Plan {
    pub fn parse(input: Value) -> Result<Self, ToolError> {
        let plan: Self = serde_json::from_value(input).map_err(|_| ToolError::InvalidInput)?;
        if plan.steps.is_empty() || plan.steps.len() > MAX_STEPS {
            return Err(ToolError::InvalidInput);
        }
        let mut seen = HashSet::new();
        for step in &plan.steps {
            if step.id.is_empty()
                || step.id.len() > 64
                || !step
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || !seen.insert(step.id.clone())
                || step.tool.is_empty()
                || step.tool.len() > 256
                || !step.arguments.is_object()
                || step.select.as_ref().is_some_and(|paths| {
                    paths.is_empty()
                        || paths.len() > 16
                        || paths
                            .iter()
                            .any(|path| !path.starts_with('/') || path.len() > 256)
                })
            {
                return Err(ToolError::InvalidInput);
            }
        }
        Ok(plan)
    }

    pub fn should_stop_on_error(&self) -> bool {
        self.stop_on_error.unwrap_or(true)
    }
}

/// Resolve `{"$ref": "<step_id>"}` or `{"$ref": "<step_id>/pointer"}` objects
/// inside a step's arguments against previously completed step outputs.
pub fn resolve_refs(value: &Value, outputs: &HashMap<String, Value>) -> Result<Value, String> {
    match value {
        Value::Object(map) => {
            if map.len() == 1 {
                if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                    let (step_id, pointer) = match reference.find('/') {
                        Some(idx) => (&reference[..idx], Some(&reference[idx..])),
                        None => (reference, None),
                    };
                    let target = outputs
                        .get(step_id)
                        .ok_or_else(|| format!("unresolved step reference: {reference}"))?;
                    return match pointer {
                        Some(ptr) => target.pointer(ptr).cloned().ok_or_else(|| {
                            format!("missing JSON pointer in reference: {reference}")
                        }),
                        None => Ok(target.clone()),
                    };
                }
            }
            let mut resolved = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                resolved.insert(k.clone(), resolve_refs(v, outputs)?);
            }
            Ok(Value::Object(resolved))
        }
        Value::Array(items) => {
            let mut resolved = Vec::with_capacity(items.len());
            for item in items {
                resolved.push(resolve_refs(item, outputs)?);
            }
            Ok(Value::Array(resolved))
        }
        other => Ok(other.clone()),
    }
}

pub fn definition() -> ToolDefinition {
    ToolDefinition {
        name: "codemode_execute".into(),
        description: "Compose up to 16 extension/MCP tool calls in one turn. Earlier step outputs can be passed into later arguments via {\"$ref\": \"<step_id>/json/pointer\"}. Each step keeps full schema, permission, and hook enforcement; optional select projects RFC 6901 JSON pointers.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_STEPS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": {"type": "string", "minLength": 1, "maxLength": 64},
                            "tool": {"type": "string", "minLength": 1, "maxLength": 256},
                            "arguments": {"type": "object"},
                            "select": {
                                "type": "array",
                                "minItems": 1,
                                "maxItems": 16,
                                "items": {"type": "string", "maxLength": 256}
                            }
                        },
                        "required": ["id", "tool", "arguments"],
                        "additionalProperties": false
                    }
                },
                "stop_on_error": {"type": "boolean", "default": true}
            },
            "required": ["steps"],
            "additionalProperties": false
        }),
    }
}

pub fn enabled_by_env() -> bool {
    std::env::var("MIAO_CODE_MODE")
        .or_else(|_| std::env::var("MIAO_EXPERIMENTAL_CODE_MODE"))
        .ok()
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{definition, resolve_refs, Plan};
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn plan_validation_enforces_unique_ids_and_bounds() {
        let ok = Plan::parse(json!({
            "steps": [
                {"id": "s1", "tool": "mcp_search", "arguments": {"q": "hello"}},
                {"id": "s2", "tool": "mcp_fetch", "arguments": {"id": {"$ref": "s1/items/0/id"}}, "select": ["/title"]}
            ]
        }))
        .expect("valid plan");
        assert_eq!(ok.steps.len(), 2);
        assert!(ok.should_stop_on_error());

        // Duplicate step IDs are rejected.
        assert!(Plan::parse(json!({
            "steps": [
                {"id": "dup", "tool": "a", "arguments": {}},
                {"id": "dup", "tool": "b", "arguments": {}}
            ]
        }))
        .is_err());

        // Empty steps are rejected.
        assert!(Plan::parse(json!({"steps": []})).is_err());
        assert_eq!(definition().name, "codemode_execute");
    }

    #[test]
    fn resolve_refs_substitutes_nested_json_pointers() {
        let mut outputs = HashMap::new();
        outputs.insert(
            "find".into(),
            json!({"items": [{"id": "doc-42", "meta": {"ok": true}}]}),
        );
        let args = json!({
            "target": {"$ref": "find/items/0/id"},
            "flags": [{"$ref": "find/items/0/meta/ok"}],
            "literal": "keep"
        });
        let resolved = resolve_refs(&args, &outputs).expect("resolved");
        assert_eq!(
            resolved,
            json!({"target": "doc-42", "flags": [true], "literal": "keep"})
        );
        assert!(resolve_refs(&json!({"x": {"$ref": "missing/a"}}), &outputs).is_err());
    }
}
