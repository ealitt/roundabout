//! Talks to the MCP server the way an agent does. With ROUNDABOUT_TEST_PHOTOS set to a folder
//! of photos it also builds, looks at, sizes, exports and deletes a model.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Agent(Child, ChildStdin, BufReader<ChildStdout>, u32);
impl Agent {
    fn new(data: &std::path::Path) -> Agent {
        let mut c = Command::new(env!("CARGO_BIN_EXE_roundabout-cli")).arg("mcp").env("ROUNDABOUT_DATA", data).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (i, o) = (c.stdin.take().unwrap(), BufReader::new(c.stdout.take().unwrap()));
        Agent(c, i, o, 0)
    }
    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.3 += 1;
        writeln!(self.1, "{}", json!({"jsonrpc": "2.0", "id": self.3, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        self.2.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], self.3);
        v["result"].clone()
    }
    fn call(&mut self, name: &str, args: Value) -> Value {
        self.ask("tools/call", json!({"name": name, "arguments": args}))
    }
    fn fine(&mut self, name: &str, args: Value) -> Value {
        let r = self.call(name, args);
        assert!(r["isError"].is_null(), "{name}: {r}");
        r["structuredContent"].clone()
    }
    fn refused(&mut self, name: &str, args: Value, why: &str) {
        let r = self.call(name, args);
        let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
        assert!(r["isError"] == true && t.contains(why), "{name}: {r}");
    }
}

/// A file of splats that lie on a ball of radius 1.
fn ball_of_splats(to: &std::path::Path) {
    let n = 8000;
    let names = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"];
    let mut o = format!("ply\nformat binary_little_endian 1.0\nelement vertex {n}\n{}end_header\n", names.map(|n| format!("property float {n}\n")).concat()).into_bytes();
    for i in 0..n {
        let z = 1.0 - (2 * i + 1) as f32 / n as f32;
        let (r, t) = ((1.0 - z * z).sqrt(), i as f32 * 2.399_963);
        let (x, y) = (r * t.cos(), r * t.sin());
        [x, y, z, 1.0, -1.0, -1.0, 4.0, -3.8, -3.8, -6.0, 1.0 + z, -y, x, 0.0].iter().for_each(|v| o.extend(v.to_le_bytes()));
    }
    std::fs::write(to, o).unwrap();
}

