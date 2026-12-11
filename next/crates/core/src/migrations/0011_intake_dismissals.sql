CREATE TABLE intake_dismissals (
    source_key TEXT PRIMARY KEY
);

CREATE VIEW visible_intake_items AS
    SELECT item.* FROM intake_items AS item
    WHERE NOT EXISTS (
        SELECT 1 FROM intake_dismissals AS dismissal
        WHERE dismissal.source_key = item.source_key
    );
