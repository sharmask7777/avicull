//! # `avicull` — High-Performance Zero-Byte Avian Photo Culling & Hierarchy Organizer
//!
//! `avicull` is an intelligent, high-performance photo organization engine specifically architected
//! for avian wildlife photographers handling massive photo collections, bursts, and raw camera assets.
//!
//! ## Architectural Invariants & Guarantees
//!
//! 1. **Strict Source Immutability**:
//!    The input photo archive (`--input`) is strictly read-only. `avicull` never moves, renames,
//!    modifies, or unlinks any file inside the source archive during hierarchy generation.
//!
//! 2. **Zero-Byte Output Tree via APFS Hard Links**:
//!    Organized directory hierarchies (`Taxonomy / Species / Date_Location`) reference the identical
//!    underlying file inodes on macOS APFS (`dst_meta.ino() == src_ino`) using POSIX hard links
//!    (`std::fs::hard_link`). This consumes 0 additional disk bytes for multi-gigabyte RAW image payloads.
//!
//! 3. **Parent & Child Multi-Level Coexistence**:
//!    A trip subdirectory hierarchy (e.g. `Pictures/Leh/birds_hierarchy`) and its parent folder
//!    (e.g. `Pictures/birds_hierarchy`) coexist seamlessly without data duplication or clobbering,
//!    cleanly incrementing filesystem inode link counts (`st_nlink`).
//!
//! 4. **Exclusion Invariants During Traversal**:
//!    Directory traversal strictly skips output directories (`birds_hierarchy`), catalog assets
//!    (`avicull_catalog_files`, legacy `.avicull`), Apple Photos packages (`*.photoslibrary`), NAS metadata (`@eaDir`), and hidden
//!    system files (`.*`).
//!
//! 5. **Two-Phase Atomic Operations**:
//!    Filesystem operations (such as in-place renames, delta updates, or reclassification) record
//!    pre- and post-state in an embedded SQLite manifest before modifying disk state, guaranteeing
//!    safe atomic rollbacks.
//!
//! ## Core Architecture
//!
//! The library is organized into cohesive, layered subsystems:
//! - [`types`]: Pure domain models (`AssetBundle`, `BundleDecision`, `AssetCategory`, `OrganizeConfig`) and canonical filesystem primitives (`SF_DATALESS`, `is_dataless_file`, `write_file_atomically`).
//! - [`cli`]: `clap` subcommand definitions, argument groups, and `ValueEnum` adapters.
//! - [`cli_runtime`]: In-process execution handlers for non-daemon CLI subcommands.
//! - [`help`]: Embedded topic reference and user manual renderer.
//! - [`scanner`]: Traverses source trees, filters paths, groups companion formats (RAW + JPEG) and sidecars (`.xmp`), and computes directory-only NAS probes.
//! - [`storage`]: Storage backends (local APFS, iCloud/FileProvider eviction checks, remote S3/OpenDAL, preview extraction, WebDAV virtual mount).
//! - [`geo`]: Fast parallel EXIF GPS/timestamp extraction, sibling propagation, and TOML/gazetteer location resolution.
//! - [`location`]: Tolerant coordinate normalization, path tokenization, embedded gazetteer lookup, and 4-tier location precedence.
//! - [`detector`]: Runs YOLO bird detection to crop bounding boxes with padding.
//! - [`classifier`]: Executes species inference, applying Bayesian spatial-temporal priors, regional checklists, and logit temperature scaling.
//! - [`burst`]: Clusters consecutive shots into bursts and calculates confidence-weighted consensus pooling.
//! - [`db`]: Embeds SQLite manifest storage for sub-second incremental delta re-runs and atomic rename journaling.
//! - [`manifest`]: Portable manifest schema helpers and serialization adapters.
//! - [`organizer`]: Materializes APFS zero-byte hardlink trees, performs atomic in-place renaming, reconciles disk moves, and orchestrates `organize`/`organize-all`.
//! - [`catalog`]: Produces a standalone, interactive, zero-dependency HTML5 review and curation dashboard.
//! - [`dataset`]: Generates anonymized, synthetic multi-taxa mini-datasets and gazetteer fixtures.
//! - [`update`]: Self-update checker and prebuilt release downloader.

#![deny(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::panic))]

/// Package version of `avicull`, compiled from `Cargo.toml`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod burst;
pub mod catalog;
pub mod classifier;
pub mod cli;
pub mod cli_descriptors;
pub mod cli_runtime;
pub mod dataset;
pub mod db;
pub mod detector;
pub mod geo;
pub mod help;
pub mod location;
pub mod manifest;
pub mod organizer;
pub mod scanner;
pub mod storage;
pub mod types;
pub mod update;

pub use burst::*;
pub use catalog::{
    generate_html_catalog, generate_html_catalog_with_policy, preview_path_and_name,
    resolve_manifest_db_path, resolve_operating_root, CatalogItem, ThumbnailEmbeddingPolicy,
    CATALOG_FILES_DIR, DEFAULT_CATALOG_FILENAME, LEGACY_CATALOG_FILES_DIR,
};
pub use classifier::*;
pub use cli::*;
pub use dataset::*;
pub use db::*;
pub use detector::*;
pub use geo::*;
pub use help::*;
pub use location::*;
pub use organizer::*;
pub use scanner::*;
pub use storage::*;
pub use types::*;
pub use update::*;
