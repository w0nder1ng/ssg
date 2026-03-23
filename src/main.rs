mod context;
mod markdown;
mod utils;

use context::Context;
use lexopt::{Arg, Parser};
use markdown::Frontmatter;
use rand::RngExt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{all_files, to_absolute};

#[derive(Serialize, Deserialize, Debug)]
struct BuildConfig {
    base_url: String,
    minify_html: bool,
    author: String,
    mode: Option<String>,
}

#[derive(Serialize)]
struct Page {
    content: String,
    #[serde(flatten)]
    frontmatter: Frontmatter,
}

#[derive(Serialize)]
struct Section {
    content: Option<String>,
    #[serde(flatten)]
    frontmatter: Frontmatter,
    pages: Vec<Frontmatter>,
}

fn make_rss(posts: &[Frontmatter]) -> String {
    let _posts = posts;
    "todo: make RSS feed".into()
}

fn should_render(ctx: &Context, front: &Frontmatter) -> bool {
    ctx.config.mode.as_deref() == Some("serve") || front.draft != Some(true)
}

fn get_others(ctx: &Context, index: &Path) -> Vec<Frontmatter> {
    let parent = index.parent().unwrap();
    let mut others = Vec::new();
    for path in parent.read_dir().unwrap() {
        let path = path.unwrap().path();
        if path.is_file()
            && path.extension().map(|s| s.as_encoded_bytes()) == Some(b"md")
            && path.file_name().map(|s| s.as_encoded_bytes()) != Some(b"_index.md")
        {
            let contents = std::fs::read_to_string(&path).unwrap();
            let (mut front, _) = markdown::get_frontmatter(&contents).unwrap();

            let rel = ctx.relative(parent);
            let parent_name = rel.to_str().unwrap();
            let post_name = path.file_stem().unwrap().to_str().unwrap();

            front.permalink = Some(format!("/{parent_name}/{post_name}/index.html"));
            if should_render(ctx, &front) {
                others.push(front);
            }
        }
    }

    others
}

fn make_post(path: &Path, contents: &[u8], ctx: &Context) {
    let contents = str::from_utf8(contents).unwrap();
    let (frontmatter, html) = crate::markdown::post_from_string(ctx, contents).unwrap();
    let relative = ctx.relative(path);
    if should_render(ctx, &frontmatter) {
        let rendered = ctx.render_template(
            "blog-post.html",
            minijinja::context! {
                page => Page {
                    content: html,
                    frontmatter,
                },
                config => &ctx.config,
            },
        );

        let output = relative.with_extension("").join("index.html");
        ctx.create_parent(&output);
        ctx.write_output(&output, rendered.as_bytes());
    }
}

fn make_html(path: &Path, contents: &[u8], ctx: &Context) {
    let relative = ctx.relative(path);
    let contents = str::from_utf8(contents).unwrap();

    let rendered = ctx
        .jinja
        .render_str(
            contents,
            minijinja::context! {
                config =>ctx. config
            },
        )
        .unwrap();

    ctx.create_parent(&relative);
    ctx.write_output(&relative, rendered.as_bytes());
}

fn make_index(path: &Path, contents: &[u8], ctx: &Context) {
    let out_dir = &ctx.out_dir;
    let relative = &ctx.relative(path);
    let contents = str::from_utf8(contents).unwrap();
    let (frontmatter, _) = markdown::get_frontmatter(contents).unwrap();

    let mut pages = get_others(ctx, path);
    pages.sort_by_key(|page| {
        chrono::NaiveDate::parse_from_str(page.date.as_deref().unwrap_or("1970-01-01"), "%Y-%m-%d")
            .unwrap()
    });
    pages.reverse();
    let section = Section {
        content: None,
        frontmatter,
        pages,
    };
    let rendered = ctx
        .jinja
        .get_template("blog-index.html")
        .unwrap()
        .render(minijinja::context! {section => section, config => ctx.config})
        .unwrap();
    ctx.create_parent(relative);
    std::fs::write(
        out_dir.join(relative.with_file_name("index.html")),
        rendered,
    )
    .unwrap();
}

fn build(in_dir: PathBuf, out_dir: PathBuf) {
    let mut config: BuildConfig =
        toml::from_str(&std::fs::read_to_string(in_dir.join("config.toml")).unwrap()).unwrap();
    config.mode = Some("build".to_owned());
    dbg!(&config);

    // TODO: what actually needs to be removed?
    // empty_dir(&out_dir);

    let mut jinja = minijinja::Environment::new();
    // jinja.add_function("asset", |name: String| Ok(name));
    jinja.add_function("randint", |start: u32, end: u32| {
        rand::rng().random_range(start..end)
    });

    let templates = in_dir.join("templates");
    for ref file in all_files(&templates) {
        let filename = file.file_name().unwrap();
        jinja
            .add_template_owned(
                filename.to_str().unwrap().to_string(),
                String::from_utf8(std::fs::read(file).unwrap()).unwrap(),
            )
            .unwrap();
    }

    let mut ctx = Context::new(config, jinja, out_dir, in_dir);

    let content = ctx.in_dir.join("content");
    let static_files = ctx.in_dir.join("static");

    ctx.set_prefix(&static_files);

    for ref file in all_files(&static_files) {
        ctx.copy_to_output(file);
    }

    let blobs = ctx.in_dir.join("blobs");
    ctx.set_prefix(&blobs);
    for ref file in all_files(&blobs) {
        ctx.add_blob(ctx.relative(file).to_str().unwrap());
    }
    ctx.encode_images();

    ctx.set_prefix(&content);
    for ref file in all_files(&content) {
        let name = file.file_name().unwrap().to_str().unwrap();
        let ext = file.extension().unwrap().to_str().unwrap();
        let relative = &ctx.relative(file);
        let contents = std::fs::read(file).unwrap();

        if name == "_index.md" {
            make_index(file, &contents, &ctx);
        } else if name == "atom.xml" {
            ctx.create_parent(relative);
            let posts = get_others(&ctx, file);
            ctx.write_output(relative, make_rss(&posts).as_ref());
        } else {
            match ext {
                "md" => make_post(file, &contents, &ctx),
                "html" => make_html(file, &contents, &ctx),
                _ => {
                    println!("unknown extension {ext} at {relative:?}");
                    ctx.create_parent(relative);
                    ctx.write_output(relative, &contents);
                }
            }
        }
    }
}

fn main() {
    let usage = "usage: ./ssg (build|serve) [in_dir] [out_dir]";
    let mut argv = Parser::from_env();

    let Some(Arg::Value(verb)) = argv.next().unwrap() else {
        panic!("{usage}");
    };

    let Some(Arg::Value(in_dir)) = argv.next().unwrap() else {
        panic!("{usage}");
    };
    let in_dir = to_absolute(in_dir);

    let out_dir = argv.next().unwrap();
    let out_dir = match out_dir {
        Some(Arg::Value(out_dir)) => to_absolute(out_dir),
        None => in_dir.join("public"),
        _ => panic!("{usage}"),
    };

    match verb.as_encoded_bytes() {
        b"build" => build(in_dir, out_dir),
        _ => panic!("{usage}"),
    };
}
