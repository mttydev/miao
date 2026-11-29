//! Deterministic draft skills distilled from a Session's completed work.
//!
//! The model is not asked to write the skill: the source is the durable plan
//! and todo state the operator already reviewed. The output is explicitly a
//! draft, so a wrong step is corrected in the file rather than trusted as a
//! verified procedure.

use serde_json::Value;

pub fn draft(
    name: &str,
    description: Option<&str>,
    session: &str,
    state: &Value,
) -> Result<String, String> {
    if !valid_name(name) {
        return Err("skill name must be 1-64 lowercase letters, digits, or hyphens".into());
    }
    let todos = state["todos"]["value"]["todos"]
        .as_array()
        .or_else(|| state["todos"]["value"].as_array())
        .cloned()
        .unwrap_or_default();
    let completed: Vec<String> = todos
        .iter()
        .filter(|todo| todo["status"] == "completed")
        .filter_map(|todo| todo["content"].as_str())
        .map(str::trim)
        .filter(|content| !content.is_empty())
        .map(str::to_owned)
        .collect();
    if completed.is_empty() {
        return Err("this Session has no completed todos to distill".into());
    }
    let goal = text(&state["goal"]["value"]["objective"]);
    let plan = &state["plan"]["value"];
    let summary = text(&plan["summary"]);
    let description = description
        .map(str::trim)
        .filter(|description| !description.is_empty())
        .or_else(|| (!goal.is_empty()).then_some(goal.as_str()))
        .or_else(|| (!summary.is_empty()).then_some(summary.as_str()))
        .unwrap_or(completed[0].as_str());
    let title: String = description.chars().take(80).collect();
    let description = serde_json::to_string(description)
        .map_err(|error| format!("invalid description: {error}"))?;
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("name: {name}\n"));
    out.push_str(&format!("description: {description}\n"));
    out.push_str("---\n\n");
    out.push_str(&format!("# {title}\n\n"));
    out.push_str(&format!(
        "Draft distilled from Session `{session}`. Review it before relying on it; this is a starting point, not a verified procedure.\n\n"
    ));
    out.push_str("## When to use\n\n");
    out.push_str(if !goal.is_empty() {
        goal.as_str()
    } else if !summary.is_empty() {
        summary.as_str()
    } else {
        description.trim_matches('"')
    });
    out.push_str("\n\n## Steps\n\n");
    for (index, step) in completed.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", index + 1, step));
    }
    out.push_str(
        "\n## Verification\n\n- Re-run the checks that proved these steps in the source Session, then edit this draft to name them.\n",
    );
    Ok(out)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state() -> Value {
        json!({
            "goal": {"value": {"objective": "Ship the parser refactor"}},
            "todos": {"value": {"todos": [
                {"content": "Map the old parser entry points", "status": "completed"},
                {"content": "Move the shared lexer", "status": "completed"},
                {"content": "Delete the dead branch", "status": "pending"}
            ]}},
            "plan": {"value": {"summary": "Refactor the parser", "steps": ["map", "move"]}}
        })
    }

    #[test]
    fn a_draft_names_completed_steps_only_and_stays_marked_as_a_draft() {
        let text = draft("parser-refactor", None, "ses_1", &state()).unwrap();
        assert!(text.starts_with("---\nname: parser-refactor\n"));
        assert!(text.contains("# Ship the parser refactor"));
        assert!(text.contains("1. Map the old parser entry points"));
        assert!(text.contains("2. Move the shared lexer"));
        assert!(!text.contains("Delete the dead branch"));
        assert!(text.contains("Draft distilled from Session `ses_1`"));
    }

    #[test]
    fn a_draft_needs_completed_work_and_a_safe_name() {
        let empty = json!({"todos": {"value": {"todos": []}}});
        assert!(draft("empty", None, "s", &empty).is_err());
        assert!(draft("Bad Name", None, "s", &state()).is_err());
        assert!(draft("-leading", None, "s", &state()).is_err());
    }
}
