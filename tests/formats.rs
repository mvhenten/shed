use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SUMMARY: &str = "<shed-summary>\nCurrent state\n</shed-summary>";

fn session(name: &str, rows: &[Value]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("messages.jsonl");
    let mut file = fs::File::create(&path).unwrap();
    for row in rows {
        writeln!(file, "{row}").unwrap();
    }
    path
}

fn run(path: &Path, event: Value) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_shed"))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{event}").unwrap();
    assert!(child.wait().unwrap().success());
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn vibe_post_agent_reads_the_final_message_from_the_session_directory() {
    let rows = [
        json!({"role":"system","content":"setup"}),
        json!({"role":"user","injected":true,"content":"instructions"}),
        json!({"role":"user","content":"Brief"}),
        json!({"role":"assistant","content":"<shed-summary>\nOld\n</shed-summary>"}),
        json!({"role":"user","content":"Continue"}),
        json!({"role":"assistant","tool_calls":[{}]}),
        json!({"role":"tool","content":"result"}),
        json!({"role":"assistant","id":"final","reasoning_content":"notes","content":format!("Done\n{SUMMARY}")}),
        json!({"role":"system","content":"closing hook"}),
    ];
    let path = session("vibe", &rows);
    let output = run(
        &path,
        json!({"hook_event_name":"post_agent","transcript_path":path.parent()}),
    );
    assert_eq!(output[..3], rows[..3]);
    assert_eq!(
        output[3],
        json!({"role":"assistant","id":"final","content":SUMMARY})
    );
    assert_eq!(output[4..], rows[8..]);
    assert_eq!(
        run(
            &path,
            json!({"hook_event_name":"post_agent","transcript_path":path,"response_text":SUMMARY})
        ),
        output
    );
}

