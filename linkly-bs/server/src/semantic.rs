use crate::{
    digest,
    models::{self, Config},
    privacy, strategy, ApiError, App, Shared,
};
use rusqlite::{params, Connection};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};

const MIN_COSINE: f32 = 0.35;
const QUERY_VECTOR_CAPACITY: usize = 32;

#[derive(Clone, PartialEq, Eq)]
struct DomainHash(String);
#[derive(PartialEq, Eq)]
struct QueryHash(String);
struct QueryEntry {
    key: QueryHash,
    vector: Arc<[f32]>,
}
#[derive(Default)]
pub(super) struct QueryVectors {
    domain: Option<DomainHash>,
    entries: VecDeque<QueryEntry>,
}
impl QueryVectors {
    fn select_domain(&mut self, domain: &DomainHash) {
        if self.domain.as_ref() != Some(domain) {
            self.entries.clear();
            self.domain = Some(domain.clone());
        }
    }
    fn get(&mut self, key: &QueryHash) -> Option<Arc<[f32]>> {
        let index = self.entries.iter().position(|entry| &entry.key == key)?;
        let entry = self.entries.remove(index)?;
        let vector = entry.vector.clone();
        self.entries.push_back(entry);
        Some(vector)
    }
    fn insert_if_current_domain(
        &mut self,
        domain: &DomainHash,
        key: QueryHash,
        vector: Arc<[f32]>,
    ) {
        if self.domain.as_ref() != Some(domain) {
            return;
        }
        if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
            self.entries.remove(index);
        }
        self.entries.push_back(QueryEntry { key, vector });
        if self.entries.len() > QUERY_VECTOR_CAPACITY {
            self.entries.pop_front();
        }
    }
}
fn domain_hash(cfg: &Config, privacy_hash: &str) -> DomainHash {
    DomainHash(digest(
        &serde_json::to_vec(&(
            cfg.revision,
            &cfg.endpoint,
            &cfg.model,
            &cfg.space_id,
            &cfg.model_digest,
            cfg.dimension,
            models::CHUNK_VERSION,
            privacy_hash,
        ))
        .expect("query vector domain contains only serializable values"),
    ))
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS semantic_documents(document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,space_id TEXT NOT NULL,revision INTEGER NOT NULL,body_hash TEXT NOT NULL,privacy_hash TEXT NOT NULL,chunks INTEGER NOT NULL,truncated INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(document_id,space_id));
    CREATE TABLE IF NOT EXISTS semantic_chunks(document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,space_id TEXT NOT NULL,chunk INTEGER NOT NULL,vector BLOB NOT NULL,PRIMARY KEY(document_id,space_id,chunk));
    CREATE TABLE IF NOT EXISTS semantic_failures(document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,space_id TEXT NOT NULL,revision INTEGER NOT NULL,privacy_hash TEXT NOT NULL,attempts INTEGER NOT NULL,retry_after INTEGER NOT NULL,error TEXT NOT NULL,PRIMARY KEY(document_id,space_id));")
}
pub(super) fn privacy_hash(db: &Connection) -> Result<String, ApiError> {
    let policy: String = db
        .query_row("SELECT policy FROM privacy_policy WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(ApiError::internal)?;
    let mut statement = db
        .prepare("SELECT id,path FROM roots ORDER BY id")
        .map_err(ApiError::internal)?;
    let roots = statement
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(ApiError::internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(ApiError::internal)?;
    Ok(digest(format!("{policy}|{roots:?}").as_bytes()))
}
pub(super) fn coverage(
    db: &Connection,
    cfg: &Config,
    allowed: Option<&HashSet<i64>>,
) -> Result<(usize, usize), ApiError> {
    let privacy = privacy_hash(db)?;
    let mut stmt=db.prepare("SELECT d.id,d.revision,s.revision,s.privacy_hash,s.truncated FROM documents d LEFT JOIN semantic_documents s ON s.document_id=d.id AND s.space_id=? WHERE d.state='ready' AND length(trim(coalesce(d.body,'')))>0 AND EXISTS(SELECT 1 FROM root_documents rd WHERE rd.document_id=d.id)").map_err(ApiError::internal)?;
    let rows = stmt
        .query_map([cfg.space_id.as_deref()], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<bool>>(4)?,
            ))
        })
        .map_err(ApiError::internal)?;
    let (mut indexed, mut eligible) = (0, 0);
    for row in rows {
        let (id, rev, srev, p, truncated) = row.map_err(ApiError::internal)?;
        if allowed.is_some_and(|a| !a.contains(&id)) {
            continue;
        }
        eligible += 1;
        if srev == Some(rev) && p.as_deref() == Some(&privacy) && truncated == Some(false) {
            indexed += 1;
        }
    }
    Ok((indexed, eligible))
}
struct Work {
    permit: strategy::Permit,
    config: Config,
    id: i64,
    revision: i64,
    body_hash: String,
    privacy_hash: String,
    chunks: Vec<String>,
    truncated: bool,
}
fn chunks(title: &str, body: &str) -> (Vec<String>, bool) {
    let chars: Vec<_> = body.chars().collect();
    let mut result = vec![];
    let mut start = 0;
    while start < chars.len() && result.len() < 64 {
        let end = (start + 1200).min(chars.len());
        result.push(format!(
            "{}\n{}",
            title.chars().take(200).collect::<String>(),
            chars[start..end].iter().collect::<String>()
        ));
        if end == chars.len() {
            return (result, false);
        }
        start = end - 120;
    }
    (result, start < chars.len())
}
fn next_work(app: &App, cfg: Config) -> Result<Option<Work>, ApiError> {
    if strategy::decision(app).permit.is_none() || !cfg.enabled || cfg.status != "ready" {
        return Ok(None);
    }
    let privacy_hash = privacy_hash(&app.db)?;
    let mut stmt=app.db.prepare("SELECT d.id,d.revision,d.title,d.path,d.body FROM documents d LEFT JOIN semantic_documents s ON s.document_id=d.id AND s.space_id=?1 WHERE d.state='ready' AND length(trim(coalesce(d.body,'')))>0 AND EXISTS(SELECT 1 FROM root_documents rd WHERE rd.document_id=d.id) AND (s.document_id IS NULL OR s.revision<>d.revision OR s.privacy_hash<>?2) AND NOT EXISTS(SELECT 1 FROM semantic_failures f WHERE f.document_id=d.id AND f.space_id=?1 AND f.revision=d.revision AND f.privacy_hash=?2 AND f.retry_after>unixepoch()) ORDER BY d.id LIMIT 1").map_err(ApiError::internal)?;
    let mut rows = stmt
        .query(params![cfg.space_id, privacy_hash])
        .map_err(ApiError::internal)?;
    let Some(row) = rows.next().map_err(ApiError::internal)? else {
        return Ok(None);
    };
    let (id, revision, mut title, path, mut body): (i64, i64, String, String, String) = (
        row.get(0).map_err(ApiError::internal)?,
        row.get(1).map_err(ApiError::internal)?,
        row.get(2).map_err(ApiError::internal)?,
        row.get(3).map_err(ApiError::internal)?,
        row.get(4).map_err(ApiError::internal)?,
    );
    let body_hash = digest(body.as_bytes());
    privacy::Protection::load(&app.db)?.mask_document(&path, &mut title, &mut body);
    let (chunks, truncated) = chunks(&title, &body);
    Ok(Some(Work {
        permit: strategy::decision(app).permit.unwrap(),
        config: cfg,
        id,
        revision,
        body_hash,
        privacy_hash,
        chunks,
        truncated,
    }))
}
fn current(app: &App, work: &Work) -> Result<bool, ApiError> {
    let cfg = models::load(&app.db)?;
    if !strategy::current(app, work.permit)
        || !cfg.enabled
        || cfg.revision != work.config.revision
        || cfg.space_id != work.config.space_id
        || privacy_hash(&app.db)? != work.privacy_hash
    {
        return Ok(false);
    }
    let current:bool=app.db.query_row("SELECT EXISTS(SELECT 1 FROM documents d WHERE id=? AND revision=? AND state='ready' AND EXISTS(SELECT 1 FROM root_documents rd WHERE rd.document_id=d.id))",params![work.id,work.revision],|r|r.get(0)).map_err(ApiError::internal)?;
    Ok(current)
}
fn commit(app: &App, work: &Work, vectors: &[Vec<f32>]) -> Result<bool, ApiError> {
    if !current(app, work)? {
        return Ok(false);
    }
    let body: String = app
        .db
        .query_row("SELECT body FROM documents WHERE id=?", [work.id], |r| {
            r.get(0)
        })
        .map_err(ApiError::internal)?;
    if digest(body.as_bytes()) != work.body_hash {
        return Ok(false);
    }
    let tx = app.db.unchecked_transaction().map_err(ApiError::internal)?;
    tx.execute("DELETE FROM semantic_chunks WHERE document_id=?", [work.id])
        .map_err(ApiError::internal)?;
    tx.execute(
        "DELETE FROM semantic_documents WHERE document_id=?",
        [work.id],
    )
    .map_err(ApiError::internal)?;
    tx.execute(
        "INSERT INTO semantic_documents VALUES(?,?,?,?,?,?,?)",
        params![
            work.id,
            work.config.space_id,
            work.revision,
            work.body_hash,
            work.privacy_hash,
            vectors.len(),
            work.truncated
        ],
    )
    .map_err(ApiError::internal)?;
    for (chunk, vector) in vectors.iter().enumerate() {
        let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
        tx.execute(
            "INSERT INTO semantic_chunks VALUES(?,?,?,?)",
            params![work.id, work.config.space_id, chunk, bytes],
        )
        .map_err(ApiError::internal)?;
    }
    tx.execute(
        "DELETE FROM semantic_failures WHERE document_id=?",
        [work.id],
    )
    .map_err(ApiError::internal)?;
    crate::index_metrics::record_index_update(&tx).map_err(ApiError::internal)?;
    tx.commit().map_err(ApiError::internal)?;
    Ok(true)
}
fn record_failure(app: &App, work: &Work, error: &models::ModelError) -> Result<(), ApiError> {
    if !current(app, work)? {
        return Ok(());
    }
    app.db.execute("INSERT INTO semantic_failures VALUES(?1,?2,?3,?4,1,unixepoch()+2,?5) ON CONFLICT(document_id,space_id) DO UPDATE SET revision=excluded.revision,privacy_hash=excluded.privacy_hash,attempts=CASE WHEN revision=excluded.revision AND privacy_hash=excluded.privacy_hash THEN min(attempts+1,6) ELSE 1 END,retry_after=unixepoch()+min(60,2 << min(attempts,5)),error=excluded.error",params![work.id,work.config.space_id,work.revision,work.privacy_hash,error.0]).map_err(ApiError::internal)?;
    Ok(())
}
pub(super) fn spawn(state: Shared) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff = 1u64;
        let mut last_revision = 0i64;
        loop {
            let delay = strategy::decision(&state.lock().unwrap()).semantic_delay_ms;
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let permit = strategy::decision(&state.lock().unwrap()).permit;
            let Some(permit) = permit else { continue };
            let cfg = { models::load(&state.lock().unwrap().db) };
            let Ok(cfg) = cfg else {
                continue;
            };
            if cfg.revision != last_revision {
                last_revision = cfg.revision;
                backoff = 1;
            }
            if !cfg.enabled {
                continue;
            }
            if cfg.status != "ready" {
                let revision = cfg.revision;
                let checked = models::verify(&state, cfg, Some(permit)).await;
                let failed = checked.is_err();
                {
                    let app = state.lock().unwrap();
                    if let Ok(current) = models::load(&app.db) {
                        if current.revision == revision
                            && current.enabled
                            && strategy::current(&app, permit)
                        {
                            match checked {
                                Ok(cfg) => {
                                    let _ = models::save(&app.db, &cfg);
                                }
                                Err(error) => {
                                    let _ = models::record_error(&app.db, revision, &error);
                                }
                            }
                        }
                    }
                }
                if failed {
                    for _ in 0..backoff * 2 {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        let now = models::load(&state.lock().unwrap().db);
                        if now.is_ok_and(|c| c.revision != revision || !c.enabled) {
                            break;
                        }
                    }
                    backoff = (backoff * 2).min(30);
                } else {
                    backoff = 1;
                }
                continue;
            }
            let work = { next_work(&state.lock().unwrap(), cfg) };
            let Ok(Some(work)) = work else {
                continue;
            };
            let mut vectors = Vec::new();
            let mut failed = None;
            for batch in work.chunks.chunks(4) {
                if !current(&state.lock().unwrap(), &work).unwrap_or(false) {
                    break;
                }
                match models::embed(&state, &work.config, batch, false, Some(work.permit)).await {
                    Ok(mut v) => {
                        vectors.append(&mut v);
                        let delay = strategy::decision(&state.lock().unwrap()).semantic_delay_ms;
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    Err(error) => {
                        failed = Some(error);
                        break;
                    }
                }
            }
            let app = state.lock().unwrap();
            if let Some(error) = failed {
                if error.0 == "policy_paused" || !current(&app, &work).unwrap_or(false) {
                    continue;
                }
                let _ = record_failure(&app, &work, &error);
                let _ = models::record_error(&app.db, work.config.revision, &error);
            } else if vectors.len() == work.chunks.len() {
                let _ = commit(&app, &work, &vectors);
            }
        }
    })
}
#[derive(Clone)]
pub(super) struct SemanticResult {
    pub ranked: Vec<(i64, f32)>,
    pub status: String,
    pub indexed: usize,
    pub eligible: usize,
    domain: DomainHash,
    pub privacy_hash: String,
    pub revisions: HashMap<i64, i64>,
}
impl SemanticResult {
    pub fn still_current(&self, app: &App) -> bool {
        models::load(&app.db).is_ok_and(|cfg| {
            cfg.enabled && privacy_hash(&app.db).is_ok_and(|p| domain_hash(&cfg, &p) == self.domain)
        })
    }
    pub fn current_failure(&self, app: &App) -> Option<String> {
        if !self.still_current(app) {
            return Some("configuration_changed".into());
        }
        let cfg = models::load(&app.db).ok()?;
        if cfg.status != "ready" {
            Some(cfg.status)
        } else if cfg.space_id.is_none() || cfg.model_digest.is_none() || cfg.dimension.is_none() {
            Some("unchecked".into())
        } else {
            None
        }
    }
    pub fn document_current(&self, app: &App, id: i64) -> bool {
        self.revisions.get(&id).is_some_and(|rev|app.db.query_row("SELECT EXISTS(SELECT 1 FROM documents d WHERE id=? AND revision=? AND state='ready' AND EXISTS(SELECT 1 FROM root_documents rd WHERE rd.document_id=d.id))",params![id,rev],|r|r.get::<_,bool>(0)).unwrap_or(false))
    }
}
pub(super) async fn query(
    state: &Shared,
    query: &str,
    allowed_ids: &HashSet<i64>,
) -> Result<SemanticResult, ApiError> {
    let (cfg, mut result, key, cached) = {
        let mut app = state.lock().unwrap();
        let cfg = models::load(&app.db)?;
        let (indexed, eligible) = coverage(&app.db, &cfg, Some(allowed_ids))?;
        let privacy_hash = privacy_hash(&app.db)?;
        let domain = domain_hash(&cfg, &privacy_hash);
        app.query_vectors.select_domain(&domain);
        let result = SemanticResult {
            ranked: vec![],
            status: if cfg.enabled {
                cfg.status.clone()
            } else {
                "disabled".into()
            },
            indexed,
            eligible,
            domain,
            privacy_hash,
            revisions: HashMap::new(),
        };
        if !cfg.enabled || allowed_ids.is_empty() || query.trim().is_empty() {
            return Ok(result);
        }
        if let Some(status) = result.current_failure(&app) {
            return Ok(SemanticResult { status, ..result });
        }
        let key = QueryHash(digest(privacy::inspect(query).0.as_bytes()));
        let cached = app.query_vectors.get(&key);
        (cfg, result, key, cached)
    };
    let encoded = if let Some(vector) = cached {
        models::check_identity(&cfg).await.map(|()| vector)
    } else {
        let masked_query = privacy::inspect(query).0;
        models::embed(state, &cfg, &[masked_query], true, None)
            .await
            .map(|mut vectors| Arc::<[f32]>::from(vectors.remove(0)))
    };
    let vector = match encoded {
        Ok(vector) => vector,
        Err(error) => {
            let app = state.lock().unwrap();
            if result.still_current(&app) {
                models::record_error(&app.db, cfg.revision, &error)?;
                result.status = error.0.into();
            } else {
                result.status = "configuration_changed".into();
            }
            return Ok(result);
        }
    };
    let mut app = state.lock().unwrap();
    if let Some(status) = result.current_failure(&app) {
        result.status = status;
        result.indexed = 0;
        return Ok(result);
    }
    app.query_vectors
        .insert_if_current_domain(&result.domain, key, vector.clone());
    let mut stmt=app.db.prepare("SELECT d.id,d.revision,c.vector FROM semantic_chunks c JOIN semantic_documents s ON s.document_id=c.document_id AND s.space_id=c.space_id JOIN documents d ON d.id=c.document_id WHERE c.space_id=? AND s.revision=d.revision AND s.privacy_hash=? AND d.state='ready' AND EXISTS(SELECT 1 FROM root_documents rd WHERE rd.document_id=d.id)").map_err(ApiError::internal)?;
    let mut rows = stmt
        .query(params![cfg.space_id, result.privacy_hash])
        .map_err(ApiError::internal)?;
    let mut candidates = Vec::new();
    while let Some(row) = rows.next().map_err(ApiError::internal)? {
        let id: i64 = row.get(0).map_err(ApiError::internal)?;
        if !allowed_ids.contains(&id) {
            continue;
        }
        candidates.push((
            id,
            row.get::<_, i64>(1).map_err(ApiError::internal)?,
            row.get::<_, Vec<u8>>(2).map_err(ApiError::internal)?,
        ));
    }
    drop(rows);
    drop(stmt);
    drop(app);
    let mut scores = HashMap::<i64, f32>::new();
    for (id, revision, bytes) in candidates {
        if bytes.len() != vector.len() * 4 {
            continue;
        }
        let stored: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        if stored.iter().any(|v| !v.is_finite()) {
            continue;
        }
        let score = vector.iter().zip(stored).map(|(a, b)| a * b).sum::<f32>();
        if score >= MIN_COSINE {
            scores
                .entry(id)
                .and_modify(|s| *s = s.max(score))
                .or_insert(score);
            result.revisions.insert(id, revision);
        }
    }
    let app = state.lock().unwrap();
    if let Some(status) = result.current_failure(&app) {
        result.status = status;
        result.indexed = 0;
        return Ok(result);
    }
    scores.retain(|id, _| result.document_current(&app, *id));
    result.ranked = scores.into_iter().collect();
    result
        .ranked
        .sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    result.ranked.truncate(100);
    result.status = if result.indexed < result.eligible {
        "partial"
    } else if result.eligible == 0 {
        "empty"
    } else {
        "ready"
    }
    .into();
    Ok(result)
}
pub(super) fn rrf(keyword: &[i64], semantic: &[(i64, f32)]) -> Vec<(i64, f32)> {
    let mut scores = HashMap::<i64, f32>::new();
    for list in [
        keyword.iter().copied().collect::<Vec<_>>(),
        semantic.iter().map(|v| v.0).collect(),
    ] {
        let mut seen = HashSet::new();
        for (rank, id) in list
            .into_iter()
            .filter(|id| seen.insert(*id))
            .take(100)
            .enumerate()
        {
            *scores.entry(id).or_default() += 1.0 / (60.0 + rank as f32 + 1.0);
        }
    }
    let mut result: Vec<_> = scores.into_iter().collect();
    result.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fusion_deduplicates_chunks_and_ties_stably() {
        let a = rrf(&[9, 2], &[(2, 0.9), (2, 0.8), (9, 0.7)]);
        assert_eq!(a.iter().map(|x| x.0).collect::<Vec<_>>(), vec![2, 9]);
        assert_eq!(a[0].1, a[1].1);
    }
    #[test]
    fn bounded_chunks_preserve_unicode() {
        let (v, truncated) = chunks("标题", &"知识".repeat(50000));
        assert_eq!(v.len(), 64);
        assert!(truncated);
        assert!(v.iter().all(|s| s.chars().count() <= 1203));
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    async fn wait_coverage(state: &Shared, n: usize) {
        for _ in 0..120 {
            {
                let app = state.lock().unwrap();
                let cfg = models::load(&app.db).unwrap();
                if cfg.status == "ready" && coverage(&app.db, &cfg, None).unwrap().0 == n {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let app = state.lock().unwrap();
        panic!("{}", models::snapshot(&app.db).unwrap());
    }
    #[tokio::test]
    #[ignore = "requires the isolated real Ollama model on 127.0.0.1:11439"]
    async fn real_model_lifecycle_and_scope() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let source = dir.path().join("sources");
        std::fs::create_dir_all(&source).unwrap();
        let app = crate::open_app(&data).unwrap();
        app.db
            .execute(
                "INSERT INTO roots(id,path) VALUES(41,?)",
                [source.to_str().unwrap()],
            )
            .unwrap();
        for (id, title, body) in [
            (
                501,
                "人员安排",
                "对持续未达到岗位要求的同事，先约定具体交付及复核期限，再评估辅导或调岗。",
            ),
            (502, "家常菜", "番茄炖牛腩需要慢火熬煮。"),
            (503, "授权外资料", "员工表现不达标需要考虑调整岗位。"),
        ] {
            let path = source.join(format!("{id}.txt"));
            std::fs::write(&path, body).unwrap();
            app.db.execute("INSERT INTO documents(id,path,title,source_hash,body,revision,state) VALUES(?,?,?,?,?,1,'ready')",params![id,path.to_str().unwrap(),title,digest(body.as_bytes()),body]).unwrap();
            app.db
                .execute("INSERT INTO root_documents VALUES(41,?)", [id])
                .unwrap();
        }
        let state = Arc::new(Mutex::new(app));
        let worker = spawn(state.clone());
        wait_coverage(&state, 3).await;
        worker.abort();
        let _ = worker.await;
        drop(state);
        let restarted = crate::open_app(&data).unwrap();
        assert_eq!(models::load(&restarted.db).unwrap().status, "unchecked");
        assert_eq!(
            coverage(&restarted.db, &models::load(&restarted.db).unwrap(), None)
                .unwrap()
                .0,
            3
        );
        let state = Arc::new(Mutex::new(restarted));
        spawn(state.clone());
        wait_coverage(&state, 3).await;
        let allowed = HashSet::from([501, 502]);
        let q = "如何应对员工表现不达标";
        let first = query(&state, q, &allowed).await.unwrap();
        assert_eq!(first.ranked[0].0, 501);
        assert!(!first.ranked.iter().any(|x| x.0 == 503));
        assert_eq!(first.indexed, 2);
        {
            let app = state.lock().unwrap();
            let mut cfg = models::load(&app.db).unwrap();
            cfg.enabled = false;
            cfg.revision += 1;
            models::save(&app.db, &cfg).unwrap();
            assert!(!first.still_current(&app));
        }
        assert_eq!(query(&state, q, &allowed).await.unwrap().status, "disabled");
        {
            let app = state.lock().unwrap();
            app.db
                .execute(
                    "UPDATE documents SET body='草莓蛋糕的烘焙方法。',revision=2 WHERE id=501",
                    [],
                )
                .unwrap();
            let mut cfg = models::load(&app.db).unwrap();
            cfg.enabled = true;
            cfg.revision += 1;
            cfg.status = "unchecked".into();
            models::save(&app.db, &cfg).unwrap();
            assert!(!first.document_current(&app, 501));
        }
        wait_coverage(&state, 3).await;
        {
            let app = state.lock().unwrap();
            app.db
                .execute("DELETE FROM root_documents WHERE document_id=502", [])
                .unwrap();
        }
        assert!(!query(&state, q, &allowed)
            .await
            .unwrap()
            .ranked
            .iter()
            .any(|x| x.0 == 502));
        {
            let app = state.lock().unwrap();
            app.db
                .execute("DELETE FROM documents WHERE id=501", [])
                .unwrap();
        }
        assert!(query(&state, q, &allowed).await.unwrap().ranked.is_empty());
        {
            let app = state.lock().unwrap();
            let mut cfg = models::load(&app.db).unwrap();
            cfg.revision += 1;
            cfg.space_id = Some("different-model-space".into());
            models::save(&app.db, &cfg).unwrap();
        }
        assert_eq!(
            query(&state, q, &HashSet::from([503]))
                .await
                .unwrap()
                .indexed,
            0
        );
        {
            let app = state.lock().unwrap();
            let mut cfg = models::load(&app.db).unwrap();
            cfg.endpoint = "http://127.0.0.1:1".into();
            cfg.revision += 1;
            models::save(&app.db, &cfg).unwrap();
        }
        let failed = query(&state, q, &HashSet::from([503])).await.unwrap();
        assert_eq!(failed.status, "engine_unavailable");
        assert!(failed.ranked.is_empty());
    }
}
