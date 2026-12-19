mod trim;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify;
use serde_json::Value;
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::process;
use std::string::FromUtf8Error;
use std::time::{Duration, Instant};
use trim::Trim;

const WAIT_BUDGET: Duration = Duration::from_secs(1);

fn main() {
    if let Err(error) = run() {
        eprintln!("shed: {}", error.to_string().replace(['\r', '\n'], " "));
        process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let hook: Value = serde_json::from_reader(io::stdin().lock())?;
    let Some(stop) = trim::Stop::parse(&hook)? else {
        return Ok(());
    };
    let path = stop.path.as_str();
    let watch = inotify::init(inotify::CreateFlags::CLOEXEC)?;
    inotify::add_watch(&watch, path, inotify::WatchFlags::MODIFY)?;
    let deadline = Instant::now() + WAIT_BUDGET;

    loop {
        if let Some(input) = complete_text(fs::read(path)?)? {
            let lines: Vec<_> = input.split_inclusive('\n').map(str::to_owned).collect();
            match stop.trim(&lines) {
                Trim::Skip => return Ok(()),
                Trim::SkipCodexRollout => {
                    eprintln!(
                        "shed: skipping Codex rollout because resume uses a SQLite projection checkpointed by byte offset and record ordinal"
                    );
                    return Ok(());
                }
                Trim::Rewrite(output) if output == lines => return Ok(()),
                Trim::Rewrite(output) => {
                    if replace(path, &output, input.len(), deadline)? {
                        return Ok(());
                    }
                }
                Trim::Pending => {}
            }
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut fds = [PollFd::new(&watch, PollFlags::IN)];
        if remaining.is_zero() || poll(&mut fds, Some(&Timespec::try_from(remaining)?))? == 0 {
            return Ok(());
        }
        let mut events = [0; 4096];
        rustix::io::read(&watch, &mut events)?;
        if Instant::now() >= deadline {
            return Ok(());
        }
    }
}

fn complete_text(bytes: Vec<u8>) -> Result<Option<String>, FromUtf8Error> {
    if bytes.last().is_some_and(|&byte| byte != b'\n') {
        return Ok(None);
    }
    String::from_utf8(bytes).map(Some)
}

fn replace(
    path: &str,
    output: &[String],
    read_len: usize,
    deadline: Instant,
) -> Result<bool, Box<dyn Error>> {
    let temp_path = format!("{path}.shed.{}.tmp", process::id());
    let mut temp = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp_path)?;
    for line in output {
        temp.write_all(line.as_bytes())?;
    }
    drop(temp);

    if fs::metadata(path)?.len() != read_len as u64 {
        fs::remove_file(temp_path)?;
        return Ok(false);
    }
    if Instant::now() >= deadline {
        fs::remove_file(temp_path)?;
        return Ok(true);
    }
    fs::rename(temp_path, path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn waits_when_an_append_splits_a_utf8_character() {
        let bytes = "{\"text\":\"caf\u{e9}\"}\n".as_bytes();
        let split = bytes[..bytes.len() - 4].to_vec();
        assert_eq!(complete_text(split), Ok(None));
    }

    #[test]
    fn keeps_the_transcript_when_the_deadline_passes_before_rename() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(".tmp");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("expired.jsonl");
        let path = path.to_str().unwrap();
        fs::write(path, "original\n").unwrap();

        let output = ["trimmed\n".to_owned()];
        assert!(replace(path, &output, "original\n".len(), Instant::now()).unwrap());
        assert_eq!(fs::read_to_string(path).unwrap(), "original\n");
        let temp_path = format!("{path}.shed.{}.tmp", process::id());
        assert!(!Path::new(&temp_path).exists());
    }
}
