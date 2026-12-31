use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

#[derive(Clone, Copy)]
enum Access {
    Read,
    Create,
    Modify,
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type":"object","properties":properties,
        "required":required,"additionalProperties":false
    })
}

fn tool(name: &str, description: &str, access: Access, props: Value, required: &[&str]) -> Value {
    json!({
        "name":name, "description":description,
        "inputSchema":object(props, required),
        "annotations":{
            "readOnlyHint":matches!(access, Access::Read),
            "destructiveHint":matches!(access, Access::Modify),
            "openWorldHint":false
        }
    })
}

pub fn default_device(cpu_only: bool) -> &'static str {
    if cpu_only {
        "cpu"
    } else {
        "auto"
    }
}

pub fn tools(cpu_only: bool) -> Vec<Value> {
    use Access::*;
    let path = json!({"type":"string","minLength":1,"description":"本地文件绝对路径"});
    let device = json!({
        "type":"string",
        "enum":if cpu_only { json!(["cpu"]) } else { json!(["auto","cpu"]) },
        "default":default_device(cpu_only),
        "description":if cpu_only { "当前服务仅允许 CPU。" } else { "默认自动选择，优先使用可用的 GPU。设为 cpu 可强制使用 CPU。" }
    });
    let mode =
        json!({"type":"string","enum":["original","translated","bilingual"],"default":"original"});
    let offset = json!({"type":"integer","minimum":0,"default":0,"description":"跳过的匹配项数"});
    let limit = json!({"type":"integer","minimum":1,"maximum":200,"default":50});
    let query = json!({"type":"string","maxLength":500,"default":""});
    let job_id = json!({"type":"string","minLength":1,"maxLength":64});
    let time = json!({"type":"integer","minimum":0,"maximum":3599999999_u64});
    let change = object(
        json!({
            "index":{"type":"integer","minimum":1,"description":"原字幕序号，从 1 开始"},
            "text":{"type":"string","minLength":1,"maxLength":8192},
            "translation":{"type":"string","maxLength":8192},
            "speaker":{"type":"string","maxLength":100},
            "start_ms":time,"end_ms":time,"reviewed":{"type":"boolean"}
        }),
        &["index"],
    );
    vec![
        tool(
            "yingzi_status", "查看本机组件文件和最近任务，不加载模型、不探测显卡。",
            Read, json!({}), &[],
        ),
        tool(
            "yingzi_probe", "用 FFmpeg 读取音视频时长和从 0 开始的音轨列表。",
            Read, json!({"media_path":path}), &["media_path"],
        ),
        tool(
            "yingzi_list_projects", "按最近修改时间列出工程，query 按工程名筛选。先查已有结果和断点。",
            Read, json!({"offset":offset,"limit":limit,"query":query}), &[],
        ),
        tool(
            "yingzi_read_subtitles", "分页读取 .yingziproj 或 .srt。可搜索原文、译文、说话人或筛选质量提示。返回毫秒时间、原序号和工程修订号。",
            Read, json!({
                "path":path,"offset":offset,"limit":limit,"query":query,
                "issues_only":{"type":"boolean","default":false}
            }), &["path"],
        ),
        tool(
            "yingzi_import_srt", "将 SRT 与媒体关联为新工程，沿用桌面版时间修正规则。无需识别。",
            Create, json!({"media_path":path,"srt_path":path}), &["media_path","srt_path"],
        ),
        tool(
            "yingzi_update_subtitles", "批量校对工程库字幕。必须传入读取时的 revision。改原文时若未传新译文会清空旧译文。保存前建立快照。",
            Modify, json!({
                "project_path":path,"revision":{"type":"string","minLength":64,"maxLength":64},
                "changes":{"type":"array","items":change,"minItems":1,"maxItems":100}
            }), &["project_path","revision","changes"],
        ),
        tool(
            "yingzi_export_subtitles", "从 .yingziproj 或 .srt 导出字幕。output_path 指定新文件，支持 .srt、.vtt、.ass 和纯文本 .txt，不覆盖已有文件。",
            Create, json!({"path":path,"output_path":path,"mode":mode}), &["path","output_path"],
        ),
        tool(
            "yingzi_transcribe", "后台本地转写，创建新工程和原文 SRT。可选本机英日译中。返回 job_id，用 yingzi_job_status 查询。已有断点请用 yingzi_resume。",
            Create, json!({
                "media_path":path,"device":device,
                "language":{"type":"string","enum":["auto","zh","en","ja"],"default":"auto"},
                "track":{"type":"integer","minimum":0,"maximum":65535,"default":0},
                "context":{"type":"string","maxLength":2000,"default":"","description":"人名、地名或专业词汇"},
                "bilingual":{"type":"boolean","default":false},
                "max_chars":{"type":"integer","minimum":16,"maximum":100,"description":"省略则智能分段，设置后使用固定字数上限"}
            }), &["media_path"],
        ),
        tool(
            "yingzi_resume", "后台继续工程库中未完成的本机识别或本机翻译。沿用原有参数和断点，不重新生成已编辑字幕。",
            Modify, json!({"project_path":path,"device":device}), &["project_path"],
        ),
        tool(
            "yingzi_export_media", "后台导出工程媒体或切片至 output/mcp 新目录。MP4 默认烧录字幕，自动模式优先使用 NVENC。纯音频使用 CPU。省略结束时间则到媒体末尾。",
            Create, json!({
                "project_path":path,"mode":mode,"device":device,
                "format":{"type":"string","enum":["mp4","m4a","mp3","wav","flac"],"default":"mp4"},
                "start_ms":time,"end_ms":time,
                "burn":{"type":"boolean"},"sidecar":{"type":"boolean","default":false}
            }), &["project_path"],
        ),
        tool(
            "yingzi_job_status", "查询本会话后台任务的状态、进度和产物路径。省略 job_id 时查询最近任务。",
            Read, json!({"job_id":job_id}), &[],
        ),
        tool(
            "yingzi_cancel_job", "请求取消本会话的指定后台任务，已保存的工程与断点保留。",
            Modify, json!({"job_id":job_id}), &["job_id"],
        ),
    ]
}

