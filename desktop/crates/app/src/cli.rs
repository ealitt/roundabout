//! The command line.
use crate::work::{self, Request};
use anyhow::{anyhow, bail, Context, Result};
use roundabout_engine::ffmpeg::Range;
use roundabout_engine::clean::{Clean, PRESETS};
use roundabout_engine::job::{Event, Job};
use roundabout_engine::pipeline::{overall, Input, Settings, STEPS};
use roundabout_engine::points::{self, Color, From};
use roundabout_engine::splat::{self, How};
use roundabout_engine::quality::{Kind, LEVELS, LEVERS};
use roundabout_engine::segment::Hint;
use roundabout_engine::{export, gpu, library, models, photos, picture};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;

const HELP: &str = "Roundabout: photos or a video of a small object in, a 3D model out.

roundabout-cli build FILES...     Build a model from photos, folders or videos
    --quality LEVEL               preview (default), low, medium, high or extra
    --out FILE                    Also export: .stl .3mf .obj .glb .ply (repeat for more)
    --name NAME
    --trim FROM-TO                Seconds of the video to use, like 3-42.5
    --fps N                       Frames to look at each second of video
    --cut auto                    Cut out the object with SAM 2
    --cut-at PICTURE@X,Y          The same, from a spot on the object (0 to 1). Repeat for
                                  more spots; --not-at marks spots that are not the object
    --cut-words \"red mug\"         Cut out what the words say, with SAM 3 (see models)
    --turntable                   The object was turned and the camera stood still
    --flash                       Place all photos at once, the way of FlashSfM. Quicker
    --keep-table                  Don't remove the surface it stands on
    --open-base                   Don't close the underside flat
    --length AXIS=MM              Real size along x, y or z
    --set CONTROL=VALUE           One of the controls under levers
    --card NAME                   auto (default), off, or a name from cards
roundabout-cli list               Finished scans
roundabout-cli export ID FILE     Export one again
roundabout-cli clean ID           Clean up a finished scan; its model as built is kept
    --how tidy|light|quads        Tidy it (default), 10,000 triangles for web and games, or
                                  even four-sided faces for sculpting
    --pieces PERCENT --spikes true|false --holes true|false --smooth 0-10
    --faces keep|fewer|triangles|quads --count N
    --out FILE                    Also export
    --undo                        Back to the model as it was built
roundabout-cli points ID FILE     A cloud of points of a scan, to .ply .xyz .pcd .las .glb
    --from surface|measured       Even over its surface (default), or as the photos measured
    --count N                     About how many points, 1000000 if not said
    --color own|none|#d08040      One for each point (default), none, or one for all
roundabout-cli splats FILE FILE   Gaussian splats (.ply .sog .splat .ksplat .spz) to points
    --count N --color COLOR       As above
    --all                         Every splat, not only the surface they show
    --background                  Keep the far surroundings and the sky
    --faint SHARE                 Leave out splats fainter than this, 0.1 if not said
roundabout-cli picture ID FILE    A picture of it (.png or .jpg)
roundabout-cli delete ID|--all    Delete one scan, or all of them
roundabout-cli examples           The example photos and video that come with the app
roundabout-cli log                What the window did last, line by line
roundabout-cli levers             Quality levels and every control
roundabout-cli cards              Graphics cards
roundabout-cli models             SAM 2 and SAM 3, and their licenses
roundabout-cli models get sam3    Read Meta's license, accept it, and download SAM 3
roundabout-cli models remove sam3
roundabout-cli models time        How fast SAM 2 reads a photo here
roundabout-cli mcp                Serve agents over MCP (standard input and output)

Add --json to build, list, examples, levers, cards and models for output that programs can read.";

