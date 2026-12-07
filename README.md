Shed. Shedding dead weight from your context.

Shed is a Claude Code Stop hook for long-lived sessions. At the end of a turn, it checks that the rolling summary in the Stop event matches the final assistant message saved in the transcript. It keeps the opening brief and its startup context, the marked summary, and any closing hook records on the active conversation chain. It drops the intervening turns, including earlier summaries, tool calls, and tool results.

Shed waits up to 1 second for Claude Code to write the final assistant row. Shed leaves the transcript untouched if the current summary cannot be verified or the retained conversation chain cannot be reconstructed. A transcript append that overlaps the final file replacement can still be lost.

## Install

On x86-64 or aarch64 Linux, download the latest release for your architecture to a directory on your `PATH`:

```sh
mkdir -p "$HOME/.local/bin"
curl -fL https://github.com/mvhenten/shed/releases/latest/download/shed-$(uname -m)-unknown-linux-musl -o "$HOME/.local/bin/shed"
chmod +x "$HOME/.local/bin/shed"
```

These commands use `$HOME/.local/bin`. Add it to your `PATH` if needed.

## Configure the Stop hook

Add this hook to `~/.claude/settings.json` or to `.claude/settings.json` in your project. If you already have Stop hooks, append the new entry to the existing `Stop` array.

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

## Add to CLAUDE.md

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
