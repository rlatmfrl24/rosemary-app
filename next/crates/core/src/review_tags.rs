use crate::{
    CatalogError, Intake, IntakeSettings,
    curation_index::bump_without_metadata_change,
    intake::{reclassify, tags},
    intake_http::invalid,
    mutation,
};

impl Intake {
    pub fn set_tag_preference(
        &self,
        tag: &str,
        preference: &str,
    ) -> Result<IntakeSettings, CatalogError> {
        let tag = tags(&[tag.to_owned()])?.remove(0);
        let (preferred, excluded) = match preference {
            "preferred" => (true, false),
            "excluded" => (false, true),
            "neutral" => (false, false),
            _ => return Err(invalid("태그 선호 설정을 확인해주세요.")),
        };
        let _intake = self.lock()?;
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut settings = self.settings()?;
        let mut changed = false;
        for (values, selected) in [
            (&mut settings.preferred, preferred),
            (&mut settings.excluded, excluded),
        ] {
            if values.contains(&tag) == selected {
                continue;
            }
            changed = true;
            if selected {
                values.push(tag.clone());
                *values = tags(values)?;
            } else {
                values.retain(|value| value != &tag);
            }
        }
        if changed {
            let mut db = self.catalog.database.write()?;
            let tx = db.transaction()?;
            tx.execute(
                "INSERT INTO app_settings VALUES('intake',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [serde_json::to_string(&settings)?],
            )?;
            reclassify(&tx, &settings)?;
            bump_without_metadata_change(&tx)?;
            tx.commit()?;
        }
        Ok(settings)
    }
}
