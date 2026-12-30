use std::cell::OnceCell;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{fs, io};

use anyhow::{Context as _, Result};
use chrono_tz::Tz;
use glob::glob;
use gray_matter::ParsedEntity;
use kuchikiki::traits::TendrilSink;
use markdown::{CompileOptions, ParseOptions};
use rayon::prelude::*;
use regex::Regex;
use tera::{Context, Tera};

use crate::checksum::Checksum;
use crate::config::Config;
use crate::minify::maybe_write_minified;
use crate::page::{Page, PageBodyHtml, PageContext, PageFrontMatter};
use crate::page_bundle::PageBundle;
use crate::shortcode::ShortcodeManager;
use crate::state::StateManager;
use crate::{html, Args, FULL_REBUILD_GLOBS};

// Default directory/file names
const CONTENT_DIR: &str = "content";
const TEMPLATE_DIR: &str = "templates";
const STATIC_DIR: &str = "static";
const OUTPUT_DIR: &str = "website";
const THEME_DIR: &str = "themes";
const STATE_CACHE_FILE: &str = "state-cache.json";

static BODY_START_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<body[^>]*>\s*").unwrap());
static BODY_END_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*</body>").unwrap());

fn yaml_matter() -> &'static gray_matter::Matter<gray_matter::engine::YAML> {
    use gray_matter::engine::YAML;
    use gray_matter::Matter;
    static MATTER: LazyLock<Matter<YAML>> = LazyLock::new(Matter::<YAML>::new);
    &MATTER
}

fn create_tera<P: AsRef<Path>>(template_path: P, config: &Config) -> Result<Tera> {
    let mut tera = Tera::new();
    // Expose site config globals
    tera.global_context().insert(
        "site",
        &serde_json::json!({
            "base_url": config.base_url,
            "domain": config.domain,
            "title": config.title,
            "author": config.author,
            "time_zone": config.time_zone.name(),
            "has_sitemap": config.generate_sitemap,
        }),
    );
    // Register filters before loading templates
    tera.register_filter("date", tera_contrib::dates::date);
    tera.register_filter("urlencode", tera_contrib::urlencode::urlencode);
    // Load html templates
    tera.load_from_glob(&template_path.as_ref().join("*.html").to_string_lossy())?;
    // Load conditional templates
    if config.enable_robots_txt {
        tera.add_template_file(
            template_path.as_ref().join("robots.txt"),
            Some("robots.txt"),
        )?;
    }
    if config.generate_sitemap {
        tera.add_template_file(
            template_path.as_ref().join("sitemap.xml"),
            Some("sitemap.xml"),
        )?;
    }
    if config.generate_atom_feed {
        tera.add_template_file(template_path.as_ref().join("atom.xml"), Some("atom.xml"))?;
    }
    Ok(tera)
}

fn markdown_options() -> markdown::Options {
    markdown::Options {
        parse: ParseOptions::gfm(),
        compile: CompileOptions {
            allow_dangerous_html: true,
            allow_dangerous_protocol: true,
            gfm_footnote_label: Some("References".into()),
            gfm_footnote_back_label: Some("Jump up".into()),
            ..CompileOptions::default()
        },
    }
}

fn ts<P: AsRef<Path>>(theme_path: P) -> syntect::highlighting::ThemeSet {
    syntect::highlighting::ThemeSet::load_from_folder(theme_path).unwrap_or_else(|e| panic!("{e}"))
}

#[allow(dead_code)]
fn load_syntax_theme<P: AsRef<Path>>(theme: &str, theme_path: P, output_path: P) -> Result<()> {
    let theme_set = ts(theme_path);
    let theme = &theme_set.themes[theme];
    let css = syntect::html::css_for_theme_with_class_style(theme, html::SYNTECT_CLASSSTYLE)?;

    let css_path = output_path.as_ref().join("syntax.css");
    fs::write(css_path, css)?;

    Ok(())
}

