Shed. Shedding dead weight from your context.

Shed is a Claude Code Stop hook for long-lived sessions. It keeps the opening brief and its startup context, the latest marked summary, and closing hook records. It drops the intervening turns, including earlier summaries, tool calls, and tool results.

Shed waits up to one second for the final assistant row. When the hook supplies a response, its summary must match the one saved in the transcript. When a Stop event omits the response, Shed checks only the final assistant row for a summary. It skips incomplete or unrecognized sessions.

**This permanently shortens the JSONL file.** Back up important sessions. An append overlapping the final write can still be lost.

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

For Claude Code, add this hook to `~/.claude/settings.json` or `.claude/settings.json` in your project. If you already have Stop hooks, append the new entry to the existing `Stop` array.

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

### Transcript support

Shed trims Claude Code's UUID-linked JSONL transcripts.

- Shed skips Codex rollouts because resume uses a SQLite projection checkpointed by byte offset and record ordinal. Shrinking a rollout would break resume.
- Shed skips Mistral Vibe. The `post_agent` hook receives the unified session directory before Vibe commits the final response. Trimming requires a hook inside Vibe that can update its live runtime and persisted session together.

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

Shed makes no model call. The trimmed transcript takes effect the next time you
resume the session with `claude --resume` or `claude --continue`. From then on,
there is one cache write of the small context, followed by cheap cache reads.
