//! A novel on disk.
//!
//! The library is a folder of novels. Each novel is a folder holding
//! `acorn.json` (the title and the order of chapters) and one plain-text
//! file per chapter in `chapters/`. Deleted chapters move to `trash/`.

use serde::{Deserialize, Serialize};
use std::fmt::Display;
use std::fs;
use std::io::{Cursor, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MANIFEST: &str = "acorn.json";

pub type Result<T> = std::result::Result<T, String>;

fn e(err: impl Display) -> String {
    err.to_string()
}

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    id: String,
    title: String,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    title: String,
    chapters: Vec<Entry>,
}

#[derive(Serialize)]
pub struct Chapter {
    pub id: String,
    pub title: String,
    pub words: usize,
}

#[derive(Serialize)]
pub struct Novel {
    pub dir: String,
    pub title: String,
    pub chapters: Vec<Chapter>,
}

#[derive(Serialize)]
pub struct NovelSummary {
    pub dir: String,
    pub title: String,
    pub words: usize,
}

/// A note in the margin, beside one paragraph of a chapter. `line` counts the
/// chapter's lines from zero; `quote` is how that line began when the note
/// was saved, so the note can find its paragraph again if lines have moved.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Note {
    pub line: usize,
    #[serde(default)]
    pub quote: String,
    pub text: String,
}

/// Names come from the window, so never let one walk out of the library.
fn safe(name: &str) -> Result<&str> {
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && name != "..";
    if ok {
        Ok(name)
    } else {
        Err(format!("\"{name}\" is not a valid name"))
    }
}

fn novel_dir(lib: &Path, dir: &str) -> Result<PathBuf> {
    Ok(lib.join(safe(dir)?))
}

/// The folder a novel is kept in.
pub fn novel_folder(lib: &Path, dir: &str) -> Result<PathBuf> {
    let novel = novel_dir(lib, dir)?;
    if novel.join(MANIFEST).is_file() {
        Ok(novel)
    } else {
        Err("That novel’s folder is no longer there.".into())
    }
}

fn chapter_path(novel: &Path, id: &str) -> Result<PathBuf> {
    Ok(novel.join("chapters").join(format!("{}.md", safe(id)?)))
}

fn notes_path(novel: &Path, id: &str) -> Result<PathBuf> {
    Ok(novel.join("notes").join(format!("{}.json", safe(id)?)))
}

fn slug(title: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in title.trim().chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.chars().count() >= 48 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        fallback.to_string()
    } else {
        out.to_string()
    }
}

fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|name| !taken(name))
        .unwrap()
}

/// Write to a sibling file, then rename over the original, so a crash
/// mid-save can never leave a half-written chapter.
fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = fs::File::create(&tmp).map_err(e)?;
    file.write_all(contents.as_bytes()).map_err(e)?;
    file.sync_all().map_err(e)?;
    fs::rename(&tmp, path).map_err(e)
}

fn load(novel: &Path) -> Result<Manifest> {
    let raw = fs::read_to_string(novel.join(MANIFEST)).map_err(e)?;
    serde_json::from_str(&raw).map_err(e)
}

fn store(novel: &Path, manifest: &Manifest) -> Result<()> {
    let raw = serde_json::to_string_pretty(manifest).map_err(e)?;
    write_atomic(&novel.join(MANIFEST), &raw)
}

fn read_text(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(e(err)),
    }
}

fn has_chapter(manifest: &Manifest, id: &str) -> Result<()> {
    if manifest.chapters.iter().any(|c| c.id == id) {
        Ok(())
    } else {
        Err(format!("There is no chapter \"{id}\" in this novel"))
    }
}

