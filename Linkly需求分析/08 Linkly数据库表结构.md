# Linkly AI 本地数据库表结构

2026-11-17 从本机 macOS 版 Linkly AI 1.5.0 的 `data/app.db` 只读提取，数据库 `user_version` 为 `28`。范围为主库的结构元数据。

完整建表和索引定义见 [Linkly数据库结构.sql](Linkly数据库结构.sql)。SQL 保留库内原注释，包含内部表和 libSQL 专用向量索引，供查阅。

## 原有中文注释

库内建表 SQL 有 8 条中文列注释，分布在以下两张表。安装包迁移脚本也包含建表和迁移说明，语言有中文和英文。下文的中文字段用途按库内定义、迁移说明和字段名整理，属于本文说明。

| 表 | 含中文注释的列 |
| --- | --- |
| `libraries` | `name`、`title`、`cloud_pushed_at` |
| `library_folders` | `path`、`path_hash`、`doc_count`、`total_size`、`last_scanned_at` |

## 表和字段

共 17 张表，含 12 张应用业务表、2 张应用管理表和 3 张引擎内部表。「必填」依据列的 `NOT NULL` 标记及 SQLite 主键规则整理。

### `documents`

文档元数据与索引进度。

- 唯一约束 `path`。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `INTEGER` | 主键、必填 | — | 文档 ID |
| `path` | `TEXT` | 必填 | — | 文档路径 |
| `doc_type` | `TEXT` | 必填 | — | 文档类型 |
| `size_bytes` | `INTEGER` | 必填 | — | 文件字节数 |
| `modified_at` | `INTEGER` | 必填 | — | 文件修改时间 |
| `created_at_fs` | `INTEGER` | — | — | 文件系统创建时间 |
| `title` | `TEXT` | — | — | 标题 |
| `author` | `TEXT` | — | — | 作者 |
| `word_count` | `INTEGER` | — | — | 词数 |
| `abstract` | `TEXT` | — | — | 摘要 |
| `brief` | `INTEGER` | 必填 | `0` | 简略记录标记 |
| `language` | `TEXT` | — | — | 语言 |
| `keywords` | `TEXT` | — | — | 关键词 |
| `outline` | `TEXT` | — | — | 大纲 |
| `outline_quality` | `TEXT` | 必填 | `'none'` | 大纲质量 |
| `total_lines` | `INTEGER` | — | — | 总行数 |
| `bm25_indexed_at` | `INTEGER` | — | — | 正文 BM25 索引时间 |
| `embedding_indexed_at` | `INTEGER` | — | — | 向量索引时间 |
| `created_at` | `INTEGER` | 必填 | — | 记录创建时间 |
| `updated_at` | `INTEGER` | 必填 | — | 记录更新时间 |
| `content_hash` | `TEXT` | — | — | 内容哈希 |
| `extract_truncated` | `INTEGER` | 必填 | `0` | 提取结果截断标记 |
| `retry_at` | `INTEGER` | — | — | 下次可重试时间 |
| `duration_ms` | `INTEGER` | — | — | 音视频时长（毫秒） |
| `skip_reason` | `TEXT` | — | — | 跳过原因 |
| `origin_hash` | `TEXT` | — | — | 源文件 SHA-256 标识 |
| `extend` | `TEXT` | — | — | 扩展元数据 JSON（例如 char_count） |
| `filename_indexed_at` | `INTEGER` | — | — | 文件名索引时间 |

### `document_embeddings`

文档向量。

- 外键 `document_id` → `documents.id`，父记录删除时级联删除。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `document_id` | `INTEGER` | 主键、必填 | — | 文档 ID |
| `embedding` | `F32_BLOB(1024)` | 必填 | — | 1024 维浮点向量 |
| `model` | `TEXT` | — | — | 生成向量的服务与模型 |

### `document_long_tasks`

文档长任务调度。

- 外键 `doc_id` → `documents.id`，父记录删除时级联删除。
- 唯一约束 `doc_id`、`kind`。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `INTEGER` | 主键、必填 | — | 任务 ID |
| `doc_id` | `INTEGER` | 必填 | — | 文档 ID |
| `kind` | `TEXT` | 必填 | — | 任务类型 |
| `status` | `TEXT` | 必填 | `'pending'` | 任务状态 |
| `attempts` | `INTEGER` | 必填 | `0` | 尝试次数 |
| `retry_at` | `INTEGER` | — | — | 下次可重试时间 |
| `error` | `TEXT` | — | — | 错误信息 |
| `extra` | `TEXT` | — | — | 任务扩展信息 |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |
| `updated_at` | `INTEGER` | 必填 | — | 更新时间 |

### `tags`

标签。

- 唯一约束 `name`。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `INTEGER` | 主键、必填 | — | 标签 ID |
| `name` | `TEXT` | 必填 | — | 标签名称 |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |
| `usage_count` | `INTEGER` | 必填 | `0` | 使用次数 |

### `document_tags`

文档与标签的多对多关联。

- 外键 `tag_id` → `tags.id`，父记录删除时级联删除。
- 外键 `document_id` → `documents.id`，父记录删除时级联删除。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `document_id` | `INTEGER` | 主键（第 1 列）、必填 | — | 文档 ID |
| `tag_id` | `INTEGER` | 主键（第 2 列）、必填 | — | 标签 ID |

### `libraries`

资料库。

- 唯一约束 `name`。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `TEXT` | 主键 | — | 资料库 ID |
| `name` | `TEXT` | 必填 | — | 资料库名称标识（slug） |
| `title` | `TEXT` | — | — | 显示标题（预留） |
| `description` | `TEXT` | — | — | 描述 |
| `source` | `TEXT` | 必填 | `'local'` | 来源类型 |
| `source_config` | `TEXT` | 必填 | `'{"type":"local"}'` | 来源配置 |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |
| `updated_at` | `INTEGER` | 必填 | — | 更新时间 |
| `cloud_pushed_at` | `INTEGER` | — | — | 最近一次成功推送到云端的时间 |

