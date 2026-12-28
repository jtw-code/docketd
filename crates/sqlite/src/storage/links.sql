CREATE TABLE ticket_links (
    source TEXT NOT NULL REFERENCES tickets(id),
    relation TEXT NOT NULL CHECK(relation IN ('related_to', 'documents', 'blocks', 'depends_on')),
    target TEXT NOT NULL REFERENCES tickets(id),
    PRIMARY KEY (source, relation, target),
    CHECK (source <> target),
    CHECK (relation <> 'related_to' OR source < target)
);
CREATE INDEX ticket_links_target ON ticket_links(target);
