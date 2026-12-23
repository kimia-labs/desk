-- New Solana pools seen by the launch recorder; cohort backtests pick pools by dex and `at`.
CREATE TABLE launches (
    pool   TEXT PRIMARY KEY,
    mint   TEXT NOT NULL,
    kind   TEXT NOT NULL,
    dex    TEXT NOT NULL,
    symbol TEXT,
    at     BIGINT NOT NULL
);
CREATE INDEX launches_dex_at ON launches (dex, at);
