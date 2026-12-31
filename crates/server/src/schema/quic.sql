-- What QUIC stateless resets are made with: drawn once, so that a restarted server can still say that it no longer
-- knows a connection. Who reads it can end a connection, not read one.
CREATE TABLE secret (one INTEGER PRIMARY KEY CHECK (one = 1), value BLOB NOT NULL);
