//! Opening photos: size, orientation and focal length first, pixels only when needed.
use crate::ffmpeg;
use anyhow::{Context, Result};
use fast_image_resize as fir;
use image::{DynamicImage, ImageReader, RgbImage};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

pub const PHOTO_TYPES: &[&str] = &["jpg", "jpeg", "png", "tif", "tiff", "webp", "bmp", "heic", "heif", "avif"];
pub const VIDEO_TYPES: &[&str] = &["mp4", "mov", "m4v", "webm", "mkv", "avi", "mts", "m2ts", "3gp"];

pub fn kind_of(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if PHOTO_TYPES.contains(&ext.as_str()) {
        Some("photo")
    } else if VIDEO_TYPES.contains(&ext.as_str()) {
        Some("video")
    } else {
        None
    }
}

/// Every photo and video in these files and folders, in the order a person would list them.
pub fn gather(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    for p in paths {
        if p.is_dir() {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && kind_of(p).is_some()).collect();
            inside.sort_by(|a, b| natural(a).cmp(&natural(b)));
            out.extend(inside);
        } else if kind_of(p).is_some() {
            out.push(p.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| {
        let hidden = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
        !hidden && seen.insert(p.clone())
    });
    out
}

/// IMG_9 before IMG_10.
fn natural(p: &Path) -> Vec<(u64, String)> {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    let mut out = vec![];
    let (mut text, mut digits) = (String::new(), String::new());
    for c in name.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push((digits.parse().unwrap_or(u64::MAX), std::mem::take(&mut text)));
            digits.clear();
        }
        text.push(c);
    }
    out.push((0, text));
    out
}

#[derive(Clone, Debug)]
pub struct Photo {
    pub name: String,
    pub path: PathBuf,
    /// Upright size in pixels.
    pub w: u32,
    pub h: u32,
    turn: u32,
    /// Focal length over the long side, from the photo's own data when it has any.
    pub focal: f64,
    pub focal_known: bool,
    /// Photos of the same camera share one lens.
    pub camera: String,
}

/// A phone's or camera's usual lens, when the photo says nothing: about 29 mm.
const USUAL_FOCAL: f64 = 0.85;

pub fn probe(path: &Path) -> Result<Photo> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("photo").to_string();
    let exif = std::fs::File::open(path).ok().and_then(|f| exif::Reader::new().read_from_container(&mut std::io::BufReader::new(f)).ok());
    let number = |tag: exif::Tag| -> Option<f64> {
        let f = exif.as_ref()?.get_field(tag, exif::In::PRIMARY)?;
        match &f.value {
            exif::Value::Rational(v) => v.first().map(|r| r.to_f64()),
            v => v.get_uint(0).map(|u| u as f64),
        }
        .filter(|v| v.is_finite() && *v > 0.0)
    };
    let text = |tag: exif::Tag| exif.as_ref().and_then(|e| e.get_field(tag, exif::In::PRIMARY)).map(|f| f.display_value().to_string()).unwrap_or_default();
    let mut turn = number(exif::Tag::Orientation).map(|v| v as u32).unwrap_or(1);
    let (w, h) = match ImageReader::open(path)?.with_guessed_format()?.into_dimensions() {
        Ok(size) => size,
        Err(_) => {
            // FFmpeg turns HEIC upright by itself.
            turn = 1;
            let img = decode(path, 1)?;
            (img.width(), img.height())
        }
    };
    let (w, h) = if turn >= 5 { (h, w) } else { (w, h) };
    let long = w.max(h) as f64;
    let known = number(exif::Tag::FocalLengthIn35mmFilm).map(|f| f / 36.0).or_else(|| {
        let per = match number(exif::Tag::FocalPlaneResolutionUnit).unwrap_or(2.0) as u32 {
            3 => 10.0,
            4 => 1.0,
            _ => 25.4,
        };
        let f = number(exif::Tag::FocalLength)?;
        let res = number(exif::Tag::FocalPlaneXResolution)?;
        // Resolution speaks of the picture as the camera saved it, before any shrinking.
        let saved = number(exif::Tag::PixelXDimension).unwrap_or(long).max(number(exif::Tag::PixelYDimension).unwrap_or(0.0));
        Some(f * res / per / saved)
    });
    let known = known.filter(|f| (0.3..12.0).contains(f));
    let focal = known.unwrap_or(USUAL_FOCAL);
    let camera = format!("{} {} {:.3} {}x{}", text(exif::Tag::Make), text(exif::Tag::Model), focal, w.max(h), w.min(h));
    Ok(Photo { name, path: path.into(), w, h, turn, focal, focal_known: known.is_some(), camera })
}

fn decode(path: &Path, turn: u32) -> Result<RgbImage> {
    let img = match ImageReader::open(path)?.with_guessed_format()?.decode() {
        Ok(img) => img,
        Err(e) => {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if !["heic", "heif", "avif"].contains(&ext.as_str()) {
                return Err(e).with_context(|| format!("{} could not be opened", path.display()));
            }
            DynamicImage::ImageRgb8(ffmpeg::still(path)?)
        }
    };
    Ok(match turn {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
    .into_rgb8())
}

/// The size with its long side at most `max` (0 = as it is).
pub fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    let long = w.max(h);
    if max == 0 || long <= max {
        return (w, h);
    }
    let k = max as f64 / long as f64;
    (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1))
}

impl Photo {
    /// The same photo, upright, from another file.
    pub fn at(&self, path: PathBuf) -> Photo {
        Photo { path, turn: 1, ..self.clone() }
    }
    pub fn load(&self, max: u32) -> Result<RgbImage> {
        let img = decode(&self.path, self.turn)?;
        let (w, h) = fit(img.width(), img.height(), max);
        Ok(shrink(img, w, h))
    }
    pub fn size_at(&self, max: u32) -> (u32, u32) {
        fit(self.w, self.h, max)
    }
}

pub fn shrink(img: RgbImage, w: u32, h: u32) -> RgbImage {
    if (img.width(), img.height()) == (w, h) {
        return img;
    }
    let (iw, ih) = img.dimensions();
    let src = fir::images::Image::from_vec_u8(iw, ih, img.into_raw(), fir::PixelType::U8x3).expect("an RGB picture");
    let mut dst = fir::images::Image::new(w, h, fir::PixelType::U8x3);
    fir::Resizer::new()
        .resize(&src, &mut dst, &fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Hamming)))
        .expect("sizes fit");
    RgbImage::from_raw(w, h, dst.into_vec()).expect("sizes fit")
}

pub fn gray_of(img: &RgbImage) -> Vec<u8> {
    img.as_raw().par_chunks_exact(3).with_min_len(1 << 16).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29 + 128) >> 8) as u8).collect()
}

pub fn probe_all(paths: &[PathBuf]) -> (Vec<Photo>, Vec<String>) {
    let mut good = vec![];
    let mut bad = vec![];
    for (p, r) in paths.par_iter().map(|p| (p, probe(p))).collect::<Vec<_>>() {
        match r {
            Ok(photo) if photo.w.min(photo.h) >= 64 => good.push(photo),
            _ => bad.push(p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string()),
        }
    }
    (good, bad)
}
