"""Smoke-test every MCP tool on a disposable railway. Only uses Python's standard library.

Run python crates/bve-editor/tests/mcp_smoke.py target/release/bve-editor.exe
The opt-in Rust bridge test supplies its own empty editor and ephemeral port.
"""

import sys
import json
import subprocess
import tempfile
import time
import base64
from pathlib import Path

exe = str(Path(sys.argv[1]).resolve())
bridge_port = int(sys.argv[2]) if len(sys.argv) > 2 else None


def rpc(i, method, **kw):
    d = dict(jsonrpc="2.0", method=method, params=kw)
    if i is not None:
        d["id"] = i
    return d


def start(folder, bridge=None):
    global proc, used, advertised, msgid
    msgid = 0
    proc = subprocess.Popen(
        [exe, "--mcp", "--log-file", str(folder / "mcp.log")]
        + (["--connect-gui", "--mcp-port", str(bridge)] if bridge else []),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        encoding="utf8",
    )
    version = "2024-11-05" if bridge else "2025-03-26"
    init = send(
        "initialize",
        protocolVersion=version,
        capabilities={},
        clientInfo=dict(name="QA", version="1"),
    )
    assert init["protocolVersion"] == version and init["serverInfo"]["version"]
    assert init["capabilities"]["resources"]["subscribe"] is True
    proc.stdin.write(json.dumps(rpc(None, "notifications/initialized")) + "\n")
    assert send("ping") == {}
    advertised = {t["name"] for t in send("tools/list")["tools"]}
    assert len(advertised) == 48
    used = set()
    print("MCP", version, "tools", len(advertised), flush=True)


def send(method, **args):
    global msgid
    msgid += 1
    proc.stdin.write(json.dumps(rpc(msgid, method, **args)) + "\n")
    proc.stdin.flush()
    line = proc.stdout.readline()
    assert line, (method, proc.poll())
    r = json.loads(line)
    assert r["id"] == msgid and r["jsonrpc"] == "2.0" and "error" not in r, str(r)[:300]
    return r["result"]


def call(name, reject=False, **args):
    r = send("tools/call", name=name, arguments=args)
    assert r["isError"] == reject, (name, str(args)[:160], str(r)[:350])
    used.add(name)
    if reject:
        return r["content"][0]["text"]
    if name == "capture_viewport_png":
        assert base64.b64decode(r["content"][1]["data"]).startswith(b"\x89PNG")
    return json.loads(r["content"][0]["text"])


def wait_ready():
    for _ in range(1200):
        r = call("get_editor_status")
        if not r["route"]["streaming"]:
            return r
        time.sleep(0.1)
    raise TimeoutError


def finish():
    proc.stdin.close()
    assert proc.wait(timeout=20) == 0 and not proc.stdout.read()