pub fn list_novels(lib: &Path) -> Result<Vec<NovelSummary>> {
    fs::create_dir_all(lib).map_err(e)?;
    let mut novels = Vec::new();
    for entry in fs::read_dir(lib).map_err(e)? {
        let entry = entry.map_err(e)?;
        let Some(dir) = entry.file_name().to_str().map(String::from) else {
            continue;
        };
        if !entry.path().join(MANIFEST).is_file() {
            continue;
        }
        if let Ok(novel) = open_novel(lib, &dir) {
            novels.push(NovelSummary {
                dir,
                title: novel.title,
                words: novel.chapters.iter().map(|c| c.words).sum(),
            });
        }
    }
    novels.sort_by_key(|n| n.title.to_lowercase());
    Ok(novels)
}

/// Creates a novel with one empty chapter and returns its folder name.
pub fn create_novel(lib: &Path, title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("Give the novel a title".into());
    }
    fs::create_dir_all(lib).map_err(e)?;
    let dir = unique(&slug(title, "novel"), |name| lib.join(name).exists());
    let novel = lib.join(&dir);
    fs::create_dir_all(novel.join("chapters")).map_err(e)?;
    store(
        &novel,
        &Manifest {
            title: title.to_string(),
            chapters: Vec::new(),
        },
    )?;
    create_chapter(lib, &dir, "", None)?;
    Ok(dir)
}

pub fn open_novel(lib: &Path, dir: &str) -> Result<Novel> {
    let novel = novel_dir(lib, dir)?;
    let manifest = load(&novel)?;
    let mut chapters = Vec::with_capacity(manifest.chapters.len());
    for entry in manifest.chapters {
        let text = read_text(&chapter_path(&novel, &entry.id)?)?;
        chapters.push(Chapter {
            words: text.split_whitespace().count(),
            id: entry.id,
            title: entry.title,
        });
    }
    Ok(Novel {
        dir: dir.to_string(),
        title: manifest.title,
        chapters,
    })
}

pub fn rename_novel(lib: &Path, dir: &str, title: &str) -> Result<()> {
    let novel = novel_dir(lib, dir)?;
    let mut manifest = load(&novel)?;
    manifest.title = title.trim().to_string();
    store(&novel, &manifest)
}

/// Adds an empty chapter after `after` (or at the end) and returns its id.
pub fn create_chapter(lib: &Path, dir: &str, title: &str, after: Option<&str>) -> Result<String> {
    let novel = novel_dir(lib, dir)?;
    let mut manifest = load(&novel)?;
    let chapters = novel.join("chapters");
    fs::create_dir_all(&chapters).map_err(e)?;
    let id = unique(&slug(title, "chapter"), |name| {
        manifest.chapters.iter().any(|c| c.id == name)
            || chapters.join(format!("{name}.md")).exists()
    });
    write_atomic(&chapter_path(&novel, &id)?, "")?;
    let at = after
        .and_then(|after| manifest.chapters.iter().position(|c| c.id == after))
        .map_or(manifest.chapters.len(), |i| i + 1);
    manifest.chapters.insert(
        at,
        Entry {
            id: id.clone(),
            title: title.trim().to_string(),
        },
    );
    store(&novel, &manifest)?;
    Ok(id)
}

pub fn read_chapter(lib: &Path, dir: &str, id: &str) -> Result<String> {
    let novel = novel_dir(lib, dir)?;
    has_chapter(&load(&novel)?, id)?;
    read_text(&chapter_path(&novel, id)?)
}

/// Saves a chapter. `base` is the text the window last saw on disk; if the
/// file has since changed underneath it (another device synced an edit),
/// that other version is set aside in `trash/` and `true` is returned.
pub fn save_chapter(
    lib: &Path,
    dir: &str,
    id: &str,
    text: &str,
    base: Option<&str>,
) -> Result<bool> {
    let novel = novel_dir(lib, dir)?;
    has_chapter(&load(&novel)?, id)?;
    let path = chapter_path(&novel, id)?;
    let mut set_aside = false;
    if let Some(base) = base {
        let disk = read_text(&path)?;
        if disk != base && disk != text {
            fs::copy(&path, trash_path(&novel, &format!("{id}-other-device"), "md")?).map_err(e)?;
            set_aside = true;
        }
    }
    write_atomic(&path, text)?;
    Ok(set_aside)
}

