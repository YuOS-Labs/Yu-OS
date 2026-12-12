//! Per-app monthly AI usage ledger.
//!
//! Each row records the abstract billing units an app used in a calendar
//! month UTC (`YYYY-MM`). A call is admitted while recorded usage is below
//! its limits; the provider-reported usage is added after it completes.
//! The last admitted calls can therefore finish over a limit, and the next
//! call is refused. `units_reserved` is kept for legacy and administrative
//! rows and still counts as used.
//!
//! The store lives at `${YUOS_DATA_DIR}/ai_budget.db`. Writing is
//! serialised through SQLite's own locking; readers see consistent
//! snapshots.

use std::path::PathBuf;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

pub(super) const OWNER_APP_BUCKET: &str = "__owner_apps__";
pub const SYSTEM_AGENT_BUCKET: &str = "system.agent";
const LEGACY_USER_BUCKET: &str = "__user__";

/// Current snapshot for an `(app, period)` row.
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub period: String,
    pub units_used: u64,
}

/// Why a reservation was rejected.
#[derive(Debug, thiserror::Error)]
pub enum BudgetError {
    #[error("budget store error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("budget store filesystem error: {0}")]
    Filesystem(#[from] std::io::Error),
    #[error("budget owner state error: {0}")]
    OwnerState(String),
    #[error("budget exceeded: app `{app}` used {used} of {cap} units this period")]
    OverUnitCap { app: String, used: u64, cap: u64 },
    #[error("the owner's AI budget does not have room for this request")]
    OwnerLimit { period: String, cap: u64 },
    #[error("owner AI budget settings: {0}")]
    Settings(String),
    #[error("budget units exceed the SQLite integer storage range")]
    StorageRange,
    #[error(
        "budget reservation mismatch for app `{app}`: tried to settle {requested} units, \
         but only {reserved} are reserved"
    )]
    ReservationMismatch {
        app: String,
        requested: u64,
        reserved: u64,
    },
}

impl BudgetError {
    pub(crate) fn is_storage_full(&self) -> bool {
        match self {
            Self::Sqlite(rusqlite::Error::SqliteFailure(error, _)) => {
                error.code == rusqlite::ErrorCode::DiskFull
            }
            Self::Filesystem(error) => error.kind() == std::io::ErrorKind::StorageFull,
            _ => false,
        }
    }
}

pub struct Store {
    conn: Connection,
}

fn db_path() -> PathBuf {
    crate::paths::ai_budget_db_path()
}

fn current_period_utc() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (year, month) = ymd_from_unix(secs);
    format!("{year:04}-{month:02}")
}

/// Cheap month decomposition (no chrono dep). Good enough for billing
/// periods — leap seconds and pre-1970 are not in scope.
fn ymd_from_unix(mut secs: i64) -> (i32, u32) {
    if secs < 0 {
        secs = 0;
    }
    let days = secs / 86_400;
    let mut year = 1970i32;
    let mut remaining = days;
    loop {
        let dy = if is_leap(year) { 366 } else { 365 };
        if remaining < dy {
            break;
        }
        remaining -= dy;
        year += 1;
    }
    let months = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let leap_extra = if is_leap(year) { 1 } else { 0 };
    let mut month = 1u32;
    let mut left = remaining;
    for (idx, days_in_month) in months.iter().enumerate() {
        let dm = *days_in_month + if idx == 1 { leap_extra } else { 0 };
        if left < dm as i64 {
            break;
        }
        left -= dm as i64;
        month += 1;
    }
    (year, month)
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn has_reserved_column(conn: &Connection) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare("PRAGMA table_info(ai_budget)")?;
    let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for name in names {
        if name? == "units_reserved" {
            return Ok(true);
        }
    }
    Ok(false)
}

fn ensure_reserved_column(conn: &Connection) -> rusqlite::Result<()> {
    if has_reserved_column(conn)? {
        return Ok(());
    }
    if let Err(error) = conn.execute(
        "ALTER TABLE ai_budget ADD COLUMN units_reserved INTEGER NOT NULL DEFAULT 0",
        [],
    ) {
        if !has_reserved_column(conn)? {
            return Err(error);
        }
    }
    Ok(())
}

