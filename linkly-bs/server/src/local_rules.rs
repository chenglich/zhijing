use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_RULE_BYTES: u64 = 1024 * 1024;

pub(super) struct LocalRules<'a> {
    root: &'a Path,
    ancestor_git: bool,
    layers: HashMap<PathBuf, Layer>,
}

struct Layer {
    ignore: Gitignore,
    gitignore: Option<Gitignore>,
    git_boundary: bool,
}

impl<'a> LocalRules<'a> {
    pub(super) fn new(root: &'a Path) -> Self {
        let ancestor_git = root.ancestors().skip(1).any(has_git_marker);
        Self {
            root,
            ancestor_git,
            layers: HashMap::new(),
        }
    }

    pub(super) fn prepare(&mut self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            self.load(parent)?;
        }
        Ok(())
    }

    fn load(&mut self, relative: &Path) -> io::Result<()> {
        if self.layers.contains_key(relative) {
            return Ok(());
        }

        let inherited_git = if let Some(parent) = relative.parent() {
            self.load(parent)?;
            self.layers[parent].gitignore.is_some()
        } else {
            self.ancestor_git
        };
        let directory = self.root.join(relative);
        if directory.canonicalize()? != directory {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "规则目录越界",
            ));
        }

        let git = directory.join(".git");
        let git_boundary = metadata(&git)?.is_some_and(|info| info.is_dir() || info.is_file());
        let gitignore = (inherited_git || git_boundary)
            .then(|| read_matcher(&directory, ".gitignore"))
            .transpose()?;
        let ignore = read_matcher(&directory, ".ignore")?;
        self.layers.insert(
            relative.to_owned(),
            Layer {
                ignore,
                gitignore,
                git_boundary,
            },
        );
        Ok(())
    }

    pub(super) fn exclusion(&self, path: &Path, directory: bool) -> Option<&'static str> {
        let parent = path.parent()?;
        let absolute = self.root.join(path);
        let mut git_result = None;
        let mut inside_git = true;

        for folder in parent.ancestors() {
            let layer = &self.layers[folder];
            let ignored = layer.ignore.matched(&absolute, directory);
            if !ignored.is_none() {
                return ignored.is_ignore().then_some(".ignore");
            }
            if inside_git && git_result.is_none() {
                git_result = layer.gitignore.as_ref().and_then(|rules| {
                    let matched = rules.matched(&absolute, directory);
                    (!matched.is_none()).then_some(matched.is_ignore())
                });
                inside_git = !layer.git_boundary;
            }
        }

        git_result.filter(|ignored| *ignored).map(|_| ".gitignore")
    }
}

fn has_git_marker(directory: &Path) -> bool {
    fs::symlink_metadata(directory.join(".git")).is_ok_and(|info| info.is_dir() || info.is_file())
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(info) => Ok(Some(info)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_matcher(directory: &Path, name: &str) -> io::Result<Gitignore> {
    let path = directory.join(name);
    let mut builder = GitignoreBuilder::new(directory);
    if metadata(&path)?.is_some_and(|info| info.is_file()) {
        let mut contents = String::new();
        fs::File::open(&path)?
            .take(MAX_RULE_BYTES + 1)
            .read_to_string(&mut contents)?;
        if contents.len() as u64 > MAX_RULE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "规则文件超过 1 MiB",
            ));
        }
        for line in contents.trim_start_matches('\u{feff}').lines() {
            let _ = builder.add_line(None, line);
        }
    }
    builder.build().map_err(io::Error::other)
}
