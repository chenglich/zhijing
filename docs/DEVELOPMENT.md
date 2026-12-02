# 开发与验证补充

## 首次安装和日常运行

在根目录执行 `npm ci && npm run setup`；随后运行 `npm run dev`。这是Nuxt热更新开发模式，浏览器端口3000、Rust端口17862。安装完成后可在无模型情况下开发。

`.env.local` 由根目录npm脚本读取。数据路径按仓库根目录解析，默认 `.local/data`。直接执行Rust二进制会使用它自己的历史默认值，建议团队统一使用根目录入口。显式外部数据目录由个人负责，不加入Git。

单端口模式执行 `npm run build && npm start`。不需要开Nuxt服务；前端静态文件由Rust提供。打包目录与模型缓存都属于生成物。

## 浏览器测试

```sh
npx playwright install chromium
npm run test:browser
```

测试使用合成文档、独立端口及临时数据库，不使用开发数据。原先依赖某台机器 `/private/tmp` 下Playwright安装的脚本，现统一默认解析仓库依赖。`LINKLY_VERIFY_DEPS` 仅作为已有测试环境的显式兼容覆盖。

完整前端组件回归为 `npm run test:ui`，按顺序运行基础、首页、Agent、解析、UI及策略测试。专项可直接执行 `node linkly-bs/verify/phase01.mjs`、`phase05.mjs`、`phase06.mjs` 等。

基础浏览器覆盖还涉及图片/Office/PDF。应安装git、zip、Poppler及Tesseract语言包。媒体专项需FFmpeg，真实模型专项需独立本机模型端点和权重。不同测试使用不同HTTP端口不等于隔离共享Ollama；策略观察与其他推理应串行。

phase06、phase06-strategy、pdf-timeout 的样本全部在运行时由 `linkly-bs/verify/fixtures/synthetic-media.mjs` 生成，写入系统临时目录并在结束时删除，**不再依赖 `.audit` 下的私人材料**。已提交的两个 PDF 可用以下命令核对或重新生成，样本说明、工具前提和清理规则见 [fixtures/README](../linkly-bs/verify/fixtures/README.md)。

```sh
node -e "import('./linkly-bs/verify/fixtures/synthetic-media.mjs').then(m => m.writeCommittedPdfs('linkly-bs/verify/fixtures'))"
node --test linkly-bs/verify/fixtures/committed.test.mjs
```

这些专项仍需要模型权重和 Ollama 端点才能跑完真实推理用例；无模型环境会在相应用例处停下，属于“需前提的专项”，不要记作基础验收通过。Rust PDF 测试使用系统临时目录，若 `TMPDIR` 不可写（部分沙箱）需显式指向可写目录再执行 `cargo test`。

`phase07.mjs` 包含模拟提供者与真实生成模型两类检查，应分别报告；无生成模型时不要把协议结果记作真实模型通过。测试报告生成在忽略的 `.audit/`。

## CI

提交和PR触发基础质量检查、无模型Rust行为测试、静态构建和合成样本浏览器测试。CI安装的是浏览器及OCR/PDF工具，不自动拉取GGUF/ONNX。模型与目标硬件质量另行执行。

CI工作流文件只授予读取仓库权限，不使用开发者个人令牌。仓库管理者可按团队政策为main设置PR审阅和必需检查；本次初始化不会擅自修改仓库权限、保护规则或团队成员。

## 常见问题

- **端口占用**：停止自己启动的进程，或在 `.env.local` 修改前后端端口；不要终止不明进程。
- **页面可开但API失败**：检查Rust终端，确认从3000开发入口访问，并使用根脚本启动；不能将API代理改为任意来源许可。
- **模型未配置**：这是可选能力，先完成基本开发；需要时下载对应清单并开启独立推理终端。
- **模型校验失败**：不导入不匹配的文件；按清单固定版本重新获取，或在审阅后更新清单。
- **语音引擎缺失**：安装隔离Python环境；模型目录有文件不等于引擎已安装。
- **本地系统和CI不同**：记录OS、架构、Node/Rust/模型版本；不要将某个平台成功推断为所有平台支持。
