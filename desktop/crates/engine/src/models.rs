//! The segmentation models: what they are, whose terms they come with, and getting them.
//! SAM 2.1 travels with the app. SAM 3 is downloaded, and only after the person has seen and
//! accepted Meta's license: the license asks everyone who uses the model to agree to it.
use crate::job::Job;
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub struct File {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}
pub struct Family {
    pub id: &'static str,
    pub label: &'static str,
    pub does: &'static str,
    pub license: &'static str,
    pub license_url: &'static str,
    /// To be accepted before anything is downloaded.
    pub accept: bool,
    pub from: &'static str,
    pub files: &'static [File],
}
impl Family {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

pub const SAM2: Family = Family {
    id: "sam2",
    label: "SAM 2.1 (tiny)",
    does: "Outlines the object by itself or from a click. Comes with the app.",
    license: "Apache 2.0, by Meta",
    license_url: "https://github.com/facebookresearch/sam2/blob/main/LICENSE",
    accept: false,
    from: "https://ealitt.github.io/roundabout/models/",
    files: &[
        File { name: "sam2.1-tiny-image.onnx", size: IMAGE.0, sha256: IMAGE.1 },
        File { name: "sam2.1-tiny-mask.onnx", size: MASK.0, sha256: MASK.1 },
    ],
};
const IMAGE: (u64, &str) = (67_242_183, "00f350ba1d9274d14d45712d415b7b7b05e3e5312d590617978f2f2c2c6415fe");
const MASK: (u64, &str) = (10_401_757, "6fb2897044d7c78add4de0d9ac7aa213da2b7f7fd11586f74cdfd3dbc1bd0bfb");

/// An ONNX copy by Danilo Bukvic, compressed to 8 bits.
pub const SAM3: Family = Family {
    id: "sam3",
    label: "SAM 3",
    does: "Finds the object from words, like \"red mug\".",
    license: "SAM License, by Meta",
    license_url: "https://github.com/facebookresearch/sam3/blob/main/LICENSE",
    accept: true,
    from: "https://huggingface.co/danilobukvic/sam3-text-onnx/resolve/main/",
    files: &[
        File { name: "vision_encoder_int8.onnx", size: 496_047_770, sha256: "1a688329a8be3ae32d5f0bbf20657faac5a38e257fa30e8f5469a7e513a0b51c" },
        File { name: "text_encoder_int8.onnx", size: 357_021_801, sha256: "c0baf8a4165ecc4039bee9389903723e74a68d617d685a4f1dbfc21c58bb4121" },
        File { name: "decoder_int8.onnx", size: 26_804_694, sha256: "d721e7b643bb3ee2c48a59d520401c035c702cfbb13cb7f50fa103f0beb27af8" },
        // Not kept as a large file there, so its page gives no checksum; it is read as text.
        File { name: "tokenizer.json", size: 3_642_073, sha256: "" },
    ],
};
pub const FAMILIES: [&Family; 2] = [&SAM2, &SAM3];

/// Meta's license, word for word, dated November 19, 2025.
pub const SAM_LICENSE: &str = include_str!("../../../assets/SAM_LICENSE.txt");
/// What a person should know before they accept it. Not a replacement for the text.
pub const SAM3_NOTICE: &str = "SAM 3 is made by Meta and is not open source. Meta's SAM License applies to you, not Roundabout's own license. Among other things it rules out military, weapons, nuclear and espionage uses and anything under export controls, forbids reverse engineering, asks you to name SAM 3 when you publish research made with it, and comes without any warranty. Meta may end the license if you break it. Roundabout is not connected with Meta. The model is downloaded from Hugging Face (about 880 MB), then everything runs on this computer and no photo leaves it.";

/// Where this computer keeps Roundabout's own files.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("ROUNDABOUT_DATA") {
        return d.into();
    }
    let home = || PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_else(|| ".".into()));
    if cfg!(target_os = "windows") {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(home).join("Roundabout")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Roundabout")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("roundabout")
    }
}
/// Folders that come with the app: next to it, in a Mac bundle, or in the source tree.
pub fn beside() -> Vec<PathBuf> {
    let mut out = vec![];
    if let Some(d) = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()).and_then(|p| p.parent().map(Path::to_path_buf)) {
        out.push(d.clone());
        out.push(d.join("../Resources"));
        out.push(d.join("../Frameworks"));
        out.push(d.join("../lib/roundabout"));
        // Run from the source tree, the web app's copy serves.
        out.extend(d.ancestors().take(9).filter(|a| a.join("desktop/Cargo.toml").is_file()).map(|a| a.join("public")));
    }
    out
}

