//! Only linked into the isolated desktop benchmark build.
use std::io::Write;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{LazyLock, Mutex},
    time::Instant,
};
use tauri::{AppHandle, Emitter, Listener, Manager};

type Samples = BTreeMap<&'static str, Vec<u64>>;
static SAMPLES: LazyLock<Mutex<Samples>> = LazyLock::new(Mutex::default);

pub struct Timer(&'static str, Instant);
impl Timer {
    pub fn start(name: &'static str) -> Self {
        Self(name, Instant::now())
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        let us = self.1.elapsed().as_micros() as u64;
        SAMPLES.lock().unwrap().entry(self.0).or_default().push(us);
    }
}

pub fn install(app: &AppHandle, dir: &Path) {
    assert_eq!(app.config().identifier, "com.repomeow.bench");
    let dir = dir.to_owned();
    assert!(dir.join(".desktop-bench").is_file());
    let seconds = std::env::var("REPOMEOW_BENCH_SECONDS")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or_default()
        .min(86400);
    let mode = std::env::var("REPOMEOW_BENCH_MODE").unwrap_or_default();
    let handle = app.clone();
    app.listen("bench:stage", move |event| {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(event.payload()) else {
            return;
        };
        match value["stage"].as_str() {
            Some("plan") => {
                let _ = handle.emit_to(
                    "main",
                    "bench:plan",
                    serde_json::json!({"mode":mode,"seconds":seconds}),
                );
            }
            Some("checkpoint") if seconds > 0 => {
                let samples = std::mem::take(&mut *SAMPLES.lock().unwrap());
                let result = serde_json::json!({"webview":value, "backendUs":samples});
                let written = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(dir.join("checkpoints.jsonl"))
                    .and_then(|mut file| writeln!(file, "{result}"));
                if written.is_err() {
                    handle.exit(1);
                }
            }
            Some("rest") if seconds > 0 => {
                let delay = value["ms"]
                    .as_u64()
                    .unwrap_or_default()
                    .min(u64::from(seconds) * 1000);
                let app = handle.clone();
                std::thread::spawn(move || {
                    let Some(window) = app.get_webview_window("main") else {
                        return;
                    };
                    if window.hide().is_err() {
                        app.exit(1);
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                    crate::tray::show_main_window(&app, None);
                    let _ = app.emit_to("main", "bench:awake", ());
                });
            }
            Some(stage @ ("cards" | "ready")) => {
                let _ = std::fs::write(dir.join(stage), []);
            }
            Some("done" | "failed") => {
                let result =
                    serde_json::json!({"webview": value, "backendUs": *SAMPLES.lock().unwrap()});
                let code =
                    i32::from(std::fs::write(dir.join("result.json"), result.to_string()).is_err());
                handle.exit(code);
            }
            _ => {}
        }
    });
}
