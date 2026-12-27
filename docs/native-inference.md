# 映字原生推理

将 Windows x64 便携包解压至可写目录，双击 **yingzi.exe**。也可运行安装器。程序包含 FFmpeg、Rust 推理进程、C++ 推理库、LibTorch、ONNX Runtime 和 Silero VAD。CPU 版不需要显卡，建议预留至少 12 GB 可用内存。CUDA 版支持 CPU 回退，GPU 路径需要支持 CUDA 12.8 和 BF16 的 NVIDIA 显卡及驱动。运行便携包无需安装 CUDA Toolkit。缺少 MSVC 运行库时请安装微软 Visual C++ x64 Redistributable。

1. 在「管理模型」下载识别和对齐模型，或双击 setup-inference.cmd。已有模型时，保留程序旁的 models/Qwen3-ASR-1.7B 和 models/Qwen3-ForcedAligner-0.6B 两个完整目录，包括权重、配置文件和词表。
2. 打开媒体，在生成页选择语言、设备和翻译方式。生成后用「保存成品」导出字幕。说话人模型、翻译模型和翻译运行库可在模型管理中下载。
3. 升级时关闭窗口后覆盖程序文件，沿用工程、模型和设置。旧引擎选择已失效。生成完成的字幕可以继续编辑，旧引擎未完成的工程需重新生成。使用付费接口时请注意重新生成会重新发送识别请求。

## 运行路径和限制

- Rust 独立进程读取单声道 16 kHz WAV，负责 Silero 分段、Qwen 字节级 BPE、对齐单元、时间戳修正和说话人聚类。C++ 通过 ONNX Runtime 调用 Silero 和可选的声纹模型，使用 LibTorch 直接读取模型权重，运行音频编码、文本解码和对齐。未引入 TensorRT 或量化权重。
- GPU 使用 BF16，CPU 使用 FP32。识别最多四条一批。没有可用显卡或在对齐时，含有超过 16 秒片段的批次最多两条。显存不足时先释放另一个模型，再把批次减半，单条仍不足才回退到 CPU。CUDA Graph 仅用于有左填充且长度合适的批次。图不可用或生成长度超过缓存时重新走普通解码。
- 原生版暂按字符处理日文汉字与假名，韩文按空格拆分，和旧版的分词器不同。超长录音超过 2500 个说话人片段时使用有界内存的聚类。识别文字、说话人编号和时间戳都可能与原版不同，重要字幕应复核。
- 模型管理支持下载和断点续传。如需访问 Hugging Face 的授权模型，可在启动前配置 HF_TOKEN。模型下载、在线识别和翻译需要网络，已有模型时本机识别可离线运行。

## 源码构建和复测

在 x64 MSVC 开发者 PowerShell 下使用 Rust stable 和 Windows SDK。CUDA 构建另需 CUDA Toolkit 12.8。构建时获取 [LibTorch 2.8.0](https://docs.pytorch.org/cppdocs/installing.html)、[ONNX Runtime 1.22.1](https://github.com/microsoft/onnxruntime/releases/tag/v1.22.1)、[Silero VAD 6.2.1](https://github.com/snakers4/silero-vad/tree/v6.2.1)、FFmpeg 及 JSON 头文件。版本和 SHA-256 固定在 tools/native-deps.ps1。CPU 构建将下方 cuda 换为 cpu 即可。

~~~powershell
.\tools\build-native.ps1 -Device cuda -Package
$env:YINGZI_BENCH = 'short short repeat mix media ja'
$env:YINGZI_BENCH_MEDIA = 'D:\样本\视频.mp4'
$env:YINGZI_METRICS = '1'
cargo test --release --locked --bin yingzi local_benchmark -- --ignored --nocapture --test-threads=1
~~~

short、repeat、mix 和 ja 使用本机 tests/fixtures 下的测试素材。YINGZI_BENCH_DUMP 指向独立目录时，会在本机额外保存对照用的工程缓存和字幕。设置 YINGZI_NATIVE_EAGER=1 可禁用原生 CUDA Graph。不要提交个人测试素材、完整识别记录和运行库。

构建生成的压缩包供本地验证。对外分发时请先核对各组件及模型的授权、附带声明和再分发范围。
