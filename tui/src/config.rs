use std::path::PathBuf;
use std::{fs, io};

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub azure: Option<AzureConfig>,
    pub model: Option<ModelConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AzureConfig {
    pub hostname: String,
    pub device_id: String,
    pub device_key: String,
}

const DEFAULT_MODEL_PATH: &str = "./models/weather_model.tflite";

#[derive(Debug, Clone, Deserialize)]
pub struct ModelConfig {
    pub path: String,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            path: DEFAULT_MODEL_PATH.to_string(),
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    Parse(toml::de::Error),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Io(e) => write!(f, "Failed to read config file: {}", e),
            ConfigError::Parse(e) => write!(f, "Failed to parse config file: {}", e),
        }
    }
}

impl std::error::Error for ConfigError {}

fn config_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    paths.push(PathBuf::from("config.toml"));

    if let Some(config_dir) = dirs::config_dir() {
        paths.push(config_dir.join("rpi-tui").join("config.toml"));
    }

    paths
}

pub fn load_config() -> Result<Config, ConfigError> {
    for path in config_paths() {
        if path.exists() {
            let contents = fs::read_to_string(&path).map_err(ConfigError::Io)?;
            let config: Config = toml::from_str(&contents).map_err(ConfigError::Parse)?;
            return Ok(config);
        }
    }

    Ok(Config {
        azure: None,
        model: None,
    })
}

pub fn load_and_validate_config() -> Result<AzureConfig, String> {
    let config = load_config().map_err(|e| e.to_string())?;

    config.azure.ok_or_else(|| {
        let paths: Vec<_> = config_paths()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        format!(
            "No Azure IoT Hub configuration found. Please create a config file at one of: {}",
            paths.join(" or ")
        )
    })
}

pub fn get_model_path() -> String {
    load_config()
        .ok()
        .and_then(|c| c.model)
        .unwrap_or_default()
        .path
}