fn dir_of(f: &Family) -> PathBuf {
    data_dir().join("models").join(f.id)
}
/// The files of a model, when all of them are here.
pub fn have(f: &Family) -> Option<Vec<PathBuf>> {
    beside().into_iter().map(|d| d.join("models")).chain([dir_of(f)]).find_map(|d| {
        let all: Vec<PathBuf> = f.files.iter().map(|x| d.join(x.name)).collect();
        all.iter().zip(f.files).all(|(p, x)| p.metadata().is_ok_and(|m| m.len() == x.size)).then_some(all)
    })
}

/// Notes that the person accepted a model's license, with the date.
pub fn accept(f: &Family) -> Result<()> {
    let d = dir_of(f);
    std::fs::create_dir_all(&d)?;
    std::fs::write(d.join("LICENSE.txt"), SAM_LICENSE)?;
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs()).unwrap_or(0);
    std::fs::write(d.join("accepted.json"), serde_json::json!({"license": f.license, "text": hex(&Sha256::digest(SAM_LICENSE)), "accepted_at": when}).to_string())?;
    Ok(())
}
pub fn accepted(f: &Family) -> bool {
    !f.accept
        || std::fs::read_to_string(dir_of(f).join("accepted.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            // A new text needs a new yes.
            .is_some_and(|v| v["text"] == serde_json::json!(hex(&Sha256::digest(SAM_LICENSE))))
}
/// Deletes a downloaded model and the note that its license was accepted.
pub fn remove(f: &Family) -> Result<()> {
    match std::fs::remove_dir_all(dir_of(f)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}

/// Downloads what is missing. A line that breaks off goes on from where it stopped.
pub fn fetch(f: &Family, job: &Job) -> Result<Vec<PathBuf>> {
    if let Some(all) = have(f) {
        return Ok(all);
    }
    if !accepted(f) {
        bail!("{} needs your yes to its license first ({})", f.label, f.license_url);
    }
    let d = dir_of(f);
    std::fs::create_dir_all(&d)?;
    let total = f.size() as f64;
    let mut before = 0u64;
    for x in f.files {
        let path = d.join(x.name);
        if path.metadata().is_ok_and(|m| m.len() == x.size) {
            before += x.size;
            continue;
        }
        let part = d.join(format!("{}.part", x.name));
        let mut tries = 0;
        loop {
            match piece(&format!("{}{}", f.from, x.name), &part, x, &mut |got| {
                let all = (before + got) as f64;
                job.progress("download", all / total, format!("{:.0} of {:.0} MB", all / 1e6, total / 1e6));
                job.check()
            }) {
                Ok(()) => break,
                Err(e) if job.cancelled() => return Err(e),
                Err(e) => {
                    tries += 1;
                    if tries >= 6 {
                        return Err(e.context(format!("{} could not be downloaded", f.label)));
                    }
                    job.log(format!("{}: {e:#}, trying again", x.name));
                    std::thread::sleep(std::time::Duration::from_millis(400 << tries));
                }
            }
        }
        if !x.sha256.is_empty() {
            job.progress("download", (before + x.size) as f64 / total, "Checking the file");
            let mut h = Sha256::new();
            std::io::copy(&mut std::fs::File::open(&part)?, &mut h)?;
            if hex(&h.finalize()) != x.sha256 {
                let _ = std::fs::remove_file(&part);
                bail!("{} arrived damaged or was changed at its source. Try again later.", x.name);
            }
        }
        std::fs::rename(&part, &path)?;
        before += x.size;
    }
    have(f).context("a file is missing")
}
fn piece(url: &str, part: &Path, x: &File, told: &mut dyn FnMut(u64) -> Result<()>) -> Result<()> {
    let mut file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(part)?;
    let mut got = file.metadata()?.len();
    if got > x.size {
        file.set_len(0)?;
        got = 0;
    }
    if got == x.size {
        return Ok(());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(std::time::Duration::from_secs(20))).build().into();
    let r = agent.get(url).header("Range", &format!("bytes={got}-")).call()?;
    if r.status().as_u16() != 206 {
        got = 0; // the whole file, from the start
        file.set_len(0)?;
    }
    file.seek(SeekFrom::Start(got))?;
    let mut body = r.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 18];
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        got += n as u64;
        told(got)?;
    }
    if got != x.size {
        bail!("{got} of {} bytes", x.size);
    }
    Ok(())
}
