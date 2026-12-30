//! Cutting the object out of the photos. SAM 2 needs a hint for every photo and nobody has to
//! give them: once the photos are placed, points on the object can be drawn into any of them.
//! SAM 3 finds the object from words.
use crate::carve::{self, Outline, View};
use crate::fuse::Cloud;
use crate::job::{trouble, Job};
use crate::models;
use crate::object::{self, Shape};
use crate::photos::Photo;
use crate::views::{Cam, Focus};
use anyhow::{anyhow, bail, Context, Result};
use image::RgbImage;
use ort::session::Session;
use ort::value::{DynValue, Tensor, ValueType};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{mpsc, OnceLock};
use std::time::Instant;

/// How the person says what the object is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "lowercase")]
pub enum Hint {
    /// Whatever the photos go around.
    Auto,
    /// Spots on the object, and off it, in one picture: 0..1 across and down.
    Click { picture: PathBuf, on: Vec<[f32; 2]>, #[serde(default)] off: Vec<[f32; 2]> },
    /// In words, found by SAM 3.
    Words { words: String },
}

// ── ONNX Runtime ────────────────────────────────────────────────────────────────
fn library() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["onnxruntime.dll"] } else if cfg!(target_os = "macos") { &["libonnxruntime.dylib"] } else { &["libonnxruntime.so"] };
    std::env::var_os("ROUNDABOUT_ONNX").map(PathBuf::from).or_else(|| models::beside().into_iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file()))
}
fn runtime() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<std::result::Result<ort::environment::Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        let lib = library().ok_or("ONNX Runtime was not found next to Roundabout")?;
        ort::init_from(&lib).map_err(|e| format!("{}: {e}", lib.display()))?.with_name("roundabout").with_telemetry(false).build().map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| anyhow!("{e}"))
}
fn session(path: &std::path::Path, card: bool) -> Result<Session> {
    let mut b = Session::builder(runtime()?).map_err(|e| anyhow!("{e}"))?;
    if card {
        #[cfg(target_os = "macos")]
        let own = {
            // Core ML compiles a model before its first use. Kept, that happens once.
            let kept = models::data_dir().join("coreml");
            std::fs::create_dir_all(&kept)?;
            [ort::ep::CoreML::default().with_model_format(ort::ep::coreml::ModelFormat::MLProgram).with_static_input_shapes(true).with_model_cache_dir(kept.to_string_lossy()).build().error_on_failure()]
        };
        #[cfg(target_os = "windows")]
        let own = [ort::ep::DirectML::default().build().error_on_failure()];
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let own = [ort::ep::CUDA::default().build().error_on_failure()];
        b = b.with_execution_providers(own).map_err(|e| anyhow!("{e}"))?;
    }
    b.commit_from_file(path).map_err(|e| anyhow!("{e}"))
}
fn open(path: &std::path::Path) -> Result<Session> {
    session(path, false)
}

/// The large part of a model. It starts on the processor at once. Meanwhile the graphics
/// card gets it ready and tries it out, which can take minutes, and takes over if it turns
/// out clearly faster.
struct Reader {
    now: Session,
    /// The card's one, and the seconds it takes for a photo.
    coming: Option<mpsc::Receiver<Result<(Session, f64)>>>,
    /// The processor's best time.
    slow: f64,
    on_card: bool,
}
/// Reads an empty photo twice. The first time warms up, the second one counts.
fn trial(mut s: Session) -> Result<(Session, f64)> {
    let ValueType::Tensor { shape, .. } = s.inputs()[0].dtype().clone() else { return Err(anyhow!("not a picture")) };
    let shape: Vec<i64> = shape.iter().map(|v| (*v).max(1)).collect();
    let x = floats(shape.clone(), vec![0.0; shape.iter().product::<i64>() as usize])?;
    let mut took = 0.0;
    for _ in 0..2 {
        let begun = Instant::now();
        let name = s.inputs()[0].name().to_string();
        run(&mut s, vec![(Cow::from(name.as_str()), x.view().into())])?;
        took = begun.elapsed().as_secs_f64();
    }
    Ok((s, took))
}
impl Reader {
    fn open(path: &std::path::Path, card: bool) -> Result<Reader> {
        let now = open(path)?;
        // An Intel Mac has nothing that Core ML is quick on, and trying it takes minutes.
        let card = card && !cfg!(all(target_os = "macos", target_arch = "x86_64"));
        let coming = card.then(|| {
            let (tell, coming) = mpsc::channel();
            let path = path.to_path_buf();
            std::thread::spawn(move || {
                let _ = tell.send(session(&path, true).and_then(trial));
            });
            coming
        });
        Ok(Reader { now, coming, slow: f64::MAX, on_card: false })
    }
    fn read(&mut self, x: &DynValue) -> Result<HashMap<String, DynValue>> {
        if self.slow < f64::MAX {
            match self.coming.as_ref().map(|c| c.try_recv()) {
                Some(Ok(Ok((s, took)))) => {
                    crate::log::note(format!("SAM: {took:.2} s a photo on the graphics chip, {:.2} s on the processor", self.slow));
                    if took < self.slow * 0.8 {
                        self.now = s;
                        self.on_card = true;
                    }
                    self.coming = None;
                }
                Some(Ok(Err(e))) => {
                    crate::log::note(format!("SAM stays on the processor: {e:#}"));
                    self.coming = None;
                }
                Some(Err(mpsc::TryRecvError::Disconnected)) => self.coming = None,
                _ => {}
            }
        }
        let name = self.now.inputs()[0].name().to_string();
        let begun = Instant::now();
        let out = run(&mut self.now, vec![(Cow::from(name.as_str()), x.view().into())]);
        if !self.on_card {
            self.slow = self.slow.min(begun.elapsed().as_secs_f64());
        }
        out
    }
}
/// Seconds that SAM 2 takes to read a photo, on the processor and on the graphics chip.
pub fn how_fast(job: &Job) -> Result<(f64, Result<f64>)> {
    let f = models::fetch(&models::SAM2, job)?;
    Ok((trial(open(&f[0])?)?.1, session(&f[0], true).and_then(trial).map(|t| t.1)))
}

