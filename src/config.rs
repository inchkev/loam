use std::fs;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use jiff::tz::TimeZone;
use serde::Deserialize;
use url::{Position, Url};

fn default_time_zone() -> TimeZone {
    TimeZone::UTC
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct Config {
    pub base_url: String,
    pub title: String,
    pub author: String,
    #[serde(skip)]
    pub domain: String,
    #[serde(default = "default_time_zone", with = "jiff::fmt::serde::tz::required")]
    pub time_zone: TimeZone,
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
        // jiff also accepts fixed offsets and POSIX time zones, but the
        // `date` template filter from `tera-contrib` requires an IANA name.
        // See https://docs.rs/tera-contrib/latest/tera_contrib/dates/fn.date.html
        if config.time_zone.iana_name().is_none() {
            bail!("config: time_zone must be an IANA time zone name");
        }
        Ok(config)
    }
}