fn owner_app_row(conn: &Connection, period: &str) -> Result<(i64, i64), BudgetError> {
    let get = |key: &str| {
        conn.query_row(
            "SELECT units_used, units_reserved FROM ai_budget WHERE app_id = ?1 AND period = ?2",
            params![key, period],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()
    };
    if let Some(row) = get(OWNER_APP_BUCKET)? {
        return Ok(row);
    }
    // The old aggregate tracked only requests made while a limit was set.
    // App rows include that same spend plus uncapped usage. Do not add the
    // old aggregate on top; retain it as a floor if an App was reset.
    let mut stmt = conn.prepare(
        "SELECT units_used, units_reserved FROM ai_budget
         WHERE period = ?1 AND app_id NOT GLOB '__*' AND app_id != ?2",
    )?;
    let rows = stmt.query_map(params![period, SYSTEM_AGENT_BUCKET], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
    })?;
    let (mut used, mut reserved) = (0i64, 0i64);
    for row in rows {
        let (app_used, app_reserved) = row?;
        used = used.checked_add(app_used.max(0)).ok_or(BudgetError::StorageRange)?;
        reserved = reserved.checked_add(app_reserved.max(0)).ok_or(BudgetError::StorageRange)?;
    }
    let (legacy_used, legacy_reserved) = get(LEGACY_USER_BUCKET)?.unwrap_or_default();
    Ok((used.max(legacy_used), reserved.max(legacy_reserved)))
}

fn ensure_owner_app_row(conn: &Connection, period: &str) -> Result<(), BudgetError> {
    let (used, reserved) = owner_app_row(conn, period)?;
    conn.execute(
        "INSERT INTO ai_budget(app_id, period, units_used, units_reserved)
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(app_id, period) DO NOTHING",
        params![OWNER_APP_BUCKET, period, used, reserved],
    )?;
    Ok(())
}

impl Store {
    pub(crate) fn open_for_owner(uid: u32) -> Result<Self, String> {
        Self::open_for_agent(Some(uid)).map_err(|error| error.to_string())
    }

    /// Open with typed storage errors for the Agent's user-facing error mapping.
    pub(crate) fn open_for_agent(owner: Option<u32>) -> Result<Self, BudgetError> {
        if let Some(uid) = owner {
            let (gid, _) = crate::yuosd::client_identity::owner_groups(uid)
                .map_err(BudgetError::OwnerState)?;
            if uid != 0 {
                crate::storage::ensure_owner_agent_state_dir(uid, gid)?;
            }
        }
        // SQLite creation/schema work is synchronous. Never carry filesystem
        // credentials across the provider await.
        let _identity = owner
            .map(crate::yuosd::client_identity::FsIdentityGuard::enter)
            .transpose()
            .map_err(BudgetError::OwnerState)?;
        let store = Self::open_database()?;
        if owner.is_some() {
            crate::storage::set_private_file(&db_path())
                .map_err(|error| BudgetError::OwnerState(error.to_string()))?;
        }
        Ok(store)
    }

