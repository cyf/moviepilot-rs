#![allow(dead_code)]
use moviepilot_core::db::Database;
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

pub fn payload_for_event(db: &Database, event_id: &str) -> Value {
    db.scan_events_after(0, None, usize::MAX)
        .unwrap()
        .into_iter()
        .find(|(event, _)| event.event_id == event_id)
        .and_then(|(_, payload)| payload)
        .unwrap_or_else(|| panic!("missing workflow event payload for {event_id}"))
}

pub fn events_with_prefix(db: &Database, prefix: &str) -> usize {
    db.scan_events_after(0, None, usize::MAX)
        .unwrap()
        .into_iter()
        .filter(|(event, _)| event.event_id.starts_with(prefix))
        .count()
}

pub fn collection_len(db: &Database, collection: &str) -> usize {
    db.list::<Value>(collection).unwrap().len()
}

pub fn unzip_mpbak(archive: &Path, dest: &Path) {
    if dest.exists() {
        fs::remove_dir_all(dest).unwrap();
    }
    fs::create_dir_all(dest).unwrap();
    let file = fs::File::open(archive).unwrap();
    let mut zip = ZipArchive::new(file).unwrap();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        let name = entry.enclosed_name().unwrap().to_path_buf();
        let out = dest.join(name);
        if entry.is_dir() {
            fs::create_dir_all(&out).unwrap();
        } else {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            let mut outfile = fs::File::create(&out).unwrap();
            std::io::copy(&mut entry, &mut outfile).unwrap();
        }
    }
}

pub fn open_backup_database(archive: &Path) -> (TempDir, Database) {
    let temp = tempfile::tempdir().unwrap();
    let db_path = temp.path().join("db");
    unzip_mpbak(archive, &db_path);
    (temp, Database::open(&db_path).unwrap())
}

pub fn repack_mpbak(source_dir: &Path, archive: &Path) {
    let file = fs::File::create(archive).unwrap();
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default();
    let mut stack = vec![source_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let name = path
                .strip_prefix(source_dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                zip.add_directory(format!("{name}/"), options).unwrap();
                stack.push(path);
            } else {
                zip.start_file(&name, options).unwrap();
                let mut input = fs::File::open(&path).unwrap();
                let mut buf = Vec::new();
                input.read_to_end(&mut buf).unwrap();
                zip.write_all(&buf).unwrap();
            }
        }
    }
    zip.finish().unwrap();
}

pub fn tamper_backup_schema_version(archive: &Path, version: u32) {
    let temp = tempfile::tempdir().unwrap();
    let db_path = temp.path().join("db");
    unzip_mpbak(archive, &db_path);
    let db = Database::open(&db_path).unwrap();
    db.write_once(|tx| {
        tx.meta_put("schema_version", version.to_string().into_bytes());
        Ok(())
    })
    .unwrap();
    drop(db);
    repack_mpbak(&db_path, archive);
}

pub fn document_bodies(db: &Database, collections: &[&str]) -> String {
    let mut bodies = String::new();
    for collection in collections {
        for value in db.list::<Value>(collection).unwrap() {
            bodies.push(' ');
            bodies.push_str(&value.to_string());
        }
    }
    bodies
}

pub fn profile_db_path(root: &Path) -> PathBuf {
    root.join("moviepilot.db")
}