fn markdown_to_page_body_html(markdown: &str, options: &markdown::Options) -> PageBodyHtml {
    let html = markdown::to_html_with_options(markdown, options).unwrap();
    let html_document = kuchikiki::parse_html().one(html);

    let has_code_blocks = html::has_code_blocks(&html_document);
    if has_code_blocks {
        html::syntax_highlight_code_blocks(&html_document);
    }
    html::add_id_to_headings(&html_document);

    // Get just what's inside the <body> tag
    let content: String = html::get_body_children_of_document(&html_document)
        .map(|nr| nr.to_string())
        .collect();
    PageBodyHtml {
        content: content.trim().to_owned(),
        has_code_blocks,
    }
}

/// - copy referenced images to output directory
/// - add dimensions to images
/// - wraps images with figure tags
/// - updates references section
///
/// Returns (processed html, copied images).
fn postprocess_html<P: AsRef<Path>, Q: AsRef<Path>, R: AsRef<Path>>(
    html: String,
    page_dir: P,
    content_dir: Q,
    static_dir: R,
) -> Result<(String, Vec<OsString>)> {
    // Find body content boundaries to avoid parsing the full document
    // Exclude leading/trailing whitespace from parsing since kuchikiki/html5ever
    // drops them
    let Some(start_match) = BODY_START_RE.find(&html) else {
        return Ok((html, vec![]));
    };
    let Some(end_match) = BODY_END_RE.find(&html[start_match.end()..]) else {
        return Ok((html, vec![]));
    };
    let start = start_match.end();
    let end = start + end_match.start();

    // Parse the body
    let body_content = kuchikiki::parse_html().one(&html[start..end]);
    html::add_dimensions_to_images(&body_content, &content_dir, static_dir);
    // TODO: this should really be done around markdown parsing time instead
    html::wrap_images_with_figure_tags(&body_content);
    let copied_images =
        html::copy_relative_path_images_and_update_image_src(&body_content, content_dir, page_dir)?;
    html::update_references_section(&body_content);

    // Re-serialize the body
    let new_body: String = html::get_body_children_of_document(&body_content)
        .map(|nr| nr.to_string())
        .collect();

    // Re-join
    let rejoined_html = format!("{}{}{}", &html[..start], new_body, &html[end..]);
    Ok((rejoined_html, copied_images))
}

pub struct Website {
    #[allow(dead_code)]
    base_path: PathBuf,
    content_path: PathBuf,
    template_path: PathBuf,
    static_path: PathBuf,
    output_path: PathBuf,
    #[allow(dead_code)]
    theme_path: PathBuf,
    state_cache_path: PathBuf,
    state_manager: Option<StateManager>,
    shortcode_manager: OnceCell<ShortcodeManager>,
    tera: Tera,
    config: Config,
    args: Args,
}

impl Website {
    pub fn init<P: AsRef<Path>, Q: AsRef<Path>>(
        path: P,
        config_path: Q,
        args: Args,
    ) -> Result<Self> {
        let base_path = path.as_ref().to_path_buf();
        let state_cache_path = base_path.join(STATE_CACHE_FILE);
        let content_path = base_path.join(CONTENT_DIR);
        let template_path = base_path.join(TEMPLATE_DIR);
        let static_path = base_path.join(STATIC_DIR);
        let output_path = base_path.join(OUTPUT_DIR);
        let theme_path = base_path.join(THEME_DIR);

        let config = Config::from_file(config_path)?;
        let tera = create_tera(&template_path, &config)?;
        let state_manager = if args.fresh {
            println!("Ignoring state cache...");
            None
        } else {
            Some(StateManager::from_file(&state_cache_path)?)
        };

        Ok(Self {
            base_path,
            content_path,
            template_path,
            static_path,
            output_path,
            theme_path,
            state_cache_path,
            state_manager,
            shortcode_manager: OnceCell::new(),
            tera,
            config,
            args,
        })
    }

    pub fn time_zone(&self) -> Tz {
        self.config.time_zone
    }

    fn shortcode_manager(&self) -> &ShortcodeManager {
        self.shortcode_manager
            .get_or_init(|| ShortcodeManager::new(&self.template_path))
    }

