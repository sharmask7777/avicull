//! # Consolidated Integration Test Runner
//!
//! This crate aggregates all integration and spec conformance tests located in `tests/test_suite/`
//! into a single compiled integration test binary (`test_suite`).
//!
//! ## Architectural Benefits
//! - **Eliminates Mach-O Link Contention**: Instead of compiling 38+ separate Mach-O binaries via `ld64`,
//!   all integration tests are linked into a single binary, reducing incremental test link times
//!   from >44s down to <5s and saving >5.8 GB of target directory bloat.
//! - **Standard Module Resolution**: Under standard Rust 2021 edition rules for directory targets
//!   (`tests/<target>/main.rs`), sibling files in `tests/<target>/<module>.rs` resolve naturally
//!   as standard submodules without any manual `#[path = "..."]` annotations.
//! - **Preserves Standalone E2E Targets**: Standalone test targets (`test_mock_directory_structure_e2e.rs`
//!   and `test_e2e_real_samples.rs`) remain decoupled to allow standalone environment and binary path overrides.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::pedantic,
    clippy::redundant_clone
)]

pub mod common;

mod test_architecture_contracts;
mod test_burst;
mod test_catalog;
mod test_catalog_db_parity;
mod test_catalog_files_dir;
mod test_catalog_html_generation;
mod test_catalog_multi_taxa;
mod test_catalog_portability;
mod test_catalog_previews;
mod test_catalog_service;
mod test_catalog_snapshot;
mod test_chunk_processing;
mod test_classification_db;
mod test_classification_types;
mod test_classifier;
mod test_clean_rollback;
mod test_cli_correct;
mod test_cli_create_mock_dataset;
mod test_cli_e2e;
mod test_cli_location;
mod test_cli_mount;
mod test_cli_runtime;
mod test_cli_verbose;
mod test_cloud_resilience;
mod test_dataset_generator;
mod test_dav_fs;
mod test_db;
mod test_db_network_resilience;
mod test_delta_catalog_thumbnail_cache;
mod test_detector;
mod test_diversity_classification;
mod test_dual_thumbnails;
mod test_e2e_fixture_generation;
mod test_e2e_location_workflow;
mod test_e2e_mock_pipeline;
mod test_extensible_taxa_guardrails;
mod test_fast_reclassify;
mod test_gazetteer;
mod test_geo;
mod test_gui_core_hooks;
mod test_help;
mod test_human_override_preservation;
mod test_incremental_skip;
mod test_inplace_catalog;
mod test_inplace_no_rename;
mod test_inplace_rename;
mod test_location_precedence;
mod test_location_resolver;
mod test_mount_lifecycle;
mod test_multi_category_correct;
mod test_organize_all;
mod test_organizer;
mod test_parent_rollup;
mod test_path_parser;
mod test_portable_deserialization;
mod test_preview_extractor;
mod test_preview_reclassify;
mod test_progress_cancel;
mod test_property_invariants;
mod test_reclassify_unclassified_bundles;
mod test_reconcile_moves;
mod test_region_cache;
mod test_regional_prior;
mod test_remote_cache;
mod test_remote_opendal;
mod test_render_catalog_cli;
mod test_rollup_write_through;
mod test_rust_python_contracts;
mod test_scanner;
mod test_shared_app_services;
mod test_spec_conformance;
mod test_standalone_inference_resolution;
mod test_static_architecture_guardrails;
mod test_storage_backend;
mod test_subdirectory_manifest_inheritance;
mod test_types;
mod test_update;
mod test_webdav_tree;
