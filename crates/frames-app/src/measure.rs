//! Measuring the window, for `cargo run --features measure`. The page types into a file by itself (`ui/src/measure.ts`),
//! and this prints what came out. None of it is in the normal program.

use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, State};

pub struct Started(Instant);

impl Started {
    pub fn now() -> Self {
        Started(Instant::now())
    }
}

/// Milliseconds since the program was started: by FRAMES_STARTED (milliseconds since 1970), or else by its own clock.
#[tauri::command]
pub fn since_start(started: State<Started>) -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.0;
    let before = std::env::var("FRAMES_STARTED").ok().and_then(|t| t.trim().parse::<f64>().ok());
    before.map_or(started.0.elapsed().as_secs_f64() * 1000.0, |b| now - b)
}

/// Prints the page's figures and the memory in use, and stops when it was the last time.
#[tauri::command]
pub fn measured(app: AppHandle, figures: serde_json::Value, last: bool) {
    println!("{}", serde_json::json!({ "figures": figures, "memory": memory() }));
    if last {
        app.exit(0);
    }
}

/// The memory of this program and all it started, in MB. Shared memory is counted for its part.
#[cfg(target_os = "linux")]
fn memory() -> Vec<(String, f64)> {
    let field = |pid: u32, file: &str, name: &str| -> Option<String> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/{file}")).ok()?;
        text.lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().to_string())
    };
    let all: Vec<(u32, u32)> = std::fs::read_dir("/proc").into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter_map(|pid| Some((pid, field(pid, "status", "PPid:")?.parse().ok()?)))
        .collect();
    let mut ours = vec![std::process::id()];
    let mut at = 0;
    while at < ours.len() {
        let one = ours[at];
        ours.extend(all.iter().filter(|(_, parent)| *parent == one).map(|(pid, _)| pid));
        at += 1;
    }
    ours.iter().filter_map(|&pid| {
        let kb: f64 = field(pid, "smaps_rollup", "Pss:")?.trim_end_matches(" kB").parse().ok()?;
        Some((field(pid, "status", "Name:")?, (kb / 102.4).round() / 10.0))
    }).collect()
}

#[cfg(windows)]
fn memory() -> Vec<(String, f64)> {
    let script = format!(
        "$all = Get-CimInstance Win32_Process; $ours = @({}); \
         do {{ $n = $ours.Count; $ours = @($ours + ($all | Where-Object {{ $ours -contains $_.ParentProcessId }}).ProcessId | \
         Select-Object -Unique) }} while ($ours.Count -gt $n); \
         $all | Where-Object {{ $ours -contains $_.ProcessId -and $_.Name -notmatch 'powershell|conhost' }} | \
         ForEach-Object {{ \"$($_.Name) $($_.PrivatePageCount)\" }}",
        std::process::id()
    );
    let said = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output();
    let said = said.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    said.lines().filter_map(|l| {
        let (name, bytes) = l.trim().rsplit_once(' ')?;
        Some((name.to_string(), (bytes.parse::<f64>().ok()? / 104857.6).round() / 10.0))
    }).collect()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn memory() -> Vec<(String, f64)> {
    vec![]
}