fn trash_path(novel: &Path, name: &str, ext: &str) -> Result<PathBuf> {
    let trash = novel.join("trash");
    fs::create_dir_all(&trash).map_err(e)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    Ok(trash.join(format!("{name}-{stamp}.{ext}")))
}

pub fn rename_chapter(lib: &Path, dir: &str, id: &str, title: &str) -> Result<()> {
    let novel = novel_dir(lib, dir)?;
    let mut manifest = load(&novel)?;
    has_chapter(&manifest, id)?;
    for chapter in &mut manifest.chapters {
        if chapter.id == id {
            chapter.title = title.trim().to_string();
        }
    }
    store(&novel, &manifest)
}

/// `ids` must be the novel's chapters, each exactly once, in the new order.
pub fn reorder_chapters(lib: &Path, dir: &str, ids: &[String]) -> Result<()> {
    let novel = novel_dir(lib, dir)?;
    let mut manifest = load(&novel)?;
    let mut reordered = Vec::with_capacity(ids.len());
    for id in ids {
        let at = manifest
            .chapters
            .iter()
            .position(|c| &c.id == id)
            .ok_or("The chapter list changed on disk. Reopen the novel and try again.")?;
        reordered.push(manifest.chapters.remove(at));
    }
    if !manifest.chapters.is_empty() {
        return Err("The chapter list changed on disk. Reopen the novel and try again.".into());
    }
    manifest.chapters = reordered;
    store(&novel, &manifest)
}

/// Takes a chapter out of the novel. Its text and its margin notes move to
/// `trash/`, never deleted.
pub fn delete_chapter(lib: &Path, dir: &str, id: &str) -> Result<()> {
    let novel = novel_dir(lib, dir)?;
    let mut manifest = load(&novel)?;
    has_chapter(&manifest, id)?;
    let path = chapter_path(&novel, id)?;
    if path.exists() {
        fs::rename(&path, trash_path(&novel, id, "md")?).map_err(e)?;
    }
    let notes = notes_path(&novel, id)?;
    if notes.exists() {
        fs::rename(&notes, trash_path(&novel, &format!("{id}-notes"), "json")?).map_err(e)?;
    }
    manifest.chapters.retain(|c| c.id != id);
    store(&novel, &manifest)
}

/// The margin notes of a chapter, in the order they stand beside the text.
pub fn read_notes(lib: &Path, dir: &str, id: &str) -> Result<Vec<Note>> {
    let novel = novel_dir(lib, dir)?;
    has_chapter(&load(&novel)?, id)?;
    load_notes(&novel, id)
}

fn load_notes(novel: &Path, id: &str) -> Result<Vec<Note>> {
    let raw = read_text(&notes_path(novel, id)?)?;
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut notes: Vec<Note> = serde_json::from_str(&raw).map_err(e)?;
    notes.sort_by_key(|n| n.line);
    Ok(notes)
}

/// Saves a chapter's margin notes. Notes with nothing written are dropped,
/// and a chapter with no notes keeps no notes file.
pub fn save_notes(lib: &Path, dir: &str, id: &str, notes: &[Note]) -> Result<()> {
    let novel = novel_dir(lib, dir)?;
    has_chapter(&load(&novel)?, id)?;
    let path = notes_path(&novel, id)?;
    let mut kept: Vec<&Note> = notes.iter().filter(|n| !n.text.trim().is_empty()).collect();
    kept.sort_by_key(|n| n.line);
    if kept.is_empty() {
        return match fs::remove_file(&path) {
            Err(err) if err.kind() != ErrorKind::NotFound => Err(e(err)),
            _ => Ok(()),
        };
    }
    fs::create_dir_all(novel.join("notes")).map_err(e)?;
    write_atomic(&path, &serde_json::to_string_pretty(&kept).map_err(e)?)
}