def check(name, verify=None, **args):
    p = call(name, **args)
    assert p["dry_run"] and p["changed"] and not call("review_changes")["dirty"], (
        name,
        str(p)[:240],
    )
    c = call(name, dry_run=False, **args)
    assert c["changed"] and not c["dry_run"] and call("review_changes")["dirty"], (
        name,
        str(c)[:240],
    )
    if verify:
        assert verify(c), (name, "state readback")
    assert not call("undo")["route"]["dirty"]
    assert call("redo")["route"]["dirty"]
    if verify:
        assert verify(c), (name, "redo readback")
    assert not call("undo")["route"]["dirty"]
    assert not call("review_changes")["diff"]
    print("preview/edit/read/undo/redo/undo", name, flush=True)


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    railway = root / "Railway"
    rt = railway / "Route"
    obj = railway / "Object"
    rt.mkdir(parents=True)
    obj.mkdir()
    path = rt / "Demo 例.csv"
    mesh = obj / "triangle.csv"
    mesh.write_text(
        "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,1,1,0\nAddFace2,0,1,2\n"
    )
    (obj / "door.animated").write_text(
        "[Object]\nStates = triangle.csv\nTranslateXFunction = leftdoors\n"
    )
    path.write_text(
        "; preserve\nTrain.Run(5) 2,Train.Flange(5) 3,Route.Signal(1) 40,Options.ObjectVisibility 1\nStructure.FreeObj(7) triangle.csv\nStructure.FreeObj(8) door.animated\nWith Track\n0,.RailStart 5;4;0;0,.Curve 0,.Pitch 0\n50,.Section 0;2;4\n100,.FreeObj 0;7;0;1;00.0, ; retain\n120,.FreeObj 0;8;0;1\n150,.Sta SHT;12.0000;12.0010;0;L;0;0;;20;100\n160,.Stop 0;5;5;0\n200,.RailEnd 5\n300,.Pitch 0\n"
    )

    def tree():
        return {p: p.read_bytes() for p in railway.rglob("*") if p.is_file()}

    src = tree()
    start(root, bridge_port)
    try:
        if bridge_port:
            assert call("get_editor_status")["route"] is None, (
                "Requires a fresh bridge fixture"
            )
        legacy = root / "Old.rw"
        legacy.write_text("[Railway]\n0 @Sta(Depot)@Stop(0)\n100 @Curve(0)\n", encoding="utf8")
        converted = root / "Converted.csv"
        assert call("convert_legacy_route", path=str(legacy))["dry_run"]
        assert not converted.exists()
        result = call("convert_legacy_route", path=str(legacy), output_path=str(converted))
        assert converted.is_file() and not result["dry_run"] and result["stations"] == 1
        call("convert_legacy_route", reject=True, path=str(legacy), output_path=str(converted))
        call("open_route", path=str(path))
        for category in ("objects", "walls", "poles", "rails", "dikes", "forms", "cracks", "roofs", "ground", "limits", "stops", "all", "stations"):
            view = call("configure_workspace", outliner=category, icon_only=category != "stations")
            assert view["outliner"] == category and view["icon_only"] == (category != "stations")
        call("reload")
        print(wait_ready()["adapter"])
        resources = send("resources/list")["resources"]
        assert len(resources) == 6
        assert send("resources/subscribe", uri="bve://asset/reload") == {}
        for item in resources:
            assert (
                send("resources/read", uri=item["uri"])["contents"][0]["uri"]
                == item["uri"]
            )
        assert send("resources/unsubscribe", uri="bve://asset/reload") == {}
        summary = call("inspect_asset_mesh", path=str(mesh))
        assert summary["vertices"] == 3 and summary["submeshes"][0]["double_sided"] == 1
        call("get_diagnostics")
        call("list_route_warnings")
        call("get_recent_logs")
        call("list_track_tools")
        sample = "<openBVE><Station><Name>A</Name></Station></openBVE>"
        assert call("edit_companion_fields", format="xml", source=sample)["count"] == 1
        assert "A &amp; B" in call("edit_companion_fields", format="xml", source=sample, index=0, value="A & B")["source"]
        call("list_route_commands")
        check("edit_route_command", action="insert", kind="Route.Comment", arguments=["Studio test"])
        check("edit_track_command", action="insert", track_pos=10, kind="Fog",
              fields=dict(start=100, end=400, red=30, green=50, blue=80),
              verify=lambda _: bool(call("list_track_tools", kind="Fog")["nodes"]))
        assert call("teleport_camera", track_pos=55, rail=5)["rail"] == 5
        assert call("query_track_frame", track_pos=10)["radius"] == 0
        call("teleport_camera", track_pos=55, rail=0)
        block = call("inspect_block_entities", start_m=0, end_m=130)
        node = next(c["node_id"] for c in block["commands"] if "Curve" in str(c))
        check(
            "apply_route_cst_edit",
            lambda _: call("query_track_frame", track_pos=10)["radius"] == 400,
            node_id=node,
            argument_index=0,
            value=400,
        )
        call("jump_to_source", file=str(path), line=8)
        call("search_assets")
        assert call("list_object_declarations", kind="freeobj")["total"] == 2
        animated = next(v for v in block["entities"] if "animated" in str(v["asset"]))
        assert call("select_entity", id=animated["id"])["id"] == animated["id"]
        assert call("inspect_asset_mesh", id=animated["id"])["type"] == "animated"
        assert call("inspect_asset_mesh")["type"] == "animated"
        call("set_camera", mode="focus")
        assert (
            call("animation_bench", variables={"leftdoors": 1})["values"]["leftdoors"]
            == 1
        )
        call("animation_bench", reset=True)
        call("clear_selection")
        for m in ["free", "orbit"]:
            call("set_camera", mode=m, x=1, y=3, z=12, pitch_deg=5, yaw_deg=43)
        caps = call("configure_view", upscaling="fsr1", quality="balanced", frame_gen=False)
        assert caps["graphics"]["upscale"] == "Spatial"
        if caps["fsr31_available"]:
            assert call("configure_view", upscaling="fsr", frame_gen=True)["graphics"]["generate"]
            if caps["dlss_available"]:
                assert call("configure_view", upscaling="dlss", frame_gen=True)["graphics"]["generate"]
        assert not call("configure_view", upscaling="native", frame_gen=False)["graphics"]["generate"]
        for m in ["cab", "chase"]:
            call("set_camera", mode=m)
        assert call("set_camera", mode="station", station="SHT")["track_pos"] == 150
        assert (
            call("configure_view", draw_distance_m=850, grid=True, exposure=1.2)[
                "draw_distance_m"
            ]
            == 850
        )
        for w in ["signals", "alignment", "spline", "objects", "timetable", "route"]:
            assert call("configure_workspace", workspace=w)["workspace"] == w
        for tab in ["schedule", "pretrain", "services", "stops", "announcements"]:
            assert (
                call("configure_workspace", timetable_tab=tab)["timetable_tab"] == tab
            )
        call(
            "configure_workspace",
            workspace="route",
            tool="translate",
            snap=True,
            local=True,
        )
        call("preview_signal", section=0, aspect=2)
        call("preview_signal", section=0, aspect=0)
        assert (
            call(
                "decode_or_pack_beacon",
                payload=2147483648,
                schema=[dict(name="speed", lsb=0, msb=7, scale=0.5)],
                values=dict(speed=80),
            )["hex"]
            == "0x800000A0"
        )
        call(
            "set_playback",
            time="12:30:07",
            playing=True,
            doors="open",
            speed_kph=36,
            cruise_kph=12,
            rate=2,
        )
        assert call("set_playback", playing=False)["doors"] == "open"
        wait_ready()
        call("capture_viewport_png", width=640, height=360)
        call("pick_viewport", x=320, y=220, width=640, height=360)
        assert (
            call("preview_object_import", path=str(mesh), mesh_format="b3d")[
                "triangles"
            ]
            == 1
        )
        for fmt in ["b3d", "csv"]:
            result = call("convert_object_pack", path=str(mesh), mesh_format=fmt)
            assert (
                result["verified"] and result["mesh_text"] and result["triangles"] == 1
            )
        check("register_object", path="triangle.csv")
        check(
            "edit_track_command",
            lambda c: any(
                x["node_id"] == c["node_id"]
                for x in call("inspect_block_entities", start_m=90, end_m=90)[
                    "commands"
                ]
            ),
            action="insert",
            track_pos=90,
            kind="FreeObj",
            fields=dict(structure=7, rail=0, x=1, yaw=30),
        )
        check("edit_alignment", start_m=25, end_m=125, radius=600, cant=12, pitch=4)
        check("create_crossover", start_m=25, end_m=125, target_rail=5)
        check(
            "edit_route_settings",
            lambda _: (s := call("get_route_settings"))["gauge_mm"] == 1520
            and s["run_sounds"] == {"5": 2} and s["flange_sounds"] == {"5": 3}
            and s["signal_speeds"] == {"1": 40} and s["object_visibility"] == 1,
            gauge_mm=1520,
            signed_cant=True,
            ambient=[90, 80, 100],
        )
        check(
            "edit_spline_run",
            kind="freeobj",
            structure_id=7,
            start_m=25,
            end_m=100,
            step_m=15,
        )
        assert call(
            "edit_spline_run",
            kind="loft",
            profile="platform",
            start_m=25,
            end_m=75,
            mesh_format="csv",
        )["slices"][0]["mesh_text"]
        tid = call("get_timetable")["stations"][0]["node_id"]
        check(
            "edit_timetable",
            lambda _: call("get_timetable")["stations"][0]["name"] == "Central",
            edits=[
                dict(
                    kind="station",
                    action="update",
                    node_id=tid,
                    fields=dict(name="Central", departure="12:03:11"),
                )
            ],
        )
        check(
            "edit_train_service",
            lambda _: call("get_timetable")["services"][0]["service"]["directory"]
            == "Demo",
            action="insert",
            service=dict(
                directory="Demo",
                start="12:30:00",
                stops=[dict(track_pos=30), dict(track_pos=150)],
            ),
        )
        check(
            "edit_announcement",
            lambda _: call("list_announcements")[0]["track_pos"] == 125,
            action="insert",
            station="SHT",
            before_m=25,
            sound="sht.wav",
        )
        assert "new directory" in call("save_route_copy", reject=True, path=str(root))
        assert not call("get_editor_status")["route"]["dirty"]
        assert tree() == src
        for mode in ["run_interval", "pre_train"]:
            check("edit_train_service",
                  lambda _: call("get_timetable")["services"][0]["service"]["mode"] == mode,
                  action="insert", service=dict(mode=mode, interval_seconds=60, directory="Demo"))
        # Keep the Studio workspace intact. The temporary test owns its output.
        call("edit_route_command", action="insert", kind="Route.Comment",
             arguments=["Studio test"], dry_run=False)
        call("edit_track_command", action="insert", track_pos=10, kind="Fog",
             fields=dict(start=100, end=400, red=30, green=50, blue=80), dry_run=False)
        dest = root / "verified"
        call("save_route_copy", path=str(dest))
        saved = next(dest.rglob(path.name)).read_text(encoding="utf-8-sig")
        assert "Studio test" in saved and "Fog 100;400;30;50;80" in saved and "; retain" in saved
        assert tree() == src
        assert call("undo")["route"]["dirty"]
        assert not call("undo")["route"]["dirty"]
        call("open_route", path=str(next(dest.rglob(path.name))))
        wait_ready()
        assert call("list_track_tools", kind="Fog")["nodes"]
        assert tree() == src
        assert used == advertised, (advertised - used, used - advertised)
        print(
            "PASS all",
            len(used),
            "including refused save, 6 resources,",
            msgid,
            "RPC calls, original tree unchanged",
        )
    finally:
        finish()