type Named<'a> = Vec<(Cow<'a, str>, ort::session::SessionInputValue<'a>)>;
fn floats(shape: Vec<i64>, v: Vec<f32>) -> Result<DynValue> {
    Ok(Tensor::from_array((shape, v)).map_err(|e| anyhow!("{e}"))?.into_dyn())
}
fn whole(shape: Vec<i64>, v: Vec<i64>) -> Result<DynValue> {
    Ok(Tensor::from_array((shape, v)).map_err(|e| anyhow!("{e}"))?.into_dyn())
}
/// Every output by name.
fn run(s: &mut Session, give: Named) -> Result<HashMap<String, DynValue>> {
    let mut out = s.run(give).map_err(|e| anyhow!("{e}"))?;
    let names: Vec<String> = out.keys().map(str::to_string).collect();
    Ok(names.into_iter().filter_map(|n| { let v = out.remove(&n)?; Some((n, v)) }).collect())
}
fn numbers(v: &DynValue) -> Result<(Vec<i64>, Vec<f32>)> {
    let (s, d) = v.try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
    Ok((s.to_vec(), d.to_vec()))
}
fn planes(img: &RgbImage, side: u32, mean: [f32; 3], spread: [f32; 3]) -> Vec<f32> {
    let img = crate::photos::shrink(img.clone(), side, side);
    let n = (side * side) as usize;
    let mut x = vec![0f32; 3 * n];
    for (i, p) in img.as_raw().chunks_exact(3).enumerate() {
        for c in 0..3 {
            x[c * n + i] = (p[c] as f32 / 255.0 - mean[c]) / spread[c];
        }
    }
    x
}

/// An outline and how sure the model is of it.
#[derive(Clone)]
pub struct Found {
    pub outline: Outline,
    pub sure: f32,
}
impl Found {
    pub fn share(&self) -> f32 {
        self.outline.on.iter().map(|v| *v as u32).sum::<u32>() as f32 / self.outline.on.len() as f32
    }
    /// Good enough to build on.
    fn sound(&self) -> bool {
        self.sure > 0.5 && self.share() > 0.001 && self.share() < 0.92
    }
    fn bounds(&self) -> [f32; 4] {
        let (w, h) = (self.outline.w, self.outline.h);
        let mut b = [1.0f32, 1.0, 0.0, 0.0];
        for (i, _) in self.outline.on.iter().enumerate().filter(|x| *x.1 != 0) {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            b = [b[0].min(x / w as f32), b[1].min(y / h as f32), b[2].max((x + 1.0) / w as f32), b[3].max((y + 1.0) / h as f32)];
        }
        b
    }
}

// ── SAM 2 ───────────────────────────────────────────────────────────────────────
const LOW: usize = 256;
#[derive(Default, Clone, Debug)]
pub struct Prompt {
    /// Left, top, right, bottom; points on and off the object. All 0..1.
    pub area: Option<[f32; 4]>,
    pub on: Vec<[f32; 2]>,
    pub off: Vec<[f32; 2]>,
    /// The box is only around the part that is known; the object may go past it.
    pub loose: bool,
}
struct Answer {
    raw: Vec<f32>,
    sure: f32,
    area: f32,
    rough: f32,
}
impl Answer {
    fn new(raw: Vec<f32>, sure: f32) -> Answer {
        let (mut area, mut edge) = (0, 0);
        for i in 0..raw.len() {
            let on = raw[i] > 0.0;
            area += on as u32;
            edge += (i % LOW > 0 && (raw[i - 1] > 0.0) != on) as u32 + (i >= LOW && (raw[i - LOW] > 0.0) != on) as u32;
        }
        // How ragged the edge is for its size (a disc: 5).
        Answer { sure, area: area as f32 / raw.len() as f32, rough: edge as f32 / (area.max(1) as f32).sqrt(), raw }
    }
    fn holds(&self, points: &[[f32; 2]]) -> bool {
        points.iter().all(|p| self.raw[((p[1] * LOW as f32) as usize).min(LOW - 1) * LOW + ((p[0] * LOW as f32) as usize).min(LOW - 1)] > 0.0)
    }
    fn beyond(&self, b: &[f32; 4]) -> f32 {
        let (mut area, mut off) = (0, 0);
        for (i, _) in self.raw.iter().enumerate().filter(|r| *r.1 > 0.0) {
            let (x, y) = ((i % LOW) as f32, (i / LOW) as f32);
            let l = LOW as f32;
            area += 1;
            off += (x < (b[0] * l).floor() || y < (b[1] * l).floor() || x >= b[2] * l || y >= b[3] * l) as u32;
        }
        off as f32 / area.max(1) as f32
    }
}
fn best(list: Vec<Answer>, worth: impl Fn(&Answer) -> f32) -> Answer {
    list.into_iter().max_by(|a, b| worth(a).total_cmp(&worth(b))).unwrap()
}

