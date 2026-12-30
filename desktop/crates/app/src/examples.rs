//! Real scans that come with the app, each under an open license. The same ones as in the web
//! app, from the same list.
use anyhow::{Context, Result};
use roundabout_engine::models::{beside, data_dir};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Credit {
    pub title: String,
    pub by: String,
    pub source: String,
    pub license: String,
    pub license_url: String,
    pub changes: String,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Example {
    pub id: String,
    pub name: String,
    about: String,
    /// What to say where only its photos are used.
    photos_about: Option<String>,
    pub credit: Credit,
}
impl Example {
    pub fn about(&self) -> &str {
        self.photos_about.as_ref().unwrap_or(&self.about)
    }
    pub fn cover(&self) -> Option<PathBuf> {
        Some(folder()?.join(&self.id).join("cover.jpg"))
    }
    /// Its photos or its video.
    pub fn files(&self) -> Result<Vec<PathBuf>> {
        let dir = folder().context("The examples did not come with this copy of Roundabout.")?.join(&self.id);
        let mut list: Vec<PathBuf> = std::fs::read_dir(&dir)?.flatten().map(|d| d.path()).filter(|p| p.file_name().is_some_and(|n| n != "cover.jpg")).collect();
        // A phone scan keeps its photos in a zip file.
        if let Some(z) = list.iter().find(|p| p.extension().is_some_and(|e| e == "zip")) {
            list = unpacked(z, &data_dir().join("examples").join(&self.id))?;
        }
        list.sort();
        Ok(list)
    }
}
fn unpacked(zip: &Path, to: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(to)?;
    let mut z = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut out = vec![];
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let Some(name) = f.enclosed_name().and_then(|p| p.file_name().map(PathBuf::from)).filter(|n| n.extension().is_some_and(|e| e == "jpg")) else { continue };
        let p = to.join(name);
        if p.metadata().map_or(0, |m| m.len()) != f.size() {
            std::io::copy(&mut f, &mut std::fs::File::create(&p)?)?;
        }
        out.push(p);
    }
    Ok(out)
}

fn folder() -> Option<PathBuf> {
    beside().into_iter().map(|d| d.join("examples")).find(|d| d.join("hound").is_dir())
}
/// The examples that are here to be used.
pub fn all() -> &'static [Example] {
    static ALL: OnceLock<Vec<Example>> = OnceLock::new();
    ALL.get_or_init(|| {
        #[derive(Deserialize)]
        struct List {
            examples: Vec<Example>,
        }
        let Some(dir) = folder() else { return vec![] };
        let list: List = serde_json::from_str(include_str!("../../../../shared/examples.json")).expect("the list of examples");
        list.examples.into_iter().filter(|e| dir.join(&e.id).is_dir()).collect()
    })
}
/// The example that a file belongs to.
pub fn of(file: &Path) -> Option<&'static Example> {
    let dir = file.parent()?;
    all().iter().find(|e| folder().is_some_and(|f| dir == f.join(&e.id)) || dir == data_dir().join("examples").join(&e.id))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_example_has_files_a_cover_and_a_credit() {
        // Tests run from the source tree, where all of them are.
        assert_eq!(super::all().len(), 6);
        for e in super::all() {
            assert!(e.cover().unwrap().is_file(), "{}", e.id);
            let f = e.files().unwrap();
            assert!(f.len() == 1 && e.id == "drone" || f.len() > 20, "{} {}", e.id, f.len());
            assert_eq!(super::of(&f[0]).unwrap().id, e.id);
            assert!(!e.credit.by.is_empty() && e.credit.source.starts_with("https://"));
        }
    }
}
