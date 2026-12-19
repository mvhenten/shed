use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Debug, PartialEq)]
pub enum Trim {
    Rewrite(Vec<String>),
    Pending,
    Skip,
    SkipCodexRollout,
}

pub struct Stop<'a> {
    pub path: String,
    summary: Option<&'a str>,
}

impl<'a> Stop<'a> {
    pub fn parse(event: &'a Value) -> Result<Option<Self>, &'static str> {
        let name = event["hook_event_name"].as_str();
        if !matches!(name, None | Some("Stop")) {
            return Ok(None);
        }
        let summary = match event.get("last_assistant_message") {
            Some(message) => match message.as_str().and_then(summary_block) {
                Some(summary) => Some(summary),
                None => return Ok(None),
            },
            None if name == Some("Stop") => None,
            None => return Ok(None),
        };
        let Some(path) = event["transcript_path"].as_str() else {
            if event["last_assistant_message"].is_string() && event.get("transcript_path").is_none()
            {
                return Err("missing or invalid transcript_path");
            }
            return Ok(None);
        };
        if path.is_empty() || Path::new(path).is_dir() {
            return Ok(None);
        }
        Ok(Some(Self {
            path: path.to_owned(),
            summary,
        }))
    }

    pub fn trim(&self, lines: &[String]) -> Trim {
        if lines.last().is_some_and(|line| !line.ends_with('\n')) {
            return Trim::Pending;
        }
        let Some(rows) = lines
            .iter()
            .map(|line| serde_json::from_str(line).ok())
            .collect::<Option<Vec<Value>>>()
        else {
            return Trim::Skip;
        };
        if rows.is_empty() {
            return Trim::Pending;
        }
        if rows.iter().any(|row| !row.is_object()) {
            return Trim::Skip;
        }
        if rows.iter().any(|row| {
            matches!(
                row["type"].as_str(),
                Some("session_meta" | "response_item" | "event_msg")
            )
        }) {
            return Trim::SkipCodexRollout;
        }
        trim_chain(lines, &rows, self.summary)
    }
}

fn trim_chain(lines: &[String], rows: &[Value], hook_summary: Option<&str>) -> Trim {
    let mut by_uuid = HashMap::new();
    let mut only_child = HashMap::new();
    let mut leaf = None;
    for (index, row) in rows.iter().enumerate() {
        if let Some(uuid) = row["uuid"].as_str() {
            if by_uuid.insert(uuid, index).is_some() {
                return Trim::Skip;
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
    let Some((summary_row, summary)) = rows
        .iter()
        .rposition(|row| row["type"] == "assistant")
        .and_then(|index| last_summary(&rows[index]).map(|summary| (index, summary)))
        .filter(|&(_, summary)| hook_summary.is_none_or(|expected| expected == summary))
    else {
        return Trim::Pending;
    };
    let Some(closing) = closing_rows(rows, &by_uuid, leaf, summary_row) else {
        return Trim::Pending;
    };
    match rewrite(
        lines,
        rows,
        &by_uuid,
        &only_child,
        closing,
        summary_row,
        summary,
    ) {
        Some(output) => Trim::Rewrite(output),
        None => Trim::Skip,
    }
}

fn last_summary(row: &Value) -> Option<&str> {
    let text = row["message"]["content"]
        .as_array()?
        .iter()
        .rfind(|block| block["type"] == "text")?["text"]
        .as_str()?;
    summary_block(text)
}

fn closing_rows(
    rows: &[Value],
    by_uuid: &HashMap<&str, usize>,
    leaf: Option<usize>,
    summary_row: usize,
) -> Option<HashSet<usize>> {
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
    Some(keep)
}

fn rewrite(
    lines: &[String],
    rows: &[Value],
    by_uuid: &HashMap<&str, usize>,
    only_child: &HashMap<&str, Option<usize>>,
    mut keep: HashSet<usize>,
    summary_row: usize,
    summary: &str,
) -> Option<Vec<String>> {
    let brief = rows.iter().position(|row| {
        row["type"] == "user"
            && row["isMeta"] != true
            && row["isCompactSummary"] != true
            && row["isSidechain"] != true
            && !has_tool_result(row)
    })?;
    let mut current = brief;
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
    replacement.push('\n');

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
            return Some(&through_closing_marker[start..]);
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

    fn trim(lines: &[String], message: &str) -> Trim {
        let event = json!({"transcript_path":"session.jsonl","last_assistant_message":message});
        Stop::parse(&event).unwrap().unwrap().trim(lines)
    }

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
    fn uses_the_final_summary_when_stop_omits_the_response() {
        let event = json!({"hook_event_name":"Stop","transcript_path":"session.jsonl"});
        let stop = Stop::parse(&event).unwrap().unwrap();
        let mut lines = transcript();
        assert_eq!(stop.trim(&lines), Trim::Rewrite(first_trim(&lines)));

        lines.push(row(
            json!({"type":"user","uuid":"prompt-3","parentUuid":"leaf","message":{"content":"Continue"}}),
        ));
        assert_eq!(stop.trim(&lines), Trim::Pending);

        lines.push(row(
            json!({"type":"assistant","uuid":"answer-3","parentUuid":"prompt-3","message":{"content":[{"type":"text","text":"Done without a summary."}]}}),
        ));
        assert_eq!(stop.trim(&lines), Trim::Pending);
    }

    #[test]
    fn keeps_opening_latest_summary_and_closing_rows() {
        let lines = transcript();
        let Trim::Rewrite(output) = trim(&lines, LAST_MESSAGE) else {
            panic!("expected a rewrite");
        };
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
    fn waits_when_the_next_prompt_follows_the_closing_rows() {
        let mut lines = transcript();
        lines.push(
            r#"{"type":"user","uuid":"prompt-3","parentUuid":"leaf","message":{"content":"Continue again"}}"#
                .to_owned()
                + "\n",
        );
        assert_eq!(trim(&lines, LAST_MESSAGE), Trim::Pending);
    }

    #[test]
    fn waits_when_the_last_assistant_row_holds_only_thinking() {
        let mut lines = transcript();
        lines.truncate(10);
        lines.push(
            r#"{"type":"assistant","uuid":"thinking-2","parentUuid":"result-2","message":{"content":[{"type":"thinking","thinking":"Notes"}]}}"#
                .to_owned()
                + "\n",
        );
        assert_eq!(trim(&lines, LAST_MESSAGE), Trim::Pending);
    }

    #[test]
    fn waits_when_the_last_line_has_no_trailing_newline() {
        let mut lines = transcript();
        lines.push(r#"{"type":"assistant","uuid":"summary-3""#.to_owned());
        assert_eq!(trim(&lines, LAST_MESSAGE), Trim::Pending);
    }

    #[test]
    fn skips_duplicate_uuids_before_waiting_for_the_summary() {
        let mut lines = transcript();
        lines.truncate(10);
        lines[5] = lines[5].replace(r#""uuid":"result-1""#, r#""uuid":"call-1""#);
        lines.push(
            r#"{"type":"assistant","uuid":"thinking-2","parentUuid":"result-2","message":{"content":[{"type":"thinking","thinking":"Notes"}]}}"#
                .to_owned()
                + "\n",
        );
        assert_eq!(trim(&lines, LAST_MESSAGE), Trim::Skip);
    }

    #[test]
    fn skips_when_two_rows_share_a_uuid() {
        let mut lines = transcript();
        lines[5] = lines[5].replace(r#""uuid":"result-1""#, r#""uuid":"call-1""#);
        assert_eq!(trim(&lines, LAST_MESSAGE), Trim::Skip);
    }

    fn first_trim(lines: &[String]) -> Vec<String> {
        match trim(lines, LAST_MESSAGE) {
            Trim::Rewrite(output) => output,
            other => panic!("expected a rewrite, got {other:?}"),
        }
    }

    fn ids(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                let row: Value = serde_json::from_str(line).unwrap();
                row["uuid"]
                    .as_str()
                    .unwrap_or(row["type"].as_str().unwrap())
                    .to_owned()
            })
            .collect()
    }

    fn row(value: Value) -> String {
        format!("{value}\n")
    }

    const THIRD_MESSAGE: &str = "Turn three.\n\n<shed-summary>\nThird state\n</shed-summary>";

    #[test]
    fn trims_the_turn_that_follows_a_restart() {
        let mut lines = first_trim(&transcript());
        lines.push(row(json!({"type":"queue-operation"})));
        lines.push(row(
            json!({"type":"attachment","uuid":"boot-1","parentUuid":"leaf"}),
        ));
        lines.push(row(
            json!({"type":"attachment","uuid":"boot-2","parentUuid":"boot-1"}),
        ));
        lines.push(row(
            json!({"type":"user","uuid":"prompt-3","parentUuid":"boot-2","message":{"content":"Again"}}),
        ));
        lines.push(row(
            json!({"type":"assistant","uuid":"call-3","parentUuid":"prompt-3","message":{"content":[{"type":"tool_use","id":"tool-3"}]}}),
        ));
        lines.push(row(
            json!({"type":"user","uuid":"result-3","parentUuid":"call-3","message":{"content":[{"type":"tool_result","tool_use_id":"tool-3"}]}}),
        ));
        lines.push(row(
            json!({"type":"assistant","uuid":"summary-3","parentUuid":"result-3","message":{"content":[{"type":"text","text":THIRD_MESSAGE}]}}),
        ));
        lines.push(row(
            json!({"type":"attachment","uuid":"hook-3","parentUuid":"summary-3"}),
        ));
        lines.push(row(
            json!({"type":"system","uuid":"leaf-3","parentUuid":"hook-3"}),
        ));

        let Trim::Rewrite(output) = trim(&lines, THIRD_MESSAGE) else {
            panic!("expected a rewrite");
        };
        assert_eq!(
            ids(&output),
            [
                "queue-operation",
                "root",
                "brief",
                "opening",
                "summary-3",
                "hook-3",
                "leaf-3"
            ]
        );
    }

    #[test]
    fn trims_a_turn_that_straddles_a_restart() {
        let mut lines = first_trim(&transcript());
        lines.push(row(
            json!({"type":"user","uuid":"prompt-3","parentUuid":"leaf","message":{"content":"Again"}}),
        ));
        lines.push(row(
            json!({"type":"assistant","uuid":"call-3","parentUuid":"prompt-3","message":{"content":[{"type":"tool_use","id":"tool-3"}]}}),
        ));
        lines.push(row(
            json!({"type":"user","uuid":"result-3","parentUuid":"call-3","message":{"content":[{"type":"tool_result","tool_use_id":"tool-3"}]}}),
        ));
        lines.push(row(
            json!({"type":"attachment","uuid":"boot-1","parentUuid":"result-3"}),
        ));
        lines.push(row(
            json!({"type":"attachment","uuid":"boot-2","parentUuid":"boot-1"}),
        ));
        lines.push(row(
            json!({"type":"user","uuid":"prompt-4","parentUuid":"boot-2","message":{"content":"Carry on"}}),
        ));
        lines.push(row(
            json!({"type":"assistant","uuid":"summary-3","parentUuid":"prompt-4","message":{"content":[{"type":"text","text":THIRD_MESSAGE}]}}),
        ));
        lines.push(row(
            json!({"type":"attachment","uuid":"hook-3","parentUuid":"summary-3"}),
        ));
        lines.push(row(
            json!({"type":"system","uuid":"leaf-3","parentUuid":"hook-3"}),
        ));

        let Trim::Rewrite(output) = trim(&lines, THIRD_MESSAGE) else {
            panic!("expected a rewrite");
        };
        assert_eq!(
            ids(&output),
            [
                "queue-operation",
                "root",
                "brief",
                "opening",
                "summary-3",
                "hook-3",
                "leaf-3"
            ]
        );
    }

    #[test]
    fn keeps_only_the_summary_row_of_a_response_split_into_rows() {
        let mut lines = transcript();
        lines.splice(
            10..11,
            [
                row(
                    json!({"type":"assistant","uuid":"thinking-2","parentUuid":"result-2","message":{"content":[{"type":"thinking","thinking":"Notes"}]}}),
                ),
                row(
                    json!({"type":"assistant","uuid":"text-2","parentUuid":"thinking-2","message":{"content":[{"type":"text","text":"Turn two."}]}}),
                ),
                row(
                    json!({"type":"assistant","uuid":"summary-2","parentUuid":"text-2","message":{"content":[{"type":"text","text":SUMMARY}]}}),
                ),
            ],
        );

        let Trim::Rewrite(output) = trim(&lines, SUMMARY) else {
            panic!("expected a rewrite");
        };
        assert_eq!(
            ids(&output),
            [
                "queue-operation",
                "root",
                "brief",
                "opening",
                "summary-2",
                "hook",
                "leaf"
            ]
        );
        let summary: Value = serde_json::from_str(&output[4]).unwrap();
        assert_eq!(
            summary["message"]["content"],
            json!([{ "type": "text", "text": SUMMARY }])
        );
    }
}