pub struct Sam2 {
    image: Reader,
    mask: Session,
    /// The photo it has read last.
    read: Option<(String, HashMap<String, DynValue>)>,
}
impl Sam2 {
    pub fn open(card: bool, job: &Job) -> Result<Sam2> {
        let files = models::fetch(&models::SAM2, job)?;
        // The outlines are quick on the processor; only reading the photo gains from a card.
        Ok(Sam2 { image: Reader::open(&files[0], card)?, mask: open(&files[1])?, read: None })
    }
    fn look(&mut self, key: &str, img: &dyn Fn() -> Result<RgbImage>) -> Result<()> {
        if self.read.as_ref().is_some_and(|r| r.0 == key) {
            return Ok(());
        }
        let x = floats(vec![1, 3, 1024, 1024], planes(&img()?, 1024, [0.485, 0.456, 0.406], [0.229, 0.224, 0.225]))?;
        let out = self.image.read(&x)?;
        self.read = Some((key.into(), out));
        Ok(())
    }
    /// One question → four answers: one for clear prompts, then a part, a bigger part, all.
    fn ask(&mut self, area: Option<[f32; 4]>, p: &Prompt, hint: Option<&[f32]>) -> Result<Vec<Answer>> {
        let mut spots: Vec<[f32; 2]> = area.iter().flat_map(|b| [[b[0], b[1]], [b[2], b[3]]]).collect();
        // 2 and 3 are a box's corners, 1 is on the object, 0 is off it; without a box, a filler.
        let mut kinds: Vec<f32> = area.iter().flat_map(|_| [2.0, 3.0]).collect();
        p.on.iter().for_each(|q| { spots.push(*q); kinds.push(1.0) });
        p.off.iter().for_each(|q| { spots.push(*q); kinds.push(0.0) });
        if area.is_none() {
            spots.push([0.0; 2]);
            kinds.push(-1.0);
        }
        let n = spots.len() as i64;
        let read = &self.read.as_ref().context("no photo read")?.1;
        let mut give: Named = read.iter().map(|(k, v)| (Cow::from(k.as_str()), v.view().into())).collect();
        for (k, v) in [
            ("point_coords", floats(vec![1, n, 2], spots.iter().flatten().map(|v| v * 1024.0).collect())?),
            ("point_labels", floats(vec![1, n], kinds)?),
            ("mask_input", floats(vec![1, 1, LOW as i64, LOW as i64], hint.map_or_else(|| vec![0.0; LOW * LOW], |h| h.iter().map(|v| v.clamp(-32.0, 32.0)).collect()))?),
            ("has_mask_input", floats(vec![1], vec![hint.is_some() as u8 as f32])?),
            ("orig_im_size", whole(vec![2], vec![LOW as i64; 2])?),
        ] {
            give.push((k.into(), v.into()));
        }
        let out = run(&mut self.mask, give)?;
        let (_, sure) = numbers(out.get("iou_predictions").context("no answer")?)?;
        let (_, low) = numbers(out.get("low_res_masks").context("no answer")?)?;
        Ok(sure.iter().zip(low.chunks_exact(LOW * LOW)).map(|(s, r)| Answer::new(r.to_vec(), *s)).collect())
    }
    pub fn cut(&mut self, key: &str, img: &dyn Fn() -> Result<RgbImage>, p: &Prompt) -> Result<Found> {
        self.look(key, img)?;
        let worth = |a: &Answer| a.sure - 0.02 * a.rough;
        let pick = if let (true, Some(b)) = (p.loose, p.area) {
            // Held to a box that leaves part of the object out, the model returns a torn
            // outline. So: a roomier box, and no box at all. The smooth and sure answer that
            // holds every known spot wins, and goes back in as a hint for the final one.
            let (w, h) = ((b[2] - b[0]) * 0.2, (b[3] - b[1]) * 0.2);
            let room = [(b[0] - w).max(0.0), (b[1] - h).max(0.0), (b[2] + w).min(1.0), (b[3] + h).min(1.0)];
            let mut all = self.ask(Some(room), p, None)?;
            all.extend(self.ask(None, p, None)?);
            if all.iter().any(|a| a.holds(&p.on)) {
                all.retain(|a| a.holds(&p.on));
            }
            let worth = |a: &Answer| worth(a) - a.beyond(&room);
            let pick = best(all, worth);
            let last = self.ask(Some(room), p, Some(&pick.raw))?.swap_remove(0);
            if worth(&last) > worth(&pick) { last } else { pick }
        } else {
            // One lone point: the biggest sensible thing around it is meant.
            let alone = p.area.is_none() && p.on.len() == 1;
            let list = self.ask(p.area, p, None)?;
            let first = if alone {
                list.into_iter().reduce(|a, b| if b.sure > a.sure + 0.08 || (b.sure > a.sure - 0.08 && b.area > a.area && b.area < 0.8) { b } else { a }).unwrap()
            } else {
                list.into_iter().next().unwrap()
            };
            if p.on.is_empty() {
                first
            } else {
                let mut all = self.ask(p.area, p, Some(&first.raw))?;
                all.retain(|a| !alone || a.area > first.area * 0.8);
                all.push(first);
                best(all, worth)
            }
        };
        let mut o = Outline { w: LOW, h: LOW, on: pick.raw.iter().map(|v| (*v > 0.0) as u8).collect() };
        o.tidy();
        Ok(Found { outline: o, sure: pick.sure })
    }
}

