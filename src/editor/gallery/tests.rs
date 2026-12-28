use super::*;
use std::time::{Duration, SystemTime};

pub(super) fn scratch(name: &str) -> Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("Kerwham-gallery-{name}-{}", std::process::id()));
    fs::create_dir(&path)?;
    Ok(path)
}

#[test]
fn scan_filters_ambiguous_items_and_orders_equal_sizes_by_name() -> Result<()> {
    let dir = scratch("scan")?;
    let job = Job::default();
    assert!(scan(&dir, &job)?.is_empty());
    let files = ["b.MP4", "A.m4a", "C.wav", "D.mp3", "E.part", "F.mp4"];
    for (i, name) in files.iter().enumerate() {
        let path = dir.join(name);
        fs::write(&path, [1; 4])?;
        File::options().write(true).open(path)?.set_modified(
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + (i as u64 * 60)),
        )?;
    }
    fs::hard_link(dir.join("F.mp4"), dir.join("G.mp4"))?;
    fs::create_dir(dir.join("H.mp4"))?;
    let mut rows = scan(&dir, &job)?;
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].path, dir.join("D.mp3"));
    assert!(!rows[0].date.is_empty());
    sort(&mut rows, Sort::Name, true);
    assert_eq!(rows[3].path, dir.join("A.m4a"));
    sort(&mut rows, Sort::Size, true);
    assert_eq!(rows[0].path, dir.join("A.m4a"));
    sort(&mut rows, Sort::Type, false);
    assert_eq!(rows[3].path, dir.join("C.wav"));
    assert!(Entry::load(&dir.join("F.mp4")).is_err());
    assert!(Entry::load(&dir.join("b.MP4:other.mp4")).is_err());
    assert!(Entry::load(&dir.join("NUL.mp4")).is_err());
    job.cancel();
    assert!(matches!(scan(&dir, &job), Err(Error::Cancelled)));
    fs::remove_dir(dir.join("H.mp4"))?;
    fs::remove_file(dir.join("G.mp4"))?;
    for name in files {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_dir(&dir)?;
    assert!(scan(&dir, &Job::default()).is_err());
    Ok(())
}

#[test]
fn filtering_uses_only_scan_metadata_and_preserves_sorted_entry_identity() -> Result<()> {
    let dir = scratch("filter")?;
    let names = ["A-RUN.MP4", "B-Run.wav", "C.mp3", "D-run.M4A", "Élan.Mp4"];
    for name in names {
        fs::write(dir.join(name), b"fixture")?;
    }
    let mut rows = scan(&dir, &Job::default())?;
    // Search must work from the scan, without opening or inspecting any clip.
    for name in names {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_dir(dir)?;
    sort(&mut rows, Sort::Name, false);
    let mut matches = Matches::default();
    matches.rebuild(&rows, Filter::All, "  ");
    assert_eq!(matches.len(&rows), 5);
    assert_eq!(matches.indices.capacity(), 0);
    matches.rebuild(&rows, Filter::Audio, "");
    assert_eq!(matches.indices, [1, 2, 3]);
    let storage = matches.indices.as_ptr();
    matches.rebuild(&rows, Filter::Audio, "  rUn ");
    assert_eq!(matches.indices.as_ptr(), storage);
    assert_eq!(matches.len(&rows), 2);
    assert!(std::ptr::eq(
        matches.get(&rows, 1).ok_or(Error::Worker)?,
        &rows[3]
    ));
    assert!(matches.get(&rows, 2).is_none());
    assert_eq!(matches.len(&rows[..4]), 0);
    assert!(matches.get(&rows[..4], 0).is_none());
    matches.rebuild(&rows, Filter::Video, "ÉLAN");
    assert_eq!(matches.indices, [4]);
    assert_eq!(matches.get(&rows, 0).map(Entry::kind), Some("mp4"));
    matches.rebuild(&rows, Filter::Video, "wav");
    assert_eq!(matches.len(&rows), 0);
    sort(&mut rows, Sort::Name, true);
    matches.rebuild(&rows, Filter::All, "run");
    assert_eq!(matches.len(&rows), 3);
    assert_eq!(matches.get(&rows, 0).map(Entry::kind), Some("m4a"));
    matches.rebuild(&rows, Filter::All, "");
    assert_eq!(matches.len(&rows), rows.len());
    assert!(std::ptr::eq(
        matches.get(&rows, 0).ok_or(Error::Worker)?,
        &rows[0]
    ));
    matches.rebuild(&[], Filter::Audio, "run");
    assert!(matches.get(&[], 0).is_none());
    Ok(())
}

#[test]
fn reads_pin_the_path_and_confirmation_cannot_follow_a_replacement() -> Result<()> {
    let dir = scratch("open")?;
    let file = dir.join("遊戯.mp4");
    fs::write(&file, b"original")?;
    let row = Entry::load(&file)?;
    let guard = row.open()?;
    assert!(fs::write(&file, b"modified").is_err());
    assert!(row.delete().is_err());
    assert!(fs::rename(&dir, dir.with_extension("other")).is_err());
    assert_eq!(fs::read(&file)?, b"original");
    drop(guard);
    let backup = dir.join("old.mp4");
    fs::rename(&file, &backup)?;
    fs::write(&file, b"replaced")?;
    assert!(row.open().is_err());
    assert!(row.delete().is_err());
    assert_eq!(fs::read(&file)?, b"replaced");
    Entry::load(&file)?.delete()?;
    assert!(!file.try_exists()?);
    assert_eq!(fs::read(&backup)?, b"original");
    fs::remove_file(backup)?;
    fs::remove_dir(dir)?;
    Ok(())
}
