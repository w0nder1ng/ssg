use pulldown_cmark::html::push_html;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use std::sync::LazyLock;
use syntect::html::{ClassStyle, ClassedHTMLGenerator};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

use crate::context::Context;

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
        // TODO: handle code block type and style code
        match next {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(code_type))) => {
                let Some(Event::Text(text)) = self.inner.next() else {
                    panic!("no text following code block");
                };
                let Some(Event::End(TagEnd::CodeBlock)) = self.inner.next() else {
                    panic!("code block has no end");
                };

                let html = if code_type.trim() == "" {
                    text.replace("\n", "<br>")
                } else {
                    let mut html_generator = ClassedHTMLGenerator::new_with_class_style(
                        SYNTAX.find_syntax_by_token(&code_type).unwrap(),
                        &SYNTAX,
                        ClassStyle::SpacedPrefixed { prefix: "z-" },
                    );
                    for line in LinesWithEndings::from(&text) {
                        html_generator
                            .parse_html_for_line_which_includes_newline(line)
                            .unwrap();
                    }
                    html_generator.finalize()
                };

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

                let without_suffix = &dest_url[..dest_url.rfind(".").unwrap()];
                let original = self.ctx.get_blob(&dest_url).unwrap();

                let mut picture = String::new();
                picture.push_str("<picture>");
                if let Some(avif) = self.ctx.get_blob(&format!("{without_suffix}.avif")) {
                    picture.push_str(&format!(
                        "<source srcset=\"/{avif}\" type=\"image/avif\" />"
                    ));
                }
                if let Some(webp) = self.ctx.get_blob(&format!("{without_suffix}.webp")) {
                    picture.push_str(&format!(
                        "<source srcset=\"/{webp}\" type=\"image/webp\" />"
                    ));
                }
                picture.push_str(&format!("<img src=\"/{original}\" alt=\"{title}\" />"));
                picture.push_str("</picture>");

                Some(Event::InlineHtml(picture.into()))
            }
            next => Some(next),
        }
    }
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