// ── SAM 3 ───────────────────────────────────────────────────────────────────────
/// CLIP's way of cutting words into numbers, from the model's own tokenizer.json.
pub struct Tokens {
    vocab: HashMap<String, i64>,
    ranks: HashMap<(String, String), usize>,
}
impl Tokens {
    pub fn read(text: &str) -> Result<Tokens> {
        let v: serde_json::Value = serde_json::from_str(text)?;
        let vocab = v["model"]["vocab"].as_object().context("no vocabulary")?.iter().filter_map(|(k, v)| Some((k.clone(), v.as_i64()?))).collect();
        let ranks = v["model"]["merges"]
            .as_array()
            .context("no merges")?
            .iter()
            .enumerate()
            .filter_map(|(i, m)| match m {
                serde_json::Value::String(s) => s.split_once(' ').map(|(a, b)| ((a.to_string(), b.to_string()), i)),
                m => Some(((m[0].as_str()?.to_string(), m[1].as_str()?.to_string()), i)),
            })
            .collect();
        Ok(Tokens { vocab, ranks })
    }
    /// → 32 numbers, and which of them count.
    pub fn encode(&self, words: &str) -> (Vec<i64>, Vec<i64>) {
        const LEN: usize = 32;
        let id = |s: &str| self.vocab.get(s).copied();
        let end = id("<|endoftext|>").unwrap_or(49407);
        let mut out = vec![id("<|startoftext|>").unwrap_or(49406)];
        for piece in split(&words.to_lowercase()) {
            let mut parts: Vec<String> = piece.bytes().map(|b| visible(b).to_string()).collect();
            if let Some(l) = parts.last_mut() {
                l.push_str("</w>");
            }
            while let Some((rank, at)) = parts.windows(2).enumerate().filter_map(|(i, p)| Some((*self.ranks.get(&(p[0].clone(), p[1].clone()))?, i))).min() {
                let _ = rank;
                let b = parts.remove(at + 1);
                parts[at].push_str(&b);
            }
            out.extend(parts.iter().map(|p| id(p).unwrap_or(end)));
        }
        out.truncate(LEN - 1);
        out.push(end);
        let n = out.len();
        out.resize(LEN, end);
        (out, (0..LEN).map(|i| (i < n) as i64).collect())
    }
}
/// Runs of letters, single digits, runs of anything else.
fn split(s: &str) -> Vec<String> {
    let kind = |c: char| if c.is_alphabetic() { 0 } else if c.is_numeric() { 1 } else if c.is_whitespace() { 2 } else { 3 };
    let mut out: Vec<String> = vec![];
    let mut last = 2;
    for c in s.chars() {
        let k = kind(c);
        if k != 2 {
            if k == last && k != 1 { out.last_mut().unwrap().push(c) } else { out.push(c.into()) }
        }
        last = k;
    }
    out
}
/// Bytes as printable letters: the vocabulary is written in them.
fn visible(b: u8) -> char {
    let plain = |b: u8| (33..=126).contains(&b) || (161..=172).contains(&b) || b >= 174;
    if plain(b) { b as char } else { char::from_u32(256 + (0..b).filter(|x| !plain(*x)).count() as u32).unwrap() }
}

