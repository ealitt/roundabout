//! An MCP server on standard input and output, so that an agent can scan things for a person.
//! It works on the same list of scans as the window.
use crate::cli;
use crate::work::{self, Request};
use anyhow::{bail, Context, Result};
use base64::Engine as _;
use roundabout_engine::clean::{Clean, PRESETS};
use roundabout_engine::job::{Event, Job, Trouble};
use roundabout_engine::library::{self, Entry};
use roundabout_engine::model::Scan;
use roundabout_engine::pipeline::{overall, Settings, STEPS};
use roundabout_engine::points::{self, Color, From};
use roundabout_engine::segment::Hint;
use roundabout_engine::splat::{self, How};
use roundabout_engine::{export, ffmpeg, gpu, log, models, picture, quality, sharp};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const GUIDE: &str = include_str!("../../../AGENTS.md");

#[derive(Default)]
struct State {
    step: String,
    note: String,
    done: f32,
    log: Vec<String>,
    /// The scan's id, or what went wrong.
    end: Option<std::result::Result<String, Value>>,
}
struct Build {
    id: String,
    job: Arc<Job>,
    state: Arc<(Mutex<State>, Condvar)>,
    begun: Instant,
}
#[derive(Default)]
struct Server {
    builds: Vec<Build>,
}

pub fn serve() -> Result<()> {
    log::open("Roundabout for agents", log::path().with_file_name(log::AGENTS));
    work::sweep();
    let mut s = Server::default();
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(m) => s.answer(&m),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(a) = answer {
            let mut o = stdout.lock();
            writeln!(o, "{a}")?;
            o.flush()?;
        }
    }
    s.builds.iter().for_each(|b| b.job.cancel());
    Ok(())
}

