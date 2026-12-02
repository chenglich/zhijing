# 知径 · Zhijing

面向人和 AI 的单用户本机知识工作台。浏览器访问，本机 Rust 服务负责目录、资料库、搜索、阅读、笔记及 Agent 工具；用户原件保留原处。

**不下载任何大模型，也能启动开发并使用文件名/全文检索、阅读与笔记。** OCR、语音、语义搜索和生成是按需启用的增强能力。

技术栈：Nuxt 4 / Nuxt UI 4、Rust / Axum、SQLite、Tantivy。代码目录和部分内部包名/环境变量暂保留 `linkly-bs` / `LINKLY_*` 历史命名，不影响仓库名与团队开发流程。

当前验证范围、依赖审计告警与平台边界见 [已知问题](docs/KNOWN-ISSUES.md)。

## 1. 开发环境

| 必需 | 版本 / 说明 |
|---|---|
| Git | 用于克隆和协作 |
| Node.js | **24.x**；可用 nvm，版本文件见 `.nvmrc` / `.node-version` |
| Rust | **1.100.0**；安装 rustup 后由 `rust-toolchain.toml` 自动选择 |
| 本地编译工具 | macOS：Xcode Command Line Tools；Ubuntu/Debian：`build-essential pkg-config` |

支持以 macOS 或 Linux 开发；Windows 建议使用 **WSL2 + Linux 环境**。原生 Windows 与特定国产 CPU/麒麟发行版尚未完成兼容验收。首次安装 npm/crates 依赖需要联网。

## 2. 第一次启动（不需要模型）

```sh
git clone https://github.com/chenglich/zhijing.git
cd zhijing
npm ci
npm run setup
npm run dev
```

访问 **http://127.0.0.1:3000**。

- `setup` 安装前端锁定依赖并构建 Rust，不下载模型，也不使用作者电脑上的数据。
- `dev` 启动后端 **127.0.0.1:17862** 和支持热更新的 Nuxt 前端。前端 `/api` 代理到后端；浏览器始终访问 3000。
- 修改 Vue/CSS 会热更新；修改 Rust 后停止并重新运行 `npm run dev`。
- Ctrl+C 停止前后端。默认开发数据库与索引保存在 `.local/data/`，模型缺失时相关功能显示未配置。
- 在页面添加自己有权读取的测试目录。不要把运行数据目录本身加入监控。

可选配置：将 `.env.example` 复制为 `.env.local`，按注释修改端口和本机路径；**不要提交 `.env.local`**。相对路径按仓库根目录解析。默认端口避开历史本机服务的 17861。

## 3. 单端口运行

```sh
npm run build
npm start
```

访问 **http://127.0.0.1:17862**。浏览器与 API 由 Rust 同源提供，无需 Node 服务常驻；这是本地构建运行，修改前端后需重新构建。开发专用来源许可仅由 `dev` 入口显式开启，`start` 不启用它。所有服务只监听回环地址。

## 4. 按需启用本地模型

模型权重不在仓库中，**不使用 Git LFS 存放模型**。固定下载版本、大小和 SHA-256 在 [`scripts/model-manifest.json`](scripts/model-manifest.json)。工具下载到被忽略的 `models/`，校验成功后才成为正式文件，重复执行会复用已校验内容。

```sh
npm run models -- list
npm run models -- fetch embedding    # 约610 MiB：语义检索
npm run models -- fetch generation   # 约610 MiB：本地生成
npm run models -- fetch sensevoice   # 约229 MiB：语音转写
# 按实际需要下载；all 会下载以上三组。
npm run models -- verify embedding
```

下载地址来自 Hugging Face 上游固定提交。网络不能访问上游时，可在可联网机器下载后复制完整 `models/<类别>/` 目录，再执行 `verify`；不要通过 Git 传递。尺寸、许可证来源和离线目录见 [模型说明](docs/MODELS.md)。

### 语义检索与本地生成

