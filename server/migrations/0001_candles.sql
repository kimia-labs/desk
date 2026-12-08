-- OHLCV bars per market and interval. `time` = bar open, unix seconds.
-- The primary key doubles as the range index for `WHERE market_id AND interval AND time BETWEEN`.
CREATE TABLE candles (
    market_id TEXT NOT NULL,
    interval  TEXT NOT NULL,
    time      BIGINT NOT NULL,
    open      DOUBLE PRECISION NOT NULL,
    high      DOUBLE PRECISION NOT NULL,
    low       DOUBLE PRECISION NOT NULL,
    close     DOUBLE PRECISION NOT NULL,
    volume    DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (market_id, interval, time)
);
