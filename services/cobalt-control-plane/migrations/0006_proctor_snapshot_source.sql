-- Distinguish screen vs camera snapshots in proctor_snapshots

ALTER TABLE proctor_snapshots
    ADD COLUMN IF NOT EXISTS source TEXT NOT NULL DEFAULT 'screen';