fn text(p: &str, about: &str) -> (String, Value) {
    (p.into(), json!({"type": "string", "description": about}))
}
fn tool(name: &str, about: &str, fields: Vec<(String, Value)>, must: &[&str], reads: bool, destroys: bool) -> Value {
    json!({
        "name": name,
        "description": about,
        "inputSchema": {"type": "object", "properties": fields.into_iter().collect::<Map<_, _>>(), "required": must, "additionalProperties": false},
        "annotations": {"readOnlyHint": reads, "destructiveHint": destroys, "openWorldHint": false},
    })
}
fn tools() -> Value {
    let id = || text("scan", "The scan's id, from list_scans or a finished build");
    let count = || ("count".to_string(), json!({"type": "integer", "minimum": 1, "maximum": points::MOST, "default": How::default().count, "description": "About how many points"}));
    let color = || text("color", "own (default): one plain color for each point. none: positions and directions only, the smallest file. Or one color for all of them, such as #d08040");
    let levels: Vec<&str> = quality::LEVELS.iter().map(|l| l.id).collect();
    json!([
        tool("read_guide", "How to get a good model with these tools. Read it once before the first build.", vec![], &[], true, false),
        tool("check_computer", "Graphics cards, FFmpeg, and which cut-out models are ready.", vec![], &[], true, false),
        tool("list_examples", "Example photos and one video that come with the app, with their paths and credits. Good for a first try. A model built from one needs the same credit.", vec![], &[], true, false),
        tool("read_log", "What was done, line by line: steps, times, memory, and anything the graphics card complained about. Read it when a build fails or looks wrong.", vec![("of".into(), json!({"type": "string", "enum": ["agent", "window"], "default": "agent", "description": "This server's own log, or that of the person's window"})), ("lines".into(), json!({"type": "integer", "minimum": 1, "maximum": 1000, "default": 100, "description": "The last so many"}))], &[], true, false),
        tool("list_controls", "Quality levels and every advanced control, with its range and its value at each level.", vec![], &[], true, false),
        tool("check_media", "Looks at photos, folders or videos before a build: how many, how sharp, what the filter would leave out.", vec![("paths".into(), json!({"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Full paths of photos, folders or videos"})), text("trim", "Seconds of a video to use, like 3-42.5")], &["paths"], true, false),
        tool("start_build", "Starts building a model and returns at once. Follow it with wait_for_build.", vec![
            ("paths".into(), json!({"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Full paths of photos, folders or videos of one object"})),
            ("quality".into(), json!({"type": "string", "enum": levels, "description": "Start with preview"})),
            text("name", "What to call the scan"),
            text("trim", "Seconds of a video to use, like 3-42.5"),
            ("fps".into(), json!({"type": "number", "exclusiveMinimum": 0, "description": "Frames to look at each second of video. Usually left out"})),
            ("cut_out".into(), json!({"description": "Cut the object out of its surroundings. \"auto\"; or a spot on it in one picture; or words, which need SAM 3", "oneOf": [
                {"type": "string", "enum": ["auto"]},
                {"type": "object", "properties": {"picture": {"type": "string", "description": "Full path of one of the photos"}, "on": {"type": "array", "items": {"type": "array", "items": {"type": "number", "minimum": 0, "maximum": 1}, "minItems": 2, "maxItems": 2}, "minItems": 1}, "off": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}}}, "required": ["picture", "on"], "additionalProperties": false},
                {"type": "object", "properties": {"words": {"type": "string"}}, "required": ["words"], "additionalProperties": false}]})),
            ("turntable".into(), json!({"type": "boolean", "description": "The object was turned and the camera stood still"})),
            ("remove_table".into(), json!({"type": "boolean", "default": true})),
            ("flat_base".into(), json!({"type": "boolean", "default": true, "description": "Close the underside flat, for printing"})),
            ("controls".into(), json!({"type": "object", "description": "Advanced: values by control id, from list_controls. {\"flash\": true} places all photos at once, the way of FlashSfM"})),
            text("card", "auto, off, or a card's name from check_computer"),
        ], &["paths"], false, false),
        tool("wait_for_build", "Waits for a build to finish, up to a time, and says how far it is.", vec![text("build", "From start_build"), ("seconds".into(), json!({"type": "integer", "minimum": 0, "maximum": 50, "default": 40}))], &["build"], true, false),
        tool("cancel_build", "Stops a build. Finished scans stay.", vec![text("build", "From start_build")], &["build"], false, false),
        tool("list_scans", "Finished scans on this computer, newest first.", vec![], &[], true, false),
        tool("get_scan", "Everything known about one scan: size, pictures placed, whether it is closed, time, settings.", vec![id()], &["scan"], true, false),
        tool("view_scan", "A picture of the model from three sides. Always look before you call it good.", vec![id(), ("shape_only".into(), json!({"type": "boolean", "description": "Gray, without color, to judge the surface"})), ("above".into(), json!({"type": "number", "minimum": -90, "maximum": 90, "description": "Degrees above the horizon, 20 by default"}))], &["scan"], true, false),
        tool("edit_scan", "Changes name, size, turn or crop of a finished scan. Each can be changed again later.", vec![
            id(), text("name", "A new name"),
            ("length".into(), json!({"type": "object", "description": "Real size, measured by the person. Never guess it", "properties": {"axis": {"type": "string", "enum": ["x", "y", "z"]}, "mm": {"type": "number", "exclusiveMinimum": 0}}, "required": ["axis", "mm"], "additionalProperties": false})),
            ("quarter_turn".into(), json!({"type": "string", "enum": ["x", "y", "z"], "description": "Turns it 90 degrees about this axis. z points up"})),
            ("crop".into(), json!({"type": "object", "description": "Keep this share of the model on each axis, 0 to 1", "properties": {"min": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, "max": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}}, "required": ["min", "max"], "additionalProperties": false})),
            ("reset".into(), json!({"type": "boolean", "description": "Take back every turn, crop and size"})),
        ], &["scan"], false, false),
        tool("clean_scan", "Cleans or lightens a finished scan: loose pieces, spikes, holes, noise, fewer triangles, or even four-sided faces. Color moves over, and fine shape too, as a normal map. Always starts from the model as built, which is kept; undo brings it back. Look at it after with view_scan. Takes seconds, up to a minute or two for a very fine model.", vec![
            id(),
            ("how".into(), json!({"type": "string", "enum": PRESETS.iter().map(|p| p.id).collect::<Vec<_>>(), "default": "tidy", "description": PRESETS.iter().map(|p| format!("{}: {}", p.id, p.about)).collect::<Vec<_>>().join(" ")})),
            ("pieces".into(), json!({"type": "number", "minimum": 0, "maximum": 100, "description": "Drop pieces smaller than this percentage of the largest one"})),
            ("spikes".into(), json!({"type": "boolean"})),
            ("holes".into(), json!({"type": "boolean"})),
            ("smooth".into(), json!({"type": "integer", "minimum": 0, "maximum": 10, "description": "How strongly noise is evened out. Edges stay"})),
            ("faces".into(), json!({"type": "string", "enum": ["keep", "fewer", "triangles", "quads"], "description": "fewer: as few as show the same shape. triangles and quads: about count of them"})),
            ("count".into(), json!({"type": "integer", "minimum": 500, "maximum": 5000000, "description": "Faces to aim for, at most 100000 with quads"})),
            ("undo".into(), json!({"type": "boolean", "description": "Take the clean-up back instead"})),
        ], &["scan"], false, false),
        tool("export_scan", "Writes the model to a file. The ending decides the kind: .3mf or .stl for printing, .obj or .glb with color, .ply.", vec![id(), text("path", "Full path to write to"), ("replace".into(), json!({"type": "boolean", "description": "Write over a file that is already there"}))], &["scan", "path"], false, false),
        tool("export_points", "Writes a finished scan as a cloud of points, for programs that want points and not a surface. The ending decides the kind: .ply (most programs), .xyz (plain text), .pcd, .las or .glb.", vec![
            id(), text("path", "Full path to write to"),
            ("from".into(), json!({"type": "string", "enum": ["surface", "measured"], "default": "surface", "description": "surface: points at even distances on the finished model. measured: what the photos measured, with gaps where they saw nothing. Older scans don't have it"})),
            count(), color(),
            ("replace".into(), json!({"type": "boolean", "description": "Write over a file that is already there"})),
        ], &["scan", "path"], false, false),
        tool("splats_to_points", "Turns a file of Gaussian splats into a cloud of points on the surface they show. No scan is needed. Takes seconds, up to a minute or two for many millions of points.", vec![
            text("file", "Full path of a .ply, .sog, .splat, .ksplat or .spz file of splats"), text("path", "Full path to write to: .ply, .xyz, .pcd, .las or .glb"),
            count(), color(),
            ("surface".into(), json!({"type": "boolean", "default": true, "description": "Only what can be seen from outside, laid flat, without fog, insides and loose specks. false: every splat gives its share"})),
            ("background".into(), json!({"type": "boolean", "default": false, "description": "Keep the far surroundings and the sky, not only the detailed middle"})),
            ("faint".into(), json!({"type": "number", "minimum": 0, "maximum": 1, "default": 0.1, "description": "Leave out splats fainter than this"})),
            ("replace".into(), json!({"type": "boolean", "description": "Write over a file that is already there"})),
        ], &["file", "path"], false, false),
        tool("delete_scan", "Deletes one finished scan for good. The photos stay. Only when the person asked.", vec![id()], &["scan"], false, true),
        tool("delete_all_scans", "Deletes every finished scan for good. The photos stay. Only when the person asked.", vec![("sure".into(), json!({"type": "boolean", "const": true}))], &["sure"], false, true),
    ])
}

