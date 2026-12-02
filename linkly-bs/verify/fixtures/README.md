# 专项验收的可再生合成样本

本目录只放产品样本，不含用户资料、真实媒体、语音、账号或运行数据。phase06、phase06-strategy、pdf-timeout 与 Rust 测试统一从这里取样本，**不读取 `.audit` 下的任何私人材料**。

## 提交的文件

- `short-native.pdf`：单页原生文字 `pdfindextoken`，验证补充 OCR 时仍保留稀疏原生文字。
- `mixed-scanned-native.pdf`：第 1 页整页图像加 OCR 标记 `SCANNED ORCHID 73429`，第 2 页原生文字 `NATIVE TEXT PEACH 58273 SECTION`。用于逐页缓存、OCR、供电策略和重启页序。
- `synthetic-media.mjs`：生成器。两个 PDF 都由它写出；媒体样本在运行时合成。

两个 PDF 都是未压缩的纯文本 PDF，生成结果**逐字节稳定**，不嵌入字体（只用 PDF 标准 14 字体里的 Helvetica），所以任何平台都能复现，也能在浏览器和 Poppler 中正常显示。

## 生成前提

| 用途 | 工具 | 说明 |
| --- | --- | --- |
| 所有 PDF 文本专项 | Poppler：`pdftotext`、`pdfinfo`、`pdftoppm`、`pdfunite` | macOS `brew install poppler`；Ubuntu `apt-get install poppler-utils` |
| OCR 专项与 Rust OCR 测试 | Tesseract 及 `chi_sim`、`eng` 语言包 | `tesseract --list-langs` 需同时包含两种语言 |
| 扫描页与媒体样本 | ffmpeg | macOS `brew install ffmpeg`；Ubuntu `apt-get install ffmpeg`。扫描页只用 ffmpeg 自带的 lavfi 与 mjpeg，不需要字体、`drawtext`、ImageMagick 或 PIL |

缺少工具时脚本会直接报出缺失的命令和本文档位置，不会悄悄退回私人样本。

## 样本如何再生

~~~sh
# 文本 PDF（逐字节一致，可用于核对与重新生成）
node -e "import('./linkly-bs/verify/fixtures/synthetic-media.mjs').then(m => m.writeCommittedPdfs('linkly-bs/verify/fixtures'))"
node --test linkly-bs/verify/fixtures/committed.test.mjs   # 已提交样本与生成器是否一致

# 混合扫描与原生页、静音视频、正弦音轨、内嵌字幕，全部写进临时目录
node -e "
import('./linkly-bs/verify/fixtures/synthetic-media.mjs').then(async m => {
  const { mkdtemp, writeFile } = await import('node:fs/promises')
  const { join } = await import('node:path'); const { tmpdir } = await import('node:os')
  const dir = await mkdtemp(join(tmpdir(), 'linkly-samples-'))
  await writeFile(join(dir, 'mixed.pdf'), m.mixedScannedNativePdf())
  await writeFile(join(dir, 'silent.mp4'), m.silentVideo())
  await writeFile(join(dir, 'audio.wav'), m.syntheticWav())
  console.log(dir)
})"
~~~

媒体样本（静音 MP4、正弦 WAV、内嵌字幕 MP4）由 ffmpeg 合成，字节随 ffmpeg 版本变化，因此专项只固定可观察形状（流类型、时长、大小上限），不比对哈希；PDF 则同时固定内容与哈希。

## 扫描页边界

第 1 页整页图像里只有一条实心墨条，没有任何字符或真实扫描件片段。ffmpeg 官方构建通常**不带** `drawtext`，所以这里不渲染文字：本机 OCR 可能在该页返回空文本，这属于预期结果。专项验收因此不把“OCR 识别出某个词”当作判定条件，而是检查：

- 页面方法确实为 `ocr`（`extraction_pages.method`），`ocr_count` 正确；
- 第 2 页原生文字在正文中稳定可读、可检索；
- 关闭 OCR 时扫描页给出 `OCR_DISABLED` 的部分正文，重新开启后自动补齐；
- 超页数、缺工具、电源暂停等状态码与恢复路径。

需要真实 OCR 文字的情形（例如 C07 的扫描 PDF 专项）应使用带字形的独立样本或在装有 `drawtext` 的 ffmpeg 上另行生成，并在结论中注明前提。

## 清理规则

- 所有专项脚本只写系统临时目录（`linkly-bs/.audit/<阶段>-evidence/result.json` 仅保留脱敏结论与截图），结束时删除临时样本目录。
- 失败时保留临时目录并在结果里写出路径，用于复核；复核完由执行者自行删除，不要提交。
- 不要把真实 PDF、录音、视频、数据库或模型复制进本目录或 `.audit`；仓库检查（`npm run check`）会拒绝 `data/`、`.audit/`、模型与密钥文件。