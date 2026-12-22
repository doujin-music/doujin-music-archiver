-- Catalog numbers and even barcodes can be shared by multiple packages.
CREATE TABLE catalog_releases (
    release_id INTEGER PRIMARY KEY,
    provider TEXT NOT NULL,
    album_id TEXT NOT NULL,
    edition TEXT NOT NULL CHECK (edition <> ''),
    catalog_number TEXT,
    barcode TEXT CHECK (length(barcode) IN (8, 12, 13, 14) AND barcode NOT GLOB '*[^0-9]*'),
    media_type TEXT,
    release_date TEXT,
    UNIQUE (provider, album_id, edition),
    FOREIGN KEY (provider, album_id) REFERENCES catalog_albums ON DELETE CASCADE
);

CREATE INDEX catalog_releases_barcode ON catalog_releases (barcode)
    WHERE barcode IS NOT NULL;
CREATE INDEX catalog_releases_number ON catalog_releases (catalog_number)
    WHERE catalog_number IS NOT NULL;

CREATE TABLE catalog_purchase_links (
    release_id INTEGER NOT NULL REFERENCES catalog_releases ON DELETE CASCADE,
    platform TEXT NOT NULL CHECK (platform <> ''),
    product_id TEXT NOT NULL CHECK (product_id <> ''),
    url TEXT NOT NULL CHECK (url LIKE 'https://%'),
    condition TEXT NOT NULL DEFAULT 'unknown' CHECK (condition IN ('new', 'used', 'unknown')),
    price INTEGER CHECK (price >= 0),
    currency TEXT,
    availability TEXT NOT NULL DEFAULT 'unknown'
        CHECK (availability IN ('available', 'sold_out', 'preorder', 'unknown')),
    match_confidence TEXT NOT NULL CHECK (match_confidence IN ('candidate', 'verified')),
    source TEXT NOT NULL CHECK (source <> ''),
    last_checked_at INTEGER,
    CHECK ((price IS NULL) = (currency IS NULL)),
    PRIMARY KEY (release_id, platform, product_id)
) WITHOUT ROWID;

INSERT INTO catalog_schema_migrations (version) VALUES (4);