fn heading(chapter: &Entry, index: usize) -> String {
    if chapter.title.is_empty() {
        format!("Chapter {}", index + 1)
    } else {
        chapter.title.clone()
    }
}

/// A title made safe to use as a file name.
fn file_name(title: &str, fallback: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| if "/\\:".contains(c) || c.is_control() { '-' } else { c })
        .take(80)
        .collect();
    let name = name.trim().trim_start_matches('.');
    if name.is_empty() {
        fallback.to_string()
    } else {
        name.to_string()
    }
}

fn manuscript(novel: &Path, manifest: &Manifest) -> Result<String> {
    let mut out = format!("# {}\n", manifest.title);
    for (i, chapter) in manifest.chapters.iter().enumerate() {
        let text = read_text(&chapter_path(novel, &chapter.id)?)?;
        out.push_str(&format!("\n## {}\n\n{}\n", heading(chapter, i), text.trim()));
    }
    Ok(out)
}

/// Writes the whole novel as one Markdown file in the novel's folder.
pub fn export_manuscript(lib: &Path, dir: &str) -> Result<PathBuf> {
    let novel = novel_dir(lib, dir)?;
    let manifest = load(&novel)?;
    let out = manuscript(&novel, &manifest)?;
    let path = novel.join(format!("{}.md", file_name(&manifest.title, "Manuscript")));
    write_atomic(&path, &out)?;
    Ok(path)
}

/// Packs the novel as a zip and returns a name for it and its bytes.
///
/// Inside is one folder named after the novel, holding the whole manuscript
/// as one file, each chapter as its own numbered file in `chapters/`, and
/// each chapter's margin notes, where it has any, in `notes/`.
pub fn export_archive(lib: &Path, dir: &str) -> Result<(String, Vec<u8>)> {
    use zip::write::SimpleFileOptions;

    let novel = novel_dir(lib, dir)?;
    let manifest = load(&novel)?;
    let name = file_name(&manifest.title, "Novel");
    let width = manifest.chapters.len().to_string().len().max(2);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |path: String, contents: &str| -> Result<()> {
        zip.start_file(path, options).map_err(e)?;
        zip.write_all(contents.as_bytes()).map_err(e)
    };

    add(format!("{name}/{name}.md"), &manuscript(&novel, &manifest)?)?;
    for (i, chapter) in manifest.chapters.iter().enumerate() {
        let heading = heading(chapter, i);
        let file = format!("{:0width$} {}.md", i + 1, file_name(&heading, "Chapter"));
        let text = read_text(&chapter_path(&novel, &chapter.id)?)?;
        add(
            format!("{name}/chapters/{file}"),
            &format!("# {heading}\n\n{}\n", text.trim()),
        )?;
        let notes = load_notes(&novel, &chapter.id)?;
        if notes.is_empty() {
            continue;
        }
        let mut out = format!("# Notes on {heading}\n");
        for note in &notes {
            if !note.quote.trim().is_empty() {
                out.push_str(&format!("\n> {}…\n", note.quote.trim()));
            }
            out.push_str(&format!("\n{}\n", note.text.trim()));
        }
        add(format!("{name}/notes/{file}"), &out)?;
    }
    let bytes = zip.finish().map_err(e)?.into_inner();
    Ok((format!("{name}.zip"), bytes))
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).map_err(e)?;
    for entry in fs::read_dir(from).map_err(e)? {
        let entry = entry.map_err(e)?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(e)?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target).map_err(e)?;
        }
    }
    Ok(())
}

