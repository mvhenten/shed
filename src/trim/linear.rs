use super::{Trim, summary_block};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub enum Format {
    Vibe,
    Antigravity,
    Gemini,
    Copilot,
    Pi,
}

#[derive(PartialEq)]
enum Record {
    Context,
    Brief,
    Turn,
    Answer,
    Closing,
}

impl Format {
    pub fn from_event(event: &Value) -> Option<Self> {
        if matches!(
            event["hook_event_name"].as_str(),
            Some("post_agent" | "post_agent_turn")
        ) || event["response_text"].is_string()
        {
            Some(Self::Vibe)
        } else if event["stopReason"] == "end_turn" || event["stop_reason"] == "end_turn" {
            Some(Self::Copilot)
        } else if event["transcriptPath"].is_string() && event["fullyIdle"] != false {
            Some(Self::Antigravity)
        } else if event["prompt_response"].is_string() {
            Some(Self::Gemini)
        } else {
            None
        }
    }

    pub fn detect(rows: &[Value]) -> Option<Self> {
        if rows[0]["type"] == "session" {
            Some(Self::Pi)
        } else if rows.iter().any(|r| r["role"] == "user") {
            Some(Self::Vibe)
        } else {
            None
        }
    }

    fn record(&self, row: &Value) -> Option<Record> {
        use Record::*;
        Some(match self {
            Self::Vibe if row["type"] == "hook" || row["type"] == "attachment" => Closing,
            Self::Vibe => match row["role"].as_str()? {
                "system" | "developer" => Context,
                "user" if row["injected"] == true => Context,
                "user" => Brief,
                "assistant" => Answer,
                "tool" => Turn,
                "hook" | "attachment" => Closing,
                _ => return None,
            },
            Self::Antigravity => match row["type"].as_str()? {
                "USER_INPUT" if row["source"] != "SYSTEM" => Brief,
                "PLANNER_RESPONSE"
                    if row["source"] != "SYSTEM"
                        && (row["status"].is_null() || row["status"] == "DONE") =>
                {
                    Answer
                }
                "CONVERSATION_HISTORY" | "SYSTEM" => Context,
                "HOOK" | "STOP_HOOK" | "HOOK_RESULT" => Closing,
                _ => Turn,
            },
            Self::Gemini if row.get("$set").is_some() && row["$set"].get("messages").is_none() => {
                Context
            }
            Self::Gemini
                if row["sessionId"].is_string()
                    && row.get("type").is_none()
                    && row.get("messages").is_none() =>
            {
                Context
            }
            Self::Gemini => match row["type"].as_str()? {
                "user" => Brief,
                "gemini" => Answer,
                "info" | "warning" => Context,
                _ => return None,
            },
            Self::Copilot => match row["type"].as_str()? {
                "session.start" | "session.model_change" => Context,
                "user.message" => Brief,
                "assistant.message" if row["agentId"].is_null() => Answer,
                "assistant.turn_end" | "session.idle" | "session.shutdown" | "hook.start"
                | "hook.end" => Closing,
                _ => Turn,
            },
            Self::Pi => match row["type"].as_str()? {
                "session"
                | "model_change"
                | "thinking_level_change"
                | "session_info"
                | "custom" => Context,
                "message" => match row["message"]["role"].as_str()? {
                    "user" => Brief,
                    "assistant" => Answer,
                    _ => Turn,
                },
                _ => return None,
            },
        })
    }

    pub fn trim(&self, lines: &[String], rows: &[Value], expected: Option<&str>) -> Trim {
        use Record::*;
        if matches!(self, Self::Pi) && (expected.is_none() || !straight_chain(&rows[1..])) {
            return Trim::Skip;
        }
        let Some(records) = rows
            .iter()
            .map(|r| self.record(r))
            .collect::<Option<Vec<_>>>()
        else {
            return Trim::Skip;
        };
        let Some(brief) = records.iter().position(|r| *r == Brief) else {
            return Trim::Skip;
        };
        if records[..brief].iter().any(|r| *r != Context) {
            return Trim::Skip;
        }
        let Some(last) = records
            .iter()
            .rposition(|r| !matches!(r, Context | Closing))
        else {
            return Trim::Skip;
        };
        if records[last] != Answer || last <= brief {
            return Trim::Pending;
        }
        let answer = &rows[last];
        let message = match self {
            Self::Copilot => &answer["data"],
            Self::Pi => &answer["message"],
            _ => answer,
        };
        if ["tool_calls", "toolCalls", "toolRequests"]
            .iter()
            .any(|key| {
                message[key]
                    .as_array()
                    .is_some_and(|calls| !calls.is_empty())
            })
        {
            return Trim::Pending;
        }
        let content = &message["content"];
        let text = match content.as_array() {
            Some(parts) => parts.last().and_then(|p| p["text"].as_str().or(p.as_str())),
            None => content.as_str(),
        };
        let Some(summary) = text.and_then(summary_block) else {
            return Trim::Pending;
        };
        if expected.is_some_and(|value| value != summary) {
            return Trim::Pending;
        }
        let mut end = brief;
        while end + 1 < last && records[end + 1] == Context {
            end += 1;
        }
        let mut replacement = answer.clone();
        if matches!(self, Self::Copilot | Self::Pi) && replacement.get("parentId").is_some() {
            if !rows[end]["id"].is_string() {
                return Trim::Skip;
            }
            replacement["parentId"] = rows[end]["id"].clone();
        }
        let body = match self {
            Self::Copilot => &mut replacement["data"],
            Self::Pi => &mut replacement["message"],
            _ => &mut replacement,
        };
        body["content"] = match content.as_array().and_then(|parts| parts.last()) {
            Some(part) if part.is_string() => json!([summary]),
            Some(part) if part["type"] == "text" => json!([{"type":"text","text":summary}]),
            Some(_) => json!([{"text":summary}]),
            None => json!(summary),
        };
        let fields = body.as_object_mut().unwrap();
        for key in [
            "tool_calls",
            "reasoning_content",
            "reasoning_payloads",
            "reasoning_message_id",
            "reasoningText",
            "toolRequests",
            "thinking",
            "thoughts",
            "toolCalls",
            "displayContent",
        ] {
            fields.remove(key);
        }
        let mut output = lines[..=end].to_vec();
        output.push(format!("{replacement}\n"));
        output.extend_from_slice(&lines[last + 1..]);
        Trim::Rewrite(output)
    }
}

fn straight_chain(rows: &[Value]) -> bool {
    let mut ids = std::collections::HashSet::new();
    let mut parent = &Value::Null;
    for row in rows {
        if row.get("parentId") != Some(parent)
            || !row["id"].as_str().is_some_and(|id| ids.insert(id))
        {
            return false;
        }
        parent = &row["id"];
    }
    true
}
