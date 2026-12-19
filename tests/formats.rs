use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn run(event: Value) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_shed"))
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{event}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn preserves_codex_startup_records_by_skipping_the_rollout() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codex");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rollout.jsonl");
    let rollout = concat!(
        r#"{"type":"session_meta","payload":{"id":"session"}}"#,
        "\n",
        r#"{"type":"event_msg","payload":{"type":"user_message","message":"Brief"}}"#,
        "\n",
        r#"{"type":"turn_context","payload":{"cwd":"/project"}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Brief"}]}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"Startup instructions"}]}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"<shed-summary>\nDone\n</shed-summary>"}]}}"#,
        "\n",
    );
    fs::write(&path, rollout).unwrap();

    let stderr = run(json!({
        "hook_event_name": "Stop",
        "transcript_path": path,
        "last_assistant_message": "<shed-summary>\nDone\n</shed-summary>",
    }));
    assert!(stderr.contains("SQLite projection checkpointed by byte offset and record ordinal"));
    assert_eq!(fs::read_to_string(path).unwrap(), rollout);
}

#[test]
fn skips_a_vibe_unified_session_directory() {
    let session = Path::new(env!("CARGO_TARGET_TMPDIR")).join("unified/vibe-session");
    fs::create_dir_all(&session).unwrap();
    let current = session.join("CURRENT");
    fs::write(&current, "generation pointer").unwrap();

    run(json!({
        "hook_event_name": "post_agent",
        "transcript_path": session,
        "response_text": "<shed-summary>\nDone\n</shed-summary>",
    }));
    assert_eq!(fs::read_to_string(current).unwrap(), "generation pointer");
}
