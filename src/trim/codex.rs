use super::{Trim, summary_block};
use serde_json::{Value, json};

pub fn detect(rows: &[Value]) -> bool {
    rows.iter().any(|row| {
        matches!(
            row["type"].as_str(),
            Some("session_meta" | "response_item" | "event_msg")
        )
    })
}

fn kind(row: &Value) -> Option<&str> {
    let payload = &row["payload"];
    match row["type"].as_str()? {
        "response_item" if payload["type"] == "message" => payload["role"].as_str(),
        "response_item" => Some("work"),
        "event_msg" => payload["type"].as_str(),
        "session_meta" | "turn_context" | "compacted" => row["type"].as_str(),
        _ => None,
    }
}

fn setup_message(row: &Value) -> bool {
    row["payload"]["content"][0]["text"]
        .as_str()
        .is_some_and(|text| {
            text.starts_with("<environment_context>")
                || text.starts_with("# AGENTS.md instructions for ")
        })
}

pub fn trim(lines: &[String], rows: &[Value], summary: &str) -> Trim {
    let Some(kinds) = rows.iter().map(kind).collect::<Option<Vec<_>>>() else {
        return Trim::Skip;
    };
    // A rollout can record the same prompt both as model input and as a UI event.
    let mut input = false;
    let mut prompt = false;
    let mut end = 0;
    for (i, kind) in kinds.iter().enumerate() {
        match *kind {
            "user" if !input && setup_message(&rows[i]) => {}
            "user" if !input => input = true,
            "user_message" if !prompt => prompt = true,
            "session_meta" | "turn_context" | "task_started" | "turn_started" | "developer"
            | "system"
                if !input && !prompt => {}
            "token_count" if !input || !prompt => {}
            _ => break,
        }
        end = i + 1;
    }
    if !input && !prompt {
        return Trim::Skip;
    }

    // Preserve both copies of the final answer, never an older matching turn.
    let mut model = false;
    let mut agent = false;
    let mut tail = Vec::new();
    for i in (end..rows.len()).rev() {
        let mut row = rows[i].clone();
        let payload = &mut row["payload"];
        match kinds[i] {
            "assistant" if !model => {
                let Some(parts) = payload["content"].as_array() else {
                    return Trim::Pending;
                };
                let Some(part) = parts.last() else {
                    return Trim::Pending;
                };
                if part["type"] != "output_text"
                    || part["text"].as_str().and_then(summary_block) != Some(summary)
                {
                    return Trim::Pending;
                }
                payload["content"] = json!([{"type":"output_text","text":summary}]);
                model = true;
            }
            "agent_message" if !agent => {
                if payload["message"].as_str().and_then(summary_block) != Some(summary) {
                    return Trim::Pending;
                }
                payload["message"] = json!(summary);
                agent = true;
            }
            "task_complete" | "turn_complete" if !model && !agent => {
                if !payload["last_agent_message"].is_null() {
                    if payload["last_agent_message"]
                        .as_str()
                        .and_then(summary_block)
                        != Some(summary)
                    {
                        return Trim::Pending;
                    }
                    payload["last_agent_message"] = json!(summary);
                } else {
                    tail.push(lines[i].clone());
                    continue;
                }
            }
            "token_count" | "hook_started" | "hook_completed" | "hook_run" | "hook" => {
                tail.push(lines[i].clone());
                continue;
            }
            _ if model || agent => break,
            _ => return Trim::Pending,
        }
        tail.push(format!("{row}\n"));
        if model && agent {
            break;
        }
    }
    if !model && (!agent || input) {
        return Trim::Pending;
    }
    let mut output = lines[..end].to_vec();
    output.extend(tail.into_iter().rev());
    Trim::RewriteInPlace(output)
}