安装 [Ollama](https://ollama.com/download) 后，在**另一个终端**运行：

```sh
npm run models:serve
# 或只启动向量模型：npm run models -- serve embedding
```

默认使用 **CPU**，不自动下载或接管已有端口。此终端会持续运行，Ctrl+C 停止它创建的服务。需要自动选择 GPU 时显式使用 `npm run models -- serve --gpu`。

| 页面配置 | 端点 | 模型名 |
|---|---|---|
| 索引管理 → 索引 → 管理 → 语义模型 | `http://127.0.0.1:11439` | `linkly-qwen3-embedding:q8` |
| 问答 → 模型配置 | `http://127.0.0.1:11440` | `linkly-qwen3-chat:q8` |

保存后点击页面里的检查按钮，验证真实推理。小型生成模型用于基础联调，不能将模型能加载当作问答、提炼或反思质量已验收。

### OCR、PDF、音视频

- macOS：`brew install poppler tesseract tesseract-lang ffmpeg`。
- Ubuntu/Debian：`sudo apt-get install poppler-utils tesseract-ocr tesseract-ocr-chi-sim tesseract-ocr-eng ffmpeg`。
- 检查 `tesseract --list-langs` 包含 `chi_sim`、`eng`。
- 转写还需 Python **3.11+**：`npm run setup:asr`，然后 `npm run models -- fetch sensevoice`。默认尝试 `python3.11`，其他可用解释器通过 `ZHIJING_PYTHON` 配置。
- 模型默认从 `models/sensevoice/` 读取，不依赖原客户端安装。识别默认关闭，需要在页面启用并检查。

## 5. 检查与测试

```sh
npm run check                      # UI规范、类型、Git文件边界
npm test                           # 下载器行为测试 + Rust测试，默认无真实模型推理
npm run build                      # 静态前端 + Rust
npx playwright install chromium    # 首次浏览器验收需要下载浏览器
npm run test:browser                # 固定合成样本，独立端口和临时数据
```

Linux 可运行 `npx playwright install --with-deps chromium` 安装浏览器系统依赖。已有 Chrome 时可设置 `LINKLY_VERIFY_CHANNEL=chrome`；默认使用 Playwright 管理的 Chromium。

浏览器验收不依赖作者的临时目录或模型目录。基础浏览器全流程还会覆盖图片、PDF、Office 等功能，因此应先安装上述 Poppler/Tesseract；媒体及真实向量专项的额外前提见 [开发指南](docs/DEVELOPMENT.md)。完整 UI 回归入口为 `npm run test:ui`。

## 6. 目录与协作

```text
linkly-bs/server/   Rust服务、SQLite/Tantivy、解析、工具及行为测试
linkly-bs/web/      Nuxt UI前端、用户主题、UI规范检查
linkly-bs/verify/   真实浏览器与协议验收（合成样本）
scripts/           团队开发入口、模型清单/下载与仓库检查
docs/              产品技术基线、模型和团队开发说明
models/            本地模型，Git忽略
.local/            开发数据与Ollama缓存，Git忽略
```

协作要求见 [CONTRIBUTING.md](CONTRIBUTING.md)，AI助手也应遵守根目录及前端的 `AGENTS.md`。依赖锁文件必须提交；模型、SQLite、索引、运行日志和真实用户资料不能提交；已授权的需求截图作为文档附件纳入版本管理。CI 检查代码、构建及仓库文件边界，不自动下载大模型。

团队文档包括：

- [AI 团队交接包](docs/handoff/README.md)：工程交接、详细任务清单、协作及验收约定。

- [docs](docs/)：启动、架构、模型、验收和已知问题。
- [Linkly复刻设计](Linkly复刻设计/README.md)：产品与技术设计、开发验收切片，以及 REA/Hopper 历史证据记录。
- [Linkly需求分析](Linkly需求分析/)：逐模块需求、界面截图及数据库结构说明/SQL（仅结构，不含运行数据库）。

历史证据中的本机路径、客户端版本和当时验收状态用于追溯，不代表新克隆环境的当前状态。原始第三方官方文档归档、含业务资料的宣讲样例及测试原件仍留在本机。当前实现与后续目标见 [产品与架构](docs/ARCHITECTURE.md)。