impl Server {
    fn answer(&mut self, m: &Value) -> Option<Value> {
        let id = m.get("id").cloned()?; // notifications get no answer
        let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
        match m["method"].as_str().unwrap_or("") {
            "initialize" => {
                let asked = m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18");
                let known = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
                ok(json!({"protocolVersion": if known.contains(&asked) { asked } else { known[1] }, "capabilities": {"tools": {}}, "serverInfo": {"name": "roundabout", "version": env!("CARGO_PKG_VERSION")}, "instructions": "Turns photos or a video of one object into a 3D model on this computer. Call read_guide first."}))
            }
            "ping" => ok(json!({})),
            "tools/list" => ok(json!({"tools": tools()})),
            "tools/call" => {
                let args = m["params"]["arguments"].as_object().cloned().unwrap_or_default();
                match self.call(m["params"]["name"].as_str().unwrap_or(""), &args) {
                    Ok(Out::Json(v)) => ok(json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap()}], "structuredContent": v})),
                    Ok(Out::Text(t)) => ok(json!({"content": [{"type": "text", "text": t}]})),
                    Ok(Out::Picture(jpg, t)) => ok(json!({"content": [{"type": "image", "mimeType": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(jpg)}, {"type": "text", "text": t}]})),
                    Err(e) => ok(json!({"isError": true, "content": [{"type": "text", "text": format!("{e:#}")}]})),
                }
            }
            other => Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("{other} is not known")}})),
        }
    }

    fn build(&self, a: &Map<String, Value>) -> Result<&Build> {
        let id = a.get("build").and_then(Value::as_str).unwrap_or("");
        self.builds.iter().find(|b| b.id == id).with_context(|| format!("There is no build called {id}"))
    }

    fn call(&mut self, name: &str, a: &Map<String, Value>) -> Result<Out> {
        let word = |k: &str| a.get(k).and_then(Value::as_str);
        let yes = |k: &str| a.get(k).and_then(Value::as_bool);
        let known = tools().as_array().unwrap().iter().find(|t| t["name"] == name).cloned().with_context(|| format!("There is no tool called {name}"))?;
        for k in a.keys() {
            if known["inputSchema"]["properties"].get(k).is_none() {
                bail!("{name} has no field called {k}");
            }
        }
        for k in known["inputSchema"]["required"].as_array().unwrap() {
            if !a.contains_key(k.as_str().unwrap()) {
                bail!("{name} needs {}", k.as_str().unwrap());
            }
        }
        let scan = || library::open(word("scan").unwrap_or(""));
        Ok(match name {
            "read_guide" => Out::Text(GUIDE.into()),
            "check_computer" => Out::Json(json!({
                "cards": gpu::cards(),
                "processor_cores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
                "ffmpeg": ffmpeg::find(),
                "models": models::FAMILIES.map(|f| json!({"id": f.id, "label": f.label, "does": f.does, "license": f.license, "license_url": f.license_url, "ready": models::have(f).is_some() && models::accepted(f)})),
                "scans_on_disk_mb": library::size() / 1_000_000,
                "note": "SAM 3 comes with Meta's own license. Only the person can accept it, in the app or with: roundabout-cli models get sam3",
            })),
            "list_examples" => Out::Json(json!({"examples": cli::examples()?})),
            "read_log" => {
                let most = a.get("lines").and_then(Value::as_u64).unwrap_or(100).clamp(1, 1000) as usize;
                Out::Text(if word("of") == Some("window") {
                    let t = std::fs::read_to_string(log::path()).context("The window has not been opened on this computer yet")?;
                    let all: Vec<&str> = t.lines().collect();
                    all[all.len().saturating_sub(most)..].join("\n")
                } else {
                    log::tail(most).join("\n")
                })
            }
            "list_controls" => Out::Json(cli::levers()),
            "check_media" => Out::Json(check(&paths(a)?, word("trim"))?),
            "start_build" => {
                if let Some(b) = self.builds.iter().find(|b| b.state.0.lock().unwrap().end.is_none()) {
                    bail!("{} is still running. Wait for it or cancel it first.", b.id);
                }
                let part = word("trim").map(cli::range).transpose()?.unwrap_or_default();
                let inputs = cli::inputs(&paths(a)?, part, a.get("fps").and_then(Value::as_f64))?;
                let mut own = quality::Own::new();
                for (k, v) in a.get("controls").and_then(Value::as_object).into_iter().flatten() {
                    own.insert(k.clone(), quality::lever(k)?.check(v)?);
                }
                let cut = match a.get("cut_out") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if s == "auto" => Some(Hint::Auto),
                    Some(Value::Object(o)) if o.contains_key("words") => {
                        if !models::accepted(&models::SAM3) {
                            bail!("Words need SAM 3, and the person has not accepted Meta's license for it. Ask them to: in the app under Cut out the object, or with `roundabout-cli models get sam3`. You can't accept it for them. Meanwhile \"auto\" or a spot on the object works without it.");
                        }
                        Some(Hint::Words { words: o["words"].as_str().unwrap_or("").into() })
                    }
                    Some(v) => {
                        let mut v = v.clone();
                        v["by"] = "click".into();
                        Some(serde_json::from_value(v).context("cut_out was not understood")?)
                    }
                };
                let settings = Settings { quality: word("quality").unwrap_or("preview").into(), own, remove_table: yes("remove_table").unwrap_or(true), flat_base: yes("flat_base").unwrap_or(true), cut, turntable: yes("turntable").unwrap_or(false) };
                quality::tuned(&settings.quality, &settings.own)?;
                let r = Request { name: word("name").map_or_else(|| work::name_for(&inputs), Into::into), inputs, settings, card: word("card").unwrap_or("auto").into() };
                let id = format!("build-{}", self.builds.len() + 1);
                let b = start(id.clone(), r);
                self.builds.push(b);
                Out::Json(json!({"build": id, "next": "wait_for_build"}))
            }
            "wait_for_build" => {
                let b = self.build(a)?;
                let wait = Duration::from_secs(a.get("seconds").and_then(Value::as_u64).unwrap_or(40).min(50));
                let (s, _) = b.state.1.wait_timeout_while(b.state.0.lock().unwrap(), wait, |s| s.end.is_none()).unwrap();
                let mut v = json!({"build": b.id, "seconds_so_far": b.begun.elapsed().as_secs()});
                match &s.end {
                    None => {
                        v["state"] = "running".into();
                        v["step"] = s.step.clone().into();
                        v["note"] = s.note.clone().into();
                        v["done"] = ((s.done * 100.0).round() / 100.0).into();
                    }
                    Some(Ok(id)) => {
                        v["state"] = "ready".into();
                        v["report"] = report(&library::open(id)?);
                    }
                    Some(Err(e)) => {
                        v["state"] = "problem".into();
                        v["problem"] = e.clone();
                        v["log"] = s.log.iter().rev().take(8).rev().cloned().collect();
                    }
                }
                Out::Json(v)
            }
            "cancel_build" => {
                let b = self.build(a)?;
                b.job.cancel();
                Out::Json(json!({"build": b.id, "state": "stopping"}))
            }
            "list_scans" => Out::Json(json!({"scans": library::list().iter().map(|e| json!({"scan": e.id, "name": e.name, "made": e.made, "quality": e.facts.quality, "triangles": e.facts.triangles, "closed": e.facts.closed})).collect::<Vec<_>>()})),
            "get_scan" => Out::Json(report(&scan()?)),
            "view_scan" => {
                let (e, s) = scan()?;
                let up = a.get("above").and_then(Value::as_f64).unwrap_or(20.0);
                let look = if yes("shape_only") == Some(true) { picture::Look::Shape } else { picture::Look::Color };
                let img = picture::sheet(&s.finished(true), &[(0.0, up), (120.0, up), (240.0, up)], 448, look);
                Out::Picture(export::jpeg(&img)?, format!("{} from three sides, 120 degrees apart, {up} degrees above the horizon", e.name))
            }
            "edit_scan" => {
                let (e, mut s) = scan()?;
                if yes("reset") == Some(true) {
                    s.edits = Default::default();
                }
                if let Some(x) = word("quarter_turn") {
                    s.edits.quarter(axis(x)?);
                }
                if let Some(c) = a.get("crop") {
                    let (lo, hi) = s.turned();
                    let get = |k: &str| -> Result<[f32; 3]> { serde_json::from_value(c[k].clone()).context("crop needs min and max with three numbers each") };
                    let (p, q) = (get("min")?, get("max")?);
                    if (0..3).any(|i| !(p[i] >= 0.0 && q[i] <= 1.0 && p[i] < q[i])) {
                        bail!("Each min has to be smaller than its max, both between 0 and 1");
                    }
                    let at = |k: [f32; 3]| std::array::from_fn(|i| lo[i] + (hi[i] - lo[i]) * k[i]);
                    s.edits.crop = Some((at(p), at(q)));
                }
                if let Some(l) = a.get("length") {
                    if !s.set_length(axis(l["axis"].as_str().unwrap_or(""))?, l["mm"].as_f64().unwrap_or(0.0)) {
                        bail!("The length has to be above 0");
                    }
                }
                let e = library::change(&e.id, word("name"), Some(s.edits))?;
                Out::Json(report(&(e, s)))
            }
            "clean_scan" => {
                let id = word("scan").unwrap_or("").to_string();
                if yes("undo") == Some(true) {
                    let (_, mut s) = scan()?;
                    let e = library::keep_clean(&id, &mut s, None)?;
                    return Ok(Out::Json(report(&(e, s))));
                }
                let own = a.iter().filter(|(k, _)| !["scan", "how", "undo"].contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
                let how = Clean::of(word("how").unwrap_or("tidy"), &own)?;
                Out::Json(report(&work::clean(&id, &how, &Job::quiet())?))
            }
            "export_scan" => {
                let (_, s) = scan()?;
                let to = PathBuf::from(word("path").unwrap_or(""));
                if !to.is_absolute() {
                    bail!("Give the full path of the file to write");
                }
                if to.exists() && yes("replace") != Some(true) {
                    bail!("{} is already there. Pick another name, or set replace.", to.display());
                }
                let files = export::save(&s, &to)?;
                Out::Json(json!({"files": files, "millimeters": s.edits.mm_per_unit.is_some(), "note": if s.edits.mm_per_unit.is_some() { "At its real size" } else { "No size was set, so slicers will open it at a made-up one" }}))
            }
            "export_points" | "splats_to_points" => {
                let to = PathBuf::from(word("path").unwrap_or(""));
                if !to.is_absolute() {
                    bail!("Give the full path of the file to write");
                }
                if to.exists() && yes("replace") != Some(true) {
                    bail!("{} is already there. Pick another name, or set replace.", to.display());
                }
                let color = Color::of(word("color").unwrap_or("own"))?;
                let count = a.get("count").and_then(Value::as_u64).map_or(How::default().count, |n| n as usize);
                let (c, mm) = if name == "export_points" {
                    work::scan_points(word("scan").unwrap_or(""), if word("from") == Some("measured") { From::Measured } else { From::Surface }, count)?
                } else {
                    let faint = a.get("faint").and_then(Value::as_f64).map_or(How::default().faint, |v| v as f32);
                    let how = How { count, surface: yes("surface") != Some(false), whole: yes("background") == Some(true), faint };
                    (splat::to_points(&splat::read(Path::new(word("file").unwrap_or("")))?, &how, &Job::quiet())?, false)
                };
                points::save(&c, &to, color, mm)?;
                let (lo, hi) = roundabout_engine::solid::bounds(&c.pos);
                Out::Json(json!({"file": to, "points": c.len(), "millimeters": mm, "from": lo, "to": hi}))
            }
            "delete_scan" => {
                library::delete(word("scan").unwrap_or(""))?;
                Out::Json(json!({"deleted": 1}))
            }
            "delete_all_scans" => {
                if yes("sure") != Some(true) {
                    bail!("Set sure to true, and only when the person asked for it");
                }
                Out::Json(json!({"deleted": library::clear()?}))
            }
            _ => unreachable!(),
        })
    }
}
enum Out {
    Json(Value),
    Text(String),
    Picture(Vec<u8>, String),
}

