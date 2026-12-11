INSERT OR IGNORE INTO curation_dirty(edition_id)
SELECT es.edition_id
FROM edition_sources es
JOIN source_galleries g USING (provider, native_id)
WHERE json_extract(g.metadata_json, '$.parent_token') IS NOT NULL
   OR json_extract(g.metadata_json, '$.current_token') IS NOT NULL
   OR json_extract(g.metadata_json, '$.first_token') IS NOT NULL;
