# 映字 Windows 桌面版 0.2.0

## 启动与安装

在原目录双击 **yingzi.exe** 或 **启动映字.vbs**。升级时先关闭映字，将程序文件放回原目录即可沿用工程、缓存、设置和本机模型。工程库、播放、切片、编辑和导出只需桌面程序和包内的 FFmpeg。

安装器在当前用户的 %LOCALAPPDATA%\Programs\Yingzi 创建程序目录和桌面快捷方式，注册 .yingziproj 文件关联。便携版应解压至有写入权限的目录。更换安装目录不会自动搬移工程和模型。需要手动注册时可运行以下命令。

~~~powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\register_project.ps1
~~~

### 准备模型

已有本项目的 .venv 和模型时可以直接复用。双击 **setup.cmd** 可以选择仅生成原文、在线翻译或完全本地三种方案，并创建快捷方式、注册工程关联。源码目录还需要下文列出的 Rust 构建工具。

新环境需要 uv 或带 py 启动器的 Python 3.12。运行 `setup-inference.cmd` 将安装推理依赖、语音识别、对齐和说话人模型。可指定 `-Device cpu`。使用 `-Profile local` 还会下载本机翻译模型和 llama.cpp 的 CUDA 运行时。可先运行以下命令查看下载计划和空间估算。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\setup-inference.ps1 -PlanOnly
```

本机识别使用 Qwen3-ASR-1.7B，时间对齐使用 Qwen3-ForcedAligner-0.6B。在线识别仍需本机人声检测和对齐组件。运行时只有本机模型推理调用 Python。安装时另复用项目原有的模型下载工具。语音模型及推理库没有打入安装包。

本机翻译使用 GGUF 模型和 llama-server。CPU 模式使用一个请求槽并关闭 GPU 卸载。自动模式优先并行处理四条字幕，若服务启动失败会改为单路重试。两种模式都通过仅监听本机回环地址的临时服务处理文本。

### 连续处理和内存

同一窗口的队列、重新识别和后续工程共用推理进程。提取音频时同步预热人声检测模型。本机识别和对齐按需加载，自动模式下每批最多 4 段。推理时会预读下一批音频，显存充足时还会在独立 CUDA 流上对齐上一批。片段沿用原始序号写入检查点，推测执行的对齐结果会逐段校验，未通过的片段留到对齐阶段重试。

本机识别在 CUDA 上默认对需要补齐长度的批次启用 CUDA Graph。首次遇到一种批量大小时会记录单步解码操作，后续批次可复用。单段、编码后等长的片段、较长的提示词或显存紧张时仍走原解码器。如果静态缓存放不下完整结果，会用原解码器重新识别整批，保留原有的 512 个新词元上限。推理进程最多保留两种批量大小的计算图，显存紧张时会先尝试释放这些缓存。CPU、在线识别和时间对齐沿用原模型调用。

自动模式会根据当前可用显存缩小批次、推迟对齐或释放闲置模型。单段仍遇到显存不足会改用 CPU。明确选择 CPU 时不会在 GPU 上加载识别和对齐权重。长时间连续处理时显存占用会随同时驻留的模型增加。空闲约 3 分钟后自动关闭推理进程，也可在「设置 → 本机模型」点击「释放推理内存」。开始本机翻译前会为翻译模型释放推理进程。

## 操作

- 在工程库选择视频或音频，多文件拖入会进入批量队列。队列按文件依次处理，使用独立参数，每个工程单独保存。队列列表只保留到退出程序，已创建的工程可以从工程库继续。
- 在「选视频、生成字幕」中设置原声语言、翻译方式、音轨、提示词及分段规则。折叠的高级设置里可选本机或在线识别。在线服务可能收费，语音识别会发送语音片段和提示词，翻译及校对会发送文字和上下文。服务设置中输入单价后，状态栏显示当次任务的估算，失败请求产生的费用不计入。
- 工程快捷键为 Ctrl+N 新建、Ctrl+O 打开文件、Ctrl+Shift+O 导入工程、Ctrl+Shift+S 另存副本。在资源管理器中双击工程可转交已运行的窗口。
- 在「检查字幕」中单击定位，双击编辑。空格播放，Alt 加上下键切换字幕，Ctrl+S 保存，Ctrl+Enter 校对后前进。Ctrl+F 搜索，Ctrl+H 查找替换，Ctrl+Z 与 Ctrl+Y 撤销和重做。右键可重识别、重译、AI 校对或切片。Shift 连选，Ctrl 多选。
- 「更多修改工具」中可以重新分段、合并或拆分。修改原文会清除该条未经同步修改的旧译文。重分段按规范化文字范围匹配，保留边界未变的手工时间、翻译、说话人及校对标记。边界变化的条目需要复核，提交前可检查差异。右栏最后一个折叠项提供连续校对及说话人分组，结果可人工命名和修正。
- 「保存成品」可选 SRT、VTT、ASS 或烧录字幕的 MP4。画面拖动调整位置。播放和拖动时采用轻量预览，暂停后自动使用与成片相同的 libass 渲染字幕。非 16∶9 视频和特殊字体请通过短片检查最终位置。快速切片支持 MP4、WAV、MP3、M4A 和 FLAC，可附带从零计时的 SRT。选择格式取决于媒体轨道。
- 「更多」可查看历史版本、缓存及重新关联媒体。移出的缓存保存在 `projects/.trash-cache`，仍占用磁盘空间。工程回收站不删除外部原媒体。

## 保存与恢复

映字沿用 v1 格式的 .yingziproj。说话人保存在 editor.rust_speakers。外部工程导入后会在工程库创建独立副本。再次导入内容未变的同一文件会回到已有副本。外部原媒体保留在原位置。可从「更多 → 历史版本」比较当前工程和最近 30 份快照，选择仅恢复字幕或恢复整个工程。恢复前保存当前版本，媒体和缓存仅恢复路径。

识别及对齐按段写入工作目录的 `.pipeline/segments.sqlite3`，阶段边界另存 state.json。恢复校验媒体路径、大小、修改时间、音轨、语言、提示词及模型。使用「继续上次处理」复用匹配片段。「重新生成」会开启新的工作目录，选择在线服务时可能再次收费。原媒体暂时不可用时，匹配的缓存 WAV 可用于校对，原视频导出需要重新关联媒体。

取消运行中的推理会关闭当前进程，下一次任务重新启动。已经写入检查点的结果可恢复，尚未返回的批次需要重算。

## 设置与导出细节

- 服务设置支持选择本机对齐模型目录和 GGUF 翻译文件，下载默认组件或释放模型内存。切换对齐模型后，恢复生成需要匹配新配置的缓存。切换识别或翻译后端时，请在生成页确认当前工程的方式。
- 识别接口使用 /audio/transcriptions，翻译与 AI 校对使用 /chat/completions。密钥按当前 Windows 用户加密并绑定接口地址。清除密钥后需点击保存。相同地址下的识别服务可复用翻译密钥。测试识别发送 1 秒静音，测试翻译发送固定英文短句，两者均可能计费。
- 合成 MP4 时可选 H.264 或 HEVC、CPU 或 NVENC、编码速度、分辨率、跟随源文件码率、固定码率或恒定质量。体积为估算值。自动音频模式直接保留兼容音轨，其他音轨转为 AAC。可选单条或全部音轨、采样率和声道。切片使用所选音轨重新编码，以便按设定时间裁剪。
- 字幕可调整字体、原译文颜色与字号、描边、阴影、底板内边距、圆角、行距、旋转和位置。局部合成只用于适合下半幅渲染的短字幕，其余情况自动使用完整画面。ASS 底板根据文本估算宽度，特殊字体可能有差异。

## 工程维护

导入单个早期 .yingzi.json 工程可直接拖放。需要批量处理时，先关闭映字，再用下列命令检查计划。确认报告中的目标路径后去掉 --dry-run 才会执行。默认报告写入 logs/project-maintenance.json，可用 --report 另选 JSON 文件。失败时查看 %TEMP%\yingzi-startup.log。图形程序在 PowerShell 中可通过管道等待退出。

~~~powershell
.\yingzi.exe --migrate-projects .\output --dry-run | Out-Null
.\yingzi.exe --organize-projects --source .\output --destination .\projects --dry-run | Out-Null
~~~

第一条命令将 .yingzi.json 改名为 .yingziproj，保留原文件内容。第二条按文件夹收纳已有 .yingziproj 工程，带走缓存和导出物并更新移动目录内的路径。遇到重名或链接时会中止。请先备份需要移动的工程。

开发者如需对比逐条与分组翻译，可以显式运行 --evaluate-translation 参数并传入工程路径。此操作使用本机配置的在线服务，发送字幕和相邻上下文，可能计费。可用 --start、--count、--request-limit 控制范围与请求上限，默认从第 1 条开始比较 3 条，最多 8 次请求。报告包含字幕和译文，默认在 logs/translation-comparison.json。

## 从源码构建

在 Windows x64 使用 Rust stable。需要支持 libass 的 `runtime-native/ffmpeg.exe` 或已安装 imageio-ffmpeg 的项目 .venv。GNU 工具链可设置环境变量 MINGW_BIN 指向包含 windres 的工具目录，以写入资源图标。构建脚本优先使用工程目录 .cache 下的 Rust 工具链，其次使用 PATH。

```powershell
.\tools\build-native.ps1 -Package
cargo fmt --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo test --release --locked
.\.venv\Scripts\python.exe -B -m unittest tests.test_installation tests.test_inference_session tests.test_cuda_decode
cargo test --release --locked -- --include-ignored --test-threads=1 --nocapture
```

最后一条命令需本机模型及测试音频，也会只读检查工程库的已完成缓存。本机测速另可单独执行 `cargo test --release --locked local_benchmark -- --ignored --nocapture --test-threads=1`。默认需要 `tests/fixtures/chinese.wav` 和 `tests/fixtures/english.wav`。也可将 `YINGZI_BENCH` 设为 `media`，将 `YINGZI_BENCH_MEDIA` 设为本地音视频文件的完整路径，单独测试自己的素材。每次都使用新建的临时工程。

设置环境变量 `YINGZI_METRICS=1` 可记录推理设备、每批数目、解码路径和峰值显存分配。诊断时用 `YINGZI_CUDA_GRAPH=0` 关闭计算图，用 `YINGZI_BATCH_SIZE=1` 禁用批量，用 `YINGZI_PIPELINE=0` 禁用预读和跨批并行。请在启动程序前设置。网络测试使用本机回环模拟服务及测试密钥。通过 `yingzi.exe --preview 路径.png editor normal` 可在临时目录渲染演示工程。页面参数可选 home、generate、editor、edit、export、clip、settings 和 queue。最后一个参数选择 normal 或 small。

### 组件分工

| 文件 | 职责 |
| --- | --- |
| src/main.rs、ui.rs、panels.rs、studio.rs | eframe 桌面界面、编辑状态、后台任务和保存 |
| src/doc.rs、maintenance.rs、timeline.rs、formats.rs | 工程、校验、断句、调整和字幕格式 |
| src/media.rs、strip.rs | FFmpeg 编解码、播放、波形和缩略图 |
| src/pipeline.rs、api.rs | 分段恢复、模型调度、网络接口、用量及 Windows DPAPI 密钥存储 |
| src/inference.rs | 常驻推理进程、请求、取消及空闲回收 |
| tools/inference.py | 本机模型推理、批量输入、CUDA 流和显存调度 |
| tools/cuda_decode.py | Qwen3-ASR 在 CUDA 上的单步贪心解码和计算图复用 |
| tools/installer.rs、build-native.ps1 | 安装器及按文件清单构建便携包 |

本机打包使用 imageio-ffmpeg 0.6.0 提供的 FFmpeg 7.1 essentials（Gyan 构建）。许可证信息随 runtime-native 目录提供，可执行 `ffmpeg.exe -L` 查看。上游项目见 [FFmpeg](https://ffmpeg.org/)、[Gyan 构建](https://www.gyan.dev/ffmpeg/builds/) 和 [imageio-ffmpeg](https://github.com/imageio/imageio-ffmpeg)。此构建供本机验证，公开分发前须核对所含二进制的许可及对应源码。
