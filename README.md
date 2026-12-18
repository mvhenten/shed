Shed. Shedding dead weight from your context.

Shed is a Stop hook for long-lived sessions. It keeps the opening brief and its startup context, the latest marked summary, and closing hook records. It drops the intervening turns, including earlier summaries, tool calls, and tool results.

Shed waits up to one second for the final assistant row. When the hook supplies a response, its summary must match the one saved in the transcript. For transcript-only hooks, Shed checks the final response rather than searching back for an older summary. It skips incomplete or unrecognized sessions.

**This permanently shortens the JSONL file.** Back up important sessions. An append overlapping the final write can still be lost. Codex keeps its rollout open, so Shed updates it in place rather than renaming it. That write is not atomic.

## Install

On x86-64 or aarch64 Linux, download the latest release for your architecture to a directory on your `PATH`:

```sh
mkdir -p "$HOME/.local/bin"
curl -fL https://github.com/mvhenten/shed/releases/latest/download/shed-$(uname -m)-unknown-linux-musl -o "$HOME/.local/bin/shed"
chmod +x "$HOME/.local/bin/shed"
```

These commands use `$HOME/.local/bin`. Add it to your `PATH` if needed.

## Configure the Stop hook

Run `shed` as a command hook with the harness's JSON event on stdin. No harness flag is needed.

For Claude Code, add this hook to `~/.claude/settings.json` or `.claude/settings.json` in your project. Codex uses the same `Stop` structure in `~/.codex/hooks.json`. If you already have Stop hooks, append the new entry to the existing `Stop` array.

```json
{
  "hooks": {
    "Stop": [
      {
        "hooks": [
          { "type": "command", "command": "shed" }
        ]
      }
    ]
  }
}
```

For Mistral Vibe releases using `hooks.toml`, add:

```toml
[[hooks]]
name = "shed"
type = "post_agent"
command = "shed"
```

### Supported transcripts

| Harness | Hook and file |
| --- | --- |
| Claude Code / Qwen Code | `Stop`, UUID-linked messages with `message.content` or `message.parts` |
| Codex | `Stop`, JSONL rollout including model messages and corresponding UI events |
| Mistral Vibe | `post_agent`, `post_agent_turn` or `Stop`, role-based `messages.jsonl` supplied directly or via its directory |
| Google Antigravity | `Stop`, `transcriptPath` with `USER_INPUT` and `PLANNER_RESPONSE` records |
| Gemini CLI | `AfterAgent`, JSONL messages with `prompt_response` verification; skips history patches, rewinds and full-history checkpoints |
| GitHub Copilot CLI | `agentStop` or `Stop` with an `end_turn` reason, JSONL session events |
| Pi | Via an extension passing `transcript_path` and `last_assistant_message` at turn end; only unbranched message logs |

Shed only edits the supplied transcript. It does not modify private runtime state, databases or metadata sidecars. Vibe directories without `messages.jsonl` are skipped. Trimming an exported log (such as Antigravity's transcript) does not guarantee a smaller resumed context when the harness restores from a separate store.

## Add to your agent instructions (e.g. CLAUDE.md)

```text
End every turn's final message with a short rolling summary. Carry forward
what still matters from the previous summary and update it with the current
goal, decisions, state, and open work. Put each marker on its own line,
outside code fences. Make the closing marker the very last line of the message.

<shed-summary>
Write the rolling summary here.
</shed-summary>
```

## Cost

Shed makes no model call. For harnesses that restore from the transcript, the
smaller context takes effect on resume (e.g. `claude --resume` or `vibe --resume <session_id>`), not in the running turn.
