use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use chrono::naive::NaiveDate;

use crate::page::Page;
use crate::page_source::PageSource;

const INDEX_FILE_NAME: &str = "index.md";
const CONTENT_EXTENSION: &str = "md";

// See https://docs.rs/chrono/latest/chrono/format/strftime/index.html
// TODO: dates are parsed loosely: not strictly ISO 8601 here, document!
const DATE_PREFIX_FORMATS: [&str; 2] = ["%Y-%m-%d", "%Y%m%d"];

// TODO: document this behavior
// (maybe date, raw slug)
fn parse_raw_segment(raw_segment: &str) -> (Option<NaiveDate>, &str) {
    let Some((prefix, suffix)) = raw_segment.split_once('_') else {
        return (None, raw_segment);
    };
    if let Some(date) = DATE_PREFIX_FORMATS
        .iter()
        .find_map(|format| NaiveDate::parse_from_str(prefix, format).ok())
    {
        return (Some(date), suffix);
    }
    if prefix.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return (None, suffix);
    }
    (None, raw_segment)
}

fn slugify(str: &str) -> Result<String> {
    let slug = slug_intl::slugify(str);
    if slug.is_empty() {
        bail!("input produced an empty slug: '{str}'");
    }
    Ok(slug)
}

#[derive(Debug)]
struct PendingNode {
    parent: Option<usize>,
    content_key: PathBuf,
    raw_segment: Box<OsStr>,
    source: Option<PageSource>,
}

#[derive(Debug)]
pub struct Node {
    parent: Option<usize>,
    children: Vec<usize>,
    content_key: PathBuf,
    url_path: Box<str>,
    draft: bool,
    page: Option<Page>,
}

#[derive(Debug)]
pub struct SiteTree {
    nodes: Vec<Node>,
    include_drafts: bool,
    #[allow(dead_code)]
    folded_url_path_to_id: HashMap<Box<str>, usize>,
}

