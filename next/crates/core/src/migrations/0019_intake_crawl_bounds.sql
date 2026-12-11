CREATE VIEW IF NOT EXISTS intake_run_bounds AS
WITH gallery_paths AS (
    SELECT id, substr(stop_url, length('https://e-hentai.org/g/') + 1) AS gallery, next_cursor
    FROM intake_runs
    WHERE stop_url GLOB 'https://e-hentai.org/g/[1-9]*/*'
), boundaries AS (
    SELECT id, substr(gallery, 1, instr(gallery, '/') - 1) AS stop_gid, next_cursor
    FROM gallery_paths
)
SELECT id, stop_gid,
       CASE WHEN next_cursor NOT GLOB '*[^0-9]*' THEN ltrim(next_cursor, '0') END AS next_gid
FROM boundaries
WHERE stop_gid <> '' AND stop_gid NOT GLOB '*[^0-9]*';

-- Compare decimal ID strings by length first, since gallery IDs are unsigned.
-- Keep download receipts and linked files visible. Only candidates can be hidden.
CREATE VIEW IF NOT EXISTS out_of_range_intake_candidates AS
SELECT item.source_key
FROM intake_items AS item
JOIN intake_run_bounds AS bounds ON bounds.id = item.run_id
WHERE (length(item.gid), item.gid) <= (length(bounds.stop_gid), bounds.stop_gid)
  AND (
      item.state = 'pending'
      OR (
          item.state IN ('excluded', 'existing', 'conflict')
          AND item.file_id IS NULL AND item.engine_uid IS NULL AND item.engine_json IS NULL
      )
  );

DROP VIEW visible_intake_items;
CREATE VIEW visible_intake_items AS
SELECT item.* FROM intake_items AS item
WHERE NOT EXISTS (
    SELECT 1 FROM intake_dismissals AS dismissal
    WHERE dismissal.source_key = item.source_key
)
AND NOT EXISTS (
    SELECT 1 FROM out_of_range_intake_candidates AS stale
    WHERE stale.source_key = item.source_key
);