#[test]
fn codex_retains_both_message_views_and_the_open_append_handle() {
    let rows = [
        json!({"type":"session_meta","payload":{"id":"session"}}),
        json!({"type":"turn_context","payload":{"cwd":"/project"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>setup"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Brief"}]}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"Brief"}}),
        json!({"type":"response_item","payload":{"type":"function_call"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output"}}),
        json!({"type":"event_msg","payload":{"type":"agent_message","message":format!("Done\n{SUMMARY}")}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":format!("Done\n{SUMMARY}")}]}}),
        json!({"type":"event_msg","payload":{"type":"hook_started"}}),
        json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":format!("Done\n{SUMMARY}")}}),
    ];
    let path = session("codex", &rows);
    let mut writer = OpenOptions::new().append(true).open(&path).unwrap();
    let event =
        json!({"hook_event_name":"Stop","transcript_path":path,"last_assistant_message":SUMMARY});
    let output = run(&path, event.clone());
    assert_eq!(output[..5], rows[..5]);
    assert_eq!(output[5]["payload"]["message"], SUMMARY);
    assert_eq!(
        output[6]["payload"]["content"],
        json!([{"type":"output_text","text":SUMMARY}])
    );
    assert_eq!(output[6]["payload"]["phase"], "final_answer");
    assert_eq!(output[7], rows[9]);
    assert_eq!(output[8]["payload"]["last_agent_message"], SUMMARY);
    for row in &rows[3..] {
        writeln!(writer, "{row}").unwrap();
    }
    assert_eq!(run(&path, event), output);
    writeln!(writer, "{}", rows[3]).unwrap();
    assert!(
        fs::read_to_string(path)
            .unwrap()
            .ends_with(&format!("{}\n", rows[3]))
    );
}

#[test]
fn antigravity_uses_the_last_planner_response_only() {
    let rows = [
        json!({"type":"USER_INPUT","source":"USER_EXPLICIT","content":"Brief"}),
        json!({"type":"PLANNER_RESPONSE","tool_calls":[{}]}),
        json!({"type":"RUN_COMMAND","source":"SYSTEM"}),
        json!({"type":"PLANNER_RESPONSE","source":"MODEL","step_index":3,"thinking":"notes","content":format!("Done\n{SUMMARY}")}),
        json!({"type":"HOOK_RESULT","source":"SYSTEM"}),
    ];
    let path = session("antigravity", &rows);
    let output = run(
        &path,
        json!({"transcriptPath":path,"fullyIdle":true,"terminationReason":"STOP"}),
    );
    assert_eq!(
        output,
        [
            rows[0].clone(),
            json!({"type":"PLANNER_RESPONSE","source":"MODEL","step_index":3,"content":SUMMARY}),
            rows[4].clone()
        ]
    );
}

#[test]
fn gemini_after_agent_keeps_metadata_and_text_parts() {
    let rows = [
        json!({"sessionId":"session","projectHash":"project"}),
        json!({"type":"user","content":"Brief"}),
        json!({"type":"gemini","toolCalls":[{}]}),
        json!({"type":"gemini","thoughts":[{}],"content":[{"text":format!("Done\n{SUMMARY}")}]}),
        json!({"$set":{"lastUpdated":"now"}}),
    ];
    let path = session("gemini", &rows);
    let output = run(
        &path,
        json!({"hook_event_name":"AfterAgent","transcript_path":path,"prompt_response":SUMMARY}),
    );
    assert_eq!(output[..2], rows[..2]);
    assert_eq!(
        output[2],
        json!({"type":"gemini","content":[{"text":SUMMARY}]})
    );
    assert_eq!(output[3..], rows[4..]);
}

#[test]
fn copilot_agent_stop_reparents_the_final_message() {
    let rows = [
        json!({"type":"session.start","id":"start"}),
        json!({"type":"user.message","id":"brief","data":{"content":"Brief"}}),
        json!({"type":"assistant.turn_start","id":"turn"}),
        json!({"type":"assistant.message","id":"final","parentId":"turn","data":{"content":format!("Done\n{SUMMARY}")}}),
        json!({"type":"assistant.turn_end","parentId":"final"}),
    ];
    let path = session("copilot", &rows);
    let output = run(
        &path,
        json!({"transcriptPath":path,"stopReason":"end_turn"}),
    );
    assert_eq!(output[..2], rows[..2]);
    assert_eq!(output[2]["parentId"], "brief");
    assert_eq!(output[2]["data"]["content"], SUMMARY);
    assert_eq!(output[3..], rows[4..]);
}

#[test]
fn pi_reconnects_a_straight_branch_but_skips_a_fork() {
    let mut rows = [
        json!({"type":"session","id":"session"}),
        json!({"type":"message","id":"u","parentId":null,"message":{"role":"user","content":"Brief"}}),
        json!({"type":"message","id":"t","parentId":"u","message":{"role":"toolResult"}}),
        json!({"type":"message","id":"a","parentId":"t","message":{"role":"assistant","content":[{"type":"text","text":format!("Done\n{SUMMARY}")}]}}),
    ];
    let path = session("pi", &rows);
    let event = json!({"transcript_path":path,"last_assistant_message":SUMMARY});
    let output = run(&path, event.clone());
    assert_eq!(output.len(), 3);
    assert_eq!(output[2]["parentId"], "u");
    assert_eq!(output[2]["message"]["content"][0]["text"], SUMMARY);
    rows[3]["parentId"] = json!("u");
    assert_eq!(run(&session("pi", &rows), event), rows);
}

#[test]
fn ignores_non_stop_events_and_unmarked_responses() {
    let rows = [
        json!({"role":"user","content":"Brief"}),
        json!({"role":"assistant","content":format!("Done\n{SUMMARY}")}),
    ];
    let path = session("ignored", &rows);
    for event in [
        json!({"hook_event_name":"post_tool","transcript_path":path,"response_text":SUMMARY}),
        json!({"hook_event_name":"post_agent","transcript_path":path,"response_text":"not marked"}),
        json!({"transcript_path":path}),
    ] {
        assert_eq!(run(&path, event), rows);
    }
}
