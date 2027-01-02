use std::path::Path;

#[derive(Debug, Default)]
pub struct Layouts {}

impl Layouts {
    pub fn new() -> Self {
        Self {}
    }

    #[allow(clippy::unused_self)]
    pub fn resolve(&self, content_key: &Path /* layout: Option<&str>*/) -> &str {
        if content_key.is_empty() {
            "index.html"
        } else {
            "default.html"
        }
    }
}