// Enforce the same small subset of JSON Schema that we advertise to clients.
// Apply defaults only when a property is absent, never on a malformed value.
pub fn validate(schema: &Value, v: &mut Value, key: &str) -> Result<()> {
    let bounds = |n: u64, min: &str, max: &str| -> Result<()> {
        ensure!(
            n >= schema[min].as_u64().unwrap_or(0) && n <= schema[max].as_u64().unwrap_or(u64::MAX),
            "{key} 超出允许范围"
        );
        Ok(())
    };
    match schema["type"].as_str() {
        Some("object") => {
            let obj = v
                .as_object_mut()
                .with_context(|| format!("{key} 需要对象"))?;
            let props = schema["properties"].as_object().unwrap();
            for name in obj.keys() {
                ensure!(props.contains_key(name), "{key} 不支持参数 {name}");
            }
            for name in schema["required"].as_array().unwrap() {
                let name = name.as_str().unwrap();
                ensure!(obj.contains_key(name), "缺少参数 {key}.{name}");
            }
            for (name, field) in props {
                if let Some(value) = obj.get_mut(name) {
                    validate(field, value, &format!("{key}.{name}"))?;
                } else if let Some(default) = field.get("default") {
                    obj.insert(name.clone(), default.clone());
                }
            }
        }
        Some("array") => {
            let items = v
                .as_array_mut()
                .with_context(|| format!("{key} 需要数组"))?;
            bounds(items.len() as u64, "minItems", "maxItems")?;
            for (i, item) in items.iter_mut().enumerate() {
                validate(&schema["items"], item, &format!("{key}[{i}]"))?;
            }
        }
        Some("string") => {
            let s = v.as_str().with_context(|| format!("{key} 需要字符串"))?;
            ensure!(!s.contains('\0'), "{key} 包含空字符");
            bounds(s.chars().count() as u64, "minLength", "maxLength")?;
            if let Some(options) = schema["enum"].as_array() {
                ensure!(options.contains(v), "{key} 仅支持 {}", schema["enum"]);
            }
        }
        Some("integer") => {
            let n = v.as_u64().with_context(|| format!("{key} 需要非负整数"))?;
            bounds(n, "minimum", "maximum")?;
        }
        Some("boolean") => ensure!(v.is_boolean(), "{key} 需要布尔值"),
        _ => anyhow::bail!("未知参数类型"),
    }
    Ok(())
}