impl SiteTree {
    #[allow(clippy::too_many_lines)]
    pub fn from_page_sources(
        sources: impl IntoIterator<Item = PageSource>,
        include_drafts: bool,
        content_path: &Path,
    ) -> Result<Self> {
        // Pass 1: collect page sources into pending tree

        let mut staging_tree: Vec<PendingNode> = vec![PendingNode {
            parent: None,
            content_key: PathBuf::new(),
            raw_segment: Box::default(),
            source: None,
        }];
        let mut content_key_to_id: HashMap<PathBuf, usize> =
            HashMap::from([(PathBuf::new(), 0usize)]);
        for source in sources {
            let path = source.path.strip_prefix(content_path)?;
            let content_key = if path.file_name().unwrap() == INDEX_FILE_NAME {
                path.parent().unwrap()
            } else {
                match path.extension() {
                    Some(ext) if ext == CONTENT_EXTENSION => &path.with_extension(""),
                    Some(ext) => {
                        eprintln!(
                            "cannot process content file {}: unsupported extension '{}'",
                            source.path.display(),
                            ext.display()
                        );
                        continue;
                    }
                    None => {
                        eprintln!(
                            "cannot process content file {}: no extension",
                            source.path.display()
                        );
                        continue;
                    }
                }
            };
            let mut curr_id = 0usize;
            let mut curr_content_key = PathBuf::new();
            for maybe_component in content_key.components() {
                let std::path::Component::Normal(component) = maybe_component else {
                    bail!("unexpected path component in {}", path.display());
                };
                curr_content_key.push(component);
                curr_id = if let Some(id) = content_key_to_id.get(&curr_content_key) {
                    *id
                } else {
                    let id = staging_tree.len();
                    staging_tree.push(PendingNode {
                        parent: Some(curr_id),
                        content_key: curr_content_key.clone(),
                        raw_segment: component.into(),
                        source: None,
                    });
                    content_key_to_id.insert(curr_content_key.clone(), id);
                    id
                }
            }
            let curr_node = &mut staging_tree[curr_id];
            if let Some(existing_source) = &curr_node.source {
                // TODO: whichever "a/index.md" or "a.md" comes first wins,
                // dependent on the order of incoming `sources`.
                // consider defining some deterministic way of resolving this
                eprintln!(
                    "skipping {}: this page is already defined by {}",
                    source.path.display(),
                    existing_source.path.display()
                );
            } else {
                curr_node.source = Some(source);
            }
        }

        // Pass 2

        let mut nodes: Vec<Node> = Vec::new();
        let mut folded_url_path_to_new_id: HashMap<Box<str>, usize> = HashMap::new();
        let mut old_id_to_new_id: Vec<Option<usize>> = vec![None; staging_tree.len()];
        // by construction, staging tree is ordered such that parents come
        // before their children
        for (old_id, pending_node) in staging_tree.into_iter().enumerate() {
            let source = pending_node.source;
            let Some(old_parent_id) = pending_node.parent else {
                assert_eq!(old_id, 0usize);
                // root node must have a source and also not set draft=true
                let Some(source) = source else {
                    bail!(
                        "missing required home page: {}",
                        content_path.join(INDEX_FILE_NAME).display()
                    );
                };
                if source.front_matter.draft {
                    bail!("home page cannot be a draft");
                }
                let date = source.front_matter.date;
                let next_id = nodes.len();
                nodes.push(Node {
                    parent: None,
                    children: Vec::new(),
                    content_key: PathBuf::new(),
                    url_path: Box::default(),
                    draft: false,
                    page: Some(Page::from_page_source(source, "", "", date, false)),
                });
                old_id_to_new_id[old_id] = Some(next_id);
                folded_url_path_to_new_id.insert(Box::default(), next_id);
                continue;
            };

            // if the parent pending node was not converted to a new node,
            // that can only mean that it had a conflicting slug and was
            // therefore entirely skipped. its children should also be skipped.
            let Some(new_parent_id) = old_id_to_new_id[old_parent_id] else {
                continue;
            };
            let parent_url_path = &nodes[new_parent_id].url_path;

            let raw_segment = pending_node.raw_segment.to_string_lossy();
            let (segment_date, segment_raw_slug) = parse_raw_segment(&raw_segment);

            let front_matter = source.as_ref().map(|s| &s.front_matter);
            let display_path: &Path = match &source {
                Some(source) => &source.path,
                None => &content_path.join(&pending_node.content_key),
            };
            let resolved_slug = slugify(
                front_matter
                    .and_then(|fm| fm.slug.as_deref())
                    .unwrap_or(segment_raw_slug),
            )
            .with_context(|| format!("cannot create url path for {}", display_path.display()))?;
            let url_path = format!("{parent_url_path}{resolved_slug}/").into_boxed_str();
            let folded_url_path = caseless::default_case_fold_str(&url_path).into_boxed_str();
            if let Some(&existing_id) = folded_url_path_to_new_id.get(&folded_url_path) {
                let existing = &nodes[existing_id];
                let used_by = match &existing.page {
                    Some(page) => page.source_path().display().to_string(),
                    None => format!("the folder at /{}", existing.url_path),
                };
                eprintln!(
                    "skipping {} and everything under it: its url /{url_path} is already used by {used_by}",
                    display_path.display(),
                );
                continue;
            }
            let resolved_draft =
                front_matter.is_some_and(|fm| fm.draft) || nodes[new_parent_id].draft;
            let page = source.map(|s| {
                let resolved_date = s.front_matter.date.or(segment_date);
                Page::from_page_source(
                    s,
                    url_path.as_ref(),
                    resolved_slug,
                    resolved_date,
                    resolved_draft,
                )
            });

            let next_id = nodes.len();
            nodes.push(Node {
                parent: Some(new_parent_id),
                children: Vec::new(),
                content_key: pending_node.content_key,
                url_path,
                draft: resolved_draft,
                page,
            });
            nodes[new_parent_id].children.push(next_id);
            old_id_to_new_id[old_id] = Some(next_id);
            folded_url_path_to_new_id.insert(folded_url_path, next_id);
        }

        Ok(Self {
            nodes,
            include_drafts,
            folded_url_path_to_id: folded_url_path_to_new_id,
        })
    }

    // includes home page
    pub fn pages(&self) -> impl Iterator<Item = &Page> {
        self.pages_with_ids().map(|(_, page)| page)
    }

    pub fn pages_with_ids(&self) -> impl Iterator<Item = (usize, &Page)> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| self.include_drafts || !node.draft)
            .filter_map(|(id, node)| node.page.as_ref().map(|page| (id, page)))
    }

    pub fn children(&self, id: usize) -> impl Iterator<Item = &Page> {
        self.nodes[id]
            .children
            .iter()
            .map(|&child_id| &self.nodes[child_id])
            .filter(|node| self.include_drafts || !node.draft)
            .filter_map(|node| node.page.as_ref())
    }

    #[allow(dead_code)]
    pub fn is_home_page(&self, id: usize) -> bool {
        self.nodes[id].parent.is_none()
    }

    pub fn content_key(&self, id: usize) -> &Path {
        &self.nodes[id].content_key
    }
}
