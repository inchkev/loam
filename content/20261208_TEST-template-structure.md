---
title: Notes on template structure
description:
date: 2026-12-08
updated:
draft: false
---
Take content of:

```
content/
  index.md                  -> /
  about.md                  -> /about/
  colophon.md               -> /colophon/
  posts.md
  posts/                    -> /posts/
    1_post-1.md             -> /posts/post-1/
    2_post-2.md             -> /posts/post-2/
    3_post-3.md             -> /posts/post-3/
  notes.md
  notes/                    -> /notes/
    1_note-1.md             -> /notes/note-1/
    2_note-2.md             -> /notes/note-2/
  fun.md
  fun/                      -> /fun/
    foo.md                  -> /fun/foo/
    more-fun.md
    more-fun/               -> /fun/more-fun/
      bar.md                -> /fun/more-fun/bar/
      baz.md                -> /fun/more-fun/baz/
```

## Default template directory

- Required: `index.html` and `default.html`. index is for `/`, default is default for all other pages
- Dependency direction does not matter (index.html could extend default.html if it wanted)

```
templates/
  _shortcodes/              (reserved) (optional)
    ... all defined shortcodes
  404.html                  (reserved) (optional)
  robots.txt                (reserved) (optional)
  index.html                (reserved)
  default.html              (reserved)
content/
  index.md                  t index.html
  about.md                  t default.html
```

- templates or template directories with underscore are never matched automatically
- shared base templates/dependencies do not come for free and must be explicitly specified

```
content/
  ...
templates/
  _shortcodes/
  _base.html
  index.html
    {% extends "_base.html" %}
  default.html
    {% extends "_base.html" %}
```

## template resolution

we perform best effort template resolution via mirrored directory names.
- similar to directory structure, `dir.html` = `dir/index.html` (having both will error)

template resolution rule
1. Use the page’s own template, if set
2. Otherwise, use the template with the page’s exact path: `x.html` or `x/index.html`
3. Otherwise, use the closest `default`, from the page’s parent folder to the root.

```
content/a/b/c/index.md OR content/a/b/c.md

order:
templates/a/b/c/index.html OR templates/a/b/c.html
templates/a/b/default.html
templates/a/default.html
templates/default.html                              (required)
```

### listings subpages is not free

if you wish to list subpages, it should either be handled in the template.html or included in the content.md (see [20261226_TEST-text-mixed-with-lists](20261226_TEST-text-mixed-with-lists.md)). for example:

```django
{# templates/default.html #}
...
{{ page.content | safe }}
{%- block subpages %}
{%- if page.children %}
<ul>
  {%- for sub in page.children %}
  <li><a href="{{ sub.path }}">{{ sub.title }}</a></li>
  {%- endfor %}
</ul>
{%- endif %}
{%- endblock subpages %}
```

## Main example

```
templates/
  index.html, default.html
  about.html
  posts.html
  posts/
    default.html
    _alternate.html
    2_post-2.html
  notes/
    index.html
  fun/
    index.html
    more-fun.html
    default.html
content/
  index.md                  -> /                    t index.html
  about.md                  -> /about/              t about.html
  colophon.md               -> /colophon/           t default.html
  posts.md
  posts/                    -> /posts/              t posts.html
    1_post-1.md             -> /posts/post-1/       t posts/default.html
    2_post-2.md             -> /posts/post-2/       t posts/2_post-2.html
    3_post-3.md             -> /posts/post-3/       t posts/alternate
      layout: _alternate
  notes.md
  notes/                    -> /notes/              t notes/index.html
    1_note-1.md             -> /notes/note-1/       t default.html
    2_note-2.md             -> /notes/note-2/       t default.html
  fun.md
  fun/                      -> /fun/                t fun/index.html
    foo.md                  -> /fun/foo/            t fun/default.html
    more-fun.md
    more-fun/               -> /fun/more-fun/       t fun/more-fun.html
      bar.md                -> /fun/more-fun/bar/   t fun/default.html
      baz.md                -> /fun/more-fun/baz/   t fun/default.html
  random.md
  random/                   -> /random/             t default.html
    random2.md              -> /random/random2/     t default.html
```

## manually setting a layout

manually set layouts ALWAYS override mirrored directory names.
### field `layout`

- path to template, extensionless
- **relative path** (no leading `/`): looks for the name in the folder that matches the page, then walks up
    - think of it like specifying to use a default template than `default.html`
- **absolute path** (leading `/`): path to the template starting from templates/ and errors if it does not exit.
### manual layout setting, relative path

```
templates/
  index.html, default.html
  recipes/
    recipe.html
    chinese/
      recipe.html
      shanghainese/
        recipe.html

content/recipes/chinese/shanghainese/some-recipe.md
  `layout: recipe`

template resolution order:

templates/recipes/chinese/shanghainese/recipe.html
templates/recipes/chinese/recipe.html
templates/recipes/recipe.html
```

### manual template setting, absolute path

```
templates/
  index.html, default.html
  misc/
    post.html
content/
  posts/
    hello.md `layout: /mist/post`   -> t misc/post.html
```

### field `child_layout` (maybe lets do this one later)

sets the default template path for children (and all subchildren), extensionless

```
templates/
  index.html, default.html
  posts.html
  post.html
  alt/
    post.html
content/
  index.md                  -> t index.html
  posts.md
    child_layout: /post
  posts/                    -> t posts.html
    1_post-1.md             -> t post.html
    2_post-2.md             -> t post.html
    3_post-3.md
      layout: /alt/post     -> t alt/post.html
    more-posts/
      subpage.md            -> t post.html
```