pub struct Sam3 {
    vision: Reader,
    decoder: Session,
    features: DynValue,
    counts: Vec<i64>,
    side: u32,
}
impl Sam3 {
    pub fn open(words: &str, card: bool, job: &Job) -> Result<Sam3> {
        if !models::accepted(&models::SAM3) {
            return Err(trouble("sam3-terms", ""));
        }
        let f = models::fetch(&models::SAM3, job)?;
        Self::from_files(&f[0], &f[1], &f[2], &f[3], words, card)
    }
    pub fn from_files(vision: &std::path::Path, text: &std::path::Path, decoder: &std::path::Path, tokens: &std::path::Path, words: &str, card: bool) -> Result<Sam3> {
        let (ids, counts) = Tokens::read(&std::fs::read_to_string(tokens)?)?.encode(words);
        // The words are read once, and then that part can go: it is large.
        let mut t = open(text)?;
        let out = run(&mut t, vec![("input_ids".into(), whole(vec![1, 32], ids)?.into()), ("attention_mask".into(), whole(vec![1, 32], counts.clone())?.into())])?;
        let features = out.into_iter().find(|(k, _)| k == "text_features").context("no text features")?.1;
        let vision = Reader::open(vision, card)?;
        let side = match vision.now.inputs()[0].dtype() {
            ValueType::Tensor { shape, .. } => shape.last().copied().filter(|v| *v > 0).unwrap_or(1008) as u32,
            _ => 1008,
        };
        Ok(Sam3 { vision, decoder: open(decoder)?, features, counts, side })
    }
    /// Everything in the photo that the words fit, surest first.
    pub fn find(&mut self, img: &RgbImage) -> Result<Vec<Found>> {
        let s = self.side as i64;
        let x = floats(vec![1, 3, s, s], planes(img, self.side, [0.5; 3], [0.5; 3]))?;
        let seen = self.vision.read(&x)?;
        let mut give: Named = vec![];
        let wants: Vec<(String, bool)> = self.decoder.inputs().iter().map(|i| (i.name().to_string(), format!("{:?}", i.dtype()).contains("Bool"))).collect();
        for (n, truth) in &wants {
            if n == "text_features" {
                give.push((n.clone().into(), self.features.view().into()));
            } else if n.contains("mask") && !seen.contains_key(n) {
                let v = if *truth { Tensor::from_array((vec![1i64, 32], self.counts.iter().map(|v| *v != 0).collect::<Vec<bool>>())).map_err(|e| anyhow!("{e}"))?.into_dyn() } else { whole(vec![1, 32], self.counts.clone())? };
                give.push((n.clone().into(), v.into()));
            } else {
                give.push((n.clone().into(), seen.get(n).with_context(|| format!("the model wants {n}"))?.view().into()));
            }
        }
        let out = run(&mut self.decoder, give)?;
        let (_, logits) = numbers(out.get("pred_logits").context("no scores")?)?;
        let (shape, masks) = numbers(out.get("pred_masks").context("no outlines")?)?;
        let sigmoid = |v: f32| 1.0 / (1.0 + (-v).exp());
        let there = match out.get("presence_logits") {
            Some(p) => sigmoid(numbers(p)?.1[0]),
            None => 1.0,
        };
        let (w, h) = (shape[shape.len() - 1] as usize, shape[shape.len() - 2] as usize);
        let mut found: Vec<Found> = logits
            .iter()
            .zip(masks.chunks_exact(w * h))
            .map(|(l, m)| (sigmoid(*l) * there, m))
            .filter(|x| x.0 > 0.4)
            .map(|(sure, m)| {
                let mut o = Outline { w, h, on: m.iter().map(|v| (*v > 0.0) as u8).collect() };
                o.tidy();
                Found { outline: o, sure }
            })
            .collect();
        found.sort_by(|a, b| b.sure.total_cmp(&a.sure));
        Ok(found)
    }
}

// ── From a hint to outlines in many photos ──────────────────────────────────────
/// Where the object is in one photo: a box around it and a few points well inside it.
pub fn prompt_for(view: &View, near: Option<&carve::Seen>, pos: &[[f32; 3]]) -> Option<Prompt> {
    let (mut us, mut vs, mut all, mut seen) = (vec![], vec![], vec![], vec![]);
    let mut out = 0;
    for p in pos.iter().step_by((pos.len() / 6000).max(1)) {
        let Some([u, v, d]) = view.look(p) else { continue };
        let q = [u as f32, v as f32];
        all.push(q);
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            out += 1;
            continue;
        }
        us.push(q[0]);
        vs.push(q[1]);
        let n = near.map_or(0.0, |s| s.at(u, v));
        if n == 0.0 || d as f32 <= n * 1.03 {
            seen.push(q);
        }
    }
    if us.len() < 20 || seen.len() < 8 || out > us.len() * 2 {
        return None;
    }
    // A few strays must not stretch the box.
    us.sort_by(f32::total_cmp);
    vs.sort_by(f32::total_cmp);
    let at = |l: &[f32], q: f32| l[((q * (l.len() - 1) as f32).round() as usize).min(l.len() - 1)];
    let b = [at(&us, 0.004), at(&vs, 0.004), at(&us, 0.996), at(&vs, 0.996)];
    let (w, h) = ((b[2] - b[0]).max(1e-4), (b[3] - b[1]).max(1e-4));
    let depth = depth_inside(&all, &b);
    let some: Vec<([f32; 2], u8)> = seen.iter().step_by((seen.len() / 300).max(1)).map(|q| (*q, depth(q))).collect();
    let full = some.iter().map(|s| s.1).max()?;
    let left: Vec<_> = some.into_iter().filter(|s| s.1 >= (full / 2).max(2)).collect();
    let mut on = vec![left.iter().max_by_key(|s| s.1)?.0];
    while on.len() < 4 {
        let far = |q: &[f32; 2]| on.iter().map(|o| ((o[0] - q[0]) / w).hypot((o[1] - q[1]) / h)).fold(f32::INFINITY, f32::min);
        let next = left.iter().map(|s| (far(&s.0), s.0)).max_by(|a, b| a.0.total_cmp(&b.0))?;
        if next.0 < 0.12 {
            break;
        }
        on.push(next.1);
    }
    let pad = 0.015;
    Some(Prompt { area: Some([(b[0] - w * pad).max(0.0), (b[1] - h * pad).max(0.0), (b[2] + w * pad).min(1.0), (b[3] + h * pad).min(1.0)]), on, off: vec![], loose: true })
}
/// How far inside the object's shape a spot lies, in 40ths of its size. Seen from the side,
/// points crowd along the edge, so counting neighbors would pick the worst places.
fn depth_inside(all: &[[f32; 2]], b: &[f32; 4]) -> impl Fn(&[f32; 2]) -> u8 {
    const N: usize = 40;
    const M: usize = N * 3;
    let (u0, v0) = (b[0], b[1]);
    let cell = (b[2] - b[0]).max(b[3] - b[1]).max(1e-4) / N as f32;
    let at = move |q: &[f32; 2]| (((q[0] - u0) / cell).floor() + N as f32, ((q[1] - v0) / cell).floor() + N as f32);
    let mut far = vec![0u8; M * M];
    for q in all {
        let (x, y) = at(q);
        if x > 0.0 && y > 0.0 && x < (M - 1) as f32 && y < (M - 1) as f32 {
            let i = y as usize * M + x as usize;
            for j in [i, i - 1, i + 1, i - M, i + M] {
                far[j] = N as u8;
            }
        }
    }
    // Two sweeps: each cell is one step deeper than its shallowest neighbor.
    for i in M + 1..M * M - M - 1 {
        if far[i] > 0 {
            far[i] = 1 + far[i - M].min(far[i - 1]).min(far[i - M - 1]).min(far[i - M + 1]);
        }
    }
    for i in (M + 1..M * M - M - 1).rev() {
        if far[i] > 0 {
            far[i] = far[i].min(1 + far[i + M].min(far[i + 1]).min(far[i + M + 1]).min(far[i + M - 1]));
        }
    }
    move |q| {
        let (x, y) = at(q);
        if x >= 0.0 && y >= 0.0 && x < M as f32 && y < M as f32 { far[y as usize * M + x as usize] } else { 0 }
    }
}

