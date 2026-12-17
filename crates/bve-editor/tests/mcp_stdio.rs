//! Exercise the actual executable's pipes, including startup and GPU logging.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};
#[test]
fn stdio_round_trip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("fixture.csv");
    let src =
        "; preserved\r\nWith Track\r\n0,.Curve 500;0\r\n50,.Pitch 2\r\n100,.Curve 0,.Sta SHT\r\n";
    fs::write(&path, src)?;
    let log = dir.path().join("mcp.log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_bve-editor"))
        .arg("--mcp")
        .arg("--route")
        .arg(&path)
        .arg("--log-file")
        .arg(&log)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().context("stdin")?;
    let mut output = BufReader::new(child.stdout.take().context("stdout")?);
    let mut count = 0;
    let mut send = |method: &str, params: Value| -> Result<Value> {
        count += 1;
        if method.starts_with("notifications/") {
            writeln!(input, "{}", json!({"jsonrpc":"2.0","method":method}))?;
            return Ok(Value::Null);
        }
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":count,"method":method,"params":params})
        )?;
        let mut line = String::new();
        output.read_line(&mut line)?;
        let reply: Value = serde_json::from_str(&line)
            .with_context(|| format!("expected pure JSON-RPC, got {line:?}"))?;
        ensure!(
            reply["jsonrpc"] == "2.0" && reply["id"] == count && reply.get("error").is_none(),
            "{reply}"
        );
        Ok(reply["result"].clone())
    };
    let init = send(
        "initialize",
        json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    )?;
    assert_eq!(init["protocolVersion"], "2025-03-26");
    assert_eq!(init["capabilities"]["resources"]["subscribe"], true);
    send("notifications/initialized", Value::Null)?;
    let resources = send("resources/list", json!({}))?;
    assert_eq!(resources["resources"].as_array().map(Vec::len), Some(6));
    let notice = json!({"uri":"bve://asset/reload"});
    assert_eq!(send("resources/subscribe", notice.clone())?, json!({}));
    assert_eq!(
        send("resources/read", notice.clone())?["contents"][0]["text"],
        json!({"revision":0}).to_string()
    );
    assert_eq!(send("resources/unsubscribe", notice)?, json!({}));
    let tools = send("tools/list", json!({}))?;
    let catalog = tools["tools"].as_array().context("tool catalog")?;
    assert_eq!(catalog.len(), 48);
    for name in [
        "list_route_commands",
        "edit_route_command",
        "edit_companion_fields",
    ] {
        assert!(
            catalog.iter().any(|tool| tool["name"] == name),
            "missing {name}"
        );
    }
    let mut call = |name: &str, args: Value| -> Result<Value> {
        let r = send("tools/call", json!({"name":name,"arguments":args}))?;
        ensure!(r["isError"] == false, "{name} failed: {r}");
        Ok(serde_json::from_str(
            r["content"][0]["text"].as_str().context("text")?,
        )?)
    };
    let model = dir.path().join("sign.csv");
    fs::write(
        &model,
        "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace2,0,1,2\n",
    )?;
    let summary = call("inspect_asset_mesh", json!({"path":model}))?;
    assert_eq!(summary["vertices"], 3);
    assert_eq!(summary["submeshes"][0]["double_sided"], 1);
    assert_eq!(
        call("get_editor_status", json!({}))?["route"]["dirty"],
        false
    );
    assert_eq!(
        call("query_track_frame", json!({"track_pos":10}))?["radius"],
        500.
    );
    let logs = call(
        "get_recent_logs",
        json!({"keyword":"query_track_frame","level":"info"}),
    )?;
    ensure!(logs.as_array().is_some_and(|l| !l.is_empty()));
    let block = call("inspect_block_entities", json!({"start_m":0,"end_m":10}))?;
    let mut args =
        json!({"node_id":block["commands"][0]["node_id"],"argument_index":0,"value":-300});
    assert_eq!(call("apply_route_cst_edit", args.clone())?["dry_run"], true);
    assert_eq!(
        call("get_editor_status", json!({}))?["route"]["dirty"],
        false
    );
    args["dry_run"] = json!(false);
    call("apply_route_cst_edit", args)?;
    assert_eq!(
        call("query_track_frame", json!({"track_pos":10}))?["radius"],
        -300.
    );
    let dest = dir.path().join("edited");
    call("save_route_copy", json!({"path":dest}))?;
    assert_eq!(
        fs::read_to_string(dest.join("fixture.csv"))?,
        src.replace("500", "-300")
    );
    assert_eq!(call("undo", json!({}))?["route"]["dirty"], false);
    assert_eq!(
        call("query_track_frame", json!({"track_pos":10}))?["radius"],
        500.
    );
    let stations = call("inspect_block_entities", json!({"start_m":100,"end_m":100}))?;
    let id = &stations["entities"][0]["id"];
    assert_eq!(call("select_entity", json!({"id":id}))?["id"], *id);
    let clock = call("set_playback", json!({"time":"10:30:09","playing":true}))?;
    assert_eq!(clock["time_seconds"], 37809.);
    assert_eq!(
        call("set_playback", json!({"playing":false}))?["playing"],
        false
    );
    let mut insert = json!({"action":"insert","station":"SHT","before_m":25,"sound":"eal\\sht.wav","all_cars":true});
    assert_eq!(call("edit_announcement", insert.clone())?["dry_run"], true);
    assert_eq!(call("list_announcements", json!({}))?, json!([]));
    insert["dry_run"] = json!(false);
    call("edit_announcement", insert)?;
    let cues = call("list_announcements", json!({}))?;
    assert_eq!(cues[0]["track_pos"], 75.);
    assert_eq!(cues[0]["all_cars"], true);
    assert_eq!(cues[0]["next_station"], "SHT");
    let cue = &cues[0]["node_id"];
    call(
        "edit_announcement",
        json!({"action":"update","node_id":cue,"speed_kph":35,"dry_run":false}),
    )?;
    assert_eq!(call("list_announcements", json!({}))?[0]["speed_kph"], 35.);
    call(
        "edit_announcement",
        json!({"action":"delete","node_id":cue,"dry_run":false}),
    )?;
    assert_eq!(call("list_announcements", json!({}))?, json!([]));
    call("undo", json!({}))?;
    assert_eq!(call("list_announcements", json!({}))?[0]["speed_kph"], 35.);
    call("redo", json!({}))?;
    assert_eq!(call("list_announcements", json!({}))?, json!([]));
    for _ in 0..3 {
        call("undo", json!({}))?;
    }
    assert_eq!(
        call("get_editor_status", json!({}))?["route"]["dirty"],
        false
    );
    let png = dir.path().join("new.png");
    call(
        "capture_viewport_png",
        json!({"width":257,"height":128,"track_pos":5,"path":png}),
    )?;
    assert_eq!(image::image_dimensions(&png)?, (257, 128));
    for arguments in [
        json!({"action":"delete","node_id":block["commands"][0]["node_id"],"dry_run":false}),
        json!({"action":"insert","station":"SHT","sound":"../outside.wav","dry_run":false}),
    ] {
        assert_eq!(
            send(
                "tools/call",
                json!({"name":"edit_announcement","arguments":arguments})
            )?["isError"],
            true
        );
    }
    let thumb = send(
        "tools/call",
        json!({"name":"capture_viewport_png","arguments":{"width":257,"height":128}}),
    )?;
    assert_eq!(thumb["content"][1]["mimeType"], "image/png");
    let overwrite = send(
        "tools/call",
        json!({"name":"capture_viewport_png","arguments":{"path":png}}),
    )?;
    assert_eq!(overwrite["isError"], true);
    for uri in [
        "bve://logs/latest",
        "bve://route/summary",
        "bve://route/warnings",
        "bve://route/stations",
        "bve://editor/selection",
    ] {
        let r = send("resources/read", json!({"uri":uri}))?;
        assert_eq!(r["contents"][0]["uri"], uri);
    }
    drop(input);
    ensure!(child.wait()?.success());
    assert!(output.fill_buf()?.is_empty());
    assert_eq!(fs::read_to_string(path)?, src);
    assert_eq!(fs::read(&log)?, fs::read(dir.path().join("latest.log"))?);
    Ok(())
}