### `library_folders`

资料库关联文件夹。

- 外键 `library_id` → `libraries.id`，父记录删除时级联删除。
- 唯一约束 `library_id`、`path`。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `TEXT` | 主键 | — | 关联 ID |
| `library_id` | `TEXT` | 必填 | — | 资料库 ID |
| `path` | `TEXT` | 必填 | — | 文件夹绝对路径 |
| `path_hash` | `TEXT` | 必填 | — | 规范化路径哈希的前 8 位十六进制字符 |
| `doc_count` | `INTEGER` | 必填 | `0` | 文档数缓存 |
| `total_size` | `INTEGER` | 必填 | `0` | 总字节数缓存 |
| `last_scanned_at` | `INTEGER` | — | — | 最近一次扫描完成时间 |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |

### `library_sources`

资料库的规则来源。

- 外键 `library_id` → `libraries.id`，父记录删除时级联删除。
- 唯一约束 `library_id`、`source_type`、`config_fingerprint`。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `TEXT` | 主键 | — | 来源 ID |
| `library_id` | `TEXT` | 必填 | — | 资料库 ID |
| `source_type` | `TEXT` | 必填 | — | 来源类型 |
| `config_json` | `TEXT` | 必填 | — | 版本化配置 JSON |
| `config_fingerprint` | `TEXT` | 必填 | — | 配置去重指纹 |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |
| `updated_at` | `INTEGER` | 必填 | — | 更新时间 |

### `library_cloud_bindings`

本地资料库与云端资料库的映射。

- 外键 `local_library_id` → `libraries.id`，父记录删除时级联删除。
- 唯一约束 `cloud_library_id`。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `local_library_id` | `TEXT` | 主键、必填 | — | 本地资料库 ID |
| `cloud_library_id` | `TEXT` | 必填 | — | 云端资料库 ID |
| `source_id` | `TEXT` | 必填 | — | 云端来源 ID |
| `cloud_owner_username` | `TEXT` | 必填 | — | 云端所有者用户名 |
| `cloud_slug` | `TEXT` | 必填 | — | 云端资料库名称标识 |
| `last_pushed_at` | `INTEGER` | — | — | 最近推送时间 |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |
| `updated_at` | `INTEGER` | 必填 | — | 更新时间 |
| `auto_sync_enabled` | `INTEGER` | 必填 | `0` | 自动同步开关 |

### `library_push_log`

资料库推送记录。

- 外键 `library_id` → `libraries.id`，父记录删除时级联删除。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `INTEGER` | 主键、必填 | — | 推送记录 ID |
| `library_id` | `TEXT` | 必填 | — | 资料库 ID |
| `started_at` | `INTEGER` | 必填 | — | 开始时间 |
| `completed_at` | `INTEGER` | — | — | 完成时间 |
| `status` | `TEXT` | 必填 | `'in_progress'` | 推送状态 |
| `error` | `TEXT` | — | — | 错误信息 |
| `docs_total` | `INTEGER` | 必填 | `0` | 文档总数 |
| `docs_created` | `INTEGER` | 必填 | `0` | 新增数 |
| `docs_deleted` | `INTEGER` | 必填 | `0` | 删除数 |
| `docs_skipped` | `INTEGER` | 必填 | `0` | 跳过数 |

### `chat_sessions`

AI 会话。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `TEXT` | 主键 | — | 会话 ID |
| `title` | `TEXT` | — | — | 会话标题 |
| `model_ref` | `TEXT` | 必填 | — | 会话模型引用 |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |
| `updated_at` | `INTEGER` | 必填 | — | 更新时间 |

### `chat_messages`

AI 会话消息。

- 外键 `session_id` → `chat_sessions.id`，父记录删除时级联删除。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `id` | `TEXT` | 主键 | — | 消息 ID |
| `session_id` | `TEXT` | 必填 | — | 会话 ID |
| `role` | `TEXT` | 必填 | — | 角色 |
| `parts` | `TEXT` | 必填 | — | 消息组成部分的 JSON 数组 |
| `model_ref` | `TEXT` | — | — | 实际生成回复的模型引用 |
| `usage` | `TEXT` | — | — | 用量 JSON |
| `created_at` | `INTEGER` | 必填 | — | 创建时间 |
| `stop_reason` | `TEXT` | — | — | 生成停止原因 |

### `app_meta`

应用元数据。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `key` | `TEXT` | 主键 | — | 键 |
| `value` | `TEXT` | 必填 | — | 值 |

### `schema_migrations`

数据库迁移登记。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `filename` | `TEXT` | 主键 | — | 迁移脚本文件名 |
| `version` | `INTEGER` | 必填 | — | 迁移版本 |

### `idx_embeddings_vector_shadow`

libSQL 向量索引内部表。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `index_key` | `INTEGER` | 主键、必填 | — | 索引键 |
| `data` | `BLOB` | — | — | 索引数据 |

### `libsql_vector_meta_shadow`

libSQL 向量索引元数据表。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `name` | `TEXT` | 主键、必填 | — | 名称 |
| `metadata` | `BLOB` | — | — | 元数据 |

### `sqlite_sequence`

SQLite 自增序列内部表。

| 字段 | 类型 | 约束 | 默认值 | 中文说明 |
| --- | --- | --- | --- | --- |
| `name` | — | — | — | 表名 |
| `seq` | — | — | — | 自增序列值 |
