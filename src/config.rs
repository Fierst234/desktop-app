//! Конфигурация приложения: %APPDATA%\desktop-app\config.json.
//!
//! Схема эволюционирует через `serde(default)` — новые поля не ломают старые конфиги.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Элемент списка задач.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TaskItem {
    pub text: String,
    pub done: bool,
}

/// Приложение в виджетах «Приложения» и «Папка».
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AppItem {
    pub name: String,
    pub path: String,
}

/// Настройки одного виджета.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WidgetConfig {
    pub id: u64,
    /// Тип виджета — идентификатор из `registry::registry()`.
    pub kind: String,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub w: i32,
    #[serde(default)]
    pub h: i32,
    /// Цвет фона, 0xRRGGBB.
    #[serde(default = "def_color")]
    pub color: u32,
    #[serde(default = "def_topmost")]
    pub topmost: bool,
    /// Произвольные опции конкретного типа виджета.
    #[serde(default)]
    pub options: BTreeMap<String, serde_json::Value>,
}

fn def_color() -> u32 {
    0x1A1A22
}

fn def_topmost() -> bool {
    true
}

impl WidgetConfig {
    pub fn opt_str(&self, key: &str) -> Option<String> {
        self.options
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }

    pub fn set_str(&mut self, key: &str, v: &str) {
        self.options.insert(key.into(), serde_json::Value::String(v.into()));
    }

    pub fn opt_bool(&self, key: &str) -> bool {
        self.options.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    pub fn set_bool(&mut self, key: &str, v: bool) {
        self.options.insert(key.into(), serde_json::Value::Bool(v));
    }

    /// Прочитать список объектов (например, задачи или приложения).
    pub fn opt_items<T: serde::de::DeserializeOwned>(&self, key: &str) -> Vec<T> {
        match self.options.get(key).and_then(|v| v.as_array()) {
            Some(a) => a
                .iter()
                .filter_map(|i| serde_json::from_value(i.clone()).ok())
                .collect(),
            None => Vec::new(),
        }
    }

    /// Записать список объектов.
    pub fn set_items<T: serde::Serialize>(&mut self, key: &str, v: &[T]) {
        let val = serde_json::Value::Array(
            v.iter()
                .map(|i| serde_json::to_value(i).unwrap_or(serde_json::Value::Null))
                .collect(),
        );
        self.options.insert(key.into(), val);
    }
}

/// Настройки общей панели виджетов.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PanelConfig {
    /// Отступ панели от краёв экрана в процентах (15 → 15%…70% экрана).
    #[serde(default = "fifteen")]
    pub margin_percent: u32,
    /// Панель скрыта в трее.
    #[serde(default)]
    pub hidden: bool,
}

fn fifteen() -> u32 {
    15
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            margin_percent: fifteen(),
            hidden: false,
        }
    }
}

/// Корневой конфиг приложения.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub widgets: Vec<WidgetConfig>,
    /// Следующий свободный идентификатор виджета.
    #[serde(default)]
    pub next_id: u64,
    /// Настройки панели (обратно совместимо: в старых конфигах поля нет).
    #[serde(default)]
    pub panel: PanelConfig,
}

pub fn config_path() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("desktop-app").join("config.json")
}

pub fn load() -> AppConfig {
    let path = config_path();
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(cfg) = serde_json::from_str(&text) {
            return cfg;
        }
    }
    AppConfig::default()
}

pub fn save(cfg: &AppConfig) {
    let path = config_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(&path, text);
    }
}
