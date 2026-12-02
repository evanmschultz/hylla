-- Declaration constructs a SQL file can carry.
CREATE TABLE speaker (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL
);

CREATE INDEX speaker_name ON speaker (name);

INSERT INTO speaker (id, name) VALUES (1, 'world');

UPDATE speaker SET name = 'there' WHERE id = 1;

DELETE FROM speaker WHERE id = 2;

SELECT id, name FROM speaker ORDER BY name;
