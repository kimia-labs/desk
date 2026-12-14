-- Perp snapshots from the funding recorder; funding history per (exchange, symbol).
CREATE TABLE cg_deriv_snap (
    exchange          TEXT NOT NULL,
    symbol            TEXT NOT NULL,
    at                BIGINT NOT NULL,
    funding_rate      DOUBLE PRECISION,
    funding_apr       DOUBLE PRECISION,
    open_interest_usd DOUBLE PRECISION,
    basis_cg          DOUBLE PRECISION,
    index_price       DOUBLE PRECISION,
    price             DOUBLE PRECISION,
    PRIMARY KEY (exchange, symbol, at)
);
