//! Read-only queries through the `sqlite3` command-line tool. The QA checker uses
//! the CLI rather than a database crate so the harness stays dependency-light.

use std::path::Path;
use std::process::Command;

/// Runs `sql` against `db` read-only and returns stdout (rows separated by newlines,
/// columns by `|`).
pub fn query(db: &Path, sql: &str) -> Result<String, String> {
    let out = Command::new("sqlite3")
        .arg("-readonly")
        .arg("-separator")
        .arg("|")
        .arg(db)
        .arg(sql)
        .output()
        .map_err(|e| format!("cannot run sqlite3: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "sqlite3 failed on {}: {}",
            db.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}
