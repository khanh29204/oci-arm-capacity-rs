//! Persisted to $DATA_DIR/state.json so a container restart keeps the AD cache and rate-limit cooldown.
use crate::util::{env, now};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct State {
    pub ad_cache: HashMap<String, Vec<String>>,
    pub rate_limit_until: u64,
    pub rate_limit_streak: u32,
    pub attempts: u64,
    pub since: u64,
}

pub struct Store {
    path: PathBuf,
    pub s: State,
}

impl Store {
    pub fn load() -> Self {
        let dir = PathBuf::from(match env("DATA_DIR") {
            d if d.is_empty() => ".".into(),
            d => d,
        });
        let path = dir.join("state.json");
        let mut s: State = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if s.since == 0 {
            s.since = now();
        }
        Self { path, s }
    }

    /// Write via tmp file + rename so a crash never leaves a half-written state.json.
    pub fn save(&self) {
        let tmp = self.path.with_extension("json.tmp");
        let res = std::fs::write(&tmp, serde_json::to_vec_pretty(&self.s).unwrap()).and_then(|_| std::fs::rename(&tmp, &self.path));
        if let Err(e) = res {
            error!("Could not write state file", path = self.path.display(), error = e);
        }
    }
}
