use super::{collect_files, local_rules::LocalRules, ApiError, ApiResult, Shared};
use axum::{extract::State, http::StatusCode, Json};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct RuleSettings {
    revision: u64,
    disabled_types: BTreeSet<String>,
    global: Vec<String>,
    roots: BTreeMap<i64, Vec<String>>,
}

const SUSPECTED: &str = "疑似密码文件";
const GENERATED_DIRS: &[&str] = &[
    "node_modules",
    "__pycache__",
    "#recycle",
    "#SynoRecycle",
    "@eaDir",
    "@Recycle",
    "$RECYCLE.BIN",
    "System Volume Information",
];

fn built_in(relative: &Path, directory: bool) -> Option<&'static str> {
    if relative.components().any(|part| {
        part.as_os_str()
            .to_str()
            .is_some_and(|name| name.starts_with('.'))
    }) {
        return Some("隐藏文件或目录");
    }
    let folders = if directory {
        Some(relative)
    } else {
        relative.parent()
    };
    if folders.is_some_and(|path| {
        path.components().any(|part| {
            part.as_os_str().to_str().is_some_and(|name| {
                GENERATED_DIRS
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(name))
            })
        })
    }) {
        return Some("系统或同步软件生成的目录");
    }
    if !directory
        && relative
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("~$") || name.eq_ignore_ascii_case("Thumbs.db"))
    {
        return Some("临时文件");
    }
    None
}

fn suspected(relative: &Path) -> bool {
    let Some(name) = relative.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    name.starts_with(".env")
        || name.starts_with("id_rsa")
        || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|extension| name.ends_with(extension))
        || ["recovery", "secret", "password", "密码", "恢复码", "助记词"]
            .iter()
            .any(|flag| name.contains(flag))
        || name
            .split_once("backup")
            .is_some_and(|(_, rest)| rest.contains("code"))
}

pub(super) struct Rules {
    settings: RuleSettings,
    global: Gitignore,
    roots: BTreeMap<i64, Gitignore>,
}

fn compile<'a>(patterns: impl Iterator<Item = &'a String>) -> Result<Gitignore, String> {
    let mut builder = GitignoreBuilder::new("");
    for pattern in patterns {
        if pattern.len() > 1024 || pattern.contains(['\r', '\n', '\0']) {
            return Err("每条规则须为不超过 1024 字节的单行文本".into());
        }
        builder
            .add_line(None, pattern)
            .map_err(|error| error.to_string())?;
    }
    builder.build().map_err(|error| error.to_string())
}

