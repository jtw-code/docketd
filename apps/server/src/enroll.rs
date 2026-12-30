use anyhow::{bail, ensure, Context, Result};
use docketed_sqlite::SqliteStore;
use docketed_storage::auth::AuthStore;
use std::{io::Write, path::Path};

pub(super) fn run(args: &[String]) -> Result<()> {
    let mut args = args.iter();
    let (mut path, mut output, mut name) = (None, None, None);
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .filter(|s| !s.starts_with("--"))
            .context("Missing enrollment option value")?;
        match flag.as_str() {
            "--database" => path = Some(Path::new(value)),
            "--auth-token-file" => output = Some(Path::new(value)),
            "--admin-name" => name = Some(value.as_str()),
            _ => bail!("Unknown enrollment option. See --help"),
        }
    }
    let path = path.context("Supply --database FILE")?;
    let output = output.context("Supply --auth-token-file NEW_FILE")?;
    let name = name.context("Supply --admin-name NAME")?;
    ensure!(
        !path.as_os_str().is_empty()
            && path != Path::new(":memory:")
            && !path.to_string_lossy().starts_with("file:"),
        "Use a persistent database file"
    );
    let store = SqliteStore::open(path)?;
    ensure!(!store.enrolled()?, "Already enrolled");
    let mut random = [0u8; 32];
    getrandom::fill(&mut random)
        .map_err(|_| anyhow::anyhow!("Could not generate random credential"))?;
    let secret = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(staged, "{secret}")?;
    staged.as_file().sync_all()?;
    // Publish without replacing a file. An interrupted enrollment can leave
    // an unused token file, never an enrolled database with no token on disk.
    staged
        .persist_noclobber(output)
        .context("Cannot create private token file")?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    store.enroll(name, &secret)?;
    println!("Enrolled administrator. Keep the new token file private.");
    Ok(())
}
