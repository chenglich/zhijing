# 知径工程交接说明

交接日期为 2026-11-30。本交接包供接手开发的 AI 团队使用。

## 交接基线

| 项目 | 基线 |
| --- | --- |
| 产品 | 知径 Zhijing，单用户本机知识工作台 |
| 仓库 | https://github.com/chenglich/zhijing |
| 分支 | main |
| 交接前提交 | 2f27e6f6bd91e399296b1b3fcd85769eb405e191 |
| 交接前工作区 | git status --short 为空 |
| 本次交付 | 文档整理，未修改运行代码，未重新执行构建、浏览器或模型推理 |
| 事实依据 | 当前仓库文档、代码及验收脚本静态核对。历史测试结果不等于当前复验结果 |

接手时记录实际提交与本基线的差异。本文路径均相对仓库根目录。

## 产品目标与范围

让用户通过浏览器管理本机资料，为人和 AI 提供同一来源的发现、检索、阅读、笔记与带引用问答。用户原件保留原目录。SQLite、Tantivy、正文副本和模型缓存放在独立运行目录。

基础使用不依赖大模型。OCR、转写、语义检索和生成按需启用，缺组件、失败和部分完成必须明确呈现。

近期建议先完成可复现交付、问答复验与现有能力补齐，再推进剪藏、作品、技能及设置。该顺序是本次交接建议，后续扩展尚未承诺版本或工期。

Graphify、LLM Wiki、Ontology 五类语义标注、知识双链与保鲜、任务留痕及夜间反思属于后续目标。当前目标说明见 [产品与技术基线](../ARCHITECTURE.md)。不要将其描述为已有能力。

## 先读哪些材料

1. 阅读根目录 [README](../../README.md)、[AGENTS](../../AGENTS.md) 和 [协作要求](../../CONTRIBUTING.md)。
2. 阅读 [架构](../ARCHITECTURE.md)、[开发指南](../DEVELOPMENT.md)、[已知问题](../KNOWN-ISSUES.md) 和 [模型说明](../MODELS.md)。
3. 阅读 [原版产品设计](../../Linkly复刻设计/02%20产品与交互设计.md)、[验收切片](../../Linkly复刻设计/04%20开发切片与验收.md) 及 [需求分析](../../Linkly需求分析/00%20整体界面.md)。
4. 阅读 [详细任务清单](02-TODO.md) 与 [协作及验收约定](03-TEAM-CONTRACT.md)。
5. 修改前端前读取 [前端 AGENTS](../../linkly-bs/web/AGENTS.md)。历史报告仅用于追溯。

## 当前状态与冲突

| 模块 | 当前依据 | 接手结论 |
| --- | --- | --- |
| 目录、搜索、解析、资料库、笔记 | server 模块、现有前端、基础浏览器脚本和历史报告 | 已有实现，基线回归后才能确认当前通过 |
| Agent、CLI、MCP、隐私 | agent、privacy、tools/linkly.mjs、phase05 | 已有实现，继续验证权限、遮罩及多入口一致性 |
| OCR、ASR、向量及资源策略 | extraction、media、semantic、strategy、phase06 | 已有实现，真实模型、物理电池和跨硬件结果分别报告 |
| 问答与历史 | chat.rs、chat/engine.rs、chat/tools.rs、ChatWorkspace.vue、ChatHistory.vue、phase07 | 已有实现，完整模型端到端验收待确认。优先复验，不能从零重写 |
| 剪藏、作品、技能完整管理 | 产品设计第 08 项 | 待逐项盘点与开发，不把现有配置入口等同于完整功能 |
| 设置、系统动作、账号和外部服务 | 产品设计第 09 项 | 部分能力依赖系统或服务合同。逐项确定支持边界 |
| 综合离线、升级、大规模及平台验收 | 产品设计第 10 项 | 待形成目标平台可复跑的交付证据 |

已核实的文档冲突与测试缺口如下。

- 历史开发计划末尾写“07 尚未开发”，当前代码与架构文档已包含问答。以当前实现盘点为准，修订旧计划。
- linkly-bs/README.md 保留 17861 等历史启动示例。团队入口统一采用根脚本，默认后端 17862、开发前端 3000。
- nuxt-ui-suite.mjs 未列入 phase07。现有 CI 仅运行基础浏览器，不能据 CI 通过宣称完整问答已验收。
- phase06、phase06-strategy、pdf-timeout 存在旧 .audit 样本依赖，见已知问题。新克隆基础验收与历史完整专项须区分。
- 部分本机交付报告、官方归档和私人材料不随仓库发布。引用本机路径不能作为团队启动前提。

