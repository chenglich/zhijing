# 团队开发准备验收

日期：2026-11-29。环境：macOS / Apple Silicon，Node 24.22.3、Rust 1.100.0。

## 本机已通过

- 在 `/private/tmp/zhijing-team-rehearsal` 新克隆，不带 node_modules、target、模型和原数据库，执行 `npm ci`、`npm run setup`、`npm run build` 成功。
- 从新克隆 `npm start`（测试覆盖端口17864），真实浏览器显示首页，索引状态 API 返回 JSON 与空数据，未下载模型。验收后停止临时服务。
- 原工作区 `npm run dev` 同时启动回环3000与17862，浏览器 GET 索引状态和 POST 搜索均返回200；Ctrl+C后两端口释放。修复了原开发代理的前缀匹配。
- `npm run check`：Nuxt UI规范、前端类型和仓库内容检查通过。
- `npm run build`：前端静态构建和Rust编译通过。
- `npm test`：模型下载器合成HTTP测试通过；Rust 86通过、1个真实模型专项忽略。
- `LINKLY_VERIFY_CHANNEL=chromium npm run test:browser`：真实 Chromium 全流程通过。覆盖文件名先于正文可搜、MD/TXT正文搜索阅读、修改后旧词消失、重启持久化，以及PDF/Office、笔记、资料库、Agent授权、隐私与CLI/MCP回归。
- 模型/数据/环境文件的 check-ignore 和跟踪文件扫描通过。权重没有进入任一提交。

## 首次远端检查发现并修复

GitHub Ubuntu 首次运行中，安装、构建和检查通过；3个Rust PDF测试失败，原因是历史样本藏在未提交的 `.audit`。已人工核验两个PDF只含固定测试词，放入 `verify/fixtures` 并将Rust测试改为正式路径。远端后续结果见仓库 Actions，不以本机成功替代Linux结果。

## 未验证与遗留

真实大模型下载/导入和推理质量、本机模型新增启动入口、SenseVoice完整安装推理、原生Windows及麒麟目标CPU未在本轮验收。下载器的缓存复用、大小/SHA-256校验、失败不覆盖正式文件由合成HTTP测试验证。依赖审计及历史专项样本边界见 `KNOWN-ISSUES.md`。