impl Rules {
    fn compile(settings: RuleSettings) -> Result<Self, String> {
        let count = settings.global.len() + settings.roots.values().map(Vec::len).sum::<usize>();
        if count > 1000 || settings.roots.len() > 1000 {
            return Err("规则或规则范围过多".into());
        }
        if settings
            .disabled_types
            .iter()
            .any(|kind| !super::extraction::Format::TYPE_KEYS.contains(&kind.as_str()))
        {
            return Err("不支持的文件类型".into());
        }
        if settings.roots.keys().any(|id| *id <= 0) {
            return Err("资料来源编号无效".into());
        }
        let global = compile(settings.global.iter())?;
        let roots = settings
            .roots
            .iter()
            .map(|(id, patterns)| compile(patterns.iter()).map(|rule| (*id, rule)))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            settings,
            global,
            roots,
        })
    }

    pub(super) fn load(db: &Connection) -> Result<Self, Box<dyn std::error::Error>> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS index_rules (id INTEGER PRIMARY KEY CHECK(id=1), settings TEXT NOT NULL);
             INSERT OR IGNORE INTO index_rules VALUES (1,'{\"revision\":0,\"disabled_types\":[],\"global\":[],\"roots\":{}}');",
        )?;
        let settings: String =
            db.query_row("SELECT settings FROM index_rules WHERE id=1", [], |row| {
                row.get(0)
            })?;
        Ok(Self::compile(serde_json::from_str(&settings)?)?)
    }

    #[cfg(test)]
    fn exclusion(&self, root_id: i64, relative: &Path, directory: bool) -> Option<&'static str> {
        self.exclusion_with(root_id, relative, directory, &|_, _| None)
    }

    pub(super) fn source_exclusion(
        &self,
        local: &LocalRules,
        root_id: i64,
        relative: &Path,
        directory: bool,
    ) -> Option<&'static str> {
        self.exclusion_with(root_id, relative, directory, &|path, folder| {
            local.exclusion(path, folder)
        })
    }

    fn exclusion_with(
        &self,
        root_id: i64,
        relative: &Path,
        directory: bool,
        local: &impl Fn(&Path, bool) -> Option<&'static str>,
    ) -> Option<&'static str> {
        if let Some(reason) = built_in(relative, directory) {
            return Some(reason);
        }
        let matches = |path, is_dir| {
            let local = self
                .roots
                .get(&root_id)
                .map(|rules| rules.matched(path, is_dir));
            match local {
                Some(matched) if !matched.is_none() => {
                    (matched.is_ignore(), matched.is_whitelist())
                }
                _ => {
                    let matched = self.global.matched(path, is_dir);
                    (matched.is_ignore(), matched.is_whitelist())
                }
            }
        };
        let exclusion = |path, is_dir| {
            let (ignored, exception) = matches(path, is_dir);
            if ignored {
                Some("排除规则")
            } else if exception {
                None
            } else {
                local(path, is_dir)
            }
        };
        for parent in relative
            .ancestors()
            .skip(1)
            .filter(|path| !path.as_os_str().is_empty())
        {
            if let Some(reason) = exclusion(parent, true) {
                return Some(reason);
            }
        }
        if let Some(reason) = exclusion(relative, directory) {
            return Some(reason);
        }
        let (_, exception) = matches(relative, directory);
        if !directory {
            if super::extraction::Format::detect(relative)
                .is_some_and(|format| self.settings.disabled_types.contains(format.key()))
            {
                return Some("已关闭的文件类型");
            }
            if !exception && suspected(relative) {
                return Some(SUSPECTED);
            }
        }
        None
    }

    pub(super) fn prune_registered_source(
        &self,
        db: &Connection,
        root_id: i64,
        root: &Path,
    ) -> rusqlite::Result<()> {
        let mut local = LocalRules::new(root);
        let mut query = db.prepare(
            "SELECT d.id,d.path FROM root_documents rd JOIN documents d ON d.id=rd.document_id
             WHERE rd.root_id=?",
        )?;
        let rows = query.query_map([root_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut remove =
            db.prepare_cached("DELETE FROM root_documents WHERE root_id=? AND document_id=?")?;
        for row in rows {
            let (document_id, path) = row?;
            if Path::new(&path)
                .strip_prefix(root)
                .ok()
                .is_none_or(|relative| {
                    local.prepare(relative).is_err()
                        || self
                            .source_exclusion(&local, root_id, relative, false)
                            .is_some()
                })
            {
                remove.execute(params![root_id, document_id])?;
            }
        }
        Ok(())
    }

    pub(super) fn prune(&self, db: &Connection) -> rusqlite::Result<usize> {
        let pairs = {
            let mut query = db.prepare(
                "SELECT r.id,r.path,d.id,d.path
                 FROM root_documents rd JOIN roots r ON rd.root_id=r.id JOIN documents d ON rd.document_id=d.id WHERE r.id>0",
            )?;
            let rows = query.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut remove =
            db.prepare_cached("DELETE FROM root_documents WHERE root_id=? AND document_id=?")?;
        for (root_id, root, document_id, path) in pairs {
            if Path::new(&path)
                .strip_prefix(root)
                .ok()
                .is_none_or(|relative| {
                    self.exclusion_with(root_id, relative, false, &|_, _| None)
                        .is_some()
                })
            {
                remove.execute(params![root_id, document_id])?;
            }
        }
        db.execute("DELETE FROM documents WHERE NOT EXISTS (SELECT 1 FROM root_documents WHERE document_id=documents.id)", [])
    }
}

pub(super) async fn get(State(state): State<Shared>) -> Json<RuleSettings> {
    Json(state.lock().unwrap().rules.settings.clone())
}

fn draft(current: &Rules, mut proposed: RuleSettings) -> Result<Rules, ApiError> {
    if proposed.revision != current.settings.revision {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "RULES_CONFLICT".into(),
            "规则已更新，请重新读取后再修改".into(),
        ));
    }
    proposed.revision += 1;
    Rules::compile(proposed).map_err(ApiError::bad)
}

pub(super) async fn put(
    State(state): State<Shared>,
    Json(proposed): Json<RuleSettings>,
) -> ApiResult<RuleSettings> {
    let mut app = state.lock().unwrap();
    let rules = draft(&app.rules, proposed)?;
    let tx = app.db.transaction().map_err(ApiError::internal)?;
    let settings = serde_json::to_string(&rules.settings).map_err(ApiError::internal)?;
    tx.execute("UPDATE index_rules SET settings=? WHERE id=1", [settings])
        .map_err(ApiError::internal)?;
    let removed = rules.prune(&tx).map_err(ApiError::internal)?;
    tx.commit().map_err(ApiError::internal)?;
    let result = rules.settings.clone();
    app.rules = rules;
    app.index_dirty |= removed > 0;
    Ok(Json(result))
}