fn evenly<T: Clone>(l: &[T], n: usize) -> Vec<T> {
    if l.len() <= n { l.to_vec() } else { (0..n).map(|i| l[(2 * i + 1) * l.len() / (2 * n)].clone()).collect() }
}

/// What the cut-out step gets to work with.
pub struct Scene<'a> {
    pub cams: &'a [Cam],
    pub photos: &'a [Photo],
    pub focus: &'a Focus,
    pub cloud: &'a Cloud,
    pub shape: Shape,
}
pub type Outlines = HashMap<String, Outline>;

impl Scene<'_> {
    /// Hints for every photo, from the points that the outlines so far leave.
    fn prompts(&self, masks: &Outlines, seen: bool) -> Vec<(usize, Prompt)> {
        let r = object::prepare(self.cloud, self.cams, self.focus, Shape { fill: false, ..self.shape }, (!masks.is_empty()).then_some(masks), seen);
        let views: Vec<View> = self.cams.iter().map(|c| View::of(c, &r.frame)).collect();
        let near = object::pictures_of(&r, &views);
        let own = &r.points.pos[..r.measured];
        views.iter().zip(&near).enumerate().filter_map(|(i, (v, n))| Some((i, prompt_for(v, Some(n), own)?))).collect()
    }
}

/// Photos to outline: a few do, more make the edge cleaner. More only where a card reads
/// them, since the processor takes seconds for each.
const FEW: usize = 12;
const MANY: usize = 32;

/// The object's outline in up to 32 placed photos.
pub fn cut_out(scene: &Scene, hint: &Hint, card: bool, job: &Job) -> Result<Outlines> {
    let name = |i: usize| scene.cams[i].name.clone();
    let photo = |i: usize| scene.photos[scene.cams[i].photo].load(1536);
    let mut masks = Outlines::new();
    let mut start = 0.05;
    let mut prompts = None;
    match hint {
        Hint::Words { words } => {
            let mut sam = Sam3::open(words, card, job)?;
            // Where the points are says which of several finds is meant.
            let near: HashMap<usize, Prompt> = scene.prompts(&masks, false).into_iter().collect();
            let mut some = evenly(&(0..scene.cams.len()).collect::<Vec<_>>(), MANY);
            let first = evenly(&some, 8);
            some.retain(|i| !first.contains(i));
            some.splice(0..0, first.iter().copied());
            let mut looked = 0;
            for (k, i) in some.iter().enumerate() {
                job.check()?;
                if k >= first.len() && !sam.vision.on_card {
                    break;
                }
                looked = k + 1;
                job.progress("cutout", 0.05 + 0.6 * k as f64 / some.len() as f64, format!("Looking for “{words}”, photo {} of {}", k + 1, if sam.vision.on_card { some.len() } else { first.len() }));
                let found = sam.find(&photo(*i)?)?;
                let fits = |f: &Found| {
                    let on = near.get(i).map_or(&[][..], |p| &p.on);
                    f.sure * (0.4 + 0.6 * if on.is_empty() { 1.0 } else { on.iter().filter(|q| f.outline.at(q[0] as f64, q[1] as f64)).count() as f32 / on.len() as f32 })
                };
                if let Some(f) = found.into_iter().filter(Found::sound).max_by(|a, b| fits(a).total_cmp(&fits(b))) {
                    masks.insert(name(*i), f.outline);
                }
            }
            job.log(format!("“{words}” in {} of {looked} photos", masks.len()));
            if masks.is_empty() {
                return Err(trouble("no-words", format!("no photo showed “{words}”")));
            }
            if masks.len() * 2 >= looked || masks.len() >= FEW {
                return Ok(masks);
            }
            start = 0.65;
        }
        Hint::Click { picture, .. } => {
            let key = picture.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let i = scene.cams.iter().position(|c| c.name == key).ok_or_else(|| trouble("no-pick", ""))?;
            let mut sam = Sam2::open(card, job)?;
            let f = click(&mut sam, key, &|| photo(i), hint)?;
            masks.insert(name(i), f.outline);
            prompts = Some((scene.prompts(&masks, true), sam));
            start = 0.2;
        }
        Hint::Auto => {}
    }
    let (mut list, mut sam) = match prompts {
        Some(p) => p,
        None => (scene.prompts(&masks, masks.len() < 3), Sam2::open(card, job)?),
    };
    // From one side only that side's points are known, so the far photos come second. A
    // last round adds more where a card has taken over by then.
    let rounds = if matches!(hint, Hint::Auto) { 1 } else { 2 };
    for round in 0..=rounds {
        let more = round == rounds;
        if more && !sam.image.on_card {
            break;
        }
        if round > 0 {
            list = scene.prompts(&masks, false);
        }
        list.retain(|(i, _)| !masks.contains_key(&scene.cams[*i].name));
        let room = (if more { MANY } else { FEW }).saturating_sub(masks.len());
        let todo = evenly(&list, if round + 1 < rounds { room.div_ceil(2) } else { room });
        let (from, to) = if more { (0.9, 1.0) } else { (0.9 * round as f64 / rounds as f64, 0.9 * (round + 1) as f64 / rounds as f64) };
        for (k, (i, p)) in todo.iter().enumerate() {
            job.check()?;
            job.progress("cutout", start + (1.0 - start) * (from + (to - from) * k as f64 / todo.len() as f64), format!("Outlining photo {} of {}", k + 1, todo.len()));
            let f = sam.cut(&name(*i), &|| photo(*i), p)?;
            if f.sound() {
                masks.insert(name(*i), f.outline);
            }
        }
    }
    job.log(format!("{} outlines, {}", masks.len(), if sam.image.on_card { "on the graphics card" } else { "on the processor" }));
    Ok(masks)
}

