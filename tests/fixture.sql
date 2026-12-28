-- Pre-commit-field schema fixture, loaded after schema.sql.
INSERT INTO projects VALUES('LAB','Development',42);
INSERT INTO tickets VALUES('LAB-42','LAB','Export','Old decision','Done','Normal','["api"]','2026-12-01T00:00:00Z','2026-12-01T02:00:00Z',2);
INSERT INTO notes VALUES(8,'LAB-42','agent','work','Use exponential retry','[]','2026-12-01T02:00:00Z');
