# 映字 MCP

`yingzi-mcp.exe` 由客户端通过[标准输入输出](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)启动。连接时不打开窗口、不加载模型、不启动 FFmpeg。转写和翻译只走本机后端，不使用桌面设置中的在线接口或密钥。读取字幕时，客户端会收到所选文字和路径，请只连接可信客户端。

## 构建与接入

已有新版安装包时，直接使用与 `yingzi.exe` 同目录的 `yingzi-mcp.exe`。在已有原生运行库的源码目录中，可以单独构建 MCP。使用与[桌面版](../RUST.md#从源码构建)相同的 Rust 和链接器环境，在仓库根目录执行以下命令。

~~~powershell
.\tools\build-native.ps1 -McpOnly
~~~

这条命令只将 `yingzi-mcp.exe` 复制到根目录，不替换桌面程序，不下载或重建推理运行库。全新安装需要另行准备 FFmpeg、原生推理组件和模型。只读取、校对和导出字幕无需安装这些组件。

### Codex

按 [Codex MCP 配置说明](https://developers.openai.com/codex/mcp/)将下列条目合并到 `~/.codex/config.toml`。若已有同名条目，直接更新该段。请按实际安装位置修改路径。

~~~toml
[mcp_servers.yingzi]
command = 'D:\ProgramFiles\ASR\yingzi-mcp.exe'
args = []
~~~

### 使用 mcpServers 的客户端

~~~json
{
  "mcpServers": {
    "yingzi": {
      "command": "D:\\ProgramFiles\\ASR\\yingzi-mcp.exe",
      "args": []
    }
  }
}
~~~

两种配置都默认使用 `device="auto"`。转写和续跑优先使用 GPU，原生识别与对齐需要 CUDA 版运行库和支持的 NVIDIA 显卡。CUDA 不可用时使用 CPU。MP4 导出和切片优先尝试 NVENC，编码失败时回退到 CPU，实际编码方式见 `result.encoder`。纯音频导出使用 CPU。

单次任务可传 `device="cpu"`。若要锁定整个服务只用 CPU，把 `--cpu-only` 加入启动参数 `args`，服务会向子进程隐藏 CUDA 设备并拒绝 `device="auto"`。使用过旧配置的客户端需移除 `--cpu-only` 并重启服务，才能启用自动选择。MCP 不修改桌面版全局设置。

## 常见用法

可直接对已接入的助手说「先查映字工程库里有没有这节课，有结果就导出 TXT，有断点就继续，否则转写 `D:\课程\第一讲.m4a`。完成后把前十条字幕给我看。」

| 工具 | 用法 |
| --- | --- |
| `yingzi_status` | 查看本机组件文件、默认设备策略和最近任务。`default_device` 为 `auto` 表示运行时选择设备，查询本身不会探测显卡。 |
| `yingzi_probe` | 用 `media_path` 获取时长和音轨。`track` 从 0 开始。 |
| `yingzi_list_projects` | 按最近修改时间列出工程、字幕数和断点文件标记。可传 `query` 搜索工程名。 |
| `yingzi_transcribe` | 为 `media_path` 创建新工程，后台识别并对齐，生成原文 SRT。 |
| `yingzi_resume` | 传 `project_path` 继续未完成的本机识别或双语翻译，不接受在线识别和在线翻译任务。 |
| `yingzi_job_status` | 传 `job_id` 获取状态、阶段进度和结果。省略时取最近任务。 |
| `yingzi_cancel_job` | 传 `job_id` 请求取消。继续查询直至任务结束，已写入的检查点会保留。 |
| `yingzi_import_srt` | 用 `media_path` 与 `srt_path` 新建工程，返回自动修正条数和前 20 条说明。 |
| `yingzi_read_subtitles` | 用 `path` 读取工程或 SRT。可传 `query` 搜索原文、译文、说话人，用 `issues_only=true` 筛选质量提示。 |
| `yingzi_update_subtitles` | 传 `project_path`、`revision` 和 `changes` 批量修改工程字幕，每批最多 100 条。 |
| `yingzi_export_subtitles` | 将工程或 SRT 从 `path` 导出为 `output_path`。扩展名支持 SRT、VTT、ASS、TXT。输出目录必须存在，禁止覆盖。 |
| `yingzi_export_media` | 用 `project_path` 后台导出 MP4 或 M4A、MP3、WAV、FLAC，写入 `output/mcp` 下独立目录。 |

路径均使用本机绝对路径。列表和读取支持 `offset` 和 `limit`，每页默认 50 条，最多 200 条。将 `next_offset` 传给下一页的 `offset`，返回 `null` 表示没有下一页。

### 转写和续跑

以下示例是工具的 `arguments`。`yingzi_transcribe` 的 `language` 可选 `auto`、`zh`、`en`、`ja`。省略 `max_chars` 使用智能分段，填写 16 到 100 的整数则限制每条字数。`bilingual=true` 使用本机 GGUF 模型和 llama-server 将英文、日文译成中文，指定中文原声时仅生成原文。模型缺失时会报错，不会自动下载或转用在线服务。

~~~json
{
  "media_path": "D:\\课程\\第一讲.m4a",
  "language": "zh",
  "track": 0,
  "context": "计算机网络、路由协议"
}
~~~

首次调用会返回 `job_id` 和 `project_path`。每次连接只运行一个后台任务。用 `yingzi_job_status` 查询，`progress` 是当前阶段的进度，翻译开始时会重新计数。`running` 和 `cancelling` 表示任务还在运行，最终状态为 `succeeded`、`partial`、`failed` 或 `cancelled`。成功后从 `result.files` 取字幕路径，或直接对 `project_path` 调用 `yingzi_read_subtitles`。

关闭连接会请求取消运行中的任务。最近 32 个已结束任务的编号只在当前连接有效。重连后用 `yingzi_list_projects` 找到工程，再用 `yingzi_resume` 继续。识别断点必须匹配原媒体、音轨、语言、提示词与模型。若在人声检测完成前中断，可能尚无断点可用。已生成或校对的字幕不会被重新识别覆盖。

### 校对和导出

创建、续跑或修改工程时，请先关闭桌面版，并等任务结束后再打开。读取和导出可以使用桌面版已经保存的内容。修改只针对当前工程库中的工程，单独的 SRT 可先用 `yingzi_import_srt` 导入。

先用 `yingzi_read_subtitles` 取得 `revision` 和从 1 开始的原字幕 `index`，筛选结果也保留原序号。将返回值代入下面的 `yingzi_update_subtitles` 参数。

~~~json
{
  "project_path": "D:\\ProgramFiles\\ASR\\projects\\第一讲_示例\\第一讲.yingziproj",
  "revision": "替换为读取结果中的完整修订号",
  "changes": [
    {"index": 3, "text": "今天讲距离向量路由协议。", "speaker": "教师", "reviewed": true},
    {"index": 4, "start_ms": 12600, "end_ms": 15300}
  ]
}
~~~

工程已变更、序号重复、字幕为空或时间重叠时，整批拒绝保存。修改原文会清空未同步提交的旧译文。修改内容后默认取消该条的校对标记，可以显式传 `reviewed=true`。保存前会创建历史快照，下一批请使用返回的新 `revision`。编辑后用 `yingzi_export_subtitles` 重新导出，转写任务在工作目录生成的 SRT 不会随手工校对同步更新。

两种导出工具都支持 `mode` 取 `original`、`translated`、`bilingual`。默认导出原文，仍有待翻译条目时不能导出译文或双语。媒体工具可用 `start_ms` 和 `end_ms` 截取区间，默认从开头到结尾。MP4 默认烧录字幕，设 `burn=false` 保留无字幕画面。`sidecar=true` 另存相对于片段起点计时的 SRT。最终路径见 `result.output_path` 和 `result.sidecar`。
