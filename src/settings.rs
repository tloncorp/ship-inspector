//! What the user has chosen for the assistant, kept in a file between runs.

use std::path::PathBuf;

use serde_json::{json, Value};

pub const OPENROUTER: &str = "https://openrouter.ai/api/v1";
pub const DEFAULT_MODEL: &str = "anthropic/claude-fable-5.2";
const KEY_VARIABLE: &str = "OPENROUTER_API_KEY";

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The OpenRouter key as saved; empty when none is.
    pub key: String,
    pub model: String,
    /// Another service that speaks the same protocol, in place of OpenRouter.
    /// There is no field for it in the window; it is set in the file.
    pub base: Option<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            key: String::new(),
            model: DEFAULT_MODEL.to_string(),
            base: None,
        }
    }
}

impl Settings {
    /// Where the settings are kept, if this system has a place for them.
    pub fn path() -> Option<PathBuf> {
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let folder = if let Some(folder) = set("XDG_CONFIG_HOME") {
            PathBuf::from(folder)
        } else if cfg!(windows) {
            PathBuf::from(set("APPDATA")?)
        } else if cfg!(target_os = "macos") {
            PathBuf::from(set("HOME")?).join("Library/Application Support")
        } else {
            PathBuf::from(set("HOME")?).join(".config")
        };
        Some(folder.join("ship-inspector").join("settings.json"))
    }

    /// The saved settings, or the defaults where nothing readable is saved.
    pub fn load() -> Settings {
        Settings::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| Settings::read(&text))
            .unwrap_or_default()
    }

    fn read(text: &str) -> Settings {
        let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let field = |name: &str| {
            value[name]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        Settings {
            key: field("openrouter_key").unwrap_or_default(),
            model: field("model").unwrap_or_else(|| DEFAULT_MODEL.to_string()),
            base: field("base_url"),
        }
    }

    fn write(&self) -> String {
        let mut value = json!({ "openrouter_key": self.key, "model": self.model });
        if let Some(base) = &self.base {
            value["base_url"] = json!(base);
        }
        format!("{value:#}\n")
    }

    /// Save, readable by the user alone since the file holds a key.
    pub fn save(&self) -> Result<(), String> {
        let path = Settings::path().ok_or("no folder to keep settings in")?;
        let folder = path.parent().ok_or("no folder to keep settings in")?;
        std::fs::create_dir_all(folder).map_err(|err| format!("{}: {err}", folder.display()))?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let failed = |err: std::io::Error| format!("{}: {err}", path.display());
        let mut file = options.open(&path).map_err(failed)?;
        #[cfg(unix)]
        {
            // The mode above only applies to a file that did not exist yet.
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(failed)?;
        }
        std::io::Write::write_all(&mut file, self.write().as_bytes()).map_err(failed)
    }

    /// The key to use: the saved one, or else the one in the environment.
    pub fn api_key(&self) -> Option<String> {
        let saved = self.key.trim();
        if !saved.is_empty() {
            return Some(saved.to_string());
        }
        Settings::environment_key()
    }

    pub fn environment_key() -> Option<String> {
        std::env::var(KEY_VARIABLE)
            .ok()
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
    }

    pub fn base(&self) -> &str {
        self.base.as_deref().unwrap_or(OPENROUTER)
    }

    /// The path as shown to the user, with their home folder shortened.
    pub fn shown_path() -> String {
        let Some(path) = Settings::path() else {
            return "nowhere: no settings folder was found".into();
        };
        let text = path.display().to_string();
        match std::env::var("HOME") {
            Ok(home) if !home.is_empty() && text.starts_with(&home) => {
                format!("~{}", &text[home.len()..])
            }
            _ => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let settings = Settings {
            key: "sk-or-test".into(),
            model: "some/model".into(),
            base: Some("http://localhost:1/v1".into()),
        };
        assert_eq!(Settings::read(&settings.write()), settings);
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        assert_eq!(Settings::read("not json"), Settings::default());
        let partial = Settings::read(r#"{"openrouter_key": " sk-or-x "}"#);
        assert_eq!(partial.key, "sk-or-x");
        assert_eq!(partial.model, DEFAULT_MODEL);
        assert_eq!(partial.base(), OPENROUTER);
    }
}
