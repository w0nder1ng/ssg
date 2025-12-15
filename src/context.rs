use crate::{BuildConfig, utils::to_hex};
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
}
impl<'a> Context<'a> {
    pub(crate) fn new(
        config: BuildConfig,
        jinja: minijinja::Environment<'a>,
        out_dir: PathBuf,
        in_dir: PathBuf,
    ) -> Self {
        Self {
            config,
            jinja,
            out_dir,
            in_dir,
            current_prefix: None,
            added_files: InternalShared::new(Vec::new()),
            blobs: HashMap::new(),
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

        self.create_parent(&title);
        self.write_output(&title, &contents);

        self.blobs.insert(path.into(), title);
    }

    pub(crate) fn get_blob(&self, path: &str) -> Option<&str> {
        self.blobs.get(path).map(|s| s.as_str())
    }

    pub(crate) fn encode_images(&mut self) {
        let suffixes = ["png", "avif", "webp"];
        let mut new_files = Vec::new();
        for file in self.blobs.values() {
            let (_, name) = file.rsplit_once("/").unwrap_or(("", file));

            if suffixes.iter().any(|s| name.ends_with(s)) {
                let (name, suffix) = name.split_once(".").unwrap();
                for new_suffix in suffixes {
                    if new_suffix != suffix {
                        let cmd = Command::new("magick")
                            .arg(self.out_dir.join(file))
                            .args(["-quality", "70%"])
                            .arg(format!("{new_suffix}:-"))
                            .stderr(Stdio::null())
                            .stdout(Stdio::piped())
                            .spawn()
                            .unwrap();

                        new_files.push((format!("{name}.{new_suffix}"), cmd));
                    }
                }
            }
        }

        for (name, proc) in new_files {
            let done = proc.wait_with_output().unwrap();
            if !done.status.success() {
                panic!("failed to run imagemagick to get {name}");
            }
            let out = done.stdout;
            let hash = to_hex(sha2::Sha256::digest(&out));
            let outfile = format!("blobs/{hash}/{name}");
            self.create_parent(&outfile);
            std::fs::write(self.out_dir.join(&outfile), &out).unwrap();
            self.blobs.insert(name, outfile);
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
