use std::fs;
use std::path::Path;

use anyhow::{anyhow, Result};
use chrono_tz::Tz;
use serde::Deserialize;
use url::{Position, Url};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct Config {
    pub base_url: String,
    pub title: String,
    pub author: String,
    #[serde(skip)]
    pub domain: String,
    #[serde(default)]
    pub time_zone: Tz,
    #[serde(default)]
    pub include_drafts: bool,
    #[serde(default)]
    pub pretty_print_state_cache: bool,
    #[serde(default)]
    pub enable_robots_txt: bool,
    #[serde(default)]
    pub generate_sitemap: bool,
    #[serde(default)]
    pub generate_atom_feed: bool,
    #[serde(default)]
    pub minify: MinifyConfig,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinifyConfig {
    #[serde(default)]
    pub js: bool,
    #[serde(default)]
    pub css: bool,
}

impl Config {
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self> {
        let contents = fs::read_to_string(path)?;
        let mut config: Config = toml::from_str(&contents)?;
        let base_url_raw = Url::parse(&config.base_url)?;
        // domain() rejects ip hosts, consider using host_str()?
        base_url_raw
            .domain()
            .ok_or_else(|| anyhow!("config: base_url \"{}\" has no domain", config.base_url))?
            .clone_into(&mut config.domain);
        // strip trailing slash from base url if present
        base_url_raw[..Position::AfterPath]
            .trim_end_matches('/')
            .clone_into(&mut config.base_url);
        Ok(config)
    }
}
