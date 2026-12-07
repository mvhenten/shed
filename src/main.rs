mod trim;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify;
use serde_json::Value;
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::process;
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
    let Some(last_message) = hook["last_assistant_message"].as_str() else {
        return Ok(());
    };
    let path = hook["transcript_path"]
        .as_str()
        .ok_or("missing or invalid transcript_path")?;
    let watch = inotify::init(inotify::CreateFlags::CLOEXEC)?;
    inotify::add_watch(&watch, path, inotify::WatchFlags::MODIFY)?;
    let deadline = Instant::now() + WAIT_BUDGET;

    loop {
        let input = fs::read_to_string(path)?;
        let lines: Vec<_> = input.split_inclusive('\n').map(str::to_owned).collect();
        match trim::trim(&lines, last_message) {
            Trim::Skip => return Ok(()),
            Trim::Rewrite(output) if output == lines => return Ok(()),
            Trim::Rewrite(output) => {
                if replace(path, &output, input.len())? {
                    return Ok(());
                }
            }
            Trim::Pending => {}
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut fds = [PollFd::new(&watch, PollFlags::IN)];
        if remaining.is_zero() || poll(&mut fds, Some(&Timespec::try_from(remaining)?))? == 0 {
            return Ok(());
        }
        let mut events = [0; 4096];
        rustix::io::read(&watch, &mut events)?;
    }
}

fn replace(path: &str, output: &[String], read_len: usize) -> Result<bool, Box<dyn Error>> {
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
    fs::rename(temp_path, path)?;
    Ok(true)
}
