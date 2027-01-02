use std::time::Instant;

use anyhow::Result;
use chrono::Utc;
use clap::Parser;

mod checksum;
mod config;
mod feeds;
mod html;
mod layouts;
mod minify;
mod page;
mod page_source;
mod shortcode;
mod site_tree;
mod state;
mod website;

use website::Website;

#[derive(Parser)]
pub struct Args {
    /// Fresh build: ignore state cache (deletes if exists)
    #[arg(long)]
    fresh: bool,
}

/// File patterns that trigger a full site rebuild when any matching file changes.
pub static FULL_REBUILD_GLOBS: &[&str] = &["config.toml", "templates/**/*.html", "src/*.rs"];

fn main() -> Result<()> {
    let args = Args::parse();
    let start = Instant::now();

    let build_time = Utc::now();
    let mut site = Website::init("", "config.toml", build_time, args)?;
    site.bake()?;

    println!("Done in {:.2?}", start.elapsed());

    Ok(())
}

// todos:
// - resource preloading filters
// - migrate use of chrono to jiff/time
// - upgrade to rust 2024
