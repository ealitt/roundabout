//! Video through FFmpeg, run as its own program: it reads every phone's format and uses the
//! computer's video hardware. Roundabout looks for it next to itself, then where it is
//! usually installed.
use crate::job::{trouble, Job};
use crate::sharp::{self, Sample, SIDE};
use anyhow::{bail, Context, Result};
use image::RgbImage;
use rayon::prelude::*;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

fn quiet(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c
}

pub fn find() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
            let mut places: Vec<PathBuf> = std::env::var_os("ROUNDABOUT_FFMPEG").map(PathBuf::from).into_iter().collect();
            if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
                places.extend([dir.join(name), dir.join("../Resources").join(name), dir.join("lib").join(name)]);
            }
            places.push(PathBuf::from(name));
            places.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "C:/ffmpeg/bin"].map(|d| Path::new(d).join(name)));
            places.into_iter().find(|p| quiet(p).arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()))
        })
        .as_deref()
}
fn ffmpeg() -> Result<Command> {
    let mut c = quiet(find().ok_or_else(|| trouble("no-ffmpeg", ""))?);
    // Without -nostdin it reads the terminal, and can hang there.
    c.args(["-nostdin", "-hide_banner"]).stdin(Stdio::null());
    Ok(c)
}

/// FFmpeg 7 reads options from files in another way than the ones before it.
fn version() -> u32 {
    static MAJOR: OnceLock<u32> = OnceLock::new();
    *MAJOR.get_or_init(|| {
        let out = find().and_then(|p| quiet(p).arg("-version").stdin(Stdio::null()).output().ok()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let word = out.split_whitespace().nth(2).unwrap_or("").trim_start_matches('n');
        word.split('.').next().and_then(|v| v.parse().ok()).filter(|v| *v < 100).unwrap_or(7)
    })
}

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

/// A single picture that our own reader can't open, like an iPhone's HEIC.
pub fn still(path: &Path) -> Result<RgbImage> {
    let out = ffmpeg()?.args(["-loglevel", "error", "-i"]).arg(path).args(["-frames:v", "1", "-c:v", "bmp", "-f", "image2pipe", "-"]).output()?;
    if out.stdout.is_empty() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("this picture could not be opened"));
    }
    Ok(image::load_from_memory(&out.stdout)?.into_rgb8())
}

/// One frame of a video, at most `max` pixels long.
pub fn frame_at(path: &Path, at: f64, max: u32) -> Result<RgbImage> {
    let mut c = ffmpeg()?;
    c.args(["-loglevel", "error", "-ss", &format!("{:.3}", at.max(0.0)), "-i"]).arg(path).args(["-frames:v", "1"]);
    if max > 0 {
        c.args(["-vf", &format!("scale='if(gt(iw,ih),min({max},iw),-2)':'if(gt(iw,ih),-2,min({max},ih))':flags=area")]);
    }
    let out = c.args(["-c:v", "bmp", "-f", "image2pipe", "-"]).output()?;
    if out.stdout.is_empty() {
        bail!("There is no picture at {at:.1} seconds");
    }
    Ok(image::load_from_memory(&out.stdout)?.into_rgb8())
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Clip {
    pub seconds: f64,
    pub fps: f64,
    pub w: u32,
    pub h: u32,
}

pub fn probe(path: &Path) -> Result<Clip> {
    let out = ffmpeg()?.arg("-i").arg(path).output()?;
    parse_probe(&String::from_utf8_lossy(&out.stderr)).with_context(|| format!("{} is not a video this computer can read", path.display()))
}

fn parse_probe(text: &str) -> Option<Clip> {
    let after = |line: &str, key: &str| line.split(key).nth(1).map(str::to_string);
    let line = text.lines().find(|l| l.contains("Duration:"))?;
    let clock = after(line, "Duration:")?;
    let seconds = clock.split(',').next()?.trim().split(':').try_fold(0.0, |s, p| p.parse::<f64>().ok().map(|v| s * 60.0 + v)).unwrap_or(0.0);
    let video = text.lines().find(|l| l.contains("Video:"))?;
    let (mut w, mut h) = video.split([',', ' ']).find_map(|p| {
        let (a, b) = p.split_once('x')?;
        Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)).filter(|(a, b)| *a > 15 && *b > 15)
    })?;
    let rate = |unit: &str| video.split(',').find_map(|p| p.trim().strip_suffix(unit)?.trim().trim_end_matches('k').parse::<f64>().ok());
    let fps = rate("fps").or_else(|| rate("tbr")).unwrap_or(30.0);
    // Phones store portrait clips lying down, with a note to turn them.
    let turned = text.lines().filter(|l| l.contains("rotation of")).filter_map(|l| after(l, "rotation of")?.trim().split(' ').next()?.parse::<f64>().ok()).any(|r| (r.abs() - 90.0).abs() < 1.0);
    if turned {
        std::mem::swap(&mut w, &mut h);
    }
    Some(Clip { seconds, fps: if fps > 0.0 && fps < 1000.0 { fps } else { 30.0 }, w, h })
}

/// The part of a clip to use, in seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Range {
    pub from: f64,
    pub to: Option<f64>,
}
impl Range {
    fn args(&self, c: &mut Command) {
        if self.from > 0.0 {
            c.args(["-ss", &format!("{:.3}", self.from)]);
        }
        if let Some(to) = self.to {
            c.args(["-t", &format!("{:.3}", (to - self.from).max(0.1))]);
        }
    }
    pub fn seconds(&self, clip: &Clip) -> f64 {
        (self.to.unwrap_or(clip.seconds).min(clip.seconds.max(0.1)) - self.from).max(0.1)
    }
}

