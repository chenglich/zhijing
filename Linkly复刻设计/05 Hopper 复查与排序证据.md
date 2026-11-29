# Hopper 复查与排序证据

2026-11-17 复查了上轮由 REA 启动的 Hopper 文档。窗口 `image.hop` 指向 `/private/tmp/rea-NLq5eS/image.macho`，临时副本与安装包可执行文件的 SHA-256 一致。Hopper 已识别 Mach-O AArch64 并显示 28,723 个标签，观察时日志显示正在创建过程，处于第 1/11 轮、47%。REA 重试关闭仍未收到 Hopper 的确认。本轮保留正在分析的文档，通过 Hopper 界面定位符号，再从原始可执行文件复核定点反汇编。

## 直接观察到的符号

| 地址 | Hopper 显示的精简名称 | 用途 |
| --- | --- | --- |
| 0x1009fa14c | search::indexer::filename_pass::write_filename_only_doc | 文件名独立写入入口 |
| 0x1009faa90 | search::indexer::filename_pass::undo_doc_write_restoring_filename_entry | 回退时恢复文件名条目的入口 |
| 0x1009f8260 | search::indexer::coordinator::PipelineCoordinator::request_run | 请求执行索引流程 |
| 0x1009f8454 | search::indexer::coordinator::PipelineCoordinator::request_run_if_idle | 空闲时请求执行 |
| 0x1009f93ac | search::indexer::coordinator::register_rebuild_pipeline_terminal | 重建流程结束登记入口 |
| 0x1009bb3f8 | search::long_tasks::claimable_task_predicate_sql | 筛选可领长任务的 SQL 谓词 |
| 0x1009b9620 | search::long_tasks::deferral_retry_at | 长任务推迟后的重试时间计算入口 |
| 0x1009da334 | search::hybrid::fuse_rrf | 倒数排名融合入口 |

名称表明程序包含这些入口，具体调用者及分支执行条件仍需交叉引用或运行验证。

## 融合排序的定点验证

在 Hopper 中打开 `fuse_rrf`，确认虚拟地址位于 `__TEXT,__text`，文件偏移为 10330932。随后用 `xcrun llvm-objdump` 对原版 Mach-O 相同地址反汇编。

| 位置 | 可复核结果 |
| --- | --- |
| 0x1009da3cc、0x1009da3e0、0x1009da464–0x1009da480 | 第一段排名计数从 0 开始。常量 `0x404e000000000000` 按双精度浮点解释为 60。依次加计数与 1，计算倒数并累加到已有分值。 |
| 0x1009da554、0x1009da568、0x1009da654–0x1009da674 | 第二段同样从 0 开始，对被接纳的条目按 `1 / (60 + 1 + rank_index)` 累加，然后推进排名计数。 |
| 0x1009da558–0x1009da560、0x1009da590–0x1009da59c | 第二段有一项双精度比较。常量为 0.6，比较值大于 0.6 时跳到下一个条目，且尚未累加本条分数。比较值的业务含义仍待追到调用方。 |

**复刻影响**。RRF 的 `k=60` 已有原版直接证据，可以固定纳入排序单测。第二分支的 0.6 先作为兼容性观察记录，待确认输入字段、距离度量及候选来源后再决定是否采用。召回大小、去重键、同分顺序和融合后的重排仍待验证。

## IPC 线索

静态字符串块中可见 `get_index_status`、`search_documents`、`list_indexed_files`、`list_skipped_files`、`retry_skipped_files`、`add_library_source` 与 `remove_library_source`。这些是候选 IPC 命令名。还需定位 Tauri 的分发注册点并核对参数、错误和事件。复刻工程已有的本地 HTTP 接口可继续作为开发合同。

原版的云端服务端内部实现仍超出当前桌面二进制的证据范围。

## REA 复跑结果

本轮通过独立 REA 进程分析同 SHA-256 的本地副本。首个请求含 Hopper 初始化，耗时约 25 分 31 秒。随后五个函数读取全部成功，导出 10 条证据记录，最后由 REA 正常关闭 Hopper 文档。界面在显示 bootstrap.py 后消失，与本轮日志记录的正常关闭一致。

- [REA 函数证据包](REA-Hopper函数证据.json) 保存五组函数的完整记录及摘要，包括反编译、汇编和已恢复的直接调用。函数体完整边界仍受 Hopper API 限制。
- [REA 副本复跑记录](REA-Hopper副本复跑记录.json) 可核对样本哈希、函数地址、证据 ID、导出与关闭结果。
- `undo_doc_write_restoring_filename_entry` 的直接调用包含 `write_filename_only_doc`。这落实了正文写入回退时复用文件名写入逻辑的证据。
- `write_filename_only_doc` 的直接调用包含文件名提取及 Tantivy schema 字段查找。`claimable_task_predicate_sql` 引用不可用目录范围的 SQL 构建函数。两者分别补足索引写入及不可用来源处理的设计证据。

## 函数级结论与复刻约束

| 证据锚点 | 可确认的程序行为 | 复刻约束 |
| --- | --- | --- |
| `request_run`，0x1009f8260 | 互斥锁保护调度状态。一个分支增加运行序号并更新状态，另一个分支只设一个标志，不创建新序号。结合函数职责，该标志可解释为合并运行中的新增请求。标志的实际消费位置仍待验证。 | 同一时刻只允许一个索引运行。运行期间将新变更合并到下一轮。当前轮结束前原子检查是否还有待处理变更，避免漏跑。 |
| `undo_doc_write_restoring_filename_entry`，0x1009faa90 | 反编译和直接调用均显示，该函数把已有字段传回 `write_filename_only_doc`（0x1009fa14c）。 | 正文发布失败时保留或恢复有效的文件名命中。失败原因或待重试状态可见，正文水位不推进。 |
| `claimable_task_predicate_sql`，0x1009bb3f8 | 调用不可用根目录范围的 SQL 构建函数（0x100a16840），并引用关联文档的 `AND NOT EXISTS` 片段。 | 不可用来源的任务暂缓领取并保留账本；来源恢复后重新判断。一个文档关联多个来源时，复刻工程按可用授权路径决定能否处理。 |
| `fuse_rrf`，0x1009da334 | 已确认两个计分路径均使用 60 作为倒数排名融合常数。其中一条路径有 0.6 的数值筛选。 | 固定 RRF 常数与起始排名。保留阈值的字段归属为待证项。 |

本轮依据函数局部静态证据。用户操作触发顺序、调度标志消费、长任务完整 SQL、IPC 参数以及排序阈值的数据来源仍需追加证据。
