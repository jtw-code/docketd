CREATE TABLE identities (
    id TEXT PRIMARY KEY NOT NULL CHECK (
        id = 'default' OR (length(id) = 32 AND id NOT GLOB '*[^a-f0-9]*')
    ),
    name TEXT NOT NULL,
    owner_id TEXT REFERENCES identities(id),
    instance TEXT,
    active INTEGER NOT NULL CHECK(active IN (0, 1)),
    revision INTEGER NOT NULL CHECK(typeof(revision) = 'integer' AND revision > 0),
    CHECK(owner_id IS NULL OR owner_id <> id),
    CHECK(owner_id IS NOT NULL OR instance IS NULL),
    CHECK(id <> 'default' OR (
        name='Default User' AND owner_id IS NULL AND active=1 AND revision=1
    ))
);

-- Display names need not identify a person. Agent labels need only distinguish
-- the instances registered to that particular person.
CREATE UNIQUE INDEX agent_instance ON identities(
    owner_id, name COLLATE NOCASE, coalesce(instance, '') COLLATE NOCASE
) WHERE owner_id IS NOT NULL;

INSERT INTO identities(id,name,owner_id,instance,active,revision)
VALUES ('default','Default User',NULL,NULL,1,1);
