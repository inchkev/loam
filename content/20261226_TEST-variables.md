---
title: Variables (notes)
description:
date: 2026-12-26
updated:
draft: false
---
## Template variables

### `site`

mostly defined in the site configuration.

| field              | type          | description                                                                                                                               |
| ------------------ | ------------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `site.base_url`    | String        | The absolute URL of the published site including the protocol, host, path, and no trailing slash. (note: different from current behavior) |
| `site.domain`      | String        | The domain of `site.base_url`, without the protocol, port, or path, e.g. “example.com”.                                                   |
| `site.title`       | String        | Site title.                                                                                                                               |
| `site.author`      | String        | Site author.                                                                                                                              |
| `site.index`       | Array\<Page\> | Flat child index of all the pages.                                                                                                        |
| `site.time_zone`   | Tz            | Time zone as a valid IANA time zone name / tz identifier / zoneinfo name.                                                                 |
| `site.has_sitemap` | bool          | Whether the site has a sitemap at `/sitemap.xml`.                                                                                         |
| `site.build_time`  | String        |                                                                                                                                           |

### `page`

defined in a content file’s front matter, derived from the content’s file location, or extracted from the content body itself.

| field                  | type                   | description                                                                                                                 |
| ---------------------- | ---------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `page.content`         | String                 | The HTML content                                                                                                            |
| `page.title`           | String                 | Page title<br><br>Taken from front matter if set, or fallback to `page.slug`                                                |
| `page.slug`            | String                 | Page slug<br><br>Taken from the front matter if set, or derived from the file name                                          |
| `page.date`            | NaiveDate              | Taken from the front matter if set, file prefix, or empty                                                                   |
| `page.updated`         | NaiveDate              | Taken from the front-matter if set, or empty                                                                                |
| `page.description`     | String                 | Page description<br><br>Taken from the front matter if set.                                                                 |
| `page.path`            | String                 | Logical path derived from the content path, as a relative path from the output directory, i.e. `""` (root), `"page/hello/"` |
| `page.tags`            | Array\<String\>        |                                                                                                                             |
| `page.children`        | Array\<Page\>          | Direct child pages. TODO: note how pages are sorted by default. To sort, call a function over them                          |
| `page.index`           | Array\<Page\>          | Flat child index of all the pages starting from the level of the current page.                                              |
| `page.has_code_blocks` | bool                   | Whether the page has a code block.                                                                                          |
| `page.draft`           | bool                   | Whether the page is a draft.<br><br>Taken from the front-matter if set.                                                     |
| `page.extra`           | HashMap\<String, Any\> | Extra key/value pairs from the frontmatter                                                                                  |

## Frontmatter fields

| field          | type            | description                                     |
| -------------- | --------------- | ----------------------------------------------- |
| `title`        | String          |                                                 |
| `slug`         | String          | Page slug. Defaults to the file name if not set |
| `date`         | NaiveDate       |                                                 |
| `updated`      | NaiveDate       |                                                 |
| `description`  | String          |                                                 |
| `layout`       | String          |                                                 |
| `tags`         | Array\<String\> |                                                 |
| `child_layout` | String          | not yet                                         |
| `draft`        | bool            | If true, TODO                                   |
| `norender`     | bool            | If true, TODO                                   |
Any front matter fields not in this table go into `page.extra` under the same key/value.

### Next steps

- How to reach subpages? recursively navigate page.children?
- How to reach arbitrary pages (ie norender pages)
    - New custom functions or something else?
    - Concept of files/page resources?
    - Concept of sibling pages?
- How to sort pages.children and more
- How to reach tags/types
- include raw page.raw_content if implementing [20261226_TEST-text-mixed-with-lists](20261226_TEST-text-mixed-with-lists.md)?