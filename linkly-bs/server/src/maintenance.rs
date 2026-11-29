use super::{ApiError, ApiResult, App, Shared};
use axum::{extract::State, http::StatusCode, Extension, Json};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Rebuild,
    Optimize,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Idle,
    Queued,
    Running,
    Completed,
    Failed,
}

#[derive(Clone, Default)]
enum Task {
    #[default]
    Idle,
    Queued(Action),
    Running(Action),
    Completed(Action),
    Failed(Action, String),
}

#[derive(Deserialize)]
pub(super) struct Request {
    action: Action,
}

#[derive(Serialize)]
pub(super) struct Details {
    data_dir: PathBuf,
    disk_bytes: Option<u64>,
    action: Option<Action>,
    status: Status,
    error: Option<String>,
}

#[derive(Clone)]
pub(super) struct Maintenance {
    task: Arc<Mutex<Task>>,
    data_dir: PathBuf,
}

impl Maintenance {
    pub(super) fn new(data_dir: PathBuf) -> Self {
        Self {
            task: Arc::new(Mutex::new(Task::Idle)),
            data_dir,
        }
    }

    pub(super) fn begin_cycle(&self, app: &mut App) {
        let action = {
            let mut task = self.task.lock().unwrap();
            let Task::Queued(action) = *task else { return };
            *task = Task::Running(action);
            action
        };

        let result: Result<(), Box<dyn std::error::Error>> = match action {
            Action::Optimize => optimize(app),
            Action::Rebuild if app.paused => Err("请继续索引后再重建".into()),
            Action::Rebuild => reset_extraction(app),
        };
        match (action, result) {
            (Action::Optimize, Ok(())) => *self.task.lock().unwrap() = Task::Completed(action),
            (_, Err(error)) => self.fail_cycle(&error.to_string()),
            (Action::Rebuild, Ok(())) => {}
        }
    }

    pub(super) fn end_cycle(&self, app: &App) {
        let mut task = self.task.lock().unwrap();
        if !matches!(*task, Task::Running(Action::Rebuild)) || app.index_dirty {
            return;
        }
        match pending_available_documents(app) {
            Ok(false) => *task = Task::Completed(Action::Rebuild),
            Ok(true) => {}
            Err(error) => *task = Task::Failed(Action::Rebuild, error.to_string()),
        }
    }

    pub(super) fn fail_cycle(&self, error: &str) {
        let mut task = self.task.lock().unwrap();
        if let Task::Running(action) = *task {
            *task = Task::Failed(action, error.to_owned());
        }
    }
}

pub(super) async fn get(Extension(maintenance): Extension<Maintenance>) -> ApiResult<Details> {
    let (action, status, error) = match maintenance.task.lock().unwrap().clone() {
        Task::Idle => (None, Status::Idle, None),
        Task::Queued(action) => (Some(action), Status::Queued, None),
        Task::Running(action) => (Some(action), Status::Running, None),
        Task::Completed(action) => (Some(action), Status::Completed, None),
        Task::Failed(action, error) => (Some(action), Status::Failed, Some(error)),
    };
    let data_dir = maintenance.data_dir;
    let directory = data_dir.clone();
    let disk_bytes = tokio::task::spawn_blocking(move || disk_usage(&directory).ok())
        .await
        .ok()
        .flatten();
    Ok(Json(Details {
        data_dir,
        disk_bytes,
        action,
        status,
        error,
    }))
}

pub(super) async fn start(
    State(state): State<Shared>,
    Extension(maintenance): Extension<Maintenance>,
    Json(request): Json<Request>,
) -> Result<StatusCode, ApiError> {
    let app = state
        .try_lock()
        .map_err(|_| conflict("索引正在处理，请稍后再试"))?;
    let mut task = maintenance.task.lock().unwrap();
    if matches!(*task, Task::Queued(_) | Task::Running(_)) {
        return Err(conflict("已有索引维护任务"));
    }
    if matches!(request.action, Action::Rebuild) {
        if app.paused {
            return Err(conflict("请继续索引后再重建"));
        }
        if app.index_dirty || pending_available_documents(&app).map_err(ApiError::internal)? {
            return Err(conflict("索引正在处理，请稍后再试"));
        }
    }
    *task = Task::Queued(request.action);
    Ok(StatusCode::ACCEPTED)
}

fn conflict(message: &str) -> ApiError {
    ApiError(
        StatusCode::CONFLICT,
        "INDEX_BUSY".into(),
        message.to_owned(),
    )
}

fn pending_available_documents(app: &App) -> rusqlite::Result<bool> {
    app.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM documents d
         JOIN root_documents rd ON rd.document_id=d.id
         JOIN roots r ON r.id=rd.root_id
         WHERE d.state='pending' AND r.status='ready')",
        [],
        |row| row.get(0),
    )
}

fn reset_extraction(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    app.db.execute(
        "UPDATE extraction_generation SET generation=generation+1 WHERE id=1",
        [],
    )?;
    app.db.execute("DELETE FROM extraction_pages", [])?;
    app.db.execute("DELETE FROM extraction_meta", [])?;
    app.db
        .execute("UPDATE documents SET body=NULL,state='pending'", [])?;
    app.index_dirty = true;
    Ok(())
}

fn optimize(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let segments = app.index.searchable_segment_ids()?;
    if segments.len() > 1 {
        app.writer.merge(&segments).wait()?;
        app.reader.reload()?;
    }
    app.writer.garbage_collect_files().wait()?;
    app.db.execute_batch("PRAGMA optimize;")?;
    Ok(())
}

fn disk_usage(directory: &Path) -> io::Result<u64> {
    let mut pending = vec![directory.to_owned()];
    let mut bytes = 0u64;
    while let Some(path) = pending.pop() {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        } else if metadata.is_file() {
            bytes = bytes.saturating_add(metadata.len());
        }
    }
    Ok(bytes)
}
