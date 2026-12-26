# 映字开发说明

Windows 原生程序的入口是 src/main.rs。界面和编辑器在 ui.rs、panels.rs、studio.rs，工程格式与维护工具在 doc.rs、maintenance.rs，字幕分段和导出在 timeline.rs、formats.rs、media.rs。操作与构建说明见 [RUST.md](RUST.md)。

- 保持 v1 工程兼容，保留未知配置和扩展字段。每次破坏性修改前保存历史版本。测试使用临时目录，现有工程库用于只读检查。
- 识别和对齐按片段提交 SQLite 检查点，阶段边界写 JSON。恢复必须核对源媒体、音轨、模型、语言和提示。涉及付费调用时不得无提示地重新识别。
- 网络访问及 Windows DPAPI 密钥管理在 src/api.rs。诊断日志仅记录状态、耗时与用量。密钥、代理凭证、原始响应、字幕与提示不得写入诊断日志。
- 本机推理适配器为 tools/inference.py 和 tools/cuda_decode.py。保留 CPU 回退、批量调度、取消和模型释放测试。下载及环境设置工具独立于桌面程序。
- 提交前运行 cargo fmt、Clippy、Rust 和 Python 测试。模拟服务仅使用本机回环地址和测试密钥。检查打包清单，避免将 projects、settings.json、模型、测试媒体或日志打包。