/// Looks at `rate` small gray frames a second: how sharp each is, and how far the view moved.
pub fn survey(path: &Path, range: Range, rate: f64, clip: &Clip, job: &Job) -> Result<Vec<Sample>> {
    let total = (range.seconds(clip) * rate).max(1.0);
    let run = |hardware: bool| -> Result<Vec<Sample>> {
        let mut c = ffmpeg()?;
        c.args(["-loglevel", "error"]);
        if hardware {
            c.args(["-hwaccel", "auto"]);
        }
        range.args(&mut c);
        c.arg("-i").arg(path).args(["-an", "-sn", "-vf", &format!("fps={rate:.4}:round=down,scale={SIDE}:{SIDE}:flags=area,format=gray"), "-f", "rawvideo", "-"]);
        let mut child = Running(c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?);
        let mut from = BufReader::with_capacity(1 << 20, child.0.stdout.take().context("no output")?);
        let mut out: Vec<(f64, f64, Vec<f32>)> = vec![];
        let size = SIDE * SIDE;
        loop {
            job.check()?;
            // A handful at a time, measured side by side.
            let mut block = vec![0u8; size * 16];
            let mut have = 0;
            while have < block.len() {
                match from.read(&mut block[have..])? {
                    0 => break,
                    n => have += n,
                }
            }
            let frames = have / size;
            out.par_extend(block[..frames * size].par_chunks_exact(size).map(|g| (sharp::sharpness(g, SIDE, SIDE), sharp::exposure(g).1, sharp::thumb(g, SIDE, SIDE))));
            job.progress("frames", 0.7 * out.len() as f64 / total, format!("{} frames looked at", out.len()));
            if have < block.len() {
                break;
            }
        }
        let mut travel = 0.0;
        Ok((0..out.len())
            .map(|i| {
                if i > 0 {
                    travel += sharp::moved(&out[i - 1].2, &out[i].2);
                }
                Sample { t: range.from + i as f64 / rate, sharp: out[i].0, travel, lost: out[i].1 }
            })
            .collect())
    };
    let found = run(true)?;
    // Some drivers start and then deliver nothing.
    let found = if found.is_empty() { run(false)? } else { found };
    if found.is_empty() {
        return Err(trouble("unreadable", path.display().to_string()));
    }
    Ok(found)
}

/// Writes the chosen frames of the same survey as JPEGs, in order. → their paths
pub fn extract(path: &Path, range: Range, rate: f64, chosen: &[usize], max_side: u32, into: &Path, prefix: &str, job: &Job) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(into)?;
    let pick = chosen.iter().map(|n| format!("eq(n\\,{n})")).collect::<Vec<_>>().join("+");
    let mut filter = format!("fps={rate:.4}:round=down,select='{pick}'");
    if max_side > 0 {
        filter += &format!(",scale='if(gt(iw,ih),min({max_side},iw),-2)':'if(gt(iw,ih),-2,min({max_side},ih))':flags=area");
    }
    // The list of frames can be longer than a command line may be.
    let script = into.join(format!("{prefix}.filter"));
    std::fs::write(&script, filter)?;
    let run = |hardware: bool| -> Result<()> {
        let mut c = ffmpeg()?;
        c.args(["-loglevel", "error", "-y"]);
        if hardware {
            c.args(["-hwaccel", "auto"]);
        }
        range.args(&mut c);
        c.arg("-i").arg(path).args(["-an", "-sn", if version() >= 7 { "-/filter:v" } else { "-filter_script:v" }]).arg(&script);
        c.args(["-fps_mode", "passthrough", "-frames:v", &chosen.len().to_string(), "-q:v", "2", "-progress", "pipe:1"]).arg(into.join(format!("{prefix}_%05d.jpg")));
        let mut child = Running(c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?);
        for line in BufReader::new(child.0.stdout.take().context("no output")?).lines() {
            job.check()?;
            if let Some(n) = line?.strip_prefix("frame=").and_then(|v| v.trim().parse::<usize>().ok()) {
                job.progress("frames", 0.7 + 0.3 * n as f64 / chosen.len() as f64, format!("{n} of {} frames saved", chosen.len()));
            }
        }
        child.0.wait()?;
        Ok(())
    };
    let written = || -> Vec<PathBuf> { (1..=chosen.len()).map(|i| into.join(format!("{prefix}_{i:05}.jpg"))).filter(|p| p.metadata().is_ok_and(|m| m.len() > 0)).collect() };
    run(true)?;
    if written().is_empty() {
        run(false)?;
    }
    std::fs::remove_file(&script).ok();
    let out = written();
    if out.is_empty() {
        return Err(trouble("unreadable", path.display().to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_what_ffmpeg_says_about_a_phone_clip() {
        let text = "  Duration: 00:01:02.50, start: 0.000000, bitrate: 8000 kb/s\n  Stream #0:0[0x1](und): Video: hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv, bt2020nc), 3840x2160, 50000 kb/s, 59.94 fps, 60 tbr, 600 tbn (default)\n    Side data:\n      displaymatrix: rotation of -90.00 degrees\n";
        let c = super::parse_probe(text).unwrap();
        assert_eq!((c.w, c.h), (2160, 3840));
        assert!((c.seconds - 62.5).abs() < 1e-9 && (c.fps - 59.94).abs() < 1e-9);
    }
}
