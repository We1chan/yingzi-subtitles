# 映字 · 本地双语字幕工作台

映字是面向 Windows 的字幕编辑器。Rust 桌面程序负责媒体播放、工程管理、字幕校对、切片、网络请求和成品导出。[Rust / C++ 原生推理引擎](docs/native-inference.md)负责语音识别、时间对齐和说话人分析，支持 CPU 和 CUDA。

![映字字幕校对工作台](docs/rust-workbench.png)

## 开始使用

1. 在安装目录运行 **yingzi.exe**。打开音视频或已有工程，也可以把多个媒体文件拖到窗口中加入队列。
2. 初次生成字幕时可在「管理模型」下载权重，或运行 **setup-inference.cmd**。已有 Qwen 模型可直接复用。已有字幕可先载入媒体，再导入 SRT。识别、翻译和 AI 校对的在线选项需要单独配置，使用时可能产生费用。
3. 在「检查字幕」里单击定位，双击编辑。用 Ctrl+Enter 标记已校对并跳至下一条。可按文字、待翻译、质量提示和校对状态筛选。
4. 在「保存成品」导出原文、中文或双语 SRT、VTT、ASS，也可合成带字幕的 MP4。快速切片另支持 M4A、MP3、WAV 和 FLAC。

## 工程与设置

工程库位于 projects，每个工程独立保存字幕、编辑进度、历史快照和处理缓存。工程文件引用原媒体，迁移时请一并保留媒体。导入外部工程会创建副本。日常编辑自动保存，完整恢复和仅恢复字幕都可从「更多 → 历史版本」进入。

本机配置位于 settings.json。API 密钥通过 Windows DPAPI 加密并绑定服务地址。识别会发送语音片段和提示，在线翻译与校对会发送文字及上下文。使用本机模型时，推理数据留在电脑上。

## 安装与开发

- [用 MCP 调用本机转写、字幕校对和导出](docs/mcp.md) · 独立服务 `yingzi-mcp.exe`，默认优先使用可用的 GPU。
- [安装、模型管理、快捷键和源码构建](RUST.md)
- [功能迁移和兼容性验证](VALIDATION.md)
- [本机推理性能与复现方法](docs/inference-performance.md)

在 Windows x64 的 MSVC 开发者 PowerShell 中使用 Rust stable 构建。脚本会按校验值获取 LibTorch、ONNX Runtime、Silero VAD 和 FFmpeg。默认在已配置 CUDA Toolkit 的环境下构建 CUDA 版，其余环境构建 CPU 版。安装包和便携包均含原生运行库，单独下载 Qwen 权重。用户设置、媒体和工程不会打包。

~~~powershell
.\tools\build-native.ps1 -Package
~~~

## 验证素材来源

- 日语：Kotoba-Whisper v2.2 模型仓库的 `sample_audio/sample_diarization_japanese.mp3`，默认取前 16 秒合成测试视频。
- 中文：Qwen3-ASR 官方演示音频 `https://qianwen-res.oss-cn-beijing.aliyuncs.com/Qwen3-ASR-Repo/asr_zh.wav`。
- 英语：Qwen3-ASR 官方演示音频 `https://qianwen-res.oss-cn-beijing.aliyuncs.com/Qwen3-ASR-Repo/asr_en.wav`，取前 16 秒合成测试视频。

这些短片仅用于功能验证，不代表识别精度或速度基准。