## 代码导航与数据责任

| 位置 | 职责 |
| --- | --- |
| linkly-bs/web/app.vue、components、types | 工作区、状态、组件与前端类型 |
| linkly-bs/web/design/theme.json | 唯一人工主题数据。未经用户明确授权不改变主题 |
| server/src/main.rs | 服务初始化、共享状态、路由与数据库基础设施 |
| sources、watcher、jobs、extraction、office、media | 来源生命周期、任务、版本与正文提取 |
| libraries、notes、markup | 逻辑库、笔记、Markdown 行号与结构 |
| agent、privacy、agent_image | 工具授权、输出隐私及图片返回 |
| chat.rs、chat/ | 模型配置、会话、运行、工具、事件、引用与压缩 |
| semantic、models、enhancements、strategy | 向量、模型能力和后台资源策略 |
| home、telemetry、index_metrics、index_management、maintenance | 统计、索引状态和维护 |
| tools/linkly.mjs | CLI 与 stdio MCP，复用服务端合同 |
| scripts/workspace.mjs、models.mjs、model-manifest.json | 启动、检查、模型固定版本与下载 |
| verify/、server 内测试、.github/workflows/ci.yml | 浏览器、协议、行为测试及基础 CI |

模块名对应 server/src 下同名 Rust 文件或目录。不要将原客户端数据库结构直接当作本实现数据库迁移依据。

## 在新环境接手

必需 Node 24.x、Rust 1.100.0、Git 和平台编译工具。macOS 与 Linux 为现有开发方向，Windows 采用 WSL2。原生 Windows、麒麟和无 AVX2 CPU 未完成兼容验收。

在根目录依次执行以下命令。

~~~sh
npm ci
npm run setup
npm run dev
~~~

浏览器访问 http://127.0.0.1:3000 。后端为 127.0.0.1:17862。修改 Rust 后重启开发命令。默认数据为 .local/data，可用 .env.local 配置，配置样例见根目录 .env.example。

单端口运行先执行 npm run build，再执行 npm start，访问 http://127.0.0.1:17862 。不要把开发 Origin 许可扩展到单端口默认配置。

完整环境安装见 README。OCR 与 PDF 需要 Poppler 和 Tesseract 中英文包，媒体需要 FFmpeg，ASR 还需 Python 3.11+ 与隔离运行库。模型通过清单按需下载，不随 Git 交付。向量端口默认 11439，生成端口默认 11440。模型可加载不代表问答质量合格。

## 不能破坏的行为

- 文件名先可见，正文后台补齐。旧解析结果不能覆盖新版本。
- 移除来源、删除逻辑库与排除索引不删除用户原件。重叠来源正确去重并保留仍被覆盖的资料。
- UI、CLI、MCP 使用同一资料事实。Agent 返回始终受当前授权与隐私策略限制。
- 笔记旧版本保存冲突时保留草稿和最新原件。对话引用能回到真实读取的来源、版本和行区间。
- 只监听回环地址。当前无多租户隔离承诺，不能直接改监听地址作为远程访问方案。
- 前端使用 Nuxt UI 4 和用户主题。原版布局与功能要核对，配色以用户主题为准。
- 模型、数据库、运行索引、令牌、真实用户资料不入 Git。需求截图与历史证据按现有授权范围保留。

## 已知限制

依赖审计的历史记录为 1 low、6 moderate，涉及 esbuild 与 minimatch 依赖链。它是 2026-11-29 的记录，本次未重跑审计。升级前复核当前结果，不使用强制升级绕过回归。

Office 阅读以纯文本为主，原版式及 Office 大纲仍有差异。原生目录选择、拖放、Finder 动作、物理电源及通知展示须按目标平台复验。笔记外部编辑在最后检查与替换之间仍有文件系统竞态。详细补齐事项见任务清单。

## 交接完成的条件

接手团队能够从新克隆目录启动无模型工作台，记录实际版本与环境，复跑基础链路，独立报告问答协议与真实模型结果，并按任务编号认领工作。历史报告中的测试数量不能替代本次执行记录。
