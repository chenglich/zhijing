# 已知边界与待处理项

更新日期：2026-12-02。

## 前端间接依赖审计

本轮使用锁文件执行 npm ci 后，npm audit 报告 7 个依赖条目（1 low、6 moderate），对应以下两类上游公告，其余条目是依赖链传播：

- esbuild：Windows 开发服务器任意文件读取，影响 `>=0.27.3 <0.28.1`，参见 https://github.com/advisories/GHSA-g7r4-m6w7-qqqr 。本轮未验收原生 Windows 开发。
- minimatch：globparts 放大可能导致拒绝服务，影响 `>=7.0.0 <11.0.1`，参见 https://github.com/advisories/GHSA-g3hv-75wg-m249 。经 archiver / Nitro / Nuxt 间接引入。

本轮保留现有 Nuxt 版本和锁文件，没有执行 audit fix --force。建议后续独立升级依赖并完成 Nuxt UI、类型、构建、浏览器及开发代理回归。当前 CI 的通过不代表 npm audit 零告警。

## 验证范围

- 真实模型权重未在本轮重新完整下载，不将下载器合成样本测试记作真实模型质量验收。
- 新增 Ollama 启动入口与 SenseVoice 安装入口仍需在成员目标机器上完成实际模型推理检查；可先用无模型模式开发。
- 原生 Windows、麒麟与无 AVX2 目标 CPU 尚未完成此次启动流程的兼容验收。WSL2 是 Windows 推荐开发方式。
- 仓库包含已授权的 `docs/`、`Linkly复刻设计/`、`Linkly需求分析/` 文档及需求截图；不包含原客户端、原运行数据库、测试原件、官方文档归档及宣讲材料。历史 REA 记录里的本机路径仅用于证据追溯。
- main 分支保护、团队成员及审阅权限由仓库负责人按团队政策设置，本轮没有修改。
- phase06、phase06-strategy、pdf-timeout 与 Rust PDF 测试的样本已统一改为可再生产品：PDF 由 `linkly-bs/verify/fixtures/synthetic-media.mjs` 生成并在提交前逐字节固定，媒体在运行时由 ffmpeg 合成，脚本不再读取 `.audit`。这些专项因此不再依赖私人材料，但仍需本机安装 Poppler、Tesseract（`chi_sim`、`eng`）与 FFmpeg，且真实模型相关用例（ASR、向量、生成）仍需模型权重与共享 Ollama 端点，属于“需前提的专项”而非基础验收。前提与清理规则见 `linkly-bs/verify/fixtures/README.md`。
- 扫描页合成样本（`mixed-scanned-native.pdf` 第 1 页）用内嵌的 Inter 字体（SIL OFL）在纯 JavaScript 中渲染，只含固定测试词，不含任何真实扫描件片段；OCR 词表与位置与历史样本一致。生成器对布局、字体和编码做逐字节固定，但 JPEG 部分由本机 ffmpeg 编码，不同 ffmpeg 版本会得到不同字节，专项按“页面方法 + 可观察结果”判定，不比对媒体哈希。
- `cargo test` 的 PDF 用例依赖系统临时目录可写（`tempfile`）。在把 `TMPDIR` 指向沙箱不可写目录的环境中运行时会报 `OCR_FAILED`，这不是样本问题；请用 `TMPDIR=<可写目录> cargo test` 复跑。
