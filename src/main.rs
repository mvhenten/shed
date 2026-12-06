mod trim;

use serde_json::Value;
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::process;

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
    let input = fs::read_to_string(path)?;
    let lines: Vec<_> = input.split_inclusive('\n').map(str::to_owned).collect();
    let Some(output) = trim::trim(&lines, last_message) else {
        return Ok(());
    };
    if output == lines {
        return Ok(());
    }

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

    if fs::metadata(path)?.len() != input.len() as u64 {
        fs::remove_file(temp_path)?;
    } else {
        fs::rename(temp_path, path)?;
    }
    Ok(())
}