    fn load_content_pages(&self) -> Result<Vec<Page>> {
        let mut seen_page_url_paths = HashMap::new();

        let mut all_pages = Vec::<Page>::new();
        for path in glob(self.content_path.join("*.md").to_string_lossy().as_ref())?
            .filter_map(std::result::Result::ok)
        {
            let file_contents = match fs::read_to_string(&path) {
                Ok(contents) => contents,
                Err(e) => {
                    eprintln!("cannot read {}:\n{e}", path.to_string_lossy());
                    continue;
                }
            };
            let parsed_file: ParsedEntity = match yaml_matter().parse(&file_contents) {
                Ok(pf) => pf,
                Err(e) => {
                    eprintln!("cannot parse {}:\n{e}", path.to_string_lossy());
                    continue;
                }
            };
            let Some(front_matter_data) = parsed_file.data else {
                eprintln!("cannot find front matter in {}", path.to_string_lossy());
                continue;
            };

            let front_matter =
                match serde_path_to_error::deserialize::<_, PageFrontMatter>(&front_matter_data) {
                    Ok(fm) => fm,
                    Err(e) => {
                        eprintln!(
                            "cannot parse front matter in {}:\n{e}",
                            path.to_string_lossy()
                        );
                        continue;
                    }
                };
            if front_matter.draft() && !self.config.include_drafts {
                // println!("skipped (draft)");
                continue;
            }

            let page = match Page::try_from_front_matter(
                front_matter,
                parsed_file.content,
                Checksum::from_data(file_contents),
                &path,
            ) {
                Ok(page) => page,
                Err(e) => {
                    eprintln!("cannot create page from {}:\n{e}", path.to_string_lossy());
                    continue;
                }
            };
            let page_url_path = page.url_path().to_owned();
            match seen_page_url_paths.entry(caseless::default_case_fold_str(&page_url_path)) {
                Entry::Occupied(other) => {
                    eprintln!(
                        "cannot build {}:\nurlpath \"{page_url_path}\" conflicts with urlpath \"{}\" of another page",
                        path.display(),
                        other.get(),
                    );
                    continue;
                }
                Entry::Vacant(entry) => {
                    entry.insert(page_url_path);
                }
            }
            all_pages.push(page);
        }

        Ok(all_pages)
    }

