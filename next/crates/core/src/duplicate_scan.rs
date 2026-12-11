use crate::{Library, LibraryError, curation_index, mutation, quick_curation::READY};
use rusqlite::{TransactionBehavior, params};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateScanProgress {
    pub total: usize,
    pub completed: usize,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateScanReport {
    pub total: usize,
    pub hashed: usize,
    pub reused: usize,
    pub skipped: usize,
    pub groups: usize,
    pub copies: usize,
}

struct Target {
    id: String,
    path: String,
    stamp: String,
    cached: Option<String>,
}

impl Library {
    pub fn scan_duplicate_hashes(
        &self,
        mut progress: impl FnMut(DuplicateScanProgress),
    ) -> Result<DuplicateScanReport, LibraryError> {
        let targets = {
            let db = self.catalog.database.read()?;
            let mut select = db.prepare(&format!(
                "WITH eligible AS MATERIALIZED (
                    SELECT f.id,f.current_path,f.native_stamp,f.file_size,f.path_key
                    FROM files f WHERE {READY} AND f.file_size>0
                ), same_size AS (
                    SELECT file_size FROM eligible GROUP BY file_size HAVING COUNT(*)>1
                )
                SELECT f.id,f.current_path,f.native_stamp,h.sha256
                FROM eligible f JOIN same_size s USING(file_size)
                LEFT JOIN quick_archive_hashes h ON h.file_id=f.id AND h.stamp=f.native_stamp
                ORDER BY f.path_key"
            ))?;
            select
                .query_map([], |r| {
                    Ok(Target {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        stamp: r.get(2)?,
                        cached: r.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        let total = targets.len();
        progress(DuplicateScanProgress {
            total,
            completed: 0,
        });
        let mut report = DuplicateScanReport {
            total,
            ..Default::default()
        };
        if total == 0 {
            return Ok(report);
        }
        let hashes: Vec<_> = targets
            .iter()
            .enumerate()
            .map(|(index, target)| {
                let sha = self
                    .hash_registered_archive(&target.id, &target.stamp, target.cached.as_deref())
                    .ok();
                progress(DuplicateScanProgress {
                    total,
                    completed: index + 1,
                });
                sha
            })
            .collect();

        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changed = 0;
        let mut matches = BTreeMap::<String, usize>::new();
        {
            let mut current = tx.prepare(&format!(
                "SELECT EXISTS(SELECT 1 FROM files f WHERE f.id=?1 AND f.current_path=?2
                 AND f.native_stamp=?3 AND {READY})"
            ))?;
            let mut save = tx.prepare(
                "INSERT INTO quick_archive_hashes VALUES(?1,?2,?3)
                ON CONFLICT(file_id) DO UPDATE SET stamp=excluded.stamp,sha256=excluded.sha256
                WHERE stamp<>excluded.stamp OR sha256<>excluded.sha256",
            )?;
            let mut forget =
                tx.prepare("DELETE FROM quick_archive_hashes WHERE file_id=? AND stamp=?")?;
            for (target, sha) in targets.into_iter().zip(hashes) {
                if !current.query_row(params![target.id, target.path, target.stamp], |r| {
                    r.get::<_, bool>(0)
                })? {
                    report.skipped += 1;
                    continue;
                }
                let Some(sha) = sha else {
                    changed += forget.execute(params![target.id, target.stamp])?;
                    report.skipped += 1;
                    continue;
                };
                changed += save.execute(params![target.id, target.stamp, sha])?;
                if target.cached.is_some() {
                    report.reused += 1;
                } else {
                    report.hashed += 1;
                }
                *matches.entry(sha).or_default() += 1;
            }
        }
        for copies in matches.into_values().filter(|&count| count > 1) {
            report.groups += 1;
            report.copies += copies - 1;
        }
        if changed > 0 {
            curation_index::bump_without_metadata_change(&tx)?;
        }
        tx.commit()?;
        Ok(report)
    }
}
