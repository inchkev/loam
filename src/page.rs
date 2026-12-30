use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use chrono::naive::NaiveDate;
use serde::{Deserialize, Serialize};
use tera::{Context, Tera};

use crate::checksum::Checksum;

fn try_get_slug_from_path<P: AsRef<Path>>(path: P) -> Option<String> {
    let stem = path.as_ref().file_stem()?.to_str()?;
    let (_date, slug) = stem.split_once('_')?;
    if slug.is_empty() {
        None
    } else {
        Some(slug.to_owned())
    }
}

#[derive(Debug, Deserialize)]
pub struct PageFrontMatter {
    title: Option<Box<str>>,
    description: Option<Box<str>>,
    date: Option<NaiveDate>,
    updated: Option<NaiveDate>,
    slug: Option<Box<str>>,
    #[serde(default)]
    draft: bool,
    #[serde(flatten)]
    extra: BTreeMap<Box<str>, serde_json::Value>,
}

impl PageFrontMatter {
    pub fn slug(&self) -> Option<&str> {
        self.slug.as_deref()
    }

    pub fn draft(&self) -> bool {
        self.draft
    }
}

#[derive(Debug, Serialize)]
pub struct Page {
    slug: Box<str>,
    title: Option<Box<str>>,
    description: Option<Box<str>>,
    date: Option<NaiveDate>,
    updated: Option<NaiveDate>,
    draft: bool,
    extra: BTreeMap<Box<str>, serde_json::Value>,
    #[serde(rename = "path")]
    url_path: Box<str>,
    #[serde(skip)]
    source_path: PathBuf,
    /// Raw markdown source
    #[serde(skip)]
    source: Box<str>,
    #[serde(skip)]
    checksum: Checksum,
}

impl Page {
    pub fn try_from_front_matter<P: AsRef<Path>>(
        front_matter: PageFrontMatter,
        source: impl Into<Box<str>>,
        checksum: Checksum,
        path: P,
    ) -> Result<Self> {
        let raw_slug = {
            if let Some(slug) = front_matter.slug() {
                slug.to_owned()
            } else {
                try_get_slug_from_path(&path).ok_or(anyhow!("No slug found"))?
            }
        };
        let slug = slug_intl::slugify(&raw_slug);
        if slug.is_empty() {
            return Err(anyhow!("slug \"{raw_slug}\" is empty after normalization"));
        }
        Ok(Self {
            slug: slug.clone().into(),
            title: front_matter.title,
            description: front_matter.description,
            date: front_matter.date,
            updated: front_matter.updated,
            draft: front_matter.draft,
            extra: front_matter.extra,
            url_path: format!("{slug}/").into(),
            source_path: path.as_ref().to_path_buf(),
            source: source.into(),
            checksum,
        })
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }
    pub fn date(&self) -> Option<NaiveDate> {
        self.date
    }
    pub fn url_path(&self) -> &str {
        &self.url_path
    }
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn checksum(&self) -> Checksum {
        self.checksum
    }

    // -- computed --
    pub fn output_dir(&self) -> &Path {
        Path::new(self.url_path.trim_end_matches('/'))
    }
}

#[derive(Debug, Serialize)]
pub struct PageBodyHtml {
    pub content: String,
    pub has_code_blocks: bool,
}

#[derive(Debug, Serialize)]
pub struct PageContext<'a> {
    #[serde(flatten)]
    page: &'a Page,
    #[serde(flatten)]
    html: PageBodyHtml,
}

impl<'a> PageContext<'a> {
    pub fn new(page: &'a Page, html: PageBodyHtml) -> Self {
        Self { page, html }
    }

    pub fn parbake(&self, tera: &Tera) -> Result<String> {
        let mut context = Context::new();
        context.insert("page", self);
        Ok(tera.render("page.html", &context)?)
    }
}