/// Copies every novel in `from` into `to`, skipping any whose folder name is
/// already there. Nothing is removed from `from`. Returns how many were copied.
pub fn copy_novels(from: &Path, to: &Path) -> Result<usize> {
    if from == to || !from.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(to).map_err(e)?;
    let mut copied = 0;
    for entry in fs::read_dir(from).map_err(e)? {
        let entry = entry.map_err(e)?;
        let target = to.join(entry.file_name());
        if !entry.path().join(MANIFEST).is_file() || target.exists() {
            continue;
        }
        copy_dir(&entry.path(), &target)?;
        copied += 1;
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Lib(PathBuf);

    impl Lib {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("acorn-test-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Lib(path)
        }
    }

    impl Drop for Lib {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ids(novel: &Novel) -> Vec<&str> {
        novel.chapters.iter().map(|c| c.id.as_str()).collect()
    }

    #[test]
    fn a_new_novel_starts_with_one_empty_chapter() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "The Oak Road").unwrap();
        assert_eq!(dir, "the-oak-road");
        let novel = open_novel(&lib.0, &dir).unwrap();
        assert_eq!(novel.title, "The Oak Road");
        assert_eq!(novel.chapters.len(), 1);
        assert_eq!(novel.chapters[0].words, 0);
    }

    #[test]
    fn novels_with_the_same_title_get_separate_folders() {
        let lib = Lib::new();
        let a = create_novel(&lib.0, "Draft").unwrap();
        let b = create_novel(&lib.0, "Draft").unwrap();
        assert_ne!(a, b);
        assert_eq!(list_novels(&lib.0).unwrap().len(), 2);
    }

    #[test]
    fn saved_text_reads_back_and_is_counted() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        let id = create_chapter(&lib.0, &dir, "Arrival", None).unwrap();
        save_chapter(&lib.0, &dir, &id, "It was raining.\n\nShe ran.", None).unwrap();
        assert_eq!(
            read_chapter(&lib.0, &dir, &id).unwrap(),
            "It was raining.\n\nShe ran."
        );
        let novel = open_novel(&lib.0, &dir).unwrap();
        assert_eq!(novel.chapters[1].words, 5);
        assert_eq!(list_novels(&lib.0).unwrap()[0].words, 5);
    }

    #[test]
    fn chapters_insert_after_a_given_chapter_and_reorder() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        let first = open_novel(&lib.0, &dir).unwrap().chapters[0].id.clone();
        let c = create_chapter(&lib.0, &dir, "C", None).unwrap();
        let b = create_chapter(&lib.0, &dir, "B", Some(&first)).unwrap();
        assert_eq!(ids(&open_novel(&lib.0, &dir).unwrap()), [&first, &b, &c]);

        reorder_chapters(&lib.0, &dir, &[c.clone(), first.clone(), b.clone()]).unwrap();
        assert_eq!(ids(&open_novel(&lib.0, &dir).unwrap()), [&c, &first, &b]);

        assert!(reorder_chapters(&lib.0, &dir, &[c.clone(), b.clone()]).is_err());
        assert!(reorder_chapters(&lib.0, &dir, &[c.clone(), c.clone(), b.clone()]).is_err());
        assert_eq!(ids(&open_novel(&lib.0, &dir).unwrap()), [&c, &first, &b]);
    }

    #[test]
    fn chapters_with_the_same_title_get_separate_files() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        let a = create_chapter(&lib.0, &dir, "Winter", None).unwrap();
        let b = create_chapter(&lib.0, &dir, "Winter", None).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn a_deleted_chapter_keeps_its_text_in_the_trash() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        let id = create_chapter(&lib.0, &dir, "Cut", None).unwrap();
        save_chapter(&lib.0, &dir, &id, "precious words", None).unwrap();
        delete_chapter(&lib.0, &dir, &id).unwrap();

        assert_eq!(open_novel(&lib.0, &dir).unwrap().chapters.len(), 1);
        assert!(read_chapter(&lib.0, &dir, &id).is_err());
        let trashed: Vec<_> = fs::read_dir(lib.0.join(&dir).join("trash"))
            .unwrap()
            .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
            .collect();
        assert_eq!(trashed, ["precious words"]);

        // A new chapter reusing the title must not collide with anything.
        let again = create_chapter(&lib.0, &dir, "Cut", None).unwrap();
        assert_eq!(read_chapter(&lib.0, &dir, &again).unwrap(), "");
    }

    #[test]
    fn an_edit_from_another_device_is_set_aside_not_lost() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        let id = open_novel(&lib.0, &dir).unwrap().chapters[0].id.clone();
        assert!(!save_chapter(&lib.0, &dir, &id, "mine", Some("")).unwrap());
        assert!(!save_chapter(&lib.0, &dir, &id, "mine again", Some("mine")).unwrap());

        // Another device writes while this window still holds "mine again".
        fs::write(lib.0.join(&dir).join("chapters").join(format!("{id}.md")), "theirs").unwrap();
        assert!(save_chapter(&lib.0, &dir, &id, "mine, later", Some("mine again")).unwrap());
        assert_eq!(read_chapter(&lib.0, &dir, &id).unwrap(), "mine, later");
        let trashed: Vec<_> = fs::read_dir(lib.0.join(&dir).join("trash"))
            .unwrap()
            .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
            .collect();
        assert_eq!(trashed, ["theirs"]);
    }

    #[test]
    fn renaming_changes_titles_but_not_text() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "Old").unwrap();
        let id = create_chapter(&lib.0, &dir, "One", None).unwrap();
        save_chapter(&lib.0, &dir, &id, "text", None).unwrap();
        rename_novel(&lib.0, &dir, "New").unwrap();
        rename_chapter(&lib.0, &dir, &id, "Uno").unwrap();
        let novel = open_novel(&lib.0, &dir).unwrap();
        assert_eq!(novel.title, "New");
        assert_eq!(novel.chapters[1].title, "Uno");
        assert_eq!(read_chapter(&lib.0, &dir, &id).unwrap(), "text");
    }

    #[test]
    fn the_manuscript_holds_every_chapter_in_order() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "Tale: A/B").unwrap();
        let first = open_novel(&lib.0, &dir).unwrap().chapters[0].id.clone();
        save_chapter(&lib.0, &dir, &first, "Opening.\n", None).unwrap();
        let id = create_chapter(&lib.0, &dir, "The End", None).unwrap();
        save_chapter(&lib.0, &dir, &id, "Closing.", None).unwrap();
        let path = export_manuscript(&lib.0, &dir).unwrap();
        assert_eq!(path.file_name().unwrap(), "Tale- A-B.md");
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "# Tale: A/B\n\n## Chapter 1\n\nOpening.\n\n## The End\n\nClosing.\n"
        );
    }

    fn note(line: usize, quote: &str, text: &str) -> Note {
        Note { line, quote: quote.into(), text: text.into() }
    }

    #[test]
    fn margin_notes_read_back_in_order_and_empty_ones_are_dropped() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        let id = open_novel(&lib.0, &dir).unwrap().chapters[0].id.clone();
        assert_eq!(read_notes(&lib.0, &dir, &id).unwrap(), []);

        let notes = [note(4, "She ran", "Too abrupt?"), note(0, "It was", "Check the weather"), note(2, "", "  ")];
        save_notes(&lib.0, &dir, &id, &notes).unwrap();
        assert_eq!(
            read_notes(&lib.0, &dir, &id).unwrap(),
            [notes[1].clone(), notes[0].clone()]
        );

        // Saving no notes removes the file, and doing so twice is fine.
        save_notes(&lib.0, &dir, &id, &[]).unwrap();
        save_notes(&lib.0, &dir, &id, &[]).unwrap();
        assert!(!lib.0.join(&dir).join("notes").join(format!("{id}.json")).exists());
        assert!(save_notes(&lib.0, &dir, "../x", &notes).is_err());
    }

    #[test]
    fn a_deleted_chapter_keeps_its_notes_in_the_trash() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        let id = create_chapter(&lib.0, &dir, "Cut", None).unwrap();
        save_notes(&lib.0, &dir, &id, &[note(0, "", "keep me")]).unwrap();
        delete_chapter(&lib.0, &dir, &id).unwrap();
        let trashed: Vec<_> = fs::read_dir(lib.0.join(&dir).join("trash"))
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(trashed.iter().any(|name| name.starts_with("cut-notes-") && name.ends_with(".json")));
        let again = create_chapter(&lib.0, &dir, "Cut", None).unwrap();
        assert_eq!(read_notes(&lib.0, &dir, &again).unwrap(), []);
    }

    #[test]
    fn the_zip_is_organized_by_manuscript_chapters_and_notes() {
        use std::io::Read;
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "Tale: A/B").unwrap();
        let first = open_novel(&lib.0, &dir).unwrap().chapters[0].id.clone();
        save_chapter(&lib.0, &dir, &first, "Opening.\n", None).unwrap();
        let end = create_chapter(&lib.0, &dir, "The End", None).unwrap();
        save_chapter(&lib.0, &dir, &end, "Closing.", None).unwrap();
        save_notes(&lib.0, &dir, &end, &[note(0, "Closing", "Too short")]).unwrap();

        let (name, bytes) = export_archive(&lib.0, &dir).unwrap();
        assert_eq!(name, "Tale- A-B.zip");
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut names: Vec<String> = zip.file_names().map(String::from).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "Tale- A-B/Tale- A-B.md",
                "Tale- A-B/chapters/01 Chapter 1.md",
                "Tale- A-B/chapters/02 The End.md",
                "Tale- A-B/notes/02 The End.md",
            ]
        );
        let mut read = |path: &str| {
            let mut text = String::new();
            zip.by_name(path).unwrap().read_to_string(&mut text).unwrap();
            text
        };
        assert_eq!(read("Tale- A-B/chapters/02 The End.md"), "# The End\n\nClosing.\n");
        assert_eq!(
            read("Tale- A-B/notes/02 The End.md"),
            "# Notes on The End\n\n> Closing…\n\nToo short\n"
        );
        assert_eq!(
            read("Tale- A-B/Tale- A-B.md"),
            "# Tale: A/B\n\n## Chapter 1\n\nOpening.\n\n## The End\n\nClosing.\n"
        );
    }

    #[test]
    fn novels_copy_to_a_new_library_without_overwriting_or_removing() {
        let old = Lib::new();
        let new = Lib::new();
        let a = create_novel(&old.0, "A").unwrap();
        let id = open_novel(&old.0, &a).unwrap().chapters[0].id.clone();
        save_chapter(&old.0, &a, &id, "from the old library", None).unwrap();
        save_notes(&old.0, &a, &id, &[note(0, "from", "n")]).unwrap();
        create_novel(&old.0, "B").unwrap();

        // The new library already has its own "b"; it must not be touched.
        let b = create_novel(&new.0, "B").unwrap();
        let b_id = open_novel(&new.0, &b).unwrap().chapters[0].id.clone();
        save_chapter(&new.0, &b, &b_id, "already here", None).unwrap();

        assert_eq!(copy_novels(&old.0, &new.0).unwrap(), 1);
        assert_eq!(read_chapter(&new.0, &a, &id).unwrap(), "from the old library");
        assert_eq!(read_notes(&new.0, &a, &id).unwrap().len(), 1);
        assert_eq!(read_chapter(&new.0, &b, &b_id).unwrap(), "already here");
        assert_eq!(list_novels(&old.0).unwrap().len(), 2);
        assert_eq!(copy_novels(&old.0, &old.0).unwrap(), 0);
    }

    #[test]
    fn names_cannot_escape_the_library() {
        let lib = Lib::new();
        let dir = create_novel(&lib.0, "N").unwrap();
        assert!(open_novel(&lib.0, "../etc").is_err());
        assert!(open_novel(&lib.0, "..").is_err());
        assert!(save_chapter(&lib.0, &dir, "../../x", "nope", None).is_err());
        assert!(read_chapter(&lib.0, &dir, "../acorn").is_err());
    }
}
