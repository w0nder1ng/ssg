use pulldown_cmark::html::push_html;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use std::sync::LazyLock;
use syntect::html::{ClassStyle, ClassedHTMLGenerator};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

use crate::context::Context;
use crate::utils::DESTS;

#[derive(Deserialize, Serialize, Debug)]
pub struct Frontmatter {
    pub title: String,
    pub date: Option<String>,
    pub authors: Option<Vec<String>>,
    pub extra: Option<toml::Table>,
    pub draft: Option<bool>,
    pub permalink: Option<String>,
}

static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

struct CodeAndImages<'a, I>
where
    I: Iterator<Item = Event<'a>>,
{
    ctx: &'a Context<'a>,
    inner: I,
}

impl<'a, I> CodeAndImages<'a, I>
where
    I: Iterator<Item = Event<'a>>,
{
    pub fn new(inner: I, ctx: &'a Context<'a>) -> Self {
        Self { inner, ctx }
    }
}

impl<'a, I> Iterator for CodeAndImages<'a, I>
where
    I: Iterator<Item = Event<'a>>,
{
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let next = self.inner.next()?;
        match next {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(code_type))) => {
                let Some(Event::Text(text)) = self.inner.next() else {
                    panic!("no text following code block");
                };
                let Some(Event::End(TagEnd::CodeBlock)) = self.inner.next() else {
                    panic!("code block has no end");
                };

                let html = highlight(&text, &code_type);
                Some(Event::InlineHtml(
                    format!("<pre class=\"z-code\"><code>{html}</code></pre>").into(),
                ))
            }
            Event::Start(Tag::Image {
                link_type: _,
                dest_url,
                title: _,
                id: _,
            }) => {
                let Some(Event::Text(title)) = self.inner.next() else {
                    panic!("no image title")
                };
                let Some(Event::End(TagEnd::Image)) = self.inner.next() else {
                    panic!("no image end tag following image")
                };

                let without_suffix = dest_url
                    .rsplit_once(".")
                    .map(|(stem, _)| stem)
                    .unwrap_or(&dest_url);
                let original = self.ctx.get_blob(&dest_url).unwrap();

                Some(Event::InlineHtml(
                    make_picture(self.ctx, without_suffix, original, &title).into(),
                ))
            }
            next => Some(next),
        }
    }
}

fn highlight(code: &str, code_type: &str) -> String {
    if code_type.trim() == "" {
        code.replace("\n", "<br>")
    } else {
        let mut html_generator = ClassedHTMLGenerator::new_with_class_style(
            SYNTAX.find_syntax_by_token(code_type).unwrap(),
            &SYNTAX,
            ClassStyle::SpacedPrefixed { prefix: "z-" },
        );
        for line in LinesWithEndings::from(code) {
            html_generator
                .parse_html_for_line_which_includes_newline(line)
                .unwrap();
        }
        html_generator.finalize()
    }
}

fn make_picture(ctx: &Context, name: &str, original: &str, title: &str) -> String {
    let mut picture = String::new();
    picture.push_str("<picture>");

    for dest in DESTS {
        if let Some(this_dest) = ctx.get_blob(&format!("{name}.{dest}")) {
            picture.push_str(&format!(
                "<source srcset=\"/{this_dest}\" type=\"image/{dest}\" />"
            ));
        }
    }
    // TODO: is this url right?
    picture.push_str(&format!(
        "<img src=\"/{original}\" alt=\"{}\" />",
        html_escape(title)
    ));
    picture.push_str("</picture>");

    picture
}

fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(crate) fn get_frontmatter(markdown: &str) -> Result<(Frontmatter, &str), String> {
    let split: Vec<&str> = markdown.splitn(3, "+++").collect();
    if let Ok([_, front, rest]) = <Vec<&str> as TryInto<[&str; 3]>>::try_into(split) {
        let table = toml::Table::from_str(front).map_err(|_| "error loading frontmatter")?;
        let frontmatter =
            Frontmatter::deserialize(table).map_err(|e| format!("failed to deserialize: {e:?}"))?;
        Ok((frontmatter, rest))
    } else {
        Err("no TOML frontmatter".into())
    }
}

pub(crate) fn post_from_string(
    ctx: &Context,
    markdown: &str,
) -> Result<(Frontmatter, String), String> {
    let (table, rest) = get_frontmatter(markdown)?;

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_SUBSCRIPT);
    opts.insert(Options::ENABLE_SUPERSCRIPT);

    let parser = CodeAndImages::new(TextMergeStream::new(Parser::new_ext(rest, opts)), ctx);

    let mut contents: String = String::with_capacity(128 + markdown.len() * 3 / 2);

    push_html(&mut contents, parser);

    Ok((table, contents))
}