/// The examples, as the command line and the MCP server give them out.
pub fn examples() -> Result<serde_json::Value> {
    let all = crate::examples::all();
    if all.is_empty() {
        bail!("The examples did not come with this copy of Roundabout.");
    }
    all.iter()
        .map(|e| {
            let f = e.files()?;
            // A video by its file, photos by their folder.
            let path = if f.len() == 1 { f[0].clone() } else { f[0].parent().unwrap().to_path_buf() };
            Ok(serde_json::json!({"example": e.id, "name": e.name, "about": e.about(), "path": path, "files": f.len(), "credit": format!("{} by {}. {}. {}", e.credit.title, e.credit.by, e.credit.license, e.credit.source)}))
        })
        .collect()
}

pub fn main() -> ExitCode {
    if run_all() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
/// → whether it went well
pub fn run_all() -> bool {
    run(std::env::args().skip(1).collect()).inspect_err(|e| eprintln!("{e:#}")).is_ok()
}

/// Flags and the words between them.
struct Args {
    words: Vec<String>,
    flags: Vec<(String, String)>,
}
const BARE: [&str; 9] = ["background", "flash", "undo", "json", "turntable", "keep-table", "open-base", "all", "help"];
fn parse(args: Vec<String>) -> Result<Args> {
    let mut a = Args { words: vec![], flags: vec![] };
    let mut it = args.into_iter();
    while let Some(w) = it.next() {
        let Some(f) = w.strip_prefix("--") else {
            a.words.push(w);
            continue;
        };
        if let Some((k, v)) = f.split_once('=').filter(|(k, _)| !["length", "set"].contains(k)) {
            a.flags.push((k.into(), v.into()));
        } else if BARE.contains(&f) {
            a.flags.push((f.into(), String::new()));
        } else {
            a.flags.push((f.into(), it.next().with_context(|| format!("--{f} needs a value"))?));
        }
    }
    Ok(a)
}
impl Args {
    fn all(&self, k: &str) -> Vec<&str> {
        self.flags.iter().filter(|f| f.0 == k).map(|f| f.1.as_str()).collect()
    }
    fn one(&self, k: &str) -> Option<&str> {
        self.all(k).pop()
    }
    fn has(&self, k: &str) -> bool {
        self.one(k).is_some()
    }
    fn only(&self, known: &[&str]) -> Result<()> {
        match self.flags.iter().find(|f| !known.contains(&f.0.as_str())) {
            Some(f) => bail!("There is no --{} here. Try: roundabout-cli help", f.0),
            None => Ok(()),
        }
    }
}

fn run(args: Vec<String>) -> Result<()> {
    let mut a = parse(args)?;
    let what = if a.words.is_empty() { String::new() } else { a.words.remove(0) };
    let json = a.has("json");
    let show = |v: serde_json::Value| println!("{}", serde_json::to_string_pretty(&v).unwrap());
    match what.as_str() {
        "build" => build(a),
        "mcp" => crate::mcp::serve(),
        "list" => {
            a.only(&["json"])?;
            let all = library::list();
            if json {
                show(serde_json::to_value(&all)?);
            } else {
                for e in all {
                    println!("{}  {}  {}, {} triangles", e.id, e.name, e.facts.quality, e.facts.triangles);
                }
            }
            Ok(())
        }
        "export" => {
            a.only(&["json"])?;
            let [id, to] = &a.words[..] else { bail!("roundabout-cli export ID FILE") };
            let (_, scan) = library::open(id)?;
            export::save(&scan, Path::new(to))?.iter().for_each(|p| println!("{}", p.display()));
            Ok(())
        }
        "points" => {
            a.only(&["from", "count", "color", "json"])?;
            let [id, to] = &a.words[..] else { bail!("roundabout-cli points ID FILE") };
            let from = match a.one("from").unwrap_or("surface") {
                "surface" => From::Surface,
                "measured" => From::Measured,
                w => bail!("--from is surface or measured, not {w}"),
            };
            let (c, mm) = work::scan_points(id, from, count(&a)?)?;
            points::save(&c, Path::new(to), Color::of(a.one("color").unwrap_or("own"))?, mm)?;
            println!("{}", if json { serde_json::json!({"file": to, "points": c.len(), "millimeters": mm}).to_string() } else { format!("{to}, {} points", c.len()) });
            Ok(())
        }
        "splats" => {
            a.only(&["count", "color", "all", "background", "faint", "json"])?;
            let [file, to] = &a.words[..] else { bail!("roundabout-cli splats FILE FILE") };
            let color = Color::of(a.one("color").unwrap_or("own"))?;
            let faint = a.one("faint").map_or(Ok(How::default().faint), str::parse).context("--faint takes a number from 0 to 1")?;
            let how = How { count: count(&a)?, surface: !a.has("all"), whole: a.has("background"), faint };
            let c = splat::to_points(&splat::read(Path::new(file))?, &how, &teller(json))?;
            points::save(&c, Path::new(to), color, false)?;
            if !json {
                eprintln!();
            }
            println!("{}", if json { serde_json::json!({"file": to, "points": c.len()}).to_string() } else { format!("{to}, {} points", c.len()) });
            Ok(())
        }
        "clean" => {
            a.only(&["how", "pieces", "spikes", "holes", "smooth", "faces", "count", "out", "undo", "json"])?;
            let [id] = &a.words[..] else { bail!("roundabout-cli clean ID --how {}", PRESETS.iter().map(|p| p.id).collect::<Vec<_>>().join("|")) };
            if a.has("undo") {
                let (_, mut scan) = library::open(id)?;
                library::keep_clean(id, &mut scan, None)?;
                println!("{id} is as it was built");
                return Ok(());
            }
            let own = a.flags.iter().filter(|f| !["how", "out", "json"].contains(&f.0.as_str())).map(|(k, v)| (k.clone(), serde_json::from_str(v).unwrap_or_else(|_| v.as_str().into()))).collect();
            let how = Clean::of(a.one("how").unwrap_or("tidy"), &own)?;
            let job = teller(json);
            let (e, scan) = work::clean(id, &how, &job)?;
            let mut files = vec![];
            for o in a.all("out") {
                files.extend(export::save(&scan, Path::new(o))?);
            }
            let done = e.cleaned.as_ref().unwrap();
            if json {
                println!("{}", serde_json::json!({"scan": e.id, "cleaned": done, "files": files}));
            } else {
                eprintln!();
                println!("{}", done.words(scan.longest_mm()));
                files.iter().for_each(|p| println!("{}", p.display()));
            }
            Ok(())
        }
        "picture" => {
            let [id, to] = &a.words[..] else { bail!("roundabout-cli picture ID FILE") };
            let (_, scan) = library::open(id)?;
            picture::sheet(&scan.finished(true), &[(25.0, 20.0), (145.0, 20.0), (265.0, 20.0)], 512, picture::Look::Color).save(to)?;
            println!("{to}");
            Ok(())
        }
        "delete" => {
            a.only(&["all"])?;
            if a.has("all") {
                println!("{} scans deleted", library::clear()?);
            } else {
                library::delete(a.words.first().context("roundabout-cli delete ID, or --all")?)?;
            }
            Ok(())
        }
        "levers" => {
            if json {
                show(levers());
            } else {
                for l in &LEVELS {
                    println!("{:8} {}", l.id, l.summary);
                }
                for l in LEVERS {
                    let values: Vec<String> = LEVELS.iter().map(|v| l.get(v).to_string()).collect();
                    let takes = match &l.kind {
                        Kind::Number { min, max, unit, .. } => format!("{min} to {max} {unit}"),
                        Kind::Choice(c) => c.iter().map(|x| x.0).collect::<Vec<_>>().join(", "),
                        Kind::Toggle => "true or false".into(),
                    };
                    println!("\n{}  ({})\n    {}: {}\n    by level: {}", l.id, takes.trim(), l.label, l.about, values.join(", "));
                }
            }
            Ok(())
        }
        "examples" => {
            a.only(&["json"])?;
            let all = examples()?;
            if json {
                show(all);
            } else {
                for e in all.as_array().unwrap() {
                    println!("{:8} {}, {}\n         {}\n         {}", e["example"].as_str().unwrap(), e["name"].as_str().unwrap(), e["about"].as_str().unwrap(), e["path"].as_str().unwrap(), e["credit"].as_str().unwrap());
                }
            }
            Ok(())
        }
        "log" => {
            a.only(&[])?;
            println!("{}", std::fs::read_to_string(roundabout_engine::log::path()).context("The window has not been opened yet")?);
            Ok(())
        }
        "cards" => {
            let all = gpu::cards();
            if json {
                show(serde_json::to_value(&all)?);
            } else if all.iter().all(|c| c.software) {
                println!("No graphics card found. Builds run on the processor.");
            } else {
                all.iter().filter(|c| !c.software).for_each(|c| println!("{}  ({}, {})", c.name, c.kind, c.through));
            }
            Ok(())
        }
        "models" => models_command(&a, json),
        "--version" | "version" => {
            println!("roundabout {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "" | "help" | "--help" | "-h" => {
            println!("{HELP}");
            Ok(())
        }
        w => bail!("There is no command {w}. Try: roundabout-cli help"),
    }
}

/// The levels and controls, for programs.
pub fn levers() -> serde_json::Value {
    let controls: Vec<serde_json::Value> = LEVERS
        .iter()
        .map(|l| {
            let mut v = serde_json::json!({"id": l.id, "group": l.group, "label": l.label, "about": l.about});
            match &l.kind {
                Kind::Number { min, max, step, unit } => {
                    v["type"] = "number".into();
                    v["min"] = (*min).into();
                    v["max"] = (*max).into();
                    v["step"] = (*step).into();
                    v["unit"] = (*unit).into();
                }
                Kind::Choice(c) => {
                    v["type"] = "choice".into();
                    v["values"] = c.iter().map(|x| x.0).collect();
                }
                Kind::Toggle => v["type"] = "true or false".into(),
            }
            v["by_level"] = LEVELS.iter().map(|x| (x.id.to_string(), l.get(x))).collect::<serde_json::Map<_, _>>().into();
            v
        })
        .collect();
    serde_json::json!({"levels": LEVELS.iter().map(|l| serde_json::json!({"id": l.id, "label": l.label, "summary": l.summary})).collect::<Vec<_>>(), "controls": controls})
}

fn models_command(a: &Args, json: bool) -> Result<()> {
    let family = |id: Option<&String>| models::FAMILIES.into_iter().find(|f| id.is_some_and(|i| i == f.id)).context("Which one: sam2 or sam3?");
    match a.words.first().map(String::as_str) {
        None => {
            for f in models::FAMILIES {
                let here = models::have(f).is_some();
                if json {
                    println!("{}", serde_json::json!({"id": f.id, "label": f.label, "does": f.does, "license": f.license, "license_url": f.license_url, "here": here, "accepted": models::accepted(f), "bytes": f.size()}));
                } else {
                    println!("{}  {} ({}, {})\n      {}", f.id, f.label, f.license, if here { "ready" } else { "not on this computer" }, f.does);
                }
            }
            Ok(())
        }
        Some("get") => {
            let f = family(a.words.get(1))?;
            if !models::accepted(f) {
                if !std::io::stdin().is_terminal() {
                    bail!("{} needs a person to read and accept its license. Run this in a terminal, or use the app.", f.label);
                }
                println!("{}\n\n{}\n\n{}", models::SAM_LICENSE, "-".repeat(60), models::SAM3_NOTICE);
                print!("\nDo you accept Meta's SAM License? Type yes to accept: ");
                std::io::stdout().flush()?;
                let mut line = String::new();
                std::io::stdin().lock().read_line(&mut line)?;
                if line.trim().to_lowercase() != "yes" {
                    println!("Nothing was downloaded.");
                    return Ok(());
                }
                models::accept(f)?;
            }
            let job = teller(false);
            models::fetch(f, &job)?;
            eprintln!();
            println!("{} is ready", f.label);
            Ok(())
        }
        Some("remove") => models::remove(family(a.words.get(1))?),
        Some("time") => {
            let begun = std::time::Instant::now();
            let (own, card) = roundabout_engine::segment::how_fast(&teller(false))?;
            println!("SAM 2 reads a photo in {own:.2} s on the processor");
            match card {
                Ok(s) => println!("and in {s:.2} s on the graphics chip, after {:.0} s to get ready", begun.elapsed().as_secs_f64() - 2.0 * (own + s)),
                Err(e) => println!("and not on the graphics chip: {e:#}"),
            }
            Ok(())
        }
        Some(w) => bail!("models {w} is not known. Try: get, remove or time"),
    }
}

/// Progress on one line of the terminal, or line by line as JSON.
fn count(a: &Args) -> Result<usize> {
    let n: usize = a.one("count").map_or(Ok(How::default().count), |v| v.replace(['_', ','], "").parse()).context("--count takes a whole number")?;
    if !(1..=points::MOST).contains(&n) {
        bail!("--count goes up to {}", points::MOST);
    }
    Ok(n)
}
fn teller(json: bool) -> std::sync::Arc<Job> {
    let last = Mutex::new((String::new(), 0u32));
    let live = std::io::stderr().is_terminal();
    Job::new(move |e| match e {
        Event::Log(t) if !json => eprintln!("{}{t}", if live { "\r\x1b[K" } else { "" }),
        Event::Log(t) => println!("{}", serde_json::json!({"log": t})),
        Event::Progress { step, fraction, note } => {
            let all = if ["download", "clean", "splats"].contains(&step) { fraction } else { overall(step, fraction) };
            let mut l = last.lock().unwrap();
            let now = (step.to_string(), (all * 100.0) as u32);
            if *l == now {
                return;
            }
            *l = now;
            let label = STEPS.iter().find(|s| s.0 == step).map_or(match step { "clean" => "Cleaning up", "splats" => "Points", _ => "Downloading" }, |s| s.2);
            if json {
                println!("{}", serde_json::json!({"step": step, "label": label, "done": (all * 1000.0).round() / 1000.0, "note": note}));
            } else if live {
                eprint!("\r\x1b[K{:3.0}%  {label}  {note}", all * 100.0);
                let _ = std::io::stderr().flush();
            }
        }
        Event::Live(_) => {}
    })
}

/// "3-42.5" → seconds.
pub fn range(text: &str) -> Result<Range> {
    let (a, b) = text.split_once('-').context("Write the part to use as FROM-TO, in seconds")?;
    let n = |t: &str| t.trim().parse::<f64>().map_err(|_| anyhow!("{t} is not a number of seconds"));
    let r = Range { from: if a.trim().is_empty() { 0.0 } else { n(a)? }, to: if b.trim().is_empty() { None } else { Some(n(b)?) } };
    if r.from < 0.0 || r.to.is_some_and(|t| t <= r.from) {
        bail!("The part to use has to end after it starts");
    }
    Ok(r)
}
/// Files and folders → inputs, with the same range and rate for every video.
pub fn inputs(paths: &[PathBuf], part: Range, rate: Option<f64>) -> Result<Vec<Input>> {
    if let Some(p) = paths.iter().find(|p| !p.exists()) {
        bail!("There is nothing at {}", p.display());
    }
    let list: Vec<Input> = photos::gather(paths).into_iter().map(|p| { let mut i = Input::new(p); if i.is_video() { i.range = part; i.rate = rate; } i }).collect();
    if list.is_empty() {
        bail!("No photos or videos found there");
    }
    Ok(list)
}

fn build(a: Args) -> Result<()> {
    a.only(&["quality", "out", "name", "trim", "fps", "cut", "cut-at", "not-at", "cut-words", "turntable", "flash", "keep-table", "open-base", "length", "set", "card", "json"])?;
    let part = a.one("trim").map(range).transpose()?.unwrap_or_default();
    let rate = a.one("fps").map(|v| v.parse::<f64>().ok().filter(|v| *v > 0.0).context("--fps needs a number above 0")).transpose()?;
    let inputs = inputs(&a.words.iter().map(PathBuf::from).collect::<Vec<_>>(), part, rate)?;
    let mut own = roundabout_engine::quality::Own::new();
    for s in a.all("set") {
        let (k, v) = s.split_once('=').context("--set needs CONTROL=VALUE")?;
        let v = serde_json::from_str(v).unwrap_or_else(|_| v.into());
        own.insert(k.into(), roundabout_engine::quality::lever(k)?.check(&v)?);
    }
    let spots = |k: &str| -> Result<Vec<(PathBuf, [f32; 2])>> {
        a.all(k)
            .iter()
            .map(|s| {
                let (p, at) = s.rsplit_once('@').context("Write it as PICTURE@X,Y")?;
                let v: Vec<f32> = at.split(',').filter_map(|v| v.trim().parse().ok()).filter(|v| (0.0..=1.0).contains(v)).collect();
                Ok((p.into(), v.try_into().map_err(|_| anyhow!("X and Y go from 0 to 1"))?))
            })
            .collect()
    };
    let (on, off) = (spots("cut-at")?, spots("not-at")?);
    let cut = if let Some(w) = a.one("cut-words") {
        Some(Hint::Words { words: w.into() })
    } else if let Some((p, _)) = on.first() {
        Some(Hint::Click { picture: p.clone(), on: on.iter().map(|o| o.1).collect(), off: off.iter().map(|o| o.1).collect() })
    } else {
        a.one("cut").map(|v| if v == "auto" { Ok(Hint::Auto) } else { bail!("--cut takes auto. Use --cut-at or --cut-words for more") }).transpose()?
    };
    if a.has("flash") {
        own.insert("flash".into(), true.into());
    }
    let settings = Settings { quality: a.one("quality").unwrap_or("preview").into(), own, remove_table: !a.has("keep-table"), flat_base: !a.has("open-base"), cut, turntable: a.has("turntable") };
    let length = a.one("length").map(|l| -> Result<(usize, f64)> {
        let (axis, mm) = l.split_once('=').context("Write it as --length z=120")?;
        Ok((["x", "y", "z"].iter().position(|x| *x == axis).context("The axis is x, y or z")?, mm.trim_end_matches("mm").parse()?))
    }).transpose()?;
    for o in a.all("out") {
        let ok = Path::new(o).extension().is_some_and(|e| export::FORMATS.iter().any(|f| e.eq_ignore_ascii_case(f.0)));
        if !ok {
            bail!("{o}: use one of these endings: {}", export::FORMATS.iter().map(|f| f.0).collect::<Vec<_>>().join(", "));
        }
    }
    let json = a.has("json");
    let job = teller(json);
    let r = Request { name: a.one("name").map_or_else(|| work::name_for(&inputs), Into::into), inputs, settings, card: a.one("card").unwrap_or("auto").into() };
    let (mut e, mut scan) = work::run(&r, &job)?;
    if let Some((axis, mm)) = length {
        if scan.set_length(axis, mm) {
            e = library::change(&e.id, None, Some(scan.edits))?;
        }
    }
    let mut files = vec![];
    for o in a.all("out") {
        files.extend(export::save(&scan, Path::new(o))?);
    }
    if json {
        println!("{}", serde_json::json!({"scan": e, "files": files}));
    } else {
        let f = &e.facts;
        eprintln!();
        println!("{}  {}: {} of {} pictures placed, {} triangles, {}, {:.0} s on {}", e.id, e.name, f.placed, f.used, f.triangles, if f.closed { "closed" } else { "not closed" }, f.seconds, f.device);
        if let Some(why) = &f.cut_missed {
            println!("Without the cut-out: {why}");
        }
        if let Some(t) = f.unseen() {
            println!("{t}");
        }
        if f.moved {
            println!("{}", roundabout_engine::model::MOVED);
        }
        files.iter().for_each(|p| println!("{}", p.display()));
    }
    Ok(())
}