    /// Persist the exact safety-filtered model input before dispatch. This is
    /// owner-partitioned AI history, never injected into another App's memory.
    pub(crate) fn record_input(
        &self,
        session: &str,
        app: &str,
        origin: &str,
        request: &impl serde::Serialize,
    ) -> Result<(), String> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS ai_inputs (
                id INTEGER PRIMARY KEY, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                session TEXT NOT NULL, app TEXT NOT NULL, origin TEXT NOT NULL, request TEXT NOT NULL
            )",
        ).map_err(|error| error.to_string())?;
        let request = serde_json::to_string(request).map_err(|error| error.to_string())?;
        self.conn
            .execute(
                "INSERT INTO ai_inputs(session, app, origin, request) VALUES (?1, ?2, ?3, ?4)",
                params![session, app, origin, request],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Open (and create on first use) the budget store.
    pub fn open() -> Result<Self, String> {
        Self::open_database().map_err(|error| error.to_string())
    }

    fn open_database() -> Result<Self, BudgetError> {
        let path = db_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS ai_budget (
                app_id TEXT NOT NULL,
                period TEXT NOT NULL,
                units_used INTEGER NOT NULL DEFAULT 0,
                units_reserved INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (app_id, period)
            );
            "#,
        )?;
        ensure_reserved_column(&conn)?;
        Ok(Self { conn })
    }

    /// Snapshot for the current period (zero-filled if no row yet).
    pub fn current(&self, app: &str) -> Result<Snapshot, BudgetError> {
        ensure_reserved_column(&self.conn)?;
        let period = current_period_utc();
        let row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT units_used, units_reserved FROM ai_budget \
                 WHERE app_id = ?1 AND period = ?2",
                params![app, period],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (used, reserved) = row.unwrap_or((0, 0));
        Ok(Snapshot {
            period,
            units_used: (used.max(0) as u64).saturating_add(reserved.max(0) as u64),
        })
    }

    /// Reserve capacity. Atomic: returns `OverUnitCap` if the
    /// post-reserve total would exceed the cap. `cap_units == 0`
    /// disables checking; enforcement is the caller's responsibility.
    ///
    /// Uses `BEGIN IMMEDIATE` so the read-then-write is serialized
    /// against concurrent reservers (the default `DEFERRED` mode
    /// would only acquire a SHARED lock for the SELECT and let
    /// another writer slip in before the INSERT, allowing two
    /// reservations to both pass the cap check). Returned snapshot
    /// includes the reserved `period`; pass it to [`Self::settle_reservation`]
    /// so settlement always lands on the SAME row even if the UTC
    /// month rolls over mid-call.
    pub fn reserve(
        &mut self,
        app: &str,
        units: u64,
        cap_units: u64,
    ) -> Result<Snapshot, BudgetError> {
        let period = current_period_utc();
        self.reserve_in_period(app, &period, units, cap_units)
    }

    /// Reserve against an explicit period for administrative or migration
    /// workflows that must not use the current UTC month.
    pub fn reserve_in_period(
        &mut self,
        app: &str,
        period: &str,
        units: u64,
        cap_units: u64,
    ) -> Result<Snapshot, BudgetError> {
        ensure_reserved_column(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row: Option<(i64, i64)> = tx
            .query_row(
                "SELECT units_used, units_reserved FROM ai_budget \
                 WHERE app_id = ?1 AND period = ?2",
                params![app, period],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (used, reserved) = row.unwrap_or((0, 0));
        let used = used.max(0) as u64;
        let reserved = reserved.max(0) as u64;
        let cur_units = used.saturating_add(reserved);
        // Saturate on overflow so a giant `units` value (which the
        // gate already saturates to u64::MAX for safety) reliably
        // trips the cap check instead of wrapping to a small number.
        let new_units = cur_units.saturating_add(units);
        if cap_units > 0 && new_units > cap_units {
            return Err(BudgetError::OverUnitCap {
                app: app.to_string(),
                used: new_units,
                cap: cap_units,
            });
        }
        let new_reserved = reserved
            .checked_add(units)
            .ok_or(BudgetError::StorageRange)?;
        let stored_reserved = i64::try_from(new_reserved).map_err(|_| BudgetError::StorageRange)?;
        tx.execute(
            "INSERT INTO ai_budget(app_id, period, units_used, units_reserved) \
             VALUES (?1, ?2, 0, ?3) \
             ON CONFLICT(app_id, period) DO UPDATE SET \
                 units_reserved = excluded.units_reserved",
            params![app, period, stored_reserved],
        )?;
        tx.commit()?;
        Ok(Snapshot {
            period: period.to_string(),
            units_used: new_units,
        })
    }

    /// Apply/read the owner limit in the same serialization order as
    /// reservations. Settings reports settled spend, not pending estimates.
    pub(super) fn owner_app_status<T>(
        &mut self,
        action: impl FnOnce(Snapshot) -> Result<T, String>,
    ) -> Result<T, BudgetError> {
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let period = current_period_utc();
        let (used, _) = owner_app_row(&tx, &period)?;
        let result = action(Snapshot { period, units_used: used.max(0) as u64 })
            .map_err(BudgetError::Settings)?;
        tx.commit()?;
        Ok(result)
    }

    /// Admit an App call while both its own and the owner's recorded usage
    /// are below their limits. Nothing is reserved.
    pub(super) fn admit_app(
        &mut self,
        app: &str,
        app_cap: u64,
        read_limit: impl FnOnce() -> Result<u64, String>,
    ) -> Result<String, BudgetError> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let period = current_period_utc();
        let owner_cap = read_limit().map_err(BudgetError::Settings)?;
        ensure_owner_app_row(&tx, &period)?;
        // Check the App restriction first so it cannot produce a user-budget
        // notification for a request that was independently barred.
        for (app, cap_units) in [(app, app_cap), (OWNER_APP_BUCKET, owner_cap)] {
            let used = recorded_units(&tx, app, &period)?;
            if cap_units > 0 && used >= cap_units {
                if app == OWNER_APP_BUCKET {
                    return Err(BudgetError::OwnerLimit { period, cap: cap_units });
                }
                return Err(BudgetError::OverUnitCap {
                    app: app.to_string(),
                    used,
                    cap: cap_units,
                });
            }
        }
        tx.commit()?;
        Ok(period)
    }

    /// Admit a call while `app`'s recorded usage is below `cap_units`.
    pub(super) fn admit(&mut self, app: &str, cap_units: u64) -> Result<String, BudgetError> {
        let period = current_period_utc();
        let used = recorded_units(&self.conn, app, &period)?;
        if cap_units > 0 && used >= cap_units {
            return Err(BudgetError::OverUnitCap {
                app: app.to_string(),
                used,
                cap: cap_units,
            });
        }
        Ok(period)
    }

    /// Apply a legacy signed adjustment. Hot-path callers should use
    /// [`Self::settle_reservation`] so one request releases exactly its
    /// own reservation while preserving other in-flight calls.
    pub fn settle(
        &mut self,
        app: &str,
        period: &str,
        delta_units: i64,
    ) -> Result<Snapshot, BudgetError> {
        self.settle_capped(app, period, delta_units, 0)
    }

    /// Apply an ad-hoc signed adjustment while preserving a hard cap.
    /// Negative adjustments consume reservations before committed usage.
    pub fn settle_capped(
        &mut self,
        app: &str,
        period: &str,
        delta_units: i64,
        cap_units: u64,
    ) -> Result<Snapshot, BudgetError> {
        ensure_reserved_column(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO ai_budget(app_id, period, units_used, units_reserved) \
             VALUES (?1, ?2, 0, 0) \
             ON CONFLICT(app_id, period) DO NOTHING",
            params![app, period],
        )?;
        let (current_used, current_reserved): (i64, i64) = tx.query_row(
            "SELECT units_used, units_reserved FROM ai_budget \
             WHERE app_id = ?1 AND period = ?2",
            params![app, period],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut used = current_used.max(0) as u64;
        let mut reserved = current_reserved.max(0) as u64;
        if delta_units >= 0 {
            used = used
                .checked_add(delta_units as u64)
                .ok_or(BudgetError::StorageRange)?;
        } else {
            let reduction = delta_units.unsigned_abs();
            let from_reserved = reduction.min(reserved);
            reserved -= from_reserved;
            used = used.saturating_sub(reduction - from_reserved);
        }
        let total = used
            .checked_add(reserved)
            .ok_or(BudgetError::StorageRange)?;
        let stored_used = i64::try_from(used).map_err(|_| BudgetError::StorageRange)?;
        let stored_reserved = i64::try_from(reserved).map_err(|_| BudgetError::StorageRange)?;
        tx.execute(
            "UPDATE ai_budget SET units_used = ?3, units_reserved = ?4 \
             WHERE app_id = ?1 AND period = ?2",
            params![app, period, stored_used, stored_reserved],
        )?;
        tx.commit()?;
        if cap_units > 0 && total > cap_units {
            return Err(BudgetError::OverUnitCap {
                app: app.to_string(),
                used: total,
                cap: cap_units,
            });
        }
        Ok(Snapshot {
            period: period.to_string(),
            units_used: total,
        })
    }

    /// Settle an estimate to an unsigned actual value without lossy casts.
    pub fn settle_reservation(
        &mut self,
        app: &str,
        period: &str,
        reserved_units: u64,
        actual_units: u64,
        cap_units: u64,
    ) -> Result<Snapshot, BudgetError> {
        ensure_reserved_column(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO ai_budget(app_id, period, units_used, units_reserved) \
             VALUES (?1, ?2, 0, 0) \
             ON CONFLICT(app_id, period) DO NOTHING",
            params![app, period],
        )?;
        let (used, reserved): (i64, i64) = tx.query_row(
            "SELECT units_used, units_reserved FROM ai_budget \
             WHERE app_id = ?1 AND period = ?2",
            params![app, period],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let used = used.max(0) as u64;
        let reserved = reserved.max(0) as u64;
        if reserved < reserved_units {
            return Err(BudgetError::ReservationMismatch {
                app: app.to_string(),
                requested: reserved_units,
                reserved,
            });
        }
        let new_used = used
            .checked_add(actual_units)
            .ok_or(BudgetError::StorageRange)?;
        let new_reserved = reserved - reserved_units;
        let total = new_used
            .checked_add(new_reserved)
            .ok_or(BudgetError::StorageRange)?;
        let stored_used = i64::try_from(new_used).map_err(|_| BudgetError::StorageRange)?;
        let stored_reserved = i64::try_from(new_reserved).map_err(|_| BudgetError::StorageRange)?;
        tx.execute(
            "UPDATE ai_budget SET units_used = ?3, units_reserved = ?4 \
             WHERE app_id = ?1 AND period = ?2",
            params![app, period, stored_used, stored_reserved],
        )?;
        tx.commit()?;
        if cap_units > 0 && total > cap_units {
            return Err(BudgetError::OverUnitCap {
                app: app.to_string(),
                used: total,
                cap: cap_units,
            });
        }
        Ok(Snapshot {
            period: period.to_string(),
            units_used: total,
        })
    }

    /// Atomically settle multiple buckets for one request. Every entry is
    /// `(app_id, reserved_units, actual_units, cap_units)`.
    pub fn settle_reservations(
        &mut self,
        period: &str,
        buckets: &[(&str, u64, u64, u64)],
    ) -> Result<Snapshot, BudgetError> {
        if buckets.is_empty() {
            return Err(BudgetError::StorageRange);
        }
        ensure_reserved_column(&self.conn)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut updates = Vec::with_capacity(buckets.len());
        let mut cap_error: Option<BudgetError> = None;
        for &(app, reserved_units, actual_units, cap_units) in buckets {
            let row: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT units_used, units_reserved FROM ai_budget \
                     WHERE app_id = ?1 AND period = ?2",
                    params![app, period],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let (used, reserved) = row.unwrap_or((0, 0));
            let used = used.max(0) as u64;
            let reserved = reserved.max(0) as u64;
            if reserved < reserved_units {
                return Err(BudgetError::ReservationMismatch {
                    app: app.to_string(),
                    requested: reserved_units,
                    reserved,
                });
            }
            let new_used = used
                .checked_add(actual_units)
                .ok_or(BudgetError::StorageRange)?;
            let new_reserved = reserved - reserved_units;
            let total = new_used
                .checked_add(new_reserved)
                .ok_or(BudgetError::StorageRange)?;
            let stored_used = i64::try_from(new_used).map_err(|_| BudgetError::StorageRange)?;
            let stored_reserved =
                i64::try_from(new_reserved).map_err(|_| BudgetError::StorageRange)?;
            if cap_error.is_none() && cap_units > 0 && total > cap_units {
                cap_error = Some(BudgetError::OverUnitCap {
                    app: app.to_string(),
                    used: total,
                    cap: cap_units,
                });
            }
            updates.push((app.to_string(), stored_used, stored_reserved, total));
        }
        for (app, stored_used, stored_reserved, _) in &updates {
            tx.execute(
                "INSERT INTO ai_budget(app_id, period, units_used, units_reserved) \
                 VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(app_id, period) DO UPDATE SET \
                 units_used = excluded.units_used, units_reserved = excluded.units_reserved",
                params![app, period, stored_used, stored_reserved],
            )?;
        }
        tx.commit()?;
        if let Some(error) = cap_error {
            return Err(error);
        }
        Ok(Snapshot {
            period: period.to_string(),
            units_used: updates[0].3,
        })
    }

    /// Convenience wrapper for `settle(app, &current_period_utc(),
    /// delta)`. Use this only when there is no matching reservation
    /// to pin against — e.g. one-off corrections from an admin CLI.
    /// Hot-path callers should pin to `Snapshot.period`.
    pub fn settle_now(&mut self, app: &str, delta_units: i64) -> Result<Snapshot, BudgetError> {
        let period = current_period_utc();
        self.settle(app, &period, delta_units)
    }

    /// Reset App diagnostics without forgiving the owner's aggregate spend
    /// or deleting capacity reserved by concurrent requests.
    pub fn reset(&mut self, app: &str) -> Result<(), BudgetError> {
        if app.starts_with("__") {
            return Err(BudgetError::Settings("the owner aggregate cannot be reset".into()));
        }
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let period = current_period_utc();
        if app == SYSTEM_AGENT_BUCKET {
            tx.execute(
                "DELETE FROM ai_budget WHERE app_id = ?1 AND period = ?2",
                params![app, period],
            )?;
        } else {
            ensure_owner_app_row(&tx, &period)?;
            tx.execute(
                "UPDATE ai_budget SET units_used = 0 WHERE app_id = ?1 AND period = ?2",
                params![app, period],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// All recorded periods for an app, newest first.
    pub fn history(&self, app: &str) -> Result<Vec<Snapshot>, BudgetError> {
        ensure_reserved_column(&self.conn)?;
        let mut stmt = self.conn.prepare(
            "SELECT period, units_used, units_reserved FROM ai_budget \
             WHERE app_id = ?1 ORDER BY period DESC",
        )?;
        let rows = stmt
            .query_map(params![app], |r| {
                Ok(Snapshot {
                    period: r.get(0)?,
                    units_used: (r.get::<_, i64>(1)?.max(0) as u64)
                        .saturating_add(r.get::<_, i64>(2)?.max(0) as u64),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

fn recorded_units(conn: &Connection, app: &str, period: &str) -> Result<u64, BudgetError> {
    let row: Option<(i64, i64)> = conn
        .query_row(
            "SELECT units_used, units_reserved FROM ai_budget \
             WHERE app_id = ?1 AND period = ?2",
            params![app, period],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (used, reserved) = row.unwrap_or((0, 0));
    Ok((used.max(0) as u64).saturating_add(reserved.max(0) as u64))
}

enum Account {
    App { id: String, owner: Option<u32> },
    SystemAgent,
}

/// One admitted model call, recorded against the UTC month in which the
/// service admitted it.
pub(super) struct Meter {
    store: Store,
    account: Account,
    period: String,
}

impl Meter {
    pub(super) fn app(
        mut store: Store,
        id: &str,
        owner: Option<u32>,
        cap: u64,
        owner_limit: impl FnOnce() -> Result<u64, String>,
    ) -> Result<Self, BudgetError> {
        let period = store.admit_app(id, cap, owner_limit)?;
        Ok(Self {
            store,
            account: Account::App { id: id.into(), owner },
            period,
        })
    }

    pub(super) fn system(mut store: Store, cap: u64) -> Result<Self, BudgetError> {
        let period = store.admit(SYSTEM_AGENT_BUCKET, cap)?;
        Ok(Self { store, account: Account::SystemAgent, period })
    }

    pub(super) fn record_input(
        &self,
        session: &str,
        origin: &str,
        input: &impl Serialize,
    ) -> Result<(), String> {
        match &self.account {
            Account::App { id, .. } => self.store.record_input(session, id, origin, input),
            Account::SystemAgent => Err("System Agent input is recorded in its session".into()),
        }
    }

    /// Record the provider-reported usage. A call that ends without a
    /// report, including a cancelled one, records nothing.
    pub(super) fn finish(mut self, units: u64) -> Result<(u64, Snapshot), BudgetError> {
        let snapshot = match &self.account {
            Account::App { id, owner } => {
                let snapshot = self.store.settle_reservations(
                    &self.period,
                    &[(id.as_str(), 0, units, 0), (OWNER_APP_BUCKET, 0, units, 0)],
                )?;
                if units > 0 {
                    if let Some(owner) = owner {
                        super::user_budget::notify(*owner, &self.period, None);
                    }
                }
                snapshot
            }
            Account::SystemAgent => {
                self.store
                    .settle_reservation(SYSTEM_AGENT_BUCKET, &self.period, 0, units, 0)?
            }
        };
        Ok((units, snapshot))
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/ai/budget.rs"
    ));
}
