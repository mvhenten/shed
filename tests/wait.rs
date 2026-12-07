use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

const SUMMARY: &str = "<shed-summary>\nCurrent state\n</shed-summary>";

const ROWS_BEFORE_FINAL: &str = concat!(
    r#"{"type":"system","uuid":"root","parentUuid":null}"#,
    "\n",
    r#"{"type":"user","uuid":"brief","parentUuid":"root","message":{"content":"The brief"}}"#,
    "\n",
    r#"{"type":"assistant","uuid":"call-1","parentUuid":"brief","message":{"content":[{"type":"tool_use","id":"tool-1"}]}}"#,
    "\n",
    r#"{"type":"user","uuid":"result-1","parentUuid":"call-1","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1"}]}}"#,
    "\n",
    r#"{"type":"assistant","uuid":"thinking-1","parentUuid":"result-1","message":{"content":[{"type":"thinking","thinking":"Notes"}]}}"#,
    "\n",
);

const FINAL_ROW: &str = concat!(
    r#"{"type":"assistant","uuid":"final","parentUuid":"thinking-1","message":{"content":[{"type":"text","text":"Done.\n\n<shed-summary>\nCurrent state\n</shed-summary>"}]}}"#,
    "\n",
);

fn transcript(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::write(&path, ROWS_BEFORE_FINAL).unwrap();
    path
}

fn start_shed(path: &PathBuf) -> Child {
    let mut shed = Command::new(env!("CARGO_BIN_EXE_shed"))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let hook = serde_json::json!({
        "transcript_path": path,
        "last_assistant_message": format!("Done.\n\n{SUMMARY}"),
    });
    shed.stdin
        .take()
        .unwrap()
        .write_all(hook.to_string().as_bytes())
        .unwrap();
    shed
}

#[test]
fn trims_once_the_final_row_arrives() {
    let path = transcript("arrives.jsonl");
    let shed = start_shed(&path);
    thread::sleep(Duration::from_millis(50));
    OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(FINAL_ROW.as_bytes())
        .unwrap();

    assert!(shed.wait_with_output().unwrap().status.success());
    let output = fs::read_to_string(&path).unwrap();
    let rows: Vec<serde_json::Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2]["uuid"], "final");
    assert_eq!(rows[2]["parentUuid"], "brief");
    assert_eq!(rows[2]["message"]["content"][0]["text"], SUMMARY);
}

#[test]
fn leaves_the_transcript_untouched_after_the_deadline() {
    let path = transcript("never.jsonl");
    let shed = start_shed(&path);

    assert!(shed.wait_with_output().unwrap().status.success());
    assert_eq!(fs::read_to_string(&path).unwrap(), ROWS_BEFORE_FINAL);
}
