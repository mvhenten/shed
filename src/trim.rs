use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub fn trim(lines: &[String], last_message: &str) -> Option<Vec<String>> {
    let summary = summary_block(last_message)?;
    let rows: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).ok())
        .collect::<Option<_>>()?;
    let summary_row = rows.iter().rposition(|row| row["type"] == "assistant")?;
    let last_text = rows[summary_row]["message"]["content"]
        .as_array()?
        .iter()
        .rfind(|block| block["type"] == "text")?["text"]
        .as_str()?;
    if summary_block(last_text)? != summary {
        return None;
    }

    let mut by_uuid = HashMap::new();
    let mut only_child = HashMap::new();
    let mut leaf = None;
    for (index, row) in rows.iter().enumerate() {
        if let Some(uuid) = row["uuid"].as_str() {
            if by_uuid.insert(uuid, index).is_some() {
                return None;
            }
            if let Some(parent) = row["parentUuid"].as_str() {
                only_child
                    .entry(parent)
                    .and_modify(|child| *child = None)
                    .or_insert(Some(index));
            }
            leaf = Some(index);
        }
    }
    let brief = rows.iter().position(|row| {
        row["type"] == "user"
            && row["isMeta"] != true
            && row["isCompactSummary"] != true
            && row["isSidechain"] != true
            && !has_tool_result(row)
    })?;
    rows[brief]["uuid"].as_str()?;
    rows[summary_row]["uuid"].as_str()?;

    let mut keep = HashSet::new();
    let mut current = leaf?;
    while current != summary_row {
        let row = &rows[current];
        if !is_attachment_or_system(row) || !keep.insert(current) {
            return None;
        }
        current = *by_uuid.get(row["parentUuid"].as_str()?)?;
    }
    keep.insert(summary_row);

    current = brief;
    loop {
        let row = &rows[current];
        if row["type"] == "assistant" || has_tool_result(row) || !keep.insert(current) {
            return None;
        }
        let parent = row.get("parentUuid")?;
        if parent.is_null() {
            break;
        }
        current = *by_uuid.get(parent.as_str()?)?;
    }

    let mut opening_end = brief;
    while let Some(Some(child)) = only_child.get(rows[opening_end]["uuid"].as_str()?) {
        if !is_attachment_or_system(&rows[*child]) {
            break;
        }
        if !keep.insert(*child) {
            return None;
        }
        opening_end = *child;
    }

    let mut replacement = rows[summary_row].clone();
    replacement["parentUuid"] = rows[opening_end]["uuid"].clone();
    replacement["message"]["content"] = json!([{ "type": "text", "text": summary }]);
    let mut replacement = replacement.to_string();
    let original = &lines[summary_row];
    if original.ends_with("\r\n") {
        replacement.push_str("\r\n");
    } else if original.ends_with('\n') {
        replacement.push('\n');
    }

    Some(
        lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| {
                if index == summary_row {
                    Some(replacement.clone())
                } else if keep.contains(&index)
                    || (index < brief && rows[index].get("uuid").is_none())
                {
                    Some(line.clone())
                } else {
                    None
                }
            })
            .collect(),
    )
}

fn summary_block(message: &str) -> Option<&str> {
    let through_closing_marker = message.trim_end_matches(['\r', '\n']);
    if through_closing_marker.lines().next_back()? != "</shed-summary>" {
        return None;
    }
    let mut start = through_closing_marker.len();
    for line in through_closing_marker.split_inclusive('\n').rev() {
        start -= line.len();
        if line.lines().next() == Some("<shed-summary>") {
            return Some(&message[start..]);
        }
    }
    None
}

fn has_tool_result(row: &Value) -> bool {
    row["message"]["content"]
        .as_array()
        .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_result"))
}

fn is_attachment_or_system(row: &Value) -> bool {
    row["type"] == "attachment" || row["type"] == "system"
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMMARY: &str = "<shed-summary>\nCurrent state\n</shed-summary>";
    const LAST_MESSAGE: &str = "Turn two.\n\n<shed-summary>\nCurrent state\n</shed-summary>";

    fn transcript() -> Vec<String> {
        [
            r#"{"type":"queue-operation"}"#,
            r#"{"type":"system","uuid":"root","parentUuid":null}"#,
            r#"{"type":"user","uuid":"brief","parentUuid":"root","message":{"content":"The brief"}}"#,
            r#"{"type":"attachment","uuid":"opening","parentUuid":"brief"}"#,
            r#"{"type":"assistant","uuid":"call-1","parentUuid":"opening","message":{"content":[{"type":"tool_use","id":"tool-1"}]}}"#,
            r#"{"type":"user","uuid":"result-1","parentUuid":"call-1","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1"}]}}"#,
            r#"{"type":"assistant","uuid":"summary-1","parentUuid":"result-1","message":{"content":[{"type":"text","text":"<shed-summary>\nPrevious state\n</shed-summary>"}]}}"#,
            r#"{"type":"user","uuid":"prompt-2","parentUuid":"summary-1","message":{"content":"Continue"}}"#,
            r#"{"type":"assistant","uuid":"call-2","parentUuid":"prompt-2","message":{"content":[{"type":"tool_use","id":"tool-2"}]}}"#,
            r#"{"type":"user","uuid":"result-2","parentUuid":"call-2","message":{"content":[{"type":"tool_result","tool_use_id":"tool-2"}]}}"#,
            r#"{"type":"assistant","uuid":"summary-2","parentUuid":"result-2","message":{"content":[{"type":"thinking","thinking":"Notes"},{"type":"text","text":"Turn two.\n\n<shed-summary>\nCurrent state\n</shed-summary>"}]}}"#,
            r#"{"type":"attachment","uuid":"hook","parentUuid":"summary-2"}"#,
            r#"{"type":"system","subtype":"stop_hook_summary","uuid":"leaf","parentUuid":"hook"}"#,
            r#"{"type":"last-prompt"}"#,
        ]
        .map(|line| format!("{line}\n"))
        .to_vec()
    }

    #[test]
    fn keeps_opening_latest_summary_and_closing_rows() {
        let lines = transcript();
        let output = trim(&lines, LAST_MESSAGE).unwrap();
        assert_eq!(&output[..4], &lines[..4]);
        assert_eq!(
            serde_json::from_str::<Value>(&output[4]).unwrap(),
            json!({
                "type": "assistant", "uuid": "summary-2", "parentUuid": "opening",
                "message": { "content": [{ "type": "text", "text": SUMMARY }] }
            })
        );
        assert_eq!(&output[5..], &lines[11..13]);
    }

    #[test]
    fn skips_when_the_next_prompt_precedes_its_assistant_row() {
        let mut lines = transcript();
        lines.push(
            r#"{"type":"user","uuid":"prompt-3","parentUuid":"leaf","message":{"content":"Continue again"}}"#
                .to_owned(),
        );
        assert_eq!(trim(&lines, LAST_MESSAGE), None);
    }
}
