# 映字 Windows 桌面版 0.2.0

## 启动与安装

在原工程目录中双击 **yingzi.exe** 或 **启动映字.vbs**。启动脚本优先加载 Rust 程序，缺少可执行文件时沿用旧入口。开发目录中的 `main.py` 仍可启动旧版。两个版本共用 `projects` 和 `settings.json`，请避免同时编辑同一工程。

新电脑可以选择安装包或解压便携版。安装包使用 Windows 自带的 tar，默认写入当前用户的 `%LOCALAPPDATA%\Programs\Yingzi`，并尝试创建「映字 Rust」快捷方式。便携版应解压到有写权限的目录。安装包和便携版均包含 FFmpeg，工程库、剪辑、播放、编辑和导出可独立使用。安装新副本时，原目录的工程、设置和模型不会自动复制过去。

### 准备模型

已有本项目的 .venv 和模型时可以直接复用。新环境需要 uv 或带 py 启动器的 Python 3.12。运行 `setup-inference.cmd` 将安装推理依赖、语音识别、对齐和说话人模型。可指定 `-Device cpu`。使用 `-Profile local` 还会下载本机翻译模型和 llama.cpp 的 CUDA 运行时。可先运行以下命令查看下载计划和空间估算。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\setup-inference.ps1 -PlanOnly
```

本机识别使用 Qwen3-ASR-1.7B，时间对齐使用 Qwen3-ForcedAligner-0.6B。在线识别仍需本机人声检测和对齐组件。运行时只有本机模型推理调用 Python。安装时另复用项目原有的模型下载工具。语音模型及推理库没有打入安装包。

### 连续处理和内存

同一窗口的队列、重新识别和后续工程共用推理进程。提取音频时同步预热人声检测模型。本机识别和对齐按需加载，自动模式下每批最多 4 段。推理时会预读下一批音频，显存充足时还会在独立 CUDA 流上对齐上一批。片段沿用原始序号写入检查点，推测执行的对齐结果会逐段校验，未通过的片段留到对齐阶段重试。

本机识别在 CUDA 上默认对需要补齐长度的批次启用 CUDA Graph。首次遇到一种批量大小时会记录单步解码操作，后续批次可复用。单段、编码后等长的片段、较长的提示词或显存紧张时仍走原解码器。如果静态缓存放不下完整结果，会用原解码器重新识别整批，保留原有的 512 个新词元上限。推理进程最多保留两种批量大小的计算图，显存紧张时会先尝试释放这些缓存。CPU、在线识别和时间对齐沿用原模型调用。

自动模式会根据当前可用显存缩小批次、推迟对齐或释放闲置模型。单段仍遇到显存不足会改用 CPU。明确选择 CPU 时不会在 GPU 上加载识别和对齐权重。长时间连续处理时显存占用可能高于旧版。空闲约 3 分钟后自动关闭推理进程，也可在「设置 → 本机模型」点击「释放推理内存」。开始本机翻译前会为翻译模型释放推理进程。

## 操作

- 在工程库选择视频或音频，多文件拖入会进入批量队列。队列按文件依次处理，使用独立参数，每个工程单独保存。队列列表只保留到退出程序，已创建的工程可以从工程库继续。
- 在「选视频、生成字幕」中设置原声语言、翻译方式、音轨、提示词及分段规则。折叠的高级设置里可选本机或在线识别。在线服务可能收费，语音识别会发送语音片段和提示词，翻译及校对会发送文字和上下文。服务设置中输入单价后，状态栏显示当次任务的估算，失败请求产生的费用不计入。
- 在「检查字幕」中单击定位，双击编辑。空格播放，Alt 加上下键切换字幕，Ctrl+S 保存，Ctrl+Enter 校对后前进。Ctrl+F 搜索，Ctrl+H 查找替换，Ctrl+Z 与 Ctrl+Y 撤销和重做。右键可重识别、重译、AI 校对或切片。Shift 连选，Ctrl 多选。
- 「更多修改工具」中可以重新分段、合并或拆分。修改原文会清除该条未经同步修改的旧译文。重分段按规范化文字范围匹配，保留边界未变的手工时间、翻译、说话人及校对标记。边界变化的条目需要复核，提交前可检查差异。右栏最后一个折叠项提供连续校对及说话人分组，结果可人工命名和修正。
- 「保存成品」可选 SRT、VTT、ASS 或烧录字幕的 MP4。画面拖动调整位置，编辑器预览使用近似字体和样式，最终排版以 libass 输出为准。快速切片支持 MP4、WAV、MP3、M4A 和 FLAC，可附带从零计时的 SRT。选择格式取决于媒体轨道。
- 「更多」可查看历史版本、缓存及重新关联媒体。移出的缓存保存在 `projects/.trash-cache`，仍占用磁盘空间。工程回收站不删除外部原媒体。

## 保存与恢复

Rust 读写 v1 格式的 .yingziproj。说话人保存在 editor.rust_speakers。旧版重新保存时可能丢弃 Rust 扩展字段。外部工程导入后会在工程库创建副本。历史版本按工程保留最近 30 份。旧版只读取 JSON 检查点，异常中断后推荐先用 Rust 版恢复 SQLite 中尚未写入 JSON 的片段。

识别及对齐按段写入工作目录的 `.pipeline/segments.sqlite3`，阶段边界另存 state.json。恢复校验媒体路径、大小、修改时间、音轨、语言、提示词及模型。使用「继续上次处理」复用匹配片段。「重新生成」会开启新的工作目录，选择在线服务时可能再次收费。原媒体暂时不可用时，匹配的缓存 WAV 可用于校对，原视频导出需要重新关联媒体。

取消运行中的推理会关闭当前进程，下一次任务重新启动。已经写入检查点的结果可恢复，尚未返回的批次需要重算。

## 从源码构建

在 Windows x64 使用 Rust stable。需要支持 libass 的 `runtime-native/ffmpeg.exe` 或已安装 imageio-ffmpeg 的项目 .venv。GNU 工具链可设置环境变量 MINGW_BIN 指向包含 windres 的工具目录，以写入资源图标。构建脚本优先使用工程目录 .cache 下的 Rust 工具链，其次使用 PATH。

```powershell
.\tools\build-native.ps1 -Package
cargo fmt --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo test --release --locked
cargo test --release --locked -- --include-ignored --test-threads=1 --nocapture
```

最后一条命令需本机模型及测试音频，也会只读检查工程库的已完成缓存。本机测速另可单独执行 `cargo test --release --locked local_benchmark -- --ignored --nocapture --test-threads=1`。默认需要 `tests/fixtures/chinese.wav` 和 `tests/fixtures/english.wav`。也可将 `YINGZI_BENCH` 设为 `media`，将 `YINGZI_BENCH_MEDIA` 设为本地音视频文件的完整路径，单独测试自己的素材。每次都使用新建的临时工程。

设置环境变量 `YINGZI_METRICS=1` 可记录推理设备、每批数目、解码路径和峰值显存分配。诊断时用 `YINGZI_CUDA_GRAPH=0` 关闭计算图，用 `YINGZI_BATCH_SIZE=1` 禁用批量，用 `YINGZI_PIPELINE=0` 禁用预读和跨批并行。请在启动程序前设置。网络测试使用本机回环模拟服务及测试密钥。通过 `yingzi.exe --preview 路径.png editor normal` 可在临时目录渲染演示工程。页面参数可选 home、generate、editor、edit、export、clip、settings 和 queue。最后一个参数选择 normal 或 small。

### 组件分工

| 文件 | 职责 |
| --- | --- |
| src/main.rs、ui.rs、panels.rs、studio.rs | eframe 桌面界面、编辑状态、后台任务和保存 |
| src/doc.rs、timeline.rs、formats.rs | 工程、校验、断句、调整和字幕格式 |
| src/media.rs、strip.rs | FFmpeg 编解码、播放、波形和缩略图 |
| src/pipeline.rs、api.rs | 分段恢复、模型调度、网络接口、用量及 Windows DPAPI 密钥存储 |
| src/inference.rs | 常驻推理进程、请求、取消及空闲回收 |
| tools/inference.py | 本机模型推理、批量输入、CUDA 流和显存调度 |
| tools/cuda_decode.py | Qwen3-ASR 在 CUDA 上的单步贪心解码和计算图复用 |
| tools/installer.rs、build-native.ps1 | 安装器及按文件清单构建便携包 |

本机打包使用 imageio-ffmpeg 0.6.0 提供的 FFmpeg 7.1 essentials（Gyan 构建）。许可证信息随 runtime-native 目录提供，可执行 `ffmpeg.exe -L` 查看。上游项目见 [FFmpeg](https://ffmpeg.org/)、[Gyan 构建](https://www.gyan.dev/ffmpeg/builds/) 和 [imageio-ffmpeg](https://github.com/imageio/imageio-ffmpeg)。此构建供本机验证，公开分发前须核对所含二进制的许可及对应源码。
