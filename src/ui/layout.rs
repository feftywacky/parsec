use super::theme::Appearance;
use crate::model::INTERVALS;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sizes {
    pub ticket: Option<f32>,
    pub book: Option<f32>,
    pub bottom: Option<f32>,
    pub cols: f32,
    pub rows: f32,
}

impl Default for Sizes {
    fn default() -> Self {
        Self { ticket: None, book: None, bottom: None, cols: 0.5, rows: 0.5 }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedPane {
    pub coin: String,
    pub interval: String,
    #[serde(default)]
    pub log: bool,
    #[serde(default = "yes")]
    pub volume: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub panes: Vec<SavedPane>,
    pub active: usize,
    pub sizes: Sizes,
    pub favorites: Vec<String>,
    pub ticker_top: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    #[serde(deserialize_with = "known")]
    pub appearance: Option<Appearance>,
}

fn known<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Appearance>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).ok())
}

pub fn prefs_path() -> PathBuf {
    crate::venue::default_keystore_path(true).with_file_name("settings.json")
}

pub fn load_prefs(path: &Path) -> Prefs {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub fn path(mainnet: bool) -> PathBuf {
    crate::venue::default_keystore_path(mainnet).with_file_name(if mainnet { "layout-mainnet.json" } else { "layout-testnet.json" })
}

pub fn load(path: &Path) -> Option<Saved> {
    let mut saved: Saved = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let s = &mut saved.sizes;
    for size in [&mut s.ticket, &mut s.book, &mut s.bottom] {
        *size = size.filter(|v| v.is_finite());
    }
    for split in [&mut s.cols, &mut s.rows] {
        *split = if split.is_finite() { split.clamp(0.2, 0.8) } else { 0.5 };
    }
    Some(saved)
}

pub fn save(path: &Path, saved: &impl Serialize) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty() && !d.exists()) {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(saved)?)?;
    std::fs::rename(&tmp, path)
}

pub fn interval_index(name: &str) -> Option<usize> {
    INTERVALS.iter().position(|(n, _)| *n == name)
}
