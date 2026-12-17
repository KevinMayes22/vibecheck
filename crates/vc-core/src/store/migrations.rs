//! Numbered migrations tracked in `PRAGMA user_version`. Append new entries; never edit old ones.

use rusqlite::Connection;

use super::{Result, StoreError};

/// `MIGRATIONS[n]` upgrades the schema from version `n` to `n + 1`.
const MIGRATIONS: &[&str] = &[
    include_str!("schema_v1.sql"),
    include_str!("schema_v2.sql"),
    include_str!("schema_v3.sql"),
    include_str!("schema_v4.sql"),
    include_str!("schema_v5.sql"),
    include_str!("schema_v6.sql"),
];

/// Newest schema version this build understands.
pub(crate) fn latest_version() -> i64 {
    MIGRATIONS.len() as i64
}

pub(crate) fn migrate(conn: &Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current > latest_version() {
        return Err(StoreError::SchemaTooNew {
            found: current,
            supported: latest_version(),
        });
    }
    let applied = usize::try_from(current)
        .map_err(|_| StoreError::Corrupt(format!("negative schema version {current}")))?;
    if applied >= MIGRATIONS.len() {
        return Ok(());
    }
    // Table rebuilds (v4) must not cascade: run every migration with foreign keys off (the pragma is
    // a no-op inside a transaction, so it is set around them) and check the references before each
    // commit. The connection's setting is restored whatever happens.
    let fk_on: bool = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    conn.pragma_update(None, "foreign_keys", false)?;
    let result = run_pending(conn, applied);
    let restored = conn.pragma_update(None, "foreign_keys", fk_on);
    result?;
    Ok(restored?)
}

fn run_pending(conn: &Connection, applied: usize) -> Result<()> {
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        let broken: i64 =
            tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if broken > 0 {
            return Err(StoreError::Corrupt(format!(
                "migration to schema v{} left {broken} broken references",
                index + 1
            )));
        }
        tx.pragma_update(None, "user_version", index as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}
