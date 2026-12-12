ALTER TABLE problems
    ADD COLUMN IF NOT EXISTS supported_languages TEXT[] NOT NULL DEFAULT '{}';

ALTER TABLE problem_versions
    ADD COLUMN IF NOT EXISTS language TEXT NOT NULL DEFAULT 'rust';

UPDATE problems p
SET supported_languages = ARRAY(
    SELECT DISTINCT pv.language
    FROM problem_versions pv
    WHERE pv.problem_id = p.id
    ORDER BY pv.language
)
WHERE EXISTS (
    SELECT 1 FROM problem_versions pv WHERE pv.problem_id = p.id
);

ALTER TABLE problem_versions
    DROP CONSTRAINT IF EXISTS problem_versions_problem_id_version_key;

ALTER TABLE problem_versions
    DROP CONSTRAINT IF EXISTS problem_versions_problem_id_language_version_key;

ALTER TABLE problem_versions
    ADD CONSTRAINT problem_versions_problem_id_language_version_key
    UNIQUE (problem_id, language, version);

ALTER TABLE sessions
    ADD COLUMN IF NOT EXISTS language TEXT NOT NULL DEFAULT 'rust';
