use std::cell::OnceCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{fs, io};

use anyhow::{Context as _, Result};
use jiff::Timestamp;
use jiff::fmt::rfc2822;
use kuchikiki::traits::TendrilSink;
use markdown::{CompileOptions, ParseOptions};
use rayon::prelude::*;
use regex::Regex;
use tera::{Context, Tera};
use walkdir::{DirEntry, WalkDir};

use crate::config::Config;
use crate::feeds::{render_atom_feed, render_sitemap};
use crate::layouts::Layouts;
use crate::minify::maybe_write_minified;
use crate::page::{Page, PageBodyHtml, PageContext};
use crate::page_source::PageSource;
use crate::shortcode::ShortcodeManager;
use crate::site_tree::SiteTree;
use crate::state::StateManager;
use crate::{Args, FULL_REBUILD_GLOBS, html};

// Default directory/file names
const CONTENT_DIR: &str = "content";
const TEMPLATE_DIR: &str = "templates";
const STATIC_DIR: &str = "static";
const OUTPUT_DIR: &str = "website";
const THEME_DIR: &str = "themes";
const STATE_CACHE_FILE: &str = "state-cache.json";

static BODY_START_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<body[^>]*>\s*").unwrap());
static BODY_END_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*</body>").unwrap());

fn create_tera<P: AsRef<Path>>(
    template_path: P,
    config: &Config,
    build_time: Timestamp,
) -> Result<Tera> {
    let mut tera = Tera::new();
    let local_build_time = build_time.to_zoned_datetime(config.time_zone.clone());
    // Expose site config globals
    tera.global_context().insert(
        "site",
        &serde_json::json!({
            "base_url": config.base_url,
            "domain": config.domain,
            "title": config.title,
            "author": config.author,
            "time_zone": config.time_zone.iana_name(),
            "has_sitemap": config.generate_sitemap,
            "build_time": rfc2822::to_string(&local_build_time)?,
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

/// Post-process a rendered page
/// - add dimensions to images
/// - wraps images with figure tags
/// - copy referenced images into the page's output folder
/// - updates references section
///
/// Returns (processed html, copied images).
fn postprocess_html<P: AsRef<Path>, Q: AsRef<Path>, R: AsRef<Path>>(
    html: String,
    page_dir: P,
    source_dir: Q,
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
    html::add_dimensions_to_images(&body_content, &source_dir, static_dir);
    // TODO: this should really be done around markdown parsing time instead
    html::wrap_images_with_figure_tags(&body_content);
    let copied_images =
        html::copy_relative_path_images_and_update_image_src(&body_content, source_dir, page_dir)?;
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
    layouts: Layouts,
    shortcode_manager: OnceCell<ShortcodeManager>,
    tera: Tera,
    config: Config,
    args: Args,
}

impl Website {
    pub fn init<P: AsRef<Path>, Q: AsRef<Path>>(
        path: P,
        config_path: Q,
        build_time: Timestamp,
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
        let tera = create_tera(&template_path, &config, build_time)?;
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
            layouts: Layouts::new(),
            shortcode_manager: OnceCell::new(),
            tera,
            config,
            args,
        })
    }

    fn shortcode_manager(&self) -> &ShortcodeManager {
        self.shortcode_manager
            .get_or_init(|| ShortcodeManager::new(&self.template_path))
    }

    fn load_content_pages(&self) -> Vec<PageSource> {
        fn is_ignored(entry: &DirEntry) -> bool {
            entry.depth() > 0
                && (entry.is_hidden() || entry.file_name().as_encoded_bytes().starts_with(b"_"))
        }

        let mut all_pages = Vec::<PageSource>::new();
        for entry in WalkDir::new(&self.content_path)
            .follow_links(true)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !is_ignored(e))
        {
            let entry = match entry.context("cannot read content") {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("{e:#}");
                    continue;
                }
            };
            let path = entry.path();
            if !entry.file_type().is_file() || path.extension().is_none_or(|ext| ext != "md") {
                continue;
            }
            let page_source = match PageSource::from_file(path) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{e:#}");
                    continue;
                }
            };
            all_pages.push(page_source);
        }
        all_pages
    }

    #[allow(clippy::too_many_lines)]
    pub fn bake(&mut self) -> Result<()> {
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
        if !output_existed
            && state_cache_exists
            && let Some(sm) = &mut self.state_manager
        {
            println!("Output directory missing, full rebuild required...");
            sm.reset();
        }

        // Check if any files that can trigger a full rebuild have changed
        let full_rebuild_paths: Vec<PathBuf> = FULL_REBUILD_GLOBS
            .iter()
            .flat_map(|pattern| {
                glob::glob(pattern)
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

        // Build the website in six (6) phases.

        // Phase 1 (sequential):
        // - read files and parse out front matter
        // - build site tree (resolve urls, drafts, detect path conflicts, etc)

        let all_page_sources = self.load_content_pages();
        let site_tree = SiteTree::from_page_sources(
            all_page_sources,
            self.config.include_drafts,
            &self.content_path,
        )?;

        // Phase 2 (sequential):
        // - filter only pages that need to be rebuilt

        let mut stale_pages: Vec<(usize, PageContext)> = Vec::new();
        for (id, page) in site_tree.pages_with_ids() {
            let page_context = PageContext::new(page, site_tree.children(id));
            if let Some(sm) = &mut self.state_manager {
                let page_output_dir = page.output_dir();
                let checksum = page_context.compute_checksum()?;
                if !sm.should_rebuild_content(page_output_dir, checksum) {
                    sm.carry_over_content(page_output_dir);
                    continue;
                }
                sm.set_content_checksum(page_output_dir, checksum);
            }
            stale_pages.push((id, page_context));
        }

        // Phase 3 (parallel):
        // - build pages that need to be rebuilt
        // - write page dirs (index.html, copied images)
        // - collect logs and results

        let tera = &self.tera;
        let shortcode_manager = self.shortcode_manager();

        let page_build_results: Vec<(&Page, Vec<PathBuf>, Vec<String>)> = stale_pages
            .into_par_iter()
            .map(
                |(id, page_context)| -> Result<(&Page, Vec<PathBuf>, Vec<String>)> {
                    let page = page_context.page();
                    let result_inner = (|| -> Result<(&Page, Vec<PathBuf>, Vec<String>)> {
                        let mut outputs: Vec<PathBuf> = vec![];
                        let mut logs: Vec<String> = vec![];

                        let page_dir = self.output_path.join(page.output_dir());
                        fs::create_dir_all(&page_dir).with_context(|| {
                            format!("cannot create page directory {}", page_dir.display())
                        })?;

                        // Markdown -> HTML pipeline:
                        // 1. Process shortcodes in markdown.
                        let markdown: String = shortcode_manager
                            .render_shortcodes(page.raw_content())
                            .with_context(|| {
                                format!(
                                    "cannot render shortcodes in {}",
                                    page.source_path().display()
                                )
                            })?;

                        // 2. Convert processed markdown to HTML. Because `kuchikiki`
                        // wraps the parsed HTML in a full page, we grab only its
                        // <body> content before passing it to Tera.
                        let page_body_html =
                            markdown_to_page_body_html(&markdown, &markdown_options());
                        // 3. Render ("bake") the HTML contents into a full-formed page.
                        let page_layout = self.layouts.resolve(site_tree.content_key(id));
                        let rendered_page = page_context
                            .parbake(&page_body_html, tera, page_layout)
                            .with_context(|| format!("cannot render with {page_layout}"))?;
                        // 4. Perform some post-processing on the HTML page.
                        let (postprocessed_rendered_page, copied_images) = postprocess_html(
                            rendered_page,
                            &page_dir,
                            page.source_path().parent().unwrap(),
                            &self.static_path,
                        )
                        .with_context(|| format!("cannot postprocess {}", page.slug()))?;
                        for copied_image in &copied_images {
                            outputs.push(page.output_dir().join(copied_image));
                            logs.push(format!(
                                "  COPY {}",
                                page_dir.join(copied_image).to_string_lossy()
                            ));
                        }
                        // 5. Create the index.html file!
                        let output_path = page_dir.join("index.html");
                        fs::write(&output_path, postprocessed_rendered_page)?;
                        outputs.push(page.output_dir().join("index.html"));

                        logs.push(format!(
                            "WRITE {} ({page_layout})",
                            output_path.to_string_lossy()
                        ));
                        Ok((page, outputs, logs))
                    })();

                    result_inner
                        .with_context(|| format!("cannot build {}", page.source_path().display()))
                },
            )
            .collect::<Result<_>>()?;

        // Set content output and print logs from Phase 3.
        for (page, outputs, logs) in page_build_results {
            if let Some(sm) = &mut self.state_manager {
                for output in outputs {
                    sm.add_content_output(page.output_dir(), output);
                }
            }
            for l in &logs {
                println!("{l}");
            }
        }

        // Phase 4: Copy static files
        // TODO: handle a static file that overwrites a page's output
        // (not restored on removal)
        self.copy_static_files()?;

        // Phase 5: Clean up stale files
        self.cleanup();

        // Phase 6: Generate 404.html, robots.txt, sitemap.xml, and atom.xml
        if should_full_rebuild {
            // Build 404 page
            // TODO: also rebuild if 404.html is missing, e.g. after cleanup
            // removes a static/404.html
            self.bake_404()?;
        }
        if self.config.enable_robots_txt {
            let rendered_robots_txt = self.tera.render("robots.txt", &Context::new())?;
            let robots_txt_path = self.output_path.join("robots.txt");
            fs::write(&robots_txt_path, rendered_robots_txt)?;
            println!("WRITE {}", robots_txt_path.display());
        }
        // TODO: consider deciding sort order within the templates themselves
        let mut sorted_pages: Vec<&Page> = site_tree.pages().collect();
        sorted_pages.sort_by(|a, b| b.date().cmp(&a.date()).then_with(|| a.slug().cmp(b.slug())));
        if self.config.generate_sitemap {
            let rendered_sitemap = render_sitemap(&self.tera, sorted_pages.iter().copied())?;
            let sitemap_path = self.output_path.join("sitemap.xml");
            fs::write(&sitemap_path, rendered_sitemap)?;
            println!("WRITE {}", sitemap_path.display());
        }
        if self.config.generate_atom_feed {
            let rendered_atom_feed = render_atom_feed(&self.tera, sorted_pages.iter().copied())?;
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
    /// - continues on directory read, directory create, minify, and copy errors
    /// - aborts if the change check cannot read a file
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
                    // NOTE: a directory that is new to the static map can
                    // already exist, because a page with the same path may
                    // have created it.
                    println!("COPY [static dir ] {}/", dest_path.display());
                    if let Err(e) = fs::create_dir_all(&dest_path) {
                        eprintln!("cannot create dir {}: {e}", dest_path.display());
                        continue;
                    }
                }
                // Recurse into subdirectory
                self.copy_static_dir_recursive(&entry_relative_path, &dest_path)?;
            }
        }

        Ok(())
    }

    /// Clean up stale files.
    fn cleanup(&self) {
        let Some(sm) = &self.state_manager else {
            return;
        };
        for path in sm.get_stale_file_paths_in_order_of_deletion() {
            let path = self.output_path.join(path);
            let attr = match fs::symlink_metadata(&path) {
                Ok(attr) => attr,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    eprintln!("cannot query metadata for {}:\n{e}", path.display());
                    continue;
                }
            };
            if attr.is_file() {
                match fs::remove_file(&path) {
                    Ok(()) => {
                        println!("DELETE [file] {}", path.display());
                    }
                    Err(e) => {
                        eprintln!("cannot remove stale file {}:\n{e}", path.display());
                    }
                }
            } else {
                // directory
                match fs::remove_dir(&path) {
                    Ok(()) => {
                        println!("DELETE [dir ] {}/", path.display());
                    }
                    Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {}
                    Err(e) => {
                        eprintln!("cannot remove stale directory {}:\n{e}", path.display());
                    }
                }
            }
        }
    }
}
