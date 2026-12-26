//! Event-driven Komorebi state subscriber over a single shared Windows named pipe (`komorebic subscribe-pipe`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;
use windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::core::PCWSTR;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePill {
    pub monitor_index: usize,
    pub index: usize,
    pub name: String,
    pub focused: bool,
    pub has_windows: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorState {
    pub index: usize,
    pub name: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub pills: Vec<WorkspacePill>,
}

/// Parses either a `komorebic state` object or a `komorebic subscribe-pipe` `{ "event", "state" }` wrapper.
pub fn parse_monitors(json: &str) -> Vec<MonitorState> {
    let Ok(root) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let state = root.get("state").unwrap_or(&root);
    let Some(monitors) = state.get("monitors").and_then(|m| m.get("elements")).and_then(Value::as_array) else {
        return Vec::new();
    };

    monitors
        .iter()
        .enumerate()
        .map(|(monitor_index, m)| {
            let name = m.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            let size = m.get("size");
            let left = size.and_then(|s| s.get("left")).and_then(Value::as_i64).unwrap_or(0) as i32;
            let top = size.and_then(|s| s.get("top")).and_then(Value::as_i64).unwrap_or(0) as i32;
            let width = size.and_then(|s| s.get("right")).and_then(Value::as_i64).unwrap_or(1920) as i32;
            let height = size.and_then(|s| s.get("bottom")).and_then(Value::as_i64).unwrap_or(1080) as i32;
            let focused_ws = m
                .get("workspaces")
                .and_then(|w| w.get("focused"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let pills = m
                .get("workspaces")
                .and_then(|w| w.get("elements"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .enumerate()
                        .map(|(index, ws)| {
                            let ws_name = ws
                                .get("name")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| (index + 1).to_string());
                            let has_tiled = ws
                                .get("containers")
                                .and_then(|c| c.get("elements"))
                                .and_then(Value::as_array)
                                .is_some_and(|a| !a.is_empty());
                            let has_floating = ws
                                .get("floating_windows")
                                .and_then(|f| f.get("elements"))
                                .and_then(Value::as_array)
                                .is_some_and(|a| !a.is_empty());
                            WorkspacePill {
                                monitor_index,
                                index,
                                name: ws_name,
                                focused: index == focused_ws,
                                has_windows: has_tiled || has_floating,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();

            MonitorState {
                index: monitor_index,
                name,
                left,
                top,
                right: left + width,
                bottom: top + height,
                pills,
            }
        })
        .collect()
}

fn komorebic_program() -> &'static str {
    const DEFAULT_PATH: &str = r"C:\Program Files\komorebi\bin\komorebic.exe";
    if std::path::Path::new(DEFAULT_PATH).is_file() {
        DEFAULT_PATH
    } else {
        "komorebic.exe"
    }
}

fn komorebic_cmd(args: &[&str]) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(komorebic_program());
    cmd.args(args).creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn fetch_state() -> Option<String> {
    let out = komorebic_cmd(&["state"]).output().ok()?;
    out.status.success().then(|| String::from_utf8(out.stdout).ok()).flatten()
}

pub fn focus_workspace(monitor_index: usize, workspace_index: usize) {
    let mon = monitor_index.to_string();
    let ws = workspace_index.to_string();
    std::thread::spawn(move || {
        let _ = komorebic_cmd(&["focus-monitor-workspace", &mon, &ws]).status();
    });
}

pub fn pipe_name_for_pid() -> String {
    format!("rustykomorebi-{}", std::process::id())
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn wake_and_unsubscribe(pipe_name: &str) {
    let full = format!(r"\\.\pipe\{pipe_name}");
    let w = wide_null(&full);
    if let Ok(h) = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    } {
        unsafe {
            let _ = CloseHandle(h);
        }
    }
    let _ = komorebic_cmd(&["unsubscribe-pipe", pipe_name]).status();
}

fn sleep_until_stopped(stop: &AtomicBool, total: Duration) {
    let step = Duration::from_millis(200);
    let mut waited = Duration::ZERO;
    while waited < total && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(step.min(total - waited));
        waited += step;
    }
}

/// Spawns ONE shared named-pipe thread for all monitors and calls `on_update` on every Komorebi state change.
pub fn spawn_subscriber(
    pipe_name: String,
    stop: Arc<AtomicBool>,
    on_update: impl Fn(Vec<MonitorState>) + Send + Sync + 'static,
) {
    let on_update = Arc::new(on_update);
    let _ = std::thread::Builder::new().name("rk-komorebi-pipe".into()).spawn(move || {
        let full_path = format!(r"\\.\pipe\{pipe_name}");
        let wide_path = wide_null(&full_path);

        while !stop.load(Ordering::Relaxed) {
            let pipe = unsafe {
                CreateNamedPipeW(
                    PCWSTR(wide_path.as_ptr()),
                    PIPE_ACCESS_INBOUND,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    0,
                    64 * 1024,
                    0,
                    None,
                )
            };
            if pipe.is_invalid() {
                sleep_until_stopped(&stop, Duration::from_secs(5));
                continue;
            }

            let sub_name = pipe_name.clone();
            let sub_stop = stop.clone();
            let sub_full = full_path.clone();
            let sub_cb = on_update.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(40));
                if sub_stop.load(Ordering::Relaxed) {
                    return;
                }
                let ok = komorebic_cmd(&["subscribe-pipe", &sub_name]).status().is_ok_and(|s| s.success());
                if ok {
                    if let Some(initial) = fetch_state() {
                        sub_cb(parse_monitors(&initial));
                    }
                } else {
                    sub_cb(Vec::new());
                    let w = wide_null(&sub_full);
                    if let Ok(h) = unsafe {
                        CreateFileW(
                            PCWSTR(w.as_ptr()),
                            GENERIC_WRITE.0,
                            FILE_SHARE_NONE,
                            None,
                            OPEN_EXISTING,
                            FILE_FLAGS_AND_ATTRIBUTES(0),
                            None,
                        )
                    } {
                        unsafe {
                            let _ = CloseHandle(h);
                        }
                    }
                }
            });

            let _ = unsafe { ConnectNamedPipe(pipe, None) };

            if !stop.load(Ordering::Relaxed) {
                let mut buf = vec![0u8; 32 * 1024];
                let mut pending = Vec::new();
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut n = 0u32;
                    if unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut n), None) }.is_err() || n == 0 {
                        break;
                    }
                    pending.extend_from_slice(&buf[..n as usize]);
                    while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=pos).collect();
                        if let Ok(text) = String::from_utf8(line) {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                on_update(parse_monitors(trimmed));
                            }
                        }
                    }
                    if pending.len() > 2 * 1024 * 1024 {
                        pending.clear();
                    }
                }
            }

            unsafe {
                let _ = DisconnectNamedPipe(pipe);
                let _ = CloseHandle(pipe);
            }

            if !stop.load(Ordering::Relaxed) {
                sleep_until_stopped(&stop, Duration::from_secs(5));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "monitors": {
        "focused": 0,
        "elements": [
          {
            "name": "DISPLAY1",
            "size": { "left": 0, "top": 0, "right": 1920, "bottom": 1080 },
            "workspaces": {
              "focused": 1,
              "elements": [
                { "name": "I", "containers": { "elements": [{}] }, "floating_windows": { "elements": [] } },
                { "name": "II", "containers": { "elements": [] }, "floating_windows": { "elements": [{}] } },
                { "name": "III", "containers": { "elements": [] }, "floating_windows": { "elements": [] } }
              ]
            }
          }
        ]
      }
    }"#;

    #[test]
    fn parses_plain_and_wrapped_subscribe_pipe_state() {
        let m = parse_monitors(SAMPLE);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].pills.len(), 3);
        assert_eq!(m[0].pills[1].monitor_index, 0);
        assert!(m[0].pills[1].focused);
        assert!(m[0].pills[1].has_windows);
        assert!(!m[0].pills[2].has_windows);

        let wrapped = format!(r#"{{"event":{{"type":"FocusWorkspaceNumber"}},"state":{SAMPLE}}}"#);
        assert_eq!(parse_monitors(&wrapped), m);
    }

    #[test]
    fn invalid_json_returns_empty() {
        assert!(parse_monitors("invalid").is_empty());
    }
}