fn axis(x: &str) -> Result<usize> {
    ["x", "y", "z"].iter().position(|a| *a == x).context("The axis is x, y or z")
}
fn paths(a: &Map<String, Value>) -> Result<Vec<PathBuf>> {
    let list: Vec<PathBuf> = a.get("paths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    if list.is_empty() || list.iter().any(|p| !p.is_absolute()) {
        bail!("paths needs full paths, like /home/me/photos");
    }
    Ok(list)
}

fn start(id: String, r: Request) -> Build {
    let state: Arc<(Mutex<State>, Condvar)> = Arc::default();
    let s = state.clone();
    let job = Job::new(move |e| {
        let mut s = s.0.lock().unwrap();
        match e {
            Event::Progress { step, fraction, note } => {
                s.step = STEPS.iter().find(|x| x.0 == step).map_or("Downloading a model", |x| x.2).into();
                s.done = s.done.max(if step == "download" { 0.0 } else { overall(step, fraction) });
                s.note = note;
            }
            Event::Log(t) => s.log.push(t),
            Event::Live(_) => {}
        }
    });
    let (j, s) = (job.clone(), state.clone());
    std::thread::spawn(move || {
        let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work::run(&r, &j)));
        let end = match end {
            Ok(Ok((e, _))) => Ok(e.id),
            Ok(Err(e)) => Err(match e.downcast_ref::<Trouble>() {
                Some(t) => serde_json::to_value(t).unwrap(),
                None => json!({"code": "failed", "title": format!("{e:#}"), "advice": "Try again, or try a lower quality."}),
            }),
            Err(_) => Err(json!({"code": "failed", "title": "The build broke off.", "advice": "Try again, or try a lower quality."})),
        };
        s.0.lock().unwrap().end = Some(end);
        s.1.notify_all();
    });
    Build { id, job, state, begun: Instant::now() }
}

