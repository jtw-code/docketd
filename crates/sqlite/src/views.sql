CREATE TABLE saved_views (
  id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32 AND id NOT GLOB '*[^a-f0-9]*'),
  owner TEXT NOT NULL,
  name TEXT NOT NULL COLLATE NOCASE,
  pinned INTEGER NOT NULL CHECK(pinned IN (0, 1)),
  search TEXT NOT NULL CHECK(json_valid(search)),
  revision INTEGER NOT NULL CHECK(typeof(revision)='integer' AND revision > 0),
  UNIQUE(owner, name)
);