/// The outline around a click, also for a preview on the screen.
pub fn click(sam: &mut Sam2, key: &str, img: &dyn Fn() -> Result<RgbImage>, hint: &Hint) -> Result<Found> {
    let Hint::Click { on, off, .. } = hint else { bail!("a click is needed") };
    if on.is_empty() {
        return Err(trouble("no-pick", ""));
    }
    sam.cut(key, img, &Prompt { area: None, on: on.clone(), off: off.clone(), loose: false })
}

/// For an object that was turned in front of a camera that stood still: everything around the
/// object is painted gray, since a background that stays put says the camera never moved.
/// Photos without an outline are left out. → the painted photos, and the outlines
pub fn paint_over(photos: &[Photo], hint: &Hint, card: bool, into: &std::path::Path, job: &Job) -> Result<(Vec<Photo>, Outlines)> {
    std::fs::create_dir_all(into)?;
    let mut words = match hint {
        Hint::Words { words } => Some(Sam3::open(words, card, job)?),
        _ => None,
    };
    let mut sam = if words.is_none() { Some(Sam2::open(card, job)?) } else { None };
    let mut guide = Prompt { area: None, on: vec![[0.5, 0.5]], off: vec![], loose: false };
    if let Hint::Click { picture, on, off } = hint {
        let key = picture.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let p = photos.iter().find(|p| p.name == key).unwrap_or(&photos[0]);
        let f = click(sam.as_mut().unwrap(), key, &|| p.load(1536), hint)?;
        guide = Prompt { area: Some(f.bounds()), on: on.clone(), off: off.clone(), loose: false };
    }
    let (mut out, mut masks) = (vec![], Outlines::new());
    for (i, p) in photos.iter().enumerate() {
        job.check()?;
        job.progress("frames", i as f64 / photos.len() as f64, format!("Outlining photo {} of {}", i + 1, photos.len()));
        let f = match (&mut words, &mut sam) {
            (Some(w), _) => w.find(&p.load(1536)?)?.into_iter().next(),
            (_, Some(s)) => Some(s.cut(&p.name, &|| p.load(1536), &guide)?),
            _ => None,
        };
        let Some(f) = f.filter(Found::sound) else { continue };
        let mut img = p.load(0)?;
        let (w, h) = img.dimensions();
        for (x, y, c) in img.enumerate_pixels_mut() {
            if !f.outline.at((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64) {
                c.0 = [128; 3];
            }
        }
        let path = into.join(format!("cut_{i:05}.png"));
        img.save(&path)?;
        out.push(p.at(path));
        masks.insert(p.name.clone(), f.outline);
    }
    if out.len() < 3 {
        return Err(trouble(if words.is_some() { "no-words" } else { "no-pick" }, format!("only {} photos gave an outline", out.len())));
    }
    Ok((out, masks))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carve::Frame;
    use crate::math::I3;

    #[test]
    fn words_become_numbers() {
        let t = Tokens::read(r#"{"model":{"vocab":{"<|startoftext|>":100,"<|endoftext|>":101,"r":1,"e":2,"d</w>":3,"re":4,"red</w>":5,"m":6,"u":7,"g</w>":8,"ug</w>":9,"mug</w>":10,"4</w>":11},"merges":["r e","re d</w>",["u","g</w>"],"m ug</w>"]}}"#).unwrap();
        let (ids, on) = t.encode("Red  mug 4");
        assert_eq!(&ids[..5], &[100, 5, 10, 11, 101]);
        assert_eq!((ids.len(), on.iter().sum::<i64>()), (32, 5));
        assert_eq!(visible(b' '), 'Ġ');
        assert_eq!(split("two-handled no.12 pot"), ["two", "-", "handled", "no", ".", "1", "2", "pot"]);
    }

    #[test]
    fn a_hint_lies_inside_the_object() {
        // A ring of points: its middle is not on the object.
        let cam = Cam { photo: 0, name: "a".into(), pose: crate::sfm::Pose { r: I3, t: [0.0, 0.0, 5.0] }, lens: crate::sfm::Lens { f: 1000.0, cx: 500.0, cy: 500.0, k: [0.0; 3] }, w: 1000.0, h: 1000.0, center: [0.0, 0.0, -5.0] };
        let v = View::of(&cam, &Frame { r: I3, center: [0.0; 3] });
        let pos: Vec<[f32; 3]> = (0..6000).map(|i| { let (a, r) = (i as f32 * 0.1, 0.7 + 0.3 * (i % 97) as f32 / 97.0); [r * a.cos(), r * a.sin(), 0.0] }).collect();
        let p = prompt_for(&v, None, &pos).unwrap();
        assert!(p.on.len() >= 3);
        for q in &p.on {
            let r = ((q[0] - 0.5).hypot(q[1] - 0.5)) * 5.0;
            assert!((0.7..1.0).contains(&r), "{r}");
        }
        let b = p.area.unwrap();
        assert!((b[0] - 0.3).abs() < 0.02 && (b[2] - 0.7).abs() < 0.02, "{b:?}");
    }

    /// Tests that need ONNX Runtime pass quietly where it is missing.
    fn ready() -> bool {
        let ok = runtime().is_ok();
        if !ok {
            println!("skipped: set ROUNDABOUT_ONNX to the ONNX Runtime library");
        }
        ok
    }

    #[test]
    fn a_ready_card_takes_over_and_a_broken_one_does_not() {
        if library().is_none() {
            println!("skipped: set ROUNDABOUT_ONNX to the ONNX Runtime library");
            return;
        }
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/sam3/vision_encoder_int8.onnx");
        let mut r = Reader::open(&file, false).unwrap();
        let ValueType::Tensor { shape, .. } = r.now.inputs()[0].dtype().clone() else { panic!() };
        let shape: Vec<i64> = shape.iter().map(|v| (*v).max(1)).collect();
        let x = floats(shape.clone(), vec![0.25; shape.iter().product::<i64>() as usize]).unwrap();
        let first = r.read(&x).unwrap();
        let (tell, coming) = mpsc::channel();
        r.coming = Some(coming);
        r.read(&x).unwrap();
        assert!(!r.on_card);
        tell.send(session(&file, false).and_then(trial)).unwrap();
        r.slow = 1e3; // so that the stand-in for a card wins
        for _ in 0..3 {
            assert_eq!(r.read(&x).unwrap().len(), first.len());
        }
        assert!(r.on_card && r.coming.is_none());
        let mut r = Reader::open(&file, true).unwrap();
        for _ in 0..3 {
            r.read(&x).unwrap();
        }
    }
    #[test]
    fn a_word_finds_the_red_thing() {
        if !ready() {
            return;
        }
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sam3");
        let open = |words: &str| Sam3::from_files(&d.join("vision_encoder_int8.onnx"), &d.join("text_encoder_int8.onnx"), &d.join("decoder_int8.onnx"), &d.join("tokenizer.json"), words, false).unwrap();
        let img = RgbImage::from_fn(600, 400, |x, y| image::Rgb(if (150..300).contains(&x) && (100..300).contains(&y) { [220, 30, 30] } else { [90, 90, 90] }));
        let f = open("red mug").find(&img).unwrap();
        assert_eq!(f.len(), 1);
        assert!(f[0].sure > 0.9 && (f[0].share() - 0.125).abs() < 0.01, "{} {}", f[0].sure, f[0].share());
        assert!(f[0].outline.at(0.4, 0.5) && !f[0].outline.at(0.1, 0.5));
        assert!(open("mug").find(&img).unwrap().is_empty());
    }

    #[test]
    fn sam_2_outlines_what_was_clicked() {
        if !ready() || models::have(&models::SAM2).is_none() {
            return;
        }
        let img = RgbImage::from_fn(600, 400, |x, y| {
            let d = (x as f32 - 330.0).hypot(y as f32 - 190.0);
            image::Rgb(if d < 90.0 { [200, 60, (40.0 + d) as u8] } else { [150 + (y / 10) as u8, 160, 150] })
        });
        let mut s = Sam2::open(false, &Job::quiet()).unwrap();
        let hint = Hint::Click { picture: "a.jpg".into(), on: vec![[0.55, 0.5]], off: vec![] };
        let f = click(&mut s, "a.jpg", &|| Ok(img.clone()), &hint).unwrap();
        let want = std::f32::consts::PI * 8100.0 / 240_000.0;
        assert!((f.share() / want - 1.0).abs() < 0.06, "{} {want}", f.share());
    }
}
