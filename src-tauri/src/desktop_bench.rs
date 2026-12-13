//! Only linked into the isolated desktop benchmark build.
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{LazyLock, Mutex},
    time::Instant,
};
use tauri::{AppHandle, Listener};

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
    let handle = app.clone();
    app.listen("bench:stage", move |event| {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(event.payload()) else {
            return;
        };
        match value["stage"].as_str() {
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