fn report((e, s): &(Entry, Scan)) -> Value {
    let f = s.finished(false);
    let share = e.facts.placed as f64 / e.facts.used.max(1) as f64;
    let mut advice: Vec<String> = vec![];
    if share < 0.8 {
        advice.push("Fewer than 8 in 10 pictures found their place. More overlap between photos helps more than a higher level.".into());
    }
    if e.facts.shell {
        advice.push("Large parts were never seen, so this is a hollow wall, not a solid. Take photos of the missing sides.".into());
    }
    advice.extend(e.facts.unseen());
    if e.facts.moved {
        advice.push(roundabout_engine::model::MOVED.into());
    }
    if let Some(w) = &e.facts.cut_missed {
        advice.push(format!("Built without the cut-out. {w}"));
    }
    if !f.millimeters {
        advice.push("No real size yet. Ask the person for one measured length, then edit_scan.".into());
    }
    json!({
        "scan": e.id, "name": e.name, "quality": e.facts.quality, "closed": f.check.closed,
        "size": f.check.size, "size_unit": if f.millimeters { "mm" } else { "none, no size set" },
        "volume_ml": f.millimeters.then(|| (f.check.volume / 100.0).round() / 10.0),
        "triangles": f.check.triangles, "photo_color": s.shape().1.is_some(),
        "cleaned": s.cleaned.as_ref().map(|c| json!({"did": c.done.words(s.longest_mm()), "how": c.done.how, "triangles_as_built": c.done.before, "four_sided": c.done.quads, "moved_share": c.done.moved, "moved_most_share": c.done.moved_most, "undo": "clean_scan with undo"})),
        "pictures": {"given": e.facts.given, "used": e.facts.used, "placed": e.facts.placed, "left_out": e.sorted},
        "placed_share": (share * 100.0).round() / 100.0, "seconds": e.facts.seconds.round(), "worked_on": e.facts.device, "placed_by": e.facts.placed_by.as_deref().unwrap_or("the usual way"), "settings": e.settings, "advice": advice,
    })
}

