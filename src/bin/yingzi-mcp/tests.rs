//! Temporary-project tests. No real models, user projects, FFmpeg or network required.
use super::*;
use std::fs;
use yingzi::doc::{Cue, Doc};

#[test]
fn device_defaults_and_explicit_overrides() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for (cpu_only, default) in [(false, "auto"), (true, "cpu")] {
        let mut server = Server::new(tmp.path().into(), cpu_only);
        let status = server.call("yingzi_status", json!({}))?;
        assert_eq!(status["default_device"], default);
        for (name, path_key) in [
            ("yingzi_transcribe", "media_path"),
            ("yingzi_resume", "project_path"),
            ("yingzi_export_media", "project_path"),
        ] {
            let tool = server.tools.iter().find(|t| t["name"] == name).unwrap();
            let schema = &tool["inputSchema"];
            let mut args = json!({(path_key): "sample"});
            catalog::validate(schema, &mut args, "arguments")?;
            assert_eq!(args["device"], default);
            args["device"] = json!("cpu");
            catalog::validate(schema, &mut args, "arguments")?;
            assert_eq!(args["device"], "cpu");
            args["device"] = json!("auto");
            assert_eq!(
                catalog::validate(schema, &mut args, "arguments").is_err(),
                cpu_only
            );
        }
    }
    Ok(())
}

#[test]
fn stdio_handshake_notifications_and_errors() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut server = Server::new(tmp.path().into(), true);
    let requests = [
        json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"yingzi_status"}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"missing"}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"yingzi_transcribe","arguments":{"media_path":"a.wav","device":"auto"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"ping"}),
    ];
    let mut input = b"{bad json}\n".to_vec();
    for request in requests {
        writeln!(input, "{request}")?;
    }
    let mut out = Vec::new();
    server.serve(input.as_slice(), &mut out)?;
    let replies = std::str::from_utf8(&out)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(replies.len(), 7);
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], "init");
    assert_eq!(replies[1]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[2]["result"]["tools"].as_array().unwrap().len(), 12);
    assert_eq!(replies[3]["result"]["structuredContent"]["cpu_only"], true);
    assert_eq!(replies[4]["error"]["code"], -32602);
    assert_eq!(replies[5]["result"]["isError"], true);
    assert!(replies[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("device"));
    assert_eq!(replies[6]["result"], json!({}));
    assert!(!tmp.path().join("projects").exists());
    Ok(())
}

#[test]
fn import_read_edit_snapshot_and_export() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut server = Server::new(tmp.path().into(), false);
    let srt = tmp.path().join("课堂.srt");
    let media = tmp.path().join("课堂.wav");
    fs::write(&media, [])?;
    fs::write(
        &srt,
        "1\n00:00:00,000 --> 00:00:02,000\nFirst\n\n2\n00:00:02,000 --> 00:00:04,000\nSecond\n",
    )?;
    let added = server.call(
        "yingzi_import_srt",
        json!({"media_path":media,"srt_path":srt}),
    )?;
    let path = PathBuf::from(added["project_path"].as_str().unwrap());
    assert_eq!(Doc::load(&path)?.options["device"], "auto");
    let first = server.call("yingzi_read_subtitles", json!({"path":path,"limit":1}))?;
    assert_eq!(first["next_offset"], 1);
    let filtered = server.call(
        "yingzi_read_subtitles",
        json!({"path":path,"query":"SECOND"}),
    )?;
    assert_eq!(filtered["cues"][0]["index"], 2);
    let old = fs::read(&path)?;
    let invalid = json!({
        "project_path":path,"revision":first["revision"],
        "changes":[{"index":1,"text":"not saved"},{"index":2,"start_ms":1500}]
    });
    assert!(server.call("yingzi_update_subtitles", invalid).is_err());
    assert_eq!(fs::read(&path)?, old);
    let changes = json!({
        "project_path":path,"revision":first["revision"],
        "changes":[{"index":1,"translation":"第一句"},{"index":2,"translation":"第二句","reviewed":true}]
    });
    let updated = server.call("yingzi_update_subtitles", changes.clone())?;
    assert_eq!(updated["changed"], 2);
    assert!(server.call("yingzi_update_subtitles", changes).is_err());
    let p = Doc::load(&path)?;
    assert_eq!(fs::read(&p.versions()[0])?, old);
    assert!(p.cues[1].reviewed);
    let target = tmp.path().join("讲稿.vtt");
    let export = json!({"path":path,"output_path":target,"mode":"bilingual"});
    server.call("yingzi_export_subtitles", export.clone())?;
    assert!(fs::read_to_string(&target)?.contains("Second\n第二句"));
    assert!(server.call("yingzi_export_subtitles", export).is_err());
    server.call("yingzi_update_subtitles", json!({
        "project_path":path,"revision":updated["revision"],"changes":[{"index":2,"text":"Changed"}]
    }))?;
    let p = Doc::load(&path)?;
    assert!(p.cues[1].translation.is_empty() && !p.cues[1].reviewed);
    Ok(())
}

#[test]
fn resume_refuses_online_edited_and_missing_checkpoints() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut server = Server::new(root.into(), true);
    let mut p = Doc::create(
        root,
        &root.join("sample.wav"),
        json!({"recognition_backend":"online"}),
    )?;
    let args = json!({"project_path":p.path});
    let err = server.call("yingzi_resume", args.clone()).unwrap_err();
    assert!(err.to_string().contains("在线"));
    p.options["recognition_backend"] = json!("local");
    p.save()?;
    assert!(server.call("yingzi_resume", args.clone()).is_err());
    p.cues.push(Cue::new(0., 1., "原文", "Chinese"));
    p.status = "edited".into();
    p.save()?;
    let saved = fs::read(&p.path)?;
    assert!(server.call("yingzi_resume", args).is_err());
    assert_eq!(saved, fs::read(&p.path)?);
    assert!(server.jobs.latest().is_none());
    Ok(())
}

#[test]
fn library_lock_does_not_block_reads_or_forward_to_mcp() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut server = Server::new(root.into(), false);
    let gui = yingzi::desktop_lock(root)?.unwrap();
    assert!(yingzi::mcp_write_lock(root).is_err());
    assert!(yingzi::desktop_lock(root)?.is_none());
    assert_eq!(server.call("yingzi_list_projects", json!({}))?["total"], 0);
    drop(gui);
    let writer = yingzi::mcp_write_lock(root)?;
    assert!(yingzi::desktop_lock(root).is_err());
    drop(writer);
    assert!(yingzi::desktop_lock(root)?.is_some());
    Ok(())
}