    #[allow(clippy::too_many_lines)]
    pub fn bake(&mut self, build_time: &str) -> Result<()> {
        // If --fresh, remove the state cache
        if self.args.fresh {
            match fs::remove_file(&self.state_cache_path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
            .with_context(|| format!("cannot remove state cache file {STATE_CACHE_FILE}"))?;
        }
        // If state cache doesn't exist, also empty the output directory
        let state_cache_exists = fs::exists(&self.state_cache_path)?;
        if !state_cache_exists {
            if !self.args.fresh {
                println!("State cache missing, full rebuild required...");
            }
            match fs::remove_dir_all(&self.output_path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
            .with_context(|| {
                format!(
                    "cannot remove output directory {}",
                    self.output_path.display()
                )
            })?;
        }

        // Ensure output directory exists
        let output_existed = self.output_path.exists();
        fs::create_dir_all(&self.output_path)?;
        if !output_existed && state_cache_exists {
            if let Some(sm) = &mut self.state_manager {
                println!("Output directory missing, full rebuild required...");
                sm.reset();
            }
        }

        // Check if any files that can trigger a full rebuild have changed
        let full_rebuild_paths: Vec<PathBuf> = FULL_REBUILD_GLOBS
            .iter()
            .flat_map(|pattern| {
                glob(pattern)
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.ok().filter(|p| p.is_file()))
            })
            .collect();
        let should_full_rebuild = match &mut self.state_manager {
            Some(sm) => {
                sm.fast_set_next_bulk(full_rebuild_paths);
                sm.bulk_has_changed()
            }
            None => true,
        };
        if should_full_rebuild {
            println!("Full rebuild required...");
        }

        let mut page_bundle = PageBundle::default();

        // Build articles in three phases.

        // Phase 1 (sequential):
        // - read file
        // - parse front matter
        // - detect url path conflicts
        let all_pages = self.load_content_pages()?;
        for page in all_pages {
            page_bundle.add_page(page);
        }
        page_bundle.sort_pages();
        // Linking, more steps here in future, etc

        // Phase 2 (sequential):
        // - filter only pages that need to be rebuilt
        let stale_pages = page_bundle
            .pages()
            .iter()
            .filter(|&page| {
                let page_url_path = page.url_path();
                if let Some(sm) = &mut self.state_manager {
                    let should_rebuild = sm.should_rebuild_content(page_url_path, page.checksum());
                    if should_rebuild {
                        // TODO: Remove when we move cleanup after phase 3
                        sm.set_content_checksum(page_url_path, page.checksum());
                    } else {
                        sm.carry_over_content(page_url_path);
                    }
                    should_rebuild
                } else {
                    true
                }
            })
            .collect::<Vec<_>>();

        // Delete stale page directories
        // Run before Phase 3: if a slug changes only in case, the old and new
        // slugs could be the same directory on a case-insensitive file system.
        if let Some(sm) = &self.state_manager {
            for url_path in sm.get_paths_to_delete() {
                let delete_path = self.output_path.join(url_path);
                if let Err(e) = fs::remove_dir_all(&delete_path) {
                    eprintln!("cannot remove dir {}:\n{e}", delete_path.to_string_lossy());
                    continue;
                }
                println!("DELETE {}", delete_path.to_string_lossy());
            }
        }

        // Phase 3 (parallel):
        // - build pages that need to be rebuilt
        // - write page dir (index.html, copied images)
        // - remove stale files in page dir
        // - collect logs and results

        let tera = &self.tera;
        let shortcode_manager = self.shortcode_manager();

        let page_build_results: Vec<(&Page, Vec<PathBuf>, Vec<String>)> = stale_pages
            .into_par_iter()
            .map(|page| -> Result<(&Page, Vec<PathBuf>, Vec<String>)> {
                let result_inner = (|| -> Result<(&Page, Vec<PathBuf>, Vec<String>)> {
                    let mut outputs: Vec<PathBuf> = vec![];
                    let mut logs: Vec<String> = vec![];

                    // Create new page directory, or collect existing files for cleanup later
                    let page_dir = self.output_path.join(page.url_path());
                    let existing_files: HashSet<OsString> = match fs::read_dir(&page_dir) {
                        Ok(entries) => entries
                            .filter_map(std::result::Result::ok)
                            .map(|entry| entry.file_name())
                            .filter(|name| name != "index.html")
                            .collect(),
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {
                            fs::create_dir(&page_dir).with_context(|| {
                                format!("cannot create page directory {}", page_dir.display())
                            })?;
                            HashSet::new()
                        }
                        Err(e) => {
                            return Err(e).with_context(|| {
                                format!("cannot read page directory {}", page_dir.display())
                            });
                        }
                    };

                    // Markdown -> HTML pipeline:
                    // 1. Process shortcodes in markdown.
                    let markdown: String = shortcode_manager
                        .render_shortcodes(page.source())
                        .with_context(|| {
                            format!(
                                "cannot render shortcodes in {}",
                                page.source_path().display()
                            )
                        })?;

                    // 2. Convert processed markdown to HTML. Because `markdown-rs`
                    // outputs a full HTML page, we grab only its <body> content
                    // before passing it to Tera.
                    let page_body_html = markdown_to_page_body_html(&markdown, &markdown_options());
                    // 3. Render ("bake") the HTML contents into a full-formed page.
                    let rendered_page = PageContext::new(page, page_body_html).parbake(tera)?;
                    // 4. Perform some post-processing on the HTML page.
                    let (postprocessed_rendered_page, copied_images) = postprocess_html(
                        rendered_page,
                        &page_dir,
                        &self.content_path,
                        &self.static_path,
                    )
                    .with_context(|| format!("cannot postprocess {}", page.slug()))?;
                    for copied_image in &copied_images {
                        outputs.push(Path::new(page.url_path()).join(copied_image));
                        logs.push(format!(
                            "  COPY {}",
                            page_dir.join(copied_image).to_string_lossy()
                        ));
                    }
                    // 5. Create the index.html file!
                    let output_path = page_dir.join("index.html");
                    fs::write(&output_path, postprocessed_rendered_page)?;
                    outputs.push(Path::new(page.url_path()).join("index.html"));

                    logs.push(format!("  WRITE {}", output_path.to_string_lossy()));

                    // Delete leftover (stale) files in the page directory.
                    for stale_file in
                        existing_files.difference(&copied_images.into_iter().collect())
                    {
                        let stale_path = page_dir.join(stale_file);
                        if let Err(e) = fs::remove_file(&stale_path) {
                            eprintln!("cannot remove stale file {}:\n{e}", stale_path.display());
                        } else {
                            logs.push(format!("  DELETE {}", stale_path.display()));
                        }
                    }

                    Ok((page, outputs, logs))
                })();

                result_inner.with_context(|| format!("cannot build {}", page.slug()))
            })
            .collect::<Result<_>>()?;

        // Set content output and print logs from Phase 3.
        for (page, outputs, logs) in page_build_results {
            if let Some(sm) = &mut self.state_manager {
                sm.set_content_checksum(page.url_path(), page.checksum());
                for output in outputs {
                    sm.add_content_output(page.url_path(), output);
                }
            }
            for l in &logs {
                println!("{l}");
            }
        }

        // Build home page (index).
        let index_checksum = Checksum::from_data(&serde_json::to_string(&page_bundle.pages())?);
        let should_rebuild_index = if let Some(sm) = &mut self.state_manager {
            sm.set_index_checksum(index_checksum);
            sm.should_rebuild_index()
        } else {
            true
        };
        if should_rebuild_index {
            let rendered_index = page_bundle.parbake(&self.tera, build_time)?;
            let (rendered_index, _) = postprocess_html(
                rendered_index,
                &self.output_path,
                &self.content_path,
                &self.static_path,
            )?;

            let index_path = self.output_path.join("index.html");
            fs::write(&index_path, rendered_index)?;

            println!("WRITE {}", index_path.to_string_lossy());
        }

        if should_full_rebuild {
            // Build 404 page
            self.bake_404()?;
        }

        // Copy files in static directory
        self.copy_static_files()?;

        if self.config.enable_robots_txt {
            let rendered_robots_txt = self.tera.render("robots.txt", &Context::new())?;
            let robots_txt_path = self.output_path.join("robots.txt");
            fs::write(&robots_txt_path, rendered_robots_txt)?;
            println!("WRITE {}", robots_txt_path.display());
        }
        if self.config.generate_sitemap {
            let rendered_sitemap = page_bundle.bake_sitemap(&self.tera)?;
            let sitemap_path = self.output_path.join("sitemap.xml");
            fs::write(&sitemap_path, rendered_sitemap)?;
            println!("WRITE {}", sitemap_path.display());
        }
        if self.config.generate_atom_feed {
            let rendered_atom_feed = page_bundle.bake_atom_feed(&self.tera)?;
            let atom_feed_path = self.output_path.join("atom.xml");
            fs::write(&atom_feed_path, rendered_atom_feed)?;
            println!("WRITE {}", atom_feed_path.display());
        }

        // Save new state file
        if let Some(sm) = &mut self.state_manager {
            sm.write_state_file_and_commit(self.config.pretty_print_state_cache)?;
        }

        // load_syntax_theme("gruvbox (Light) (Hard)", &self.theme_path, &self.output_path)?;

        Ok(())
    }

    fn bake_404(&self) -> Result<()> {
        let mut context = Context::new();
        context.insert("page", &serde_json::json!({"title": "404"}));
        let rendered = match self.tera.render("404.html", &context) {
            Ok(r) => r,
            Err(e) => {
                if matches!(e.kind(), tera::ErrorKind::TemplateNotFound(_)) {
                    println!("cannot find template '404.html', consider adding one");
                    return Ok(());
                }
                return Err(e.into());
            }
        };
        let path = self.output_path.join("404.html");
        fs::write(&path, rendered)?;
        println!("WRITE {}", path.display());
        Ok(())
    }

    /// Copies files from the static directory to the output directory.
    ///
    /// - preserves directory structure
    /// - only copies directories and regular files
    /// - only copies files that have changed
    /// - overwrites existing files
    /// - continues on individual file errors
    /// - deletes stale files (deleted) and directories (empty)
    fn copy_static_files(&mut self) -> Result<()> {
        if !self.static_path.exists() {
            return Ok(());
        }
        let Ok(metadata) = fs::symlink_metadata(&self.static_path) else {
            return Ok(());
        };
        if !metadata.is_dir() {
            return Ok(());
        }
        let output_path = self.output_path.clone();
        self.copy_static_dir_recursive(Path::new(""), &output_path)?;

        // remove stale static files
        if let Some(sm) = &self.state_manager {
            let stale_files = sm.get_stale_static_files_in_order_of_deletion();
            for (stale_file, is_file) in stale_files {
                let stale_path = output_path.join(stale_file);
                if is_file {
                    if let Err(e) = fs::remove_file(&stale_path) {
                        eprintln!("cannot remove stale file {}:\n{e}", stale_file.display());
                    } else {
                        println!("DELETE [static file] {}", stale_file.display());
                    }
                } else {
                    // empty directory (unless theres a page with the same name)
                    // try to remove the directory
                    if fs::remove_dir(&stale_path).is_ok() {
                        println!("DELETE [static dir ] {}/", stale_file.display());
                    }
                }
            }
        }

        Ok(())
    }

    /// Recursively copies a static source directory to `dest`.
    ///
    /// - `src_relative_path`: source directory, relative to `self.static_path`
    /// - `dest`: destination directory to copy to
    fn copy_static_dir_recursive(&mut self, src_relative_path: &Path, dest: &Path) -> Result<()> {
        let dir_path = self.static_path.join(src_relative_path);
        let entries = match fs::read_dir(&dir_path) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("cannot read dir {}: {e}", dir_path.display());
                return Ok(());
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("cannot read direntry in {}: {e}", dir_path.display());
                    continue;
                }
            };
            let entry_path = entry.path();
            let file_type = match entry.file_type() {
                Ok(m) => m,
                Err(e) => {
                    eprintln!("cannot get filetype of {}: {e}", entry_path.display());
                    continue;
                }
            };