fn check(list: &[PathBuf], trim: Option<&str>) -> Result<Value> {
    let part = trim.map(cli::range).transpose()?.unwrap_or_default();
    let inputs = cli::inputs(list, part, None)?;
    let (videos, stills): (Vec<_>, Vec<_>) = inputs.iter().partition(|i| i.is_video());
    let paths: Vec<PathBuf> = stills.iter().map(|i| i.path.clone()).collect();
    let looked = roundabout_engine::pipeline::look(&paths, 1.0);
    let blurry: Vec<&Path> = looked.iter().filter(|l| !l.1).map(|l| l.0.as_path()).collect();
    let mut clips = vec![];
    for v in &videos {
        let c = ffmpeg::probe(&v.path)?;
        let seconds = v.range.seconds(&c);
        let rate = (90.0 * 6.0 / seconds).clamp(0.2, c.fps);
        let s = ffmpeg::survey(&v.path, v.range, rate, &c, &Job::quiet())?;
        let why = sharp::pick(&s, 90, 1.0);
        let n = |w: sharp::Why| why.iter().filter(|x| **x == w).count();
        clips.push(json!({"path": v.path, "seconds": c.seconds, "used_seconds": seconds, "fps": c.fps, "size": [c.w, c.h], "frames_looked_at": s.len(), "sharp_frames_at_preview": n(sharp::Why::Kept), "blurry": n(sharp::Why::Blurry), "standing_still": n(sharp::Why::Still), "too_dark_or_bright": n(sharp::Why::Exposure)}));
    }
    let good = paths.len() - blurry.len();
    let advice = if videos.is_empty() && good < 20 { "Under 20 sharp photos usually leaves holes. 30 to 80, all the way around, work best." } else { "Looks fine. Start with preview." };
    Ok(json!({"photos": paths.len(), "sharp_photos": good, "blurry_photos": blurry, "videos": clips, "advice": advice}))
}
