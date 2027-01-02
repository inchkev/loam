use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context as _, Result};
use chrono::naive::NaiveDate;
use gray_matter::ParsedEntity;
use serde::Deserialize;

fn yaml_matter() -> &'static gray_matter::Matter<gray_matter::engine::YAML> {
    use gray_matter::Matter;
    use gray_matter::engine::YAML;
    static MATTER: LazyLock<Matter<YAML>> = LazyLock::new(Matter::<YAML>::new);
    &MATTER
}

#[derive(Debug, Default, Deserialize)]
pub struct FrontMatter {
    pub title: Option<Box<str>>,
    pub description: Option<Box<str>>,
    pub date: Option<NaiveDate>,
    pub updated: Option<NaiveDate>,
    pub slug: Option<Box<str>>,
    #[serde(default)]
    pub draft: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<Box<str>, serde_json::Value>,
}

#[derive(Debug)]
pub struct PageSource {
    pub path: PathBuf,
    /// front matter content
    pub front_matter: FrontMatter,
    /// body content (i.e. the markdown)
    pub raw_content: Box<str>,
}

impl PageSource {
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref();
        let file_contents =
            fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        let parsed_file: ParsedEntity = yaml_matter()
            .parse(&file_contents)
            .with_context(|| format!("cannot parse {}", path.display()))?;
        let front_matter: FrontMatter = match parsed_file.data {
            Some(data) => serde_path_to_error::deserialize(&data)
                .with_context(|| format!("cannot parse front matter in {}", path.display()))?,
            None => FrontMatter::default(),
        };
        Ok(Self {
            path: path.to_path_buf(),
            front_matter,
            raw_content: parsed_file.content.into(),
        })
    }
}
