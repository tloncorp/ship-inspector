//! What the user has chosen for the assistant, kept in a file between runs.

use std::path::PathBuf;

use serde_json::{json, Value};

pub const OPENROUTER: &str = "https://openrouter.ai/api/v1";
pub const DEFAULT_MODEL: &str = "anthropic/claude-fable-5.2";
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provider {
    #[default]
    OpenRouter,
    Codex,
    Claude,
    Antigravity,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::Codex => "OpenAI (Codex)",
            Self::Claude => "Claude Code",
            Self::Antigravity => "Antigravity",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
        }
    }
    /// What the command-line assistant is called, for one that is: a program
    /// on this computer with a setup of the user's own.
    pub fn cli(self) -> Option<&'static str> {
        match self {
            Self::OpenRouter => None,
            Self::Codex => Some("Codex"),
            Self::Claude => Some("Claude Code"),
            Self::Antigravity => Some("Antigravity"),
        }
    }
    fn from_id(id: &str) -> Self {
        match id {
            "codex" => Self::Codex,
            "claude" => Self::Claude,
            "antigravity" => Self::Antigravity,
            _ => Self::OpenRouter,
        }
    }
}
const KEY_VARIABLE: &str = "OPENROUTER_API_KEY";
/// How every OpenRouter key begins.
pub const KEY_START: &str = "sk-or-";

/// The key in what was pasted or typed. Keys are copied out of shell profiles
/// as often as from the page that issues them, so one arrives as a whole
/// `export OPENROUTER_API_KEY="sk-or-…"` line or in quotes as readily as
/// bare. Text with no OpenRouter key in it is kept as it is: another service
/// (`base_url`) has keys of its own.
pub fn key_in(text: &str) -> String {
    let text = text.trim();
    match text.find(KEY_START) {
        Some(at) => text[at..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect(),
        None => text.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub provider: Provider,
    /// The OpenRouter key as saved; empty when none is.
    pub key: String,
    pub model: String,
    /// Another service that speaks the same protocol, in place of OpenRouter.
    /// There is no field for it in the window; it is set in the file.
    pub base: Option<String>,
    /// Run a command-line assistant as the user runs it: with its own
    /// instructions, memory, skills and tools, and not shut off from them.
    pub own_setup: bool,
    /// The folder to run it in, whose project it then takes itself to be in.
    /// Empty for the home folder.
    pub folder: String,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            provider: Provider::OpenRouter,
            key: String::new(),
            model: DEFAULT_MODEL.to_string(),
            base: None,
            own_setup: false,
            folder: String::new(),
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
            provider: Provider::from_id(&field("provider").unwrap_or_default()),
            key: key_in(&field("openrouter_key").unwrap_or_default()),
            model: field("model").unwrap_or_else(|| DEFAULT_MODEL.to_string()),
            base: field("base_url"),
            own_setup: value["own_setup"].as_bool().unwrap_or(false),
            folder: field("folder").unwrap_or_default(),
        }
    }

    fn write(&self) -> String {
        let mut value = json!({ "provider": self.provider.id(), "openrouter_key": self.key, "model": self.model });
        if let Some(base) = &self.base {
            value["base_url"] = json!(base);
        }
        if self.own_setup {
            value["own_setup"] = json!(true);
        }
        if !self.folder.trim().is_empty() {
            value["folder"] = json!(self.folder.trim());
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
        if self.provider != Provider::OpenRouter {
            return Some(String::new());
        }
        let saved = self.key.trim();
        if !saved.is_empty() {
            return Some(saved.to_string());
        }
        Settings::environment_key()
    }

    pub fn environment_key() -> Option<String> {
        std::env::var(KEY_VARIABLE)
            .ok()
            .map(|key| key_in(&key))
            .filter(|key| !key.is_empty())
    }

    pub fn base(&self) -> &str {
        self.base.as_deref().unwrap_or(OPENROUTER)
    }

    /// Where a command-line assistant is to run as the user's own, if it
    /// is to: the folder chosen, with a leading `~` read as home, or home.
    pub fn own_folder(&self) -> Option<PathBuf> {
        if !self.own_setup || self.provider.cli().is_none() {
            return None;
        }
        let home = || std::env::var_os("HOME").map(PathBuf::from);
        let folder = self.folder.trim();
        match folder.strip_prefix('~') {
            _ if folder.is_empty() => home().or_else(|| Some(std::env::temp_dir())),
            Some(rest) => Some(home()?.join(rest.trim_start_matches('/'))),
            None => Some(PathBuf::from(folder)),
        }
    }

    /// Whether `key` is one OpenRouter would turn away unread: it answers a
    /// key of the wrong shape with "Missing Authentication header", which
    /// says nothing of what is wrong.
    pub fn misshapen(&self, key: &str) -> bool {
        self.provider == Provider::OpenRouter
            && self.base.is_none()
            && !key.is_empty()
            && !key.starts_with(KEY_START)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let settings = Settings {
            provider: Provider::Claude,
            key: "sk-or-test".into(),
            model: "some/model".into(),
            base: Some("http://localhost:1/v1".into()),
            own_setup: true,
            folder: "~/src/urbit".into(),
        };
        assert_eq!(Settings::read(&settings.write()), settings);
    }

    #[test]
    fn an_assistant_runs_as_the_users_own_only_when_asked() {
        let mut settings = Settings {
            provider: Provider::Claude,
            folder: "/srv/ship".into(),
            ..Settings::default()
        };
        assert_eq!(settings.own_folder(), None);
        settings.own_setup = true;
        assert_eq!(settings.own_folder(), Some(PathBuf::from("/srv/ship")));
        // A hosted model has no setup to run with.
        settings.provider = Provider::OpenRouter;
        assert_eq!(settings.own_folder(), None);
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        assert_eq!(Settings::read("not json"), Settings::default());
        let partial = Settings::read(r#"{"openrouter_key": " sk-or-x "}"#);
        assert_eq!(partial.key, "sk-or-x");
        assert_eq!(partial.model, DEFAULT_MODEL);
        assert_eq!(partial.base(), OPENROUTER);
    }

    #[test]
    fn a_key_is_found_in_what_was_pasted() {
        let key = "sk-or-v1-0a1b2c";
        for pasted in [
            "sk-or-v1-0a1b2c",
            "  sk-or-v1-0a1b2c\n",
            "\"sk-or-v1-0a1b2c\"",
            "OPENROUTER_API_KEY=sk-or-v1-0a1b2c",
            "export OPENROUTER_API_KEY='sk-or-v1-0a1b2c' # mine",
            "Bearer sk-or-v1-0a1b2c",
        ] {
            assert_eq!(key_in(pasted), key, "{pasted}");
        }
        assert_eq!(key_in(" sk-test "), "sk-test");
        assert_eq!(key_in(""), "");

        let settings = Settings::default();
        assert!(!settings.misshapen(key) && !settings.misshapen(""));
        assert!(settings.misshapen("hello"));
        let elsewhere = Settings {
            base: Some("http://localhost:1/v1".into()),
            ..Settings::default()
        };
        assert!(!elsewhere.misshapen("sk-test"));
    }
}
