use std::time::Instant;

use anyhow::Result;
use chrono::Utc;
use clap::Parser;

mod checksum;
mod config;
mod html;
mod minify;
mod page;
mod page_bundle;
mod shortcode;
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

    let mut site = Website::init("", "config.toml", args)?;
    let build_time = Utc::now().with_timezone(&site.time_zone()).to_rfc2822();
    site.bake(&build_time)?;

    println!("Done in {:.2?}", start.elapsed());

    Ok(())
}

// todos:
// - resource preloading filters
// - configurable subpage structure over index -> post[]
// - migrate use of chrono to jiff/time
