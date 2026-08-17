use crate::{
    BuildConfig,
    utils::{SOURCES, to_hex},
};
use serde::Serialize;
use sha2::Digest;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

#[repr(transparent)]
struct InternalShared<T>(Arc<Mutex<T>>);
impl<T> InternalShared<T> {
    fn new(inner: T) -> Self {
        Self(Arc::new(Mutex::new(inner)))
    }
    fn apply(&self, f: impl FnOnce(&mut T)) {
        f(&mut *self.0.lock().unwrap());
    }
}

pub struct Context<'a> {
    pub config: BuildConfig,
    pub jinja: minijinja::Environment<'a>,
    pub out_dir: PathBuf,
    pub in_dir: PathBuf,
    current_prefix: Option<PathBuf>,
    added_files: InternalShared<Vec<PathBuf>>,
    blobs: HashMap<String, String>,
    source_hashes: HashMap<String, String>,
    cache_db: rusqlite::Connection,
}

fn transcode_output_key(path: &str, new_suffix: &str) -> String {
    let stem = path.rsplit_once(".").map(|(s, _)| s).unwrap_or(path);
    format!("{stem}.{new_suffix}")
}

impl<'a> Context<'a> {
    pub(crate) fn new(
        config: BuildConfig,
        jinja: minijinja::Environment<'a>,
        out_dir: &Path,
        in_dir: &Path,
    ) -> Self {
        let db_path = out_dir.join(".ssg_cache.db");
        let cache_db =
            rusqlite::Connection::open(&db_path).expect("failed to open sqlite cache db");
        cache_db
            .execute(
                "CREATE TABLE IF NOT EXISTS transcode_cache (
                    source_path TEXT NOT NULL,
                    source_hash TEXT NOT NULL,
                    suffix TEXT NOT NULL,
                    output_hash TEXT NOT NULL,
                    PRIMARY KEY (source_path, suffix)
                )",
                [],
            )
            .expect("failed to create transcode_cache table");

        Self {
            config,
            jinja,
            out_dir: out_dir.into(),
            in_dir: in_dir.into(),
            current_prefix: None,
            added_files: InternalShared::new(Vec::new()),
            blobs: HashMap::new(),
            source_hashes: HashMap::new(),
            cache_db,
        }
    }
    pub(crate) fn relative(&self, path: &Path) -> PathBuf {
        let base = self.current_prefix.as_deref().unwrap_or(&self.in_dir);
        path.strip_prefix(base).unwrap().into()
    }
    pub(crate) fn set_prefix(&mut self, prefix: &Path) {
        self.current_prefix = Some(prefix.into());
    }
    pub(crate) fn render_template(&self, name: &str, ctx: impl Serialize) -> String {
        self.jinja.get_template(name).unwrap().render(ctx).unwrap()
    }
    pub(crate) fn create_parent(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(self.out_dir.join(parent)).unwrap();
        }
    }

    pub(crate) fn add_blob(&mut self, path: &str) {
        let prefix = self.current_prefix.as_deref().unwrap();
        let contents = std::fs::read(prefix.join(path)).unwrap();

        let hash = sha2::Sha256::digest(&contents);
        let as_hex = to_hex(hash);
        let title = format!("blobs/{as_hex}/{path}");

        self.source_hashes.insert(path.into(), as_hex);

        if !std::fs::exists(self.out_dir.join(&title)).unwrap() {
            self.create_parent(&title);
            self.write_output(&title, &contents);
        }

        self.blobs.insert(path.into(), title);
    }

    pub(crate) fn get_blob(&self, path: &str) -> Option<&str> {
        self.blobs.get(path).map(|s| s.as_str())
    }

    fn get_cached_transcode(
        &self,
        source_path: &str,
        suffix: &str,
        source_hash: &str,
        output_name: &str,
    ) -> Option<String> {
        let output_hash: String = self
            .cache_db
            .query_row(
                "SELECT output_hash FROM transcode_cache WHERE source_path = ?1 AND suffix = ?2 AND source_hash = ?3",
                rusqlite::params![source_path, suffix, source_hash],
                |row| row.get(0),
            )
            .ok()?;
        let outfile = format!("blobs/{output_hash}/{output_name}");
        if std::fs::exists(self.out_dir.join(&outfile)).unwrap() {
            Some(outfile)
        } else {
            None
        }
    }

    pub(crate) fn encode_images(&mut self) {
        self.blobs.retain(|k, _| self.source_hashes.contains_key(k));
        let mut pending = Vec::new();
        let mut cache_hits = Vec::new();
        for (path, file) in self.blobs.iter() {
            let source_hash = self.source_hashes.get(path).unwrap();
            let (_, name) = file.rsplit_once("/").unwrap_or(("", file));

            if SOURCES.iter().any(|s| name.ends_with(s)) {
                let (name, suffix) = name.rsplit_once(".").unwrap();
                for new_suffix in &self.config.transcode {
                    if new_suffix == suffix {
                        continue;
                    }
                    let output_name = transcode_output_key(path, new_suffix);
                    if let Some(outfile) =
                        self.get_cached_transcode(path, new_suffix, source_hash, &output_name)
                    {
                        cache_hits.push((output_name, outfile));
                        println!("cache hit for {name}.{new_suffix}");
                    } else {
                        let cmd = Command::new("magick")
                            .arg(self.out_dir.join(file))
                            .args(["-quality", "70%", "-strip"])
                            .arg(format!("{new_suffix}:-"))
                            .stderr(Stdio::null())
                            .stdout(Stdio::piped())
                            .spawn()
                            .unwrap();

                        pending.push((output_name, path.clone(), source_hash.clone(), cmd));
                    }
                }
            }
        }

        for (output_name, outfile) in cache_hits {
            self.blobs.insert(output_name, outfile);
        }

        for (output_name, source_path, source_hash, proc) in pending {
            let done = proc.wait_with_output().unwrap();
            if !done.status.success() {
                panic!("failed to run imagemagick to get {output_name}");
            }
            let out = done.stdout;
            let hash = to_hex(sha2::Sha256::digest(&out));
            let outfile = format!("blobs/{hash}/{output_name}");
            self.create_parent(&outfile);
            std::fs::write(self.out_dir.join(&outfile), &out).unwrap();
            self.blobs.insert(output_name.clone(), outfile);

            let (_, suffix) = output_name.rsplit_once(".").unwrap();
            self.cache_db
                .execute(
                    "INSERT INTO transcode_cache (source_path, source_hash, suffix, output_hash)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(source_path, suffix) DO UPDATE SET
                        source_hash = excluded.source_hash,
                        output_hash = excluded.output_hash",
                    rusqlite::params![source_path, source_hash, suffix, hash],
                )
                .unwrap();
        }
    }

    pub(crate) fn write_output(&self, path: impl AsRef<Path>, contents: &[u8]) {
        let path = path.as_ref();
        let output = self.out_dir.join(path);
        std::fs::write(&output, contents).unwrap();
        self.added_files.apply(move |v| v.push(output));
    }
    pub(crate) fn copy_to_output(&self, a: &Path) {
        let b = self.relative(a);
        let output = self.out_dir.join(&b);
        self.create_parent(&b);
        std::fs::copy(a, &output).unwrap();
        self.added_files.apply(|v| v.push(output));
    }
}
