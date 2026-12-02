# 专项验收的可再生合成样本

本目录只放产品样本，不含用户资料、真实媒体、真实录音、账号或运行数据。phase06、phase06-strategy、pdf-timeout 与 Rust 测试统一从这里取样本，**不读取 `.audit` 下的任何私人材料**。

## 提交的文件

| 文件 | 内容 | 字节是否固定 |
| --- | --- | --- |
| `short-native.pdf` | 单页原生文字 `pdfindextoken` | 固定，逐字节可比 |
| `mixed-scanned-native.pdf` | 第 1 页整页图像加测试词 `SCANNED ORCHID 73429`，第 2 页原生文字 `NATIVE TEXT PEACH 58273 SECTION` | 见下方“字节稳定性” |
| `synthetic-media.mjs` | 生成器。两个 PDF 由它写出；语音、视频、字幕在运行时合成 | — |
| `font-raster.mjs`、`inter-font.mjs`、`FONT-LICENSE.txt` | 扫描页字形渲染与内嵌 Inter 字体（SIL OFL 1.1） | 固定 |

### 字节稳定性

- **`short-native.pdf`**：完全未压缩的文本 PDF，不嵌入字体（只用 PDF 标准 14 字体里的 Helvetica）。`committed.test.mjs` 要求它与生成器输出**逐字节相等**，任何平台都成立。
- **`mixed-scanned-native.pdf`**：PDF 结构、页面对象、文本流与 xref 由生成器逐字节固定，但第 1 页的图像是 **JPEG**，由本机 ffmpeg 编码。同一 ffmpeg 版本输出稳定，不同版本或不同编译选项可能给出不同字节。因此该项只能保证“本机工具版本内可比”，**不宣称跨平台逐字节一致**；验证时以 `verification.sha256` 与 `pdfinfo`/`pdftotext` 的可观察结果为准。

当前验证所用的工具版本记录在各专项 `result.json` 的 `environment` 里：macOS arm64、FFmpeg 8.1.2、Poppler 25.09.1、Tesseract 已装 `chi_sim`+`eng`、Node 24.22.3。

## 扫描页边界

第 1 页是**整页图像**，页面里没有文字层：文字被渲染成像素，所以 `pdftotext` 对它返回空，只有 OCR 才能读出内容。字形来自内嵌 Inter 字体，由 `font-raster.mjs` 在纯 JavaScript 中栅格化，不依赖本机字体、`drawtext`、PIL 或 ImageMagick。

专项因此**确实**会检查 OCR 后的词（`ORCHID`），并且要求：

- 页面方法确实为 `ocr`（`extraction_pages.method`），`ocr_count` 正确；
- 第 2 页原生文字在正文中稳定可读、可检索；
- 关闭 OCR 时扫描页给出 `OCR_DISABLED` 的部分正文，重新开启后自动补齐；
- 超页数、缺工具、电源暂停等状态码与恢复路径。

## 语音样本（真实 ASR）

`SPEECH.sentence` 是固定句子 `人工智能正在改变人们的工作方式。今天的天气很好。`，由 **Piper** 离线 TTS 合成中文语音，输入给真实 SenseVoice 做转写。专项断言转写结果包含 `SPEECH.phrases`（`人工智能`、`今天的天气很好`），允许标点与空白差异。这一断言来自真实识别，**不使用正弦波或巧合幻觉**。

