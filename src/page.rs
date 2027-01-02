use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::naive::NaiveDate;
use serde::Serialize;
use tera::{Context, Tera};

use crate::checksum::Checksum;
use crate::page_source::PageSource;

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
    raw_content: Box<str>,
}

impl Page {
    pub fn from_page_source(
        source: PageSource,
        url_path: impl Into<Box<str>>,
        resolved_slug: impl Into<Box<str>>,
        resolved_date: Option<NaiveDate>,
        resolved_draft: bool,
    ) -> Self {
        Self {
            slug: resolved_slug.into(),
            title: source.front_matter.title,
            description: source.front_matter.description,
            date: resolved_date,
            updated: source.front_matter.updated,
            draft: resolved_draft,
            extra: source.front_matter.extra,
            url_path: url_path.into(),
            source_path: source.path,
            raw_content: source.raw_content,
        }
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }
    pub fn date(&self) -> Option<NaiveDate> {
        self.date
    }
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }
    pub fn raw_content(&self) -> &str {
        &self.raw_content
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
    children: Vec<&'a Page>,
}

impl<'a> PageContext<'a> {
    pub fn new(page: &'a Page, children: impl IntoIterator<Item = &'a Page>) -> Self {
        Self {
            page,
            children: children.into_iter().collect(),
        }
    }

    pub fn page(&self) -> &'a Page {
        self.page
    }

    pub fn compute_checksum(&self) -> Result<Checksum> {
        // TODO: include referenced images so a replaced image changes checksum??
        let Self { page, children } = self;
        // page's ser skips raw content so we must hash it separately
        Checksum::from_serialize(&(page.raw_content(), page, children))
    }

    pub fn parbake(&self, html: &PageBodyHtml, tera: &Tera, template: &str) -> Result<String> {
        #[derive(Serialize)]
        struct TemplatePage<'a> {
            #[serde(flatten)]
            context: &'a PageContext<'a>,
            #[serde(flatten)]
            html: &'a PageBodyHtml,
        }

        let mut context = Context::new();
        context.insert(
            "page",
            &TemplatePage {
                context: self,
                html,
            },
        );
        Ok(tera.render(template, &context)?)
    }
}
