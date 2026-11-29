# 模型获取、配置和离线协作

基础开发无须模型。模型权重始终保存在仓库忽略的 `models/`；Ollama导入缓存保存在 `.local/ollama-*/`，语音Python环境在 `linkly-bs/data/asr-runtime/`。这些目录都不能提交。

## 固定清单

| 类别 | 版本与文件 | 约下载量 | 上游 |
|---|---|---|---|
| embedding | Qwen3-Embedding-0.6B，Q8_0 GGUF | 610 MiB | [Qwen官方](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF) |
| generation | Qwen3-0.6B，Q8_0 GGUF | 610 MiB | [Qwen官方](https://huggingface.co/Qwen/Qwen3-0.6B-GGUF) |
| sensevoice | 2024-07-17导出，INT8 ONNX + tokens + LICENSE | 229 MiB | [sherpa-onnx上游导出](https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17) |

实际字节数、不可变上游提交号及每个文件的SHA-256见 `scripts/model-manifest.json`。Qwen仓库标注Apache-2.0；SenseVoice导出附带的LICENSE指向上游许可，下载时一并保留。

```sh
npm run models -- fetch embedding
npm run models -- fetch generation
npm run models -- fetch sensevoice
npm run models -- verify all
```

只用全文检索时不运行以上命令。清单工具不会安装引擎或在启动应用时自动下载权重。网络失败时重新执行，已完成且通过SHA校验的文件会复用；未完成文件不会冒充正式模型。当前下载器重试失败文件时重新下载，不承诺大文件断点续传。

## Ollama

安装Ollama引擎后运行 `npm run models:serve`，或 `npm run models -- serve embedding`。工具先验证文件、检查端口归属，再用本地GGUF创建清单中的模型名。

默认在Modelfile中设置 `num_gpu 0`，两类推理独立监听回环11439/11440。`--gpu` 只表示交给Ollama自动选择设备，不承诺具体加速效果。不能接管同端口已有服务；已有服务可直接在页面配置，只要其协议、模型及能力匹配。

生成模型为0.6B小模型，用于基础联调。工具调用、引用、长文提炼与夜间反思质量应分别验收；模型下载成功不代表业务质量通过。模型改变时需重新检查能力和向量覆盖，不混用不同向量空间。

## 语音与OCR

`npm run setup:asr` 创建项目隔离环境；若没有 `python3.11`，先设置 `ZHIJING_PYTHON` 为已安装的Python 3.11+解释器。语音模型默认 `models/sensevoice/`；可通过 `.env.local` 的 `LINKLY_ASR_MODEL_DIR` 指向个人已有模型，但该路径不能写进提交。

OCR语言模型由操作系统的Tesseract包管理，必须有 `chi_sim` 和 `eng`。PDF转换需要Poppler，音视频预处理需要FFmpeg/ffprobe。安装命令在根目录README。引擎缺失与模型缺失是不同状态，页面检查会实际加载模型。

## 内网或离线场景

在能访问上游的机器下载后，复制 `models/embedding/`、`models/generation/`、`models/sensevoice/` 及其配套文件到目标机器的同名目录，再运行 `verify`。权重可以经团队文件存储分发，不进入Git或Git LFS。

同时准备目标系统架构对应的Node、Rust编译依赖、Ollama、Tesseract/Poppler/FFmpeg、Python wheel包和npm/crates缓存。macOS/arm64安装结果不能直接当成Linux/x86_64离线包；不支持AVX2/FMA的办公CPU尤其需要实机确认。本仓库提供可复现的本地开发入口，不声称已交付完整跨硬件离线安装包。
