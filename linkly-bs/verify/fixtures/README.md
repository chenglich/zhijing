# 可提交的合成 PDF 样本

这些文件仅含固定测试词，不含用户资料、脚本或附件。

- `short-native.pdf`：单页原生文字 `pdfindextoken`，验证 OCR 替换仍保留稀疏原生文字。
- `mixed-scanned-native.pdf`：第一页是图片文字 `SCANNED ORCHID 73429`，第二页是原生文字 `NATIVE TEXT PEACH 58273 SECTION`；验证逐页缓存、OCR、供电策略和重启顺序。

PDF 已人工检查文本和第一页图像。运行相关 Rust 测试需要 Poppler 与 Tesseract 的 chi_sim、eng 语言包（见根 README）。样本属于测试输入，不能继续放在忽略的本机 `.audit` 目录内。
