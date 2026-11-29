# 已知边界与待处理项

更新日期：2026-11-29。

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
- 历史 phase06、phase06-strategy、pdf-timeout 专项脚本还引用 `.audit` 下语音/视频或旧 PDF 证据，不属于新克隆即可执行的基础验收；后续需将其样本生成也迁入正式测试输入。基础 `npm test`、`npm run test:browser` 使用仓库内合成输入或运行时生成输入。
