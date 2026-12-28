---
title: Notes on directory structure
description:
date: 2026-12-08
updated:
draft: false
---
general
- Opt-in, not opt-out (use tags to group same level content, rather than `hidden=true`)

## Example layouts

```
content/
  index.md
  about.md                      -> /about/
  1_post-1.md (`type: post`)    -> /post-1/
  2_post-2.md (`type: post`)    -> /post-2/
  3_post-3.md (`type: post`)    -> /post-3/
```
- here index can reference about as a separate page, and iterate through posts

```
content/
  index.md                  -> /
  about.md                  -> /about/
  posts/                    -> /posts/
    index.md
    1_post-1.md             -> /posts/post-1/
    2_post-2.md             -> /posts/post-2/
    2_post-2/
      image.png
    3_post-3/               -> /posts/post-3/
      index.md
      image.png
```

todo: note of difference between tagged pages and page bundles (page bundles = hugo “sections”)
### `norender=true` hides pages but keeps them accessible to templates to import as content

The option is named `norender` rather than `render` so the default is falsy.

```
content/
  index.md                  -> /
  about.md `norender=true`  (nopage) but index can import `about`
  posts/                    -> /posts/
    index.md
    1_post-1.md             -> /posts/post-1/
    2_post-2.md             -> /posts/post-2/
    2_post-2/
      image.png
      appendix.md `norender=true` (nopage) but post-2 can import `appendix`
```

```
content/
  index.md                      -> /
  sections/
    intro.md `norender=true`    (nopage) but index can import `sections/intro`
    about.md `norender=true`    (nopage) but index can import `sections/about`
```

## index.md resolution

Every content path maps to one website path
- `hello.md` or `hello/index.md` both work
- pairing only works with exact names, not the string after slug trimming
- Idea inspired by Rust’s “mod-rs” and “non-mod-rs” convention

```
content/
  index.md                      -> /
  posts.md                      -> /posts/
  posts/
    1_hello.md                  -> /posts/hello/
    1_hello/
      image.png (usable asset)
```

is the same as:

```
content/
  index.md                      -> /
  posts/
    index.md                    -> /posts/
    1_hello/
      index.md                  -> /posts/hello/
      image.png
```

you cannot have both, it will generate an error.

```
content/
  index.md                      -> /
  posts.md                      -> error!
  posts/
    index.md                    -> error!
```

### hiding branch pages works in the same way

subpages are still rendered!

```
content/
  index.md                      -> /
  posts/                        (nopage)
    1_post-1.md                 -> /posts/post-1/
    2_post-2.md                 -> /posts/post-2/
```

or, more verbosely equivalent:  (`norender=true` does not cascade!)

```
content/
  index.md                      -> /
  posts.md `norender=true`
  posts/                        (nopage)
    -- OR, --
    index.md `norender=true`
    1_post-1.md                 -> /posts/post-1/
    2_post-2.md                 -> /posts/post-2/
```

## Draft pages

Draft pages are hidden entirely, subpages are draft as well, and only build with the include_drafts option set

**When `include_drafts=false` or not specified**, `section-1` is skipped and not referenceable by index, `section-2` is hidden but referenceable by index

**When `include_drafts=true`**, `/section-1` is rendered as a regular page (must also have norender=true to be hidden but referenceable.)

```
content/
  index.md
  section-1.md `draft=true`
  section-2.md `norender=true`
```

When `include_drafts=false` `/page` AND its subpages are all skipped.

```
content/
  index.md
  page.md `draft=true`
  page/                         (skipped)
    page-1.md                   (skipped)
    page-2.md                   (skipped)
    page-3.md                   (skipped)
```

You cannot draft the entire site! draft=true on the root index.md returns an error.
## Raw html

todo:

```
content/
  index.md
  custom-html.md
  custom-html/      -> /custom-html/
    index.html
    style.css
```

## Slug trimming

### prefixes of digits or a valid iso 8601 date followed by `_` are stripped and only for directory organization

```
content/
  index.md
  about.md              -> /about/
  1_note-1.md           -> /note-1/
  20260812_note-2.md    -> /note-2/
  a_note.md             -> /a-note/
  2_custom-html.md
  2_custom-html/        -> /custom-html/
    index.html
    style.css
```

**magic**: prefixes with valid iso 8601 `YYYYMMDD` or `YYYY-MM-DD` dates are used as the backup date frontmatter field. If `date` frontmatter field exists and the prefix has a valid date, the frontmatter field takes precedence.

## Future magic

tag pages
```
# content/posts/hello.md
tags: [short]
```

creates pages:
```
/posts/tags/
/posts/tags/short/...
```