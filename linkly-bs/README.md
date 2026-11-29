# Linkly 本机工作台

> 团队开发请先阅读仓库根目录 [README](../README.md)：提供无模型启动、Nuxt热更新、固定模型下载及协作检查。以下保留工作台详细使用和底层接口说明。

浏览器通过本机 Rust 服务访问已登记的目录。SQLite 保存目录、文档状态和语义向量，Tantivy 提供全文检索。支持 Markdown、MDX、TXT、PDF、DOCX、XLSX、UTF-8 CSV、PPTX、UTF-8 HTML/HTM、EPUB、图片及音视频。DOC 和 RTF 使用 macOS 的 `textutil`。各格式提取正文供阅读，原始版式并未完整保留。

添加目录后，文件名先可搜索，正文由后台任务处理。扫描 PDF 逐页 OCR，混合 PDF 按原页序合并文字层与识别文字。音视频优先读取字幕，启用转写后才使用本机语音模型。正文与图片输入限 4 MiB，媒体输入限 64 MiB。超限文件仍可按文件名定位。

## 前端风格与组件

全部现有及后续前端统一使用Nuxt UI，视觉配置来自用户分享主题。主色orange、辅色fuchsia、中性色zinc，字体与Heroicons本地打包。主题和派生CSS由同一份数据生成，构建前自动执行UI规范检查。开发前读取 [前端规范](web/AGENTS.md)，实现和验收边界见 [迁移报告](NuxtUI迁移与验收报告.md)。

## 首页

首页展示实际目录、库与有效笔记数量，新增资料热力图、本周已记录新增和文件类型分布。旧资料没有首次发现日期时显示未知，不按升级日补造。使用统计可切换滚动7天或30天，分别显示Agent调用、成功读取文档、工作台与Agent搜索趋势和MCP运行条件。首页刷新不产生搜索事件或模型推理。

使用引导可以跳过并恢复，进度和隐藏偏好在本机服务保存。尚未实现的问答、剪藏扩展明确显示未启用。Cmd或Ctrl加0打开首页，加L打开并聚焦找资料，加B切换侧栏，加Shift与N打开笔记。编辑区保留加B的原生行为。侧栏折叠偏好保存在当前浏览器。

固定样本验收及统计口径见 [01交付与验收报告](01交付与验收报告.md)。

## 启动

在本目录运行以下命令。首次构建需要从 npm 和 crates.io 下载依赖。本机使用 Node.js 24 和 Rust 1.100 构建，前端为Nuxt4与Nuxt UI4。

```sh
npm --prefix web ci
npm --prefix web run build
cargo build --locked --manifest-path server/Cargo.toml
LINKLY_PUBLIC_DIR="$PWD/web/.output/public" \
LINKLY_DATA_DIR="$PWD/data" \
./server/target/debug/linkly-server
```

