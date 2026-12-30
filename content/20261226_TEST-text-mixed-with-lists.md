---
title: Text mixed with lists (draft)
description:
date: 2026-12-26
updated:
draft: true
---
Goal: put lists of pages between paragraphs of `index.md`, with the list HTML defined only in that page's template.

## Idea

- The template builds each list as a variable.
- The template renders the Markdown and passes in those variables.
- The Markdown only says where each list goes.

## Template

`templates/index.html`:

```jinja
{% block content %}
{%- set diy_list -%}
<ul class="diy">
{%- for p in diy_pages %}
<li><a href="{{ p.slug | urlencode }}/">{{ p.title }}</a></li>
{%- endfor %}
</ul>
{%- endset -%}

{{ source | render_markdown(diy_list=diy_list) }}
{% endblock %}
```

## Content

`content/index.md`:

```markdown
Welcome to my site.

{{ diy_list }}

I also cook.
```

## Filter

```rust
let mut context = Context::new();
for (k, v) in kwargs.iter() {
    context.insert_value(k.to_string(), v.clone());
}
let markdown = shortcodes_tera.render_str(source, &context, false)?;
Ok(Value::safe_string(&to_html(&markdown)))
```

## Remember

- Only passed names are visible. An unknown name is a build error.
- Keep blank lines and indentation out of the list HTML (`{%-`), or Markdown can turn it into a code block.
- `SHORTCODE_REGEX` must also match plain variables.
- The filter needs the Tera instance that holds the shortcodes.
- Use this only for `index.html`. `page.html` needs `has_code_blocks` before the body renders.
- Shortcodes are for any page. Passed variables are for one template.