            // don't copy symlinks
            if file_type.is_symlink() {
                eprintln!("skipping symlink: {}", entry_path.display());
                continue;
            }

            let entry_file_name = entry.file_name();
            let dest_path = dest.join(&entry_file_name);

            let entry_relative_path = src_relative_path.join(entry_file_name);

            if file_type.is_file() {
                // Copy regular file (overwrites existing)
                // TODO: changing minify js/css options in the config
                // doesn't properly invalidate the state cache, you have to
                // manually run with --fresh afterwards. fix this
                let has_changed = match &mut self.state_manager {
                    Some(sm) => sm.fast_set_next_static_file_state_and_check_if_changed(
                        &entry_path,
                        entry_relative_path,
                    )?,
                    None => true,
                };
                if !has_changed {
                    continue;
                }
                let should_copy =
                    match maybe_write_minified(&self.config.minify, &entry_path, &dest_path) {
                        Some(Ok(())) => {
                            println!("COPY [static file] {} (MINIFIED)", dest_path.display());
                            false
                        }
                        Some(Err(e)) => {
                            eprintln!(
                                "cannot minify {}, copying instead: {e}",
                                entry_path.display()
                            );
                            true
                        }
                        None => true,
                    };
                if should_copy {
                    match fs::copy(&entry_path, &dest_path) {
                        Ok(_) => {
                            println!("COPY [static file] {}", dest_path.display());
                        }
                        Err(e) => {
                            eprintln!(
                                "cannot copy {} to {}: {e}",
                                entry_path.display(),
                                dest_path.display()
                            );
                        }
                    }
                }
            } else if file_type.is_dir() {
                // Create destination directory if needed
                let does_not_exist = match &mut self.state_manager {
                    Some(sm) => sm.fast_set_next_static_file_state_and_check_if_changed(
                        &entry_path,
                        entry_relative_path.clone(),
                    )?,
                    None => true,
                };
                if does_not_exist {
                    // NOTE: a directory could be marked as removed according
                    // to its updated state in the static map, but it could
                    // still correctly exist if there was a page with the same
                    // name that created that directory.
                    println!("COPY [static dir ] {}/", dest_path.display());
                    if let Err(e) = fs::create_dir_all(&dest_path) {
                        eprintln!("cannot create dir {}: {e}", dest_path.display());
                        continue;
                    }
                }
                // TODO: optimization: if the directory doesn't exist,
                // Recurse into subdirectory
                self.copy_static_dir_recursive(&entry_relative_path, &dest_path)?;
            }
        }

        Ok(())
    }
}
