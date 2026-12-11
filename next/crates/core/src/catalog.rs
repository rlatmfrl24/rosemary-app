use crate::{CatalogError, database::Database};
use serde::Serialize;
use std::path::Path;

#[derive(Clone)]
pub struct Catalog {
    pub(crate) database: Database,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogOverview {
    pub catalog_id: String,
    pub schema_version: i64,
    pub works: i64,
    pub editions: i64,
    pub files: i64,
    pub source_galleries: i64,
}

impl Catalog {
    /// Opens a current catalog without creating or migrating it.
    pub fn open_existing(path: impl AsRef<Path>) -> Result<Self, CatalogError> {
        Ok(Self {
            database: Database::open_existing(path.as_ref())?,
        })
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, CatalogError> {
        Ok(Self {
            database: Database::open(path.as_ref())?,
        })
    }

    pub fn overview(&self) -> Result<CatalogOverview, CatalogError> {
        let db = self.database.read()?;
        Ok(db.query_row(
            "SELECT catalog_id, (SELECT user_version FROM pragma_user_version),
             (SELECT COUNT(*) FROM works), (SELECT COUNT(*) FROM editions),
             (SELECT COUNT(*) FROM files WHERE file_state<>'deleted'), (SELECT COUNT(*) FROM source_galleries)
             FROM catalog_meta WHERE id=1",
            [],
            |row| {
                Ok(CatalogOverview {
                    catalog_id: row.get(0)?,
                    schema_version: row.get(1)?,
                    works: row.get(2)?,
                    editions: row.get(3)?,
                    files: row.get(4)?,
                    source_galleries: row.get(5)?,
                })
            },
        )?)
    }
}
