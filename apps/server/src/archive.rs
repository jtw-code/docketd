//! Local operator commands. ArchiveStore owns transaction and format semantics.
//! None of these commands start an HTTP listener or accept a caller identity.
use crate::config::{DatabaseProvider, Settings};
use anyhow::{bail, ensure, Context, Result};
use docketed_core::model::Archive;
use docketed_sqlite::SqliteStore;
use docketed_storage::ArchiveStore;
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

pub(super) fn run(command: &str, args: &[String]) -> Result<()> {
    let (archive, options) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Supply an archive file immediately after the command. See --help")?;
    let archive = Path::new(archive);
    if command == "verify" {
        ensure!(options.is_empty(), "Expected verify ARCHIVE");
        let snapshot = read(archive)?;
        let version = snapshot.version;
        SqliteStore::open(Path::new(":memory:"))?.restore(snapshot)?;
        println!("Verified archive version {version} with a full in-memory restore");
        return Ok(());
    }
    let settings = Settings::load(options.to_vec())?;
    match (settings.provider, command) {
        (DatabaseProvider::Sqlite, "backup") => {
            backup(&settings.database, archive)?;
            println!("Created backup {}", archive.display());
        }
        (DatabaseProvider::Sqlite, "restore") => {
            restore(archive, &settings.database)?;
            println!("Restored database {}", settings.database.display());
        }
        _ => bail!("Unknown archive command"),
    }
    Ok(())
}

fn read(path: &Path) -> Result<Archive> {
    let file =
        File::open(path).with_context(|| format!("Cannot open archive {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file(),
        "Expected a regular archive file"
    );
    serde_json::from_reader(BufReader::new(file)).map_err(|e| {
        // The default error may quote private data from a malformed archive.
        anyhow::anyhow!(
            "Cannot decode archive at line {}, column {}. Use a compatible, intact JSON export.",
            e.line(),
            e.column()
        )
    })
}

fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(_) => bail!("Refusing to overwrite {}", path.display()),
    }
}

fn check_sidecars(path: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        require_absent(Path::new(&name))
            .context("SQLite journal files must stay with their original database")?;
    }
    Ok(())
}

// Stage in the destination filesystem, then publish only complete files.
// persist_noclobber also protects against a competing creator after preflight.
fn publish(path: &Path, write: impl FnOnce(&mut NamedTempFile) -> Result<()>) -> Result<()> {
    require_absent(path)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir =
        tempfile::tempdir_in(parent).context("Cannot stage output in the destination directory")?;
    let mut file = NamedTempFile::new_in(&dir)?;
    write(&mut file)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .with_context(|| format!("Cannot publish {} without overwriting", path.display()))?;
    #[cfg(unix)]
    File::open(parent)?
        .sync_all()
        .context("Output published but directory sync failed")?;
    Ok(())
}

fn backup(source: &Path, archive: &Path) -> Result<()> {
    publish(archive, |file| {
        let snapshot = SqliteStore::open_for_backup(source)
            .context("Cannot open backup source with this server version")?
            .export()?;
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, &snapshot)?;
        writer.flush()?;
        SqliteStore::record_backup(source).context("Cannot audit workspace export")?;
        Ok(())
    })
}

fn restore(archive: &Path, target: &Path) -> Result<()> {
    publish(target, |file| {
        check_sidecars(target)?;
        let snapshot = read(archive)?;
        // Closing the sole connection checkpoints SQLite's WAL before the
        // main file is moved. Refuse to publish if a journal remains.
        {
            let store = SqliteStore::open(file.path())?;
            store.restore(snapshot)?;
        }
        check_sidecars(file.path())?;
        check_sidecars(target)
    })
}

#[cfg(test)]
mod tests;