在浏览器打开 [本机工作台](http://127.0.0.1:17861)。打开「资料库 → 资料」，点击加号「添加新目录」，填写本机目录的绝对路径并保存。可组合选择资料夹和文件类型。搜索结果显示文件名或正文命中，点击结果即可查看正文。正文尚在处理时，文件名结果仍可定位资料。

按 Ctrl+C 停止服务。用相同数据目录重新启动可继续使用已登记的资料。服务仅监听 IPv4 回环地址，可通过环境变量 `LINKLY_PORT` 更改端口。请将数据目录放在资料目录之外，数据目录包含派生索引及正文副本。

图片 OCR 支持 PNG、JPEG、BMP 和 WebP。服务通过 PATH 调用 Tesseract，需安装 chi_sim 和 eng 模型。沿用每文件 4 MiB 和转换 5 秒上限。损坏图片、缺少识别组件或超时时，可按文件名定位并查看失败原因。成功但没有识别文字的图片仍可请求图片。当前阅读提供识别文字，Agent 可选择附带图片。

## 启用本机解析与语义检索

打开「索引管理 → 索引 → 管理」。保存 OCR、音频转写和视频转写开关。重新开启后，因相应能力关闭而等待的文件会重新排队。关闭开关会取消尚未提交的相关任务，已有解析正文保留。

扫描 PDF 使用 PATH 中的 `pdfinfo`、`pdftotext`、`pdftoppm` 和带 `chi_sim`、`eng` 语言包的 Tesseract。单个 PDF 输入限 4 MiB、100 页，其中最多识别 20 页扫描页。每个外部命令限 15 秒。页面结果保存在 SQLite，重启后继续处理。阅读器显示总页数、OCR 页数及部分完成原因。

语义检索使用已安装的 Ollama 和本地 GGUF。本工程不自动下载模型。已导入模型时，在本目录运行以下命令启动隔离服务。

```sh
python3 tools/local-embedding.py start
python3 tools/local-embedding.py status
```

首次导入时，向 `start` 追加 `--import-gguf` 和已有 GGUF 的绝对路径。工具使用 `data/ollama-models`，仅监听 `127.0.0.1:11439`。端口被占用时会退出，不接管已有服务。

在页面填写本机端点及模型名称，保存后点击「检查模型」。检查会实际执行推理。当前固定模型为 `linkly-qwen3-embedding:q8`，由本机已有的 Qwen3-Embedding-0.6B-Q8_0 GGUF 导入。原 GGUF 为 639150592 字节。模型加载成功后，后台逐步建立语义索引，页面显示覆盖数。

搜索将词法和语义排名按 RRF k60 合并，并保留文件名优先和显式时间排序。 页面刷新会重新检查当前资料与权限。同一问题可复用最多 32 项内存查询向量，仍核对模型身份，不缓存命中文档。固定问题的刷新不会反复进行模型推理；模型休眠后，缓存问题可继续检索，新问题按需加载模型。语义候选最低余弦相似度为 0.35，这是根据固定合成样本选择的本实现阈值，原版阈值未核实。模型无法连接时保留词法结果并显示降级状态。关闭模型后仅使用词法检索。模型身份、正文版本或隐私规则变化后会重新建立相应向量。

语音运行环境、模型路径和安装命令见 [本地语音识别](tools/本地语音识别说明.md)。转写默认关闭，单个媒体最多识别 600 秒。没有配置生成模型，页面会明确显示未配置。

## 控制后台资源

「索引管理 → 索引 → 策略」支持自动、均衡和高性能。自动根据本机键鼠空闲超过 120 秒切换高性能；未知空闲保持均衡。两种模式改变工作单元间隔，不承诺固定 CPU 占用或具体吞吐量。

开启省电模式后，电池供电或电源未知时暂停 OCR、转写和语义后台索引。文件名、基本正文、PDF 原生文字、字幕和已有索引查询继续可用。恢复插电后自动补齐等待任务，不需要重新添加来源。

空闲休眠开关控制 Ollama 的 5 分钟保留或持续保留，已加载模型也会同步新的保留策略。未加载模型不会因切换开关被唤醒。语音模型每个文件任务结束后释放，界面分别说明。主机观察、当前实际模式、暂停原因和同步失败均可查看。策略跨服务重启保留。

测试环境变量 `LINKLY_SYSTEM_STATE_FIXTURE` 用于固定样本模拟，正常启动不要设置。当前主机探测支持 macOS，其他平台显示未知。

## 管理索引

从左下角的索引按钮进入「索引管理」。在「规则」中可切换当前支持的文件类型，或添加适用于所有资料夹或单个资料夹的规则。预览显示新增排除、恢复和部分受影响路径。排除只改变索引和列表，源文件仍保存在原处。

扫描也会读取登记资料夹内按层生效的 `.ignore`，以及 Git 仓库中的 `.gitignore`。应用里显式配置的规则优先，其次是 `.ignore`，再到 `.gitignore`。直接编辑磁盘上的规则文件后，搜索与阅读会在后续扫描生效。

「高级」显示应用数据目录与磁盘占用。优化整理派生索引。完全重建需要确认，并重新提取正文，期间正文结果逐步恢复。

## 笔记

从左侧进入「笔记」。可新建、编辑、搜索和按标签筛选。保存后的笔记写入 `LINKLY_DATA_DIR/Notes/YYYY-MM`，格式为带 YAML 头的 Markdown，并进入全局搜索。创建时确定文件名，后续编辑保留路径。

如果另一个窗口或外部编辑器已修改同一笔记，保存会提示版本冲突并保留当前草稿。可查看最新正文再继续编辑。未发布的草稿保存在当前浏览器里。

## 本地知识库

打开「资料库 → 库」，新建一个库并填写标题与标识。通过「库设置」选择已登记的资料夹和笔记标签组。同组标签需全部匹配，不同标签组之间满足任意一组即可。资料夹与标签命中的文档合并显示，并按文档去重。

在库页点击「搜索库内正文」，或在「找资料」中选择知识库。手动选择资料夹和文件类型可进一步缩小范围。删除库只移除库配置。

## 授权本机 Agent

打开左下角「Agent 使用」。勾选可以访问的知识库，开启访问并保存。生成并复制令牌。界面仅在生成时显示令牌，重新生成后旧令牌立即失效。在「日志」查看最近最多 500 条搜索、阅读与笔记保存调用。日志保留时间、操作和状态，不保存搜索词、正文或令牌。

本机调用者可向 `POST /api/v1/agent/search` 发送 JSON，例如 `{"query":"会议纪要"}`。用结果的文档 ID 调用 `GET /api/v1/agent/read/{id}` 阅读。两个接口都需要 `Authorization: Bearer <令牌>`，只返回当前授权库中的资料，不返回绝对路径字段。关闭 Agent 访问可立即停用接口。此授权约束 Agent 接口。本机工作台仍面向使用同一系统账号的单用户，不提供操作系统层面的隔离。

## 使用 CLI 和 MCP

在「Agent 使用」授权要访问的知识库，启用本机访问并生成令牌。将令牌交给子进程的 `LINKLY_AGENT_TOKEN` 环境变量。默认连接 `127.0.0.1:17861`。服务使用其他端口时，同时设置 `LINKLY_PORT`。

从项目目录运行 CLI。结果以 JSON 输出。用搜索结果的 `id` 阅读资料。

```sh
node tools/linkly.mjs --help
node tools/linkly.mjs search "会议纪要" --library "项目资料"
node tools/linkly.mjs search "会议纪要" --library "项目资料" --type md,txt --limit 10
node tools/linkly.mjs search "会议纪要" --modified-after 2024-01-01 --time-sort newest
node tools/linkly.mjs search "会议纪要" --path-glob '/Archive/*.md'
node tools/linkly.mjs search "会议纪要" --scope notes --tags project,review
node tools/linkly.mjs read 123
node tools/linkly.mjs read 123 --offset 1 --limit 200
node tools/linkly.mjs list-libraries
node tools/linkly.mjs outline 123
node tools/linkly.mjs grep "验收|回归" 123 -C 3
node tools/linkly.mjs explore --library-id 7
node tools/linkly.mjs find-paths --patterns Archive,归档 --library-id 7
node tools/linkly.mjs list --scope library --library-id 7 --root-id 3 --path Archive
node tools/linkly.mjs list --scope folder --type md,txt --sort oldest
node tools/linkly.mjs list --scope folder --modified-after 2024-01-01 --modified-before 2024-02-01T00:00:00Z
node tools/linkly.mjs list --scope notes --tags project,review
node tools/linkly.mjs list --scope folder --snippet --output-format json
```

在 MCP 客户端选择 stdio。将命令设为 Node.js 24 的可执行文件路径，传入 `tools/linkly.mjs` 的绝对路径及 `mcp` 两个参数。为子进程设置与 CLI 相同的环境变量。MCP 工具列表包含阅读、搜索、文档发现和笔记保存工具。CLI 的 `find-paths` 和 `list-libraries` 分别对应 MCP 的 `find_paths` 和 `list_libraries`。

`search`、`list`、`explore` 和 `find-paths` 支持 `--library`，MCP 对应参数是 `library`。可填授权库的完整名称，或用授权库列表返回的数字 ID 构造 `local://7` 这样的标识。名称重名或被隐私遮罩时使用 `local://<id>`。也可以继续使用 `--library-id`，每次调用只接受一种库选择参数。

`search` 默认输出 Markdown。已有脚本如果解析 CLI 的搜索结果，请加 `--output-format json`。MCP 使用 `output_format` 选择文本格式，并始终保留 `structuredContent`。

CLI 和 MCP 的 `search` 默认最多返回 20 条，可用 `--limit` 或 `limit` 指定 1 至 50 条。用 CLI 的 `--type md,txt` 或 MCP 的 `doc_types` 数组按文档类型筛选。指定旧参数 `--format` 时，结果需同时满足两种类型条件。筛选和排序完成后再截取结果。

搜索支持 `--modified-after`、`--modified-before` 和 `--time-sort default|newest|oldest`。MCP 的对应参数为 `modified_after`、`modified_before` 和 `time_sort`。上下界包含端点，裸日期表示 UTC 当天零点。日期范围先收窄索引候选。时间排序对最多 10,000 条索引候选中的命中结果重排，再按 `limit` 截取。

用 CLI 的 `--path-glob` 或 MCP 的 `path_glob` 在授权索引内按路径筛选。模式区分大小写，按子串匹配。`*` 可以跨目录，`?` 匹配一个字符，反斜杠用于转义。直接复制 `find-paths` 返回的 `path_glob` 可按完整目录片段匹配。同一片段出现在多个授权来源时会一并匹配，也可以加 `--library` 缩小范围。被隐私规则遮罩的路径不参与匹配。

用 `search --scope notes` 仅搜索已授权的本机笔记。此范围忽略本机知识库选择和路径模式，仍按已配置的 Agent 授权筛选。使用 `--tags project,review` 要求笔记同时包含两个可见标签。MCP 使用 `scope` 和 `tags` 数组。标签比较忽略开头的 `#` 和 ASCII 大小写。

`explore` 按文档格式和目录汇总授权集合。`find-paths` 按目录名关键词发现相对路径。把候选的 `root_id` 和 `path` 交给 `list` 即可递归列出该目录的文档。使用 `offset` 和 `limit` 分页。文档 ID 可以直接交给 `read`。按笔记列举时，目录字段为空。Agent 发现工具使用相对路径，路径命中隐私规则时不作为目录候选返回。

列举目录或知识库时，用 CLI 的 `--type md,txt` 或 MCP 的 `doc_types: ["md", "txt"]` 筛选文档类型。默认 `recent` 从新到旧，`oldest` 从旧到新，`name` 按名称排序。`notes` 范围按创建时间排序。其余范围按文件修改时间排序。筛选和排序先于分页。图片可按 OCR 文字检索；音频和视频可按已提取字幕或转写正文检索。

目录和知识库支持修改时间上下界，两端都包含。裸日期表示 UTC 当天零点。要指定其他时刻，传入带时区的 RFC 3339 时间。MCP 对应字段为 `modified_after` 和 `modified_before`。`notes` 范围可通过 CLI 的 `--tags` 或 MCP 的 `tags` 数组筛选。笔记必须同时包含全部指定标签。比较时忽略标签开头的 `#` 和 ASCII 字母大小写。

列举目录或知识库默认输出 Markdown，摘录默认关闭。笔记默认输出 JSON，并附带摘录。已有脚本若解析目录或知识库列表的 JSON，请加 `--output-format json`。用 `--snippet` 或 `--no-snippet` 控制摘录。开启时每页最多 50 条，摘录最多 200 个字符。文件摘录来自索引正文，笔记摘录来自当前正文，两者都先遮罩再截取。MCP 的 `output_format` 只改变文本输出，`structuredContent` 始终是对象。

`list --scope notes` 的 JSON 返回每条笔记的可见 `tags`。顶层 `available_tags` 按已授权笔记中的使用频次列出最多 50 个标签，标签筛选和分页不会缩小统计范围。写入开启且全文能安全读取时，条目附带 `note_id` 和 `version`。用 `read` 取得全文后再编辑，将版本传给 `note_save` 的 `base_version`。

保存后即可在笔记列表看到当前正文摘录。索引尚未处理当前正文时，`indexed` 为 `false`，`doc_id` 为 `null`。等当前正文进入索引后，列表会返回可用于 `read` 的文档 ID。

文件列表返回修改时间、词数、字符数、行数、是否有可用大纲及关键词。词频按遮罩后正文的前 50,000 字符计算。文件正文暂不可读时，`skip_reason` 给出原因。显式指定 `--root-id` 和 `--path` 时，如果该目录直接包含已授权且可读的 README，结果会附上它的文档 ID。文件类型筛选和分页不影响这条指针。

`list-libraries` 返回已授权的库。用其中的 `id` 和 `search --library-id` 限定搜索范围。`outline` 接收最多 10 个文档 ID，提取 Markdown 和 MDX 的井号标题，返回起止行。`grep` 在单篇文档遮罩后的正文中逐行匹配 Rust 正则表达式，返回匹配数、行号和上下文。默认返回 20 条，上下文前后各 3 行。上下文每侧最多 10 行，单行文本最多返回 500 字符。用 `next_offset` 续查，或用 `--mode count` 只看总数。将命中行号传给 `read --offset` 阅读当前位置。

`explore` 的 `median_word_count` 是同一目录下可读文档词数的中位数；没有可读文档时为 `null`。词数按连续的 ASCII 字母数字串和单个汉字计量。关键词采用小写英文词及连续汉字的双字组合，返回出现次数和涉及文档数。关键词最多返回 50 项，按遮罩后的前 100 万字符统计。若超过此处理范围，`keywords_sampled` 为 `true`。

分页从第 1 行开始。传入 `offset`、`limit` 或 `column` 会启用分页。每页默认 200 行，最多 500 行，同时受 16,000 字符上限约束。用结果中 `page.next_offset` 和 `page.next_column` 作为下一次的行号与列号。两者为 `null` 时读到末尾。续读长行时，列号按遮罩后的正文字符计算。文档或隐私设置变更后，从第一页重新读取。省略三项参数时默认读取前 200 行，响应仍提供接续位置。

Markdown 和 MDX 阅读结果的 `images` 列出当前页中能关联到已授权图片索引的本地图片引用。用 `read ID --image-text none|abstract|full` 选择只返回映射、OCR 摘录或 OCR 全文。默认 `abstract`，摘录最多 200 字符。`full` 每图最多 2,000 字符，总预算 20,000 字符，超出时返回摘录及截断标记。可用图片的 `doc_id` 单独阅读。支持普通相对路径、尖括号内的空格路径、转义空格和括号，以及 UTF-8 百分号编码。编码只解码一次。支持完整引用、折叠引用和简写引用。引用定义从完整正文读取，因此可位于当前页之外。同一标识采用首个定义。当前定义需写在单行内。标签按小写和折叠空白匹配，尚未实现完整 Unicode casefold。首个定义的目标不可用时不回退到后续同名定义。

对图片文档执行 `read ID --include-image` 可取得图片。MCP 对应参数为 `include_image: true`，返回独立图片块；CLI 的 JSON 返回 `image`，包含 `mime_type`、`data` 和输出尺寸。默认不传图片，`image_info` 提供原始方向修正后的尺寸、格式和操作提示。文档内引用的图片需按各自的 `doc_id` 单独读取。

图片只在第 1 行、第 1 列返回，每次最多一张。图片依据 EXIF 修正方向，缩小到长边不超过 1568 像素、总面积不超过 115 万像素，再从像素重新编码 PNG，清除原文件元数据。支持 PNG、JPEG、BMP 和 WebP。原始文件最多 4 MiB，源尺寸各不超过 16384，源面积最多 3200 万像素。超限或损坏时不回退原文件。

返回图片前检查授权、完整 OCR 正文及标题的隐私规则，并校验本次文件字节与已识别版本的哈希。触发遮罩、版本过期或 OCR 尚未完成时不返回图片。成功识别但无文字的图片也可读取。隐私开关和目录例外沿用 Agent 设置。升级前已被记为识别失败的无文字图片需从索引管理发起重试。动画逐帧行为尚未验收。

要写笔记，先在「Agent 使用」勾选「允许保存授权库内的笔记」。笔记的新正文须匹配至少一个授权库的笔记标签组。CLI 的 `note-save` 从标准输入读取与 MCP 同结构的 JSON。

```sh
node tools/linkly.mjs note-save <<'JSON'
{"mode":"create","content":"会议纪要正文","tags":["项目"]}
JSON
```

编辑时，从完整的 `read` 结果取得 `note_id` 和 `note_version`，向 `note_save` 发送 `mode: "edit"`、`note_id`、`base_version` 和修改后的全文。收到 `NOTE_VERSION_CONFLICT` 时，重新阅读后合并修改。带遮罩或超过读取上限的笔记需要在浏览器里编辑。

Agent 笔记支持段落、加粗、删除线、有序和无序列表以及标签。常见的标题、斜体、引用、代码、链接、图片、表格、任务列表和 HTML 会触发 `NOTE_INVALID_INPUT`。用反斜杠保留字面标点，例如 `\#114`。复杂的 Markdown 嵌套仍有识别差异。

## 管理隐私防护

打开左下角「隐私数据防护」。在「设置」选择自动隐藏的内容类型，或从已登记资料夹中添加例外并保存。默认开启密钥和令牌、密码、恢复码和助记词、银行卡号、证件号五类规则。手机号和邮箱规则可以单独开启。例外适用于所选资料夹及其子目录。

自动隐藏处理 Agent 搜索摘要和阅读结果。关闭自动隐藏或设置资料夹例外后，Agent 可收到符合授权范围的原文。匹配使用内置格式规则，规则覆盖常见写法。Agent 使用本机索引召回，并在返回前按可见内容复核命中。被遮罩的敏感词不会单独构成 Agent 命中。浏览器普通阅读仍显示原文。

「事件」显示最近最多 500 次命中自动隐藏规则的调用，包含时间、操作、类型和处数。记录按 40 天保留，7 天和 30 天汇总基于完整保留期，不受列表 500 条显示上限影响。处数按摘要或阅读截取前检查的内容计算。按文件名排除疑似密码文件仍在「索引管理」配置。

## Agent 统计与接入

「Agent 使用」显示本机运行状态、24 小时/7 天/30 天调用及读取文档统计、最近文件和 AI 应用。日志可按 UTC 日期、应用名称及工具筛选，显示状态、固定错误类别、文档 ID 和耗时。日志保留 40 天。关闭「记录访问日志」后不写入新记录，既有记录在保留期内仍可查看。

CLI 可使用全局 `--json`、`--client 名称` 和 `--version`。`read`、`grep`、`outline` 可接多个 ID，也可用 `-` 从标准输入逐行接收 ID。多文档 JSON 输出为 JSON Lines。默认 `read` 显示行号、批注、引用图片的 OCR 及续读提示。显式 `--exit-code` 时，无结果返回 1、错误返回 2；省略该参数保持原有成功/失败退出约定。

MCP 默认读取初始化消息里的客户端名称，`--client` 可覆盖。接入配置可在页面展开并复制，令牌由用户在本机填写。CLI 和本机 Skills 版本取自本项目，不对应官方商业客户端版本。Skills 安装、更新和卸载只操作当前数据目录下的受管文件。自动更新只同步已安装 Skills 的本项目内置版本，不联网更新官方组件。

搜索结果保留 `id` 并增加 `doc_id` 及正文计数等元数据。`path` 为授权来源内相对路径，避免泄漏本机绝对目录。`relevance` 对正文引擎 BM25 分数使用 `score/(1+score)` 单调映射，批注独立命中没有引擎分数时为 null。该数值不宣称与原版评分相同。

## 批注读取与搜索

已支持 Markdown 旁的 `<stem>.annotations.json`，字段依据本机原版 1.5.0 的反序列化证据恢复。`read` 在第一页或指定 `--annotations-offset N` 时附带批注，每次最多 20 条且共 20000 字符。引文最多 120 字符，无法可靠定位的锚点标为 lost。普通搜索包含用户批注，`--scope annotations` 只匹配用户批注文字；文件类型、路径、时间与授权范围继续生效。

批注输入上限 4 MiB，拒绝符号链接和不支持的格式。坏旁文件不会阻断其他正文搜索，响应 `annotations_incomplete` 标记批注扫描缺口。批注搜索最多扫描 10000 个候选，该预算不裁剪正文检索候选。当前只读旁文件，剪藏编辑器属于后续交付。

## 应用会话提醒

在「隐私数据防护 → 设置」显式开启已发现会话记录的应用。默认只检查目录及文件信息，不读取会话内容。开启时从已有会话末尾建立检查点，仅检查此后的工具输出。监控支持 Codex JSONL 和 Claude 工具结果记录形状，不保存原始会话、命令输出或敏感值。

「暂停 10 分钟」只暂停应用监控，Agent 自动隐藏继续按原开关工作。暂停状态和增量游标跨重启保留。会话重命名后按文件身份接续，截断重写通过边界摘要检测。重写保留相同边界字节、升级前已轮转的旧游标，以及读取期间并发改写仍有文件系统边界限制。

声音提醒和系统通知单独配置。测试通过 `LINKLY_WATCH_FIXTURE_DIR` 使用隔离合成会话并抑制真实声音和通知，记录为 suppressed_test。系统实际展示仍受 macOS 通知权限影响，命令成功不代表用户已经看到通知。

## 浏览器验收

先按启动章节完成构建，再从本目录运行以下命令。验收通过 Playwright 启动本机 Chrome，使用独立端口和临时测试目录。PDF、忽略规则和 Office 用例分别使用本机的 `pdftotext`、`git` 和 `zip`。验收结束后会清理该目录。

```sh
npm install --prefix /tmp/linkly-bs-browser --no-audit --no-fund playwright
LINKLY_VERIFY_DEPS=/tmp/linkly-bs-browser node verify/browser.mjs
```

验收覆盖暂停正文时的文件名检索、恢复后的全文检索和阅读、文件修改后旧词退出搜索，以及服务重启后的检索和阅读。第 05 项另可运行 `node verify/cli-contract.mjs` 和 `node verify/phase05.mjs`，后者使用独立端口 17863，生成六个页面截图和实际结果到 `.audit/05-evidence`。

原版页面与功能的对照范围和后续顺序见[开发与验收计划](开发与验收计划.md)。