| 项 | 值 |
| --- | --- |
| TTS | `piper-tts`（验证版本 1.8.0，要求 `>=1.5,<2`；该 voice 的模型卡要求 Piper 1.5+） |
| 语音 | `zh_CN-chaowen-medium`，训练数据 CC0（[voice-datasets](https://github.com/OHF-Voice/voice-datasets)），模型卡见 [piper-voices](https://huggingface.co/rhasspy/piper-voices) |
| 模型 SHA-256 | `83a5268616ad0aa2d3e2b67158824b5e23b24e0973473ce28859c059457b824e` |
| ASR | `sherpa-onnx==1.12.40` + `numpy==2.3.5`，权重按 `scripts/model-manifest.json` 校验下载 |

Piper 是神经网络 TTS，同一句话在不同运行间**不是**逐字节一致，所以语音样本只断言可观察内容（转写文本与时长范围），不固定音频哈希。

语音不是纯工具就能生成的：需要 Piper 运行时与 voice 文件。两者都用环境变量显式给出，脚本不猜本机路径：

~~~sh
# 1. Piper 运行时（含中文音素化依赖）
python3 -m venv /tmp/piper-tts && /tmp/piper-tts/bin/pip install 'piper-tts>=1.5,<2' unicode_rbnf g2pW sentence_stream

# 2. voice 文件（CC0；下载后核对上面的 SHA-256）
curl -LO https://huggingface.co/rhasspy/piper-voices/resolve/main/zh/zh_CN/chaowen/medium/zh_CN-chaowen-medium.onnx
curl -LO https://huggingface.co/rhasspy/piper-voices/resolve/main/zh/zh_CN/chaowen/medium/zh_CN-chaowen-medium.onnx.json
shasum -a 256 zh_CN-chaowen-medium.onnx

# 3. 提供给专项
export LINKLY_TTS_PYTHON=/tmp/piper-tts/bin/python
export LINKLY_TTS_VOICE=$PWD/zh_CN-chaowen-medium.onnx
~~~

缺少这两个变量或文件不存在时，脚本会直接报出所需变量与本文档位置。`pdf-timeout` 只验证调度与超时、不做识别断言，所以它继续使用不产生文本的正弦信号。

## 生成前提

| 用途 | 工具 | 说明 |
| --- | --- | --- |
| 所有 PDF 文本专项 | Poppler：`pdftotext`、`pdfinfo`、`pdftoppm`、`pdfunite` | macOS `brew install poppler`；Ubuntu `apt-get install poppler-utils` |
| OCR 专项与 Rust OCR 测试 | Tesseract 及 `chi_sim`、`eng` 语言包 | `tesseract --list-langs` 需同时包含两种语言 |
| 扫描页与视频样本 | ffmpeg | macOS `brew install ffmpeg`；Ubuntu `apt-get install ffmpeg` |
| 真实 ASR 用例 | Piper 运行时 + voice 文件、SenseVoice 权重、`linkly-bs/data/asr-runtime` | 见上表；`npm run models -- fetch sensevoice` |

缺少工具时脚本会直接报出缺失的命令和本文档位置，不会悄悄退回私人样本。

## 样本如何再生

~~~sh
# 文本 PDF（逐字节一致，可用于核对与重新生成）
node -e "import('./linkly-bs/verify/fixtures/synthetic-media.mjs').then(m => m.writeCommittedPdfs('linkly-bs/verify/fixtures'))"
node --test linkly-bs/verify/fixtures/committed.test.mjs   # 已提交样本与生成器是否一致

# 内嵌字幕视频、静音视频、真实语音，写进一个临时目录
node -e "
import('./linkly-bs/verify/fixtures/synthetic-media.mjs').then(async m => {
  const { mkdtemp, writeFile } = await import('node:fs/promises')
  const { join } = await import('node:path'); const { tmpdir } = await import('node:os')
  const dir = await mkdtemp(join(tmpdir(), 'linkly-samples-'))
  await writeFile(join(dir, 'mixed-scanned-native.pdf'), m.mixedScannedNativePdf())
  await writeFile(join(dir, 'silent.mp4'), m.silentVideo())
  await writeFile(join(dir, 'speech.wav'), m.speechWav()) // 需要 LINKLY_TTS_PYTHON 与 LINKLY_TTS_VOICE
  await writeFile(join(dir, 'embedded.mp4'), m.embedSubtitles(m.silentVideo(), m.srt('embeddedapricot76391')))
  console.log(dir)
})"
~~~

## 运行产物与清理规则

每个专项的读写位置不同，按下列规则处理。

| 专项 | 本次运行的样本与数据 | 成功时 | 失败时 |
| --- | --- | --- | --- |
| `phase06.mjs` | 系统临时目录 `linkly-phase06-*` 下的 `fixtures/`、`sources/`、`data/` | 删除整个临时目录 | **保留**临时目录，路径写入 `.audit/06-evidence/result.json` 的 `sample_directory`，并打印到终端 |
| `phase06-strategy.mjs` | 系统临时目录 `linkly-strategy-*` 下的 `fixtures/`、`sources/`、`data/` | 删除整个临时目录 | **保留**临时目录，路径写入 `.audit/06-strategy-evidence/result.json` 的 `sample_directory` |
| `pdf-timeout.mjs` | `.audit/pdf-timeout/<时间戳>/` 下的 `sources/`、`data/`、`host.json`、`server.log`、`observations.jsonl` | 同失败：都保留 | **保留**，路径打印到终端并写入该目录的 `result.json` |
| Rust PDF 测试 | `tempfile` 创建的系统临时目录 | 自动删除 | 由 Rust 测试框架处理 |

证据目录 `.audit/*-evidence/` 只保存脱敏结论、`result.json` 与截图，不保存真实资料。保留的失败现场由执行者复核后自行删除；**不要提交**。仓库检查（`npm run check`）会拒绝 `data/`、`.audit/`、模型与密钥文件。

真实 PDF、录音、视频、数据库或模型不得复制进本目录或 `.audit`。