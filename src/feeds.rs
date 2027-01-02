use anyhow::Result;
use tera::{Context, Tera};

use crate::page::Page;

// TODO: add `pages` field to site var?

pub fn render_sitemap<'a>(
    tera: &Tera,
    pages: impl IntoIterator<Item = &'a Page>,
) -> Result<String> {
    let pages: Vec<&Page> = pages.into_iter().collect();
    let mut context = Context::new();
    context.insert("pages", &pages);
    Ok(tera.render("sitemap.xml", &context)?)
}

pub fn render_atom_feed<'a>(
    tera: &Tera,
    pages: impl IntoIterator<Item = &'a Page>,
) -> Result<String> {
    let pages: Vec<&Page> = pages.into_iter().collect();
    let mut context = Context::new();
    context.insert("pages", &pages);
    Ok(tera.render("atom.xml", &context)?)
}