#[test]
fn an_agent_can_find_its_way() {
    let data = std::env::temp_dir().join(format!("roundabout-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let mut a = Agent::new(&data);
    assert_eq!(a.ask("initialize", json!({"protocolVersion": "2025-06-18"}))["serverInfo"]["name"], "roundabout");
    writeln!(a.1, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
    let tools = a.ask("tools/list", json!({}))["tools"].as_array().unwrap().len();
    assert_eq!(tools, 19);
    let six = a.fine("list_examples", json!({}));
    assert!(six["examples"].as_array().unwrap().len() == 6 && std::path::Path::new(six["examples"][0]["path"].as_str().unwrap()).is_dir());
    assert!(a.call("read_log", json!({}))["content"][0]["text"].as_str().unwrap().contains("Roundabout for agents"));
    a.refused("read_log", json!({"of": "window"}), "has not been opened");
    assert!(a.call("read_guide", json!({}))["content"][0]["text"].as_str().unwrap().contains("The order that works"));
    assert_eq!(a.fine("list_controls", json!({}))["levels"].as_array().unwrap().len(), 5);
    a.fine("check_computer", json!({}));
    a.refused("start_build", json!({}), "needs paths");
    a.refused("start_build", json!({"paths": ["photos"]}), "full paths");
    a.refused("start_build", json!({"paths": ["/nowhere"], "speed": 9}), "no field called speed");
    a.refused("get_scan", json!({"scan": "../../etc"}), "no scan called");
    a.refused("wait_for_build", json!({"build": "build-9"}), "no build called");
    // Nobody but the person accepts Meta's license.
    let photo = data.join("a.jpg");
    std::fs::write(&photo, b"not a photo").unwrap();
    a.refused("start_build", json!({"paths": [photo], "cut_out": {"words": "red mug"}}), "You can't accept it for them");
    let b = a.fine("start_build", json!({"paths": [photo]}))["build"].clone();
    let end = a.fine("wait_for_build", json!({"build": b, "seconds": 20}));
    assert_eq!((end["state"].as_str(), end["problem"]["code"].as_str()), (Some("problem"), Some("unreadable")), "{end}");

    let (splats, cloud) = (data.join("ball.ply"), data.join("ball points.ply"));
    ball_of_splats(&splats);
    a.refused("splats_to_points", json!({"file": splats, "path": "cloud.ply"}), "full path");
    a.refused("splats_to_points", json!({"file": photo, "path": cloud}), "not a file of splats");
    a.refused("splats_to_points", json!({"file": splats, "path": cloud, "color": "reddish"}), "six digits");
    let got = a.fine("splats_to_points", json!({"file": splats, "path": cloud, "count": 5000, "color": "#20c040"}));
    assert!((4500..5600).contains(&got["points"].as_u64().unwrap()) && (got["to"][2].as_f64().unwrap() - 1.0).abs() < 0.03, "{got}");
    a.refused("splats_to_points", json!({"file": splats, "path": cloud}), "already there");
    // A cloud of points is not a file of splats, and says so.
    a.refused("splats_to_points", json!({"file": cloud, "path": data.join("again.ply")}), "ordinary point cloud");

    if let Some(photos) = std::env::var_os("ROUNDABOUT_TEST_PHOTOS") {
        let photos = photos.to_string_lossy().into_owned();
        assert!(a.fine("check_media", json!({"paths": [photos]}))["sharp_photos"].as_u64().unwrap() > 20);
        let b = a.fine("start_build", json!({"paths": [photos], "name": "Hound", "controls": {"frames": 40, "flash": true}}))["build"].clone();
        a.refused("start_build", json!({"paths": [photos]}), "still running");
        let end = (0..6).map(|_| a.fine("wait_for_build", json!({"build": b}))).find(|r| r["state"] != "running").expect("still going");
        assert_eq!(end["state"], "ready", "{end}");
        let id = end["report"]["scan"].clone();
        assert_eq!(end["report"]["placed_by"], "FlashSfM", "{end}");
        assert!(end["report"]["closed"] == true && end["report"]["placed_share"].as_f64().unwrap() > 0.8);
        assert_eq!(a.call("view_scan", json!({"scan": id}))["content"][0]["type"], "image");
        let sized = a.fine("edit_scan", json!({"scan": id, "length": {"axis": "z", "mm": 80}, "crop": {"min": [0, 0, 0.2], "max": [1, 1, 1]}}));
        assert!((sized["size"][2].as_f64().unwrap() - 80.0).abs() < 0.5 && sized["closed"] == true, "{sized}");
        let clean = a.fine("clean_scan", json!({"scan": id, "how": "light", "faces": "triangles", "count": 5000}));
        assert!(clean["closed"] == true && (2000..6000).contains(&clean["triangles"].as_u64().unwrap()), "{clean}");
        assert_eq!(a.call("view_scan", json!({"scan": id}))["content"][0]["type"], "image");
        a.refused("clean_scan", json!({"scan": id, "smooth": 99}), "smooth");
        let back = a.fine("clean_scan", json!({"scan": id, "undo": true}));
        assert!(back["cleaned"].is_null(), "{back}");
        let to = data.join("hound.3mf");
        a.fine("export_scan", json!({"scan": id, "path": to}));
        a.refused("export_scan", json!({"scan": id, "path": to}), "already there");
        for (from, kind) in [("surface", "las"), ("measured", "ply")] {
            let got = a.fine("export_points", json!({"scan": id, "path": data.join(format!("hound.{kind}")), "from": from, "count": 20000}));
            // The size that was set holds for the points too. Noise may stick out a little.
            let tall = got["to"][2].as_f64().unwrap() - got["from"][2].as_f64().unwrap();
            assert!(got["points"].as_u64().unwrap() > 15000 && got["millimeters"] == true && (tall - 80.0).abs() < 4.0, "{got}");
        }
        a.fine("delete_scan", json!({"scan": id}));
        assert!(a.fine("list_scans", json!({}))["scans"].as_array().unwrap().is_empty());
    }
    drop(a.1);
    a.0.wait().unwrap();
    std::fs::remove_dir_all(data).unwrap();
}