#[derive(Serialize)]
pub(super) struct Preview {
    excluded: usize,
    restored: usize,
    unavailable_roots: usize,
    samples: Vec<Sample>,
    suspected_skipped: usize,
    suspected_samples: Vec<Sample>,
}

#[derive(Serialize)]
struct Sample {
    path: String,
    reason: &'static str,
}

pub(super) async fn preview(
    State(state): State<Shared>,
    Json(proposed): Json<RuleSettings>,
) -> ApiResult<Preview> {
    let app = state.lock().unwrap();
    let draft = draft(&app.rules, proposed)?;
    let mut query = app
        .db
        .prepare("SELECT id,path FROM roots WHERE id>0 ORDER BY id")
        .map_err(ApiError::internal)?;
    let roots = query
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(ApiError::internal)?;
    let mut changes = BTreeMap::new();
    let mut unavailable_roots = 0;
    for root in roots {
        let (id, root) = root.map_err(ApiError::internal)?;
        let root = Path::new(&root);
        if root.starts_with(&app.data_dir)
            || app.data_dir.starts_with(root)
            || root.canonicalize().ok().as_deref() != Some(root)
        {
            unavailable_roots += 1;
            continue;
        }
        let mut paths = Vec::new();
        if collect_files(root, &mut paths).is_err() {
            unavailable_roots += 1;
            continue;
        }
        let mut local = LocalRules::new(root);
        let paths = paths
            .iter()
            .filter_map(|path| path.strip_prefix(root).ok())
            .collect::<Vec<_>>();
        if paths
            .iter()
            .any(|relative| local.prepare(relative).is_err())
        {
            unavailable_roots += 1;
            continue;
        }
        for relative in paths {
            let path = root.join(relative);
            let Some(utf8) = path.to_str() else { continue };
            let before = app.rules.source_exclusion(&local, id, relative, false);
            let after = draft.source_exclusion(&local, id, relative, false);
            let item = changes
                .entry(utf8.to_owned())
                .or_insert((false, false, after, false));
            item.0 |= before.is_none();
            item.1 |= after.is_none();
            item.3 |= after == Some(SUSPECTED);
        }
    }

    let mut preview = Preview {
        excluded: 0,
        restored: 0,
        unavailable_roots,
        samples: Vec::new(),
        suspected_skipped: 0,
        suspected_samples: Vec::new(),
    };
    for (path, (before, after, reason, suspected)) in changes {
        if suspected && !after {
            preview.suspected_skipped += 1;
            if preview.suspected_samples.len() < 30 {
                preview.suspected_samples.push(Sample {
                    path: path.clone(),
                    reason: SUSPECTED,
                });
            }
        }
        preview.excluded += usize::from(before && !after);
        preview.restored += usize::from(!before && after);
        if before != after && preview.samples.len() < 30 {
            preview.samples.push(Sample {
                path,
                reason: reason.filter(|_| !after).unwrap_or("恢复索引"),
            });
        }
    }
    Ok(Json(preview))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspected_filename_requires_an_exception_in_each_affected_source() {
        let rules = Rules::compile(RuleSettings {
            roots: BTreeMap::from([(2, vec!["!reference-password.txt".into()])]),
            ..RuleSettings::default()
        })
        .unwrap();
        let name = Path::new("materials/reference-password.txt");
        assert_eq!(rules.exclusion(1, name, false), Some(SUSPECTED));
        assert_eq!(rules.exclusion(2, name, false), None);
        assert_eq!(
            rules.exclusion(1, Path::new("lessons/恢复码说明.txt"), false),
            Some(SUSPECTED)
        );
        assert_eq!(
            rules.exclusion(1, Path::new("lessons/example.txt"), false),
            None
        );
    }

    #[test]
    fn exceptions_do_not_restore_generated_directories_or_temporary_files() {
        let rules = Rules::compile(RuleSettings {
            global: vec!["!*".into()],
            ..RuleSettings::default()
        })
        .unwrap();
        assert_eq!(
            rules.exclusion(1, Path::new("Node_Modules/sample.txt"), false),
            Some("系统或同步软件生成的目录")
        );
        assert_eq!(
            rules.exclusion(1, Path::new("folder/~$notes.txt"), false),
            Some("临时文件")
        );
        assert_eq!(
            rules.exclusion(1, Path::new(".hidden/notes.txt"), false),
            Some("隐藏文件或目录")
        );
        assert_eq!(
            rules.exclusion(1, Path::new("node_modules.txt"), false),
            None
        );
    }
}
