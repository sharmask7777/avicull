# Concepts

> Shared domain vocabulary for this project — entities, named processes, and status concepts with project-specific meaning. Seeded with core domain vocabulary, then accretes as ce-compound captures and refreshes learnings; direct edits are fine. Glossary only, not a spec or catch-all.

## Storage & Filesystem Architecture

### AssetBundle
The atomic unit of management representing a primary photographic image together with all its associated metadata and editing sidecars.
*Avoid:* Photo, image file, raw file

An AssetBundle binds a raw image or JPEG payload to its sidecars so that downstream operations never separate an image from its capture metadata or edit history. All bundling, hashing, and link operations treat the bundle as an indivisible entity.

### SidecarPair
The association between a primary image file and an auxiliary data file carrying external adjustments, color ratings, or metadata tags.
*Avoid:* Metadata file, companion file

Sidecars share the same base stem as their primary image or append an auxiliary extension. Deleting, moving, or linking an AssetBundle must atomically propagate across all files in the pair.

### HardLinkTree
An organized directory hierarchy referencing photographic assets on the same local volume through filesystem inodes, consuming zero additional disk space.
*Avoid:* Copy tree, export folder

A HardLinkTree creates multiple organized views of an archive without duplicating image payloads. Because hard links share underlying storage, modifying an image payload in one tree alters it in all linked trees, but creating, moving, or unlinking path entries is strictly safe and isolated.

### InPlaceCataloging
The default non-destructive organization mode where source files and companion sidecars in the input archive remain strictly untouched on disk.
*Avoid:* Read-only scan, catalog only

In-place cataloging generates precomputed RAW preview thumbnails, populates the persistent SQLite manifest store, and materializes `catalog.html` inside the input directory without modifying, renaming, or moving any original photograph or companion file.

### InPlaceFileRenaming
An explicit opt-in organization mode (`--mode in-place-rename`) that transactionally renames primary images and companion sidecars in place with descriptive taxonomy, date, and location tokens.
*Avoid:* In-place mode, rename mode

In-place renaming is purely cosmetic. All file operations are recorded transactionally in the manifest store under `in_place_rename` with status `renamed`, enabling lossless rollback via `avicull clean`.

### VirtualMount
An on-demand virtual filesystem mount providing a local path interface to stream and inspect remote or cloud-hosted photographic archives.
*Avoid:* Cloud sync, local cache

A VirtualMount allows directory scanning and thumbnail extraction to execute over network channels without requiring an eager, full download of the entire remote archive.

### DatalessFaultGuard
A filesystem inspection mechanism that detects cloud-managed placeholder files and prevents initiating blocking network downloads during archive traversal.
*Avoid:* Cloud check, hydration guard

Dataless files appear as normal directory entries but lack local disk blocks. Reading or opening their content triggers an operating system cloud fault that blocks until downloaded; the guard inspects file flags beforehand to skip or defer unhydrated files.

### EmbeddedAssetResolver
A mechanism that locates companion runtime scripts and checklist data by prioritizing workspace paths, falling back to binary-adjacent paths, and unpacking compiled-in binary payloads to a user cache directory.

### GeolocationNormalizer
A parser and validator that extracts geographic coordinates `(latitude, longitude)` from diverse real-world user formats including Google Maps URLs, cardinal degrees (`34.15° N, 77.58° E`), Degrees Minutes Seconds (DMS), and inverted `(lon, lat)` pairs, resolving them against regional gazetteers and eBird regional checklists.
*Avoid:* Lat/lon parser, string splitter
*Avoid:* Path finder, script locator

When executing outside a development repository (such as on network storage or external drives), the resolver ensures inference engines and biodiversity checklists remain accessible by extracting embedded fallback assets into persistent local cache storage without requiring manual path configuration.

### CatalogFilesDirectory
The unhidden companion directory (`avicull_catalog_files`) located at the root of a photographic archive or trip folder storing persistent database manifests (`manifest.sqlite`) and precomputed image preview streams (`previews/`).
*Avoid:* Hidden folder, avicull internal dir, dot avicull

CatalogFilesDirectory provides transparent inspection of catalog assets on network shares and local disks while remaining strictly isolated from photographic source files. All directory walkers and asset scanners explicitly skip this directory.

### DecoupledViewProjection
A presentation generation model where the user-facing HTML catalog (`catalog.html`) is rendered purely as an offline projection of state stored in the SQLite manifest store without touching, scanning, or decoding raw image files.
*Avoid:* Monolithic HTML generation, scan-and-render

DecoupledViewProjection enables instantaneous re-rendering of the catalog presentation layer (`avicull render-catalog` or `organize-all --view-only`) in milliseconds when layout styles, sorting options, or templates change, completely decoupled from neural inference and filesystem scanning.

### DirectoryOnlySignatureProbe
A high-speed change detection mechanism for network-attached storage that traverses directory inodes only (skipping all regular file entries) to compute composite modification and entry signatures in milliseconds.
*Avoid:* Shallow probe, full file stat scan

The probe computes $(\max_{d} \text{mtime}(d), \sum_{d} \text{readdir\_count}(d))$ down to depth 8 across directory nodes only, enabling instant detection of nested photo additions on SMB/NFS shares while skipping up-to-date trip directories in $<2\text{ms}$.

### DualThumbnailStrategy
A tiered thumbnail delivery architecture where single-trip catalogs ($\le 2,500$ photos) embed base64 micro-thumbnails for standalone portability, while multi-trip parent rollup catalogs suppress embedded payloads and link to disk preview JPEGs with lazy loading.
*Avoid:* Mega HTML, all-embedded thumbnails

In large archives ($50,000–100,000+$ photos), suppressing base64 payloads shrinks parent catalog documents from over 2.6 GB to under 30 MB, preventing browser Out-of-Memory crashes while preserving smooth virtual grid navigation.

### FastSoftwareReclassification
A re-evaluation mode (`--reclassify-mode fast`) that recalculates species routing tiers, thresholds, and Bayesian priors directly from stored 512-dimensional visual embeddings in SQLite without executing neural network models.
*Avoid:* Full re-detection, model re-run

FastSoftwareReclassification operates purely in software in milliseconds across tens of thousands of assets, allowing instant updates to eBird taxonomy splits, geographic priors, and confidence gates with zero raw image reads.

### ClientEvictionRemediation
A client-side diagnosis and script generation mechanism in `catalog.html` that distinguishes genuinely dataless cloud files (`is_local === false`) from missing disk previews, generating executable macOS FileProvider hydration commands (`head -c 1 "$filepath" > /dev/null`) to restore local availability without requiring manual terminal path reconstruction.
*Avoid:* Automatic cloud download, silent eviction fallback

Because web browsers run in a secure sandbox preventing direct host process execution, client eviction remediation provides one-click copy commands and downloadable helper scripts (`materialize_evicted.sh`) that trigger operating system cloud faults on demand, restoring local asset payloads cleanly.

## Taxonomy & Classification

### TaxonIdentifier
An immutable, permanent alphanumeric key designating a biological taxon within standardized global biodiversity taxonomies.
*Avoid:* Species code, scientific name

TaxonIdentifiers remain constant across taxonomy revisions, even when ornithological committees split, lump, or alter scientific and common species names.

### FolderSlug
A filesystem-sanitized directory name incorporating common species or subject names, capture dates, and inferred regional tags.
*Avoid:* Category name, folder title

A FolderSlug is derived from taxonomy and metadata for human readability in directory navigators. Unlike the underlying TaxonIdentifier, a FolderSlug can change when common names or regional aliases are updated.

### AssetCategory
The primary domain classification dividing assets into broad visual and biodiversity kingdoms prior to fine-grained classification.
*Avoid:* Classification type, asset type

Categories partition the archive into distinct branches such as birds, other wildlife, botanical subjects, landscapes, portraits, architecture, or non-subject images. This partitioning prevents bird classification models from forcing non-avian photos into avian species categories.

### ClassificationTarget
A strongly typed pair binding an `AssetCategory` to an optional granular entity or species slug.
*Avoid:* Species string, category slug

ClassificationTarget decouples broad domain categories from specific species entities. It enables top-level kingdom or genre filing when granular species names are blank (routing to `birds_hierarchy/<Category>/` and `<Stem>_<Category>.<ext>`), while preserving explicit human curation for novel avian hybrids and multi-taxa wildlife without fragile string prefix sniffing.

### SpatialPrior
A probability distribution over geographic taxa derived from capture coordinates or inferred waypoint proximity, weighting species likelihoods against visual evidence.
*Avoid:* Location filter, regional heuristic

A SpatialPrior scales neural classification confidence based on historical regional occurrence data. Species impossible for a geographical region are down-weighted without completely overriding overwhelming visual confidence.

### BurstConsensus
A consensus aggregation mechanism that unifies classification across a series of images captured in rapid temporal succession.
*Avoid:* Group voting, burst clustering

Burst photos of the same subject under fluctuating lighting or angles may yield divergent single-frame predictions; consensus pooling aggregates visual signals across the burst to assign a single authoritative taxon.

### GenreTaxonomy
The classification schema governing non-wildlife and photographic genre subjects.
*Avoid:* Scene classification, custom categories

GenreTaxonomy provides standardized targets for non-biological photos (e.g. Scenery, Botanical, Architecture, Portrait, Abstract) so that mixed archives maintain consistent organization without false biological assignments.

## Manifest & State Management

### ManifestStore
An embedded, portable database recording asset identities, cryptographic content digests, classification embeddings, and human overrides.
*Avoid:* Cache, metadata index

The ManifestStore acts as the persistent ledger for an archive. It survives re-runs and directory relocations, ensuring that expensive neural classifications and manual human corrections are preserved permanently.

### UserCorrection
An explicit human classification or location override submitted to correct automated neural inferences.
*Avoid:* Manual tag, user edit

A UserCorrection takes absolute precedence over neural predictions and spatial priors across subsequent catalog generations, normal incremental runs, and filesystem reorganizations unless explicitly discarded by an archive-wide reclassification pass.

### DeltaScan
An incremental traversal pass that consults previous manifest records to bypass neural inference and metadata extraction for unmodified assets.
*Avoid:* Quick scan, incremental run

DeltaScans compare filesystem timestamps and file identity against existing manifest records, executing expensive neural inference only on newly introduced or modified files.

### CatalogView
A standalone, zero-dependency interactive interface generated within the organized hierarchy for visual verification and correction submission.
*Avoid:* Web gallery, preview page

The CatalogView runs entirely client-side without a running backend server, loading thumbnail streams, embedding canonical taxonomy definitions for offline category routing, and allowing reviewers to submit corrections directly back into the local manifest.

### ReclassificationPrecedence
A strict four-tier hierarchy determining when previously evaluated asset bundles undergo re-inference versus cache reuse during organization passes.
*Avoid:* Re-run check, reclassify rule

Reclassification precedence prevents unnecessary re-inference of unchanged assets by ensuring explicit archive-wide reclassification requests force full re-evaluation, normal incremental runs keep human overrides intact, coordinate shifts trigger re-evaluation for non-overridden assets against regional biodiversity checklists, and unchanged bundles reuse cached decisions.

## Desktop UI & Shared Core Architecture

### SharedFunctionalCore
The library surface in `avicull` that owns all archive mutation, SQLite access, EXIF/hashing, ML inference, preview resolution, taxonomy search, and descriptor-driven CLI execution shared by both the CLI binary and the desktop app.
*Avoid:* Core backend, GUI helpers

Keeping functional logic in the core library guarantees parity across CLI commands, `catalog.html`, and `Avicull.app` with a single source of truth for invariants and error handling.

### PureUiShell
The isolated `avicull_gui` GPUI workspace that renders views, manages focus/selection/LRU texture state, and invokes `SharedFunctionalCore` APIs without performing archive mutations, subprocess spawning, or direct SQLite queries.
*Avoid:* Thick desktop client, forked GUI logic

The boundary is enforced statically by `scripts/assert_gui_ui_only.py` (normal dependency allowlist) and `avicull_gui/clippy.toml` (disallowed `std::fs` mutators, `std::process::Command::new`, and `rusqlite::Connection`).

### ParentRollupWriteThrough
The transactional update pattern where edits, validations, or location overrides made from a parent rollup propagate child-first to each owning trip manifest and roll back atomically on failure, with undo support across both CLI and GUI.
*Avoid:* Parent-only edit, best-effort sync

Write-through keeps child trip manifests, parent rollup manifests, and rendered `catalog.html` views consistent without silent divergence.

### DebouncedCatalogSync
The background synchronization coordinator (`HtmlSyncCoordinator`) that coalesces rapid implicit GUI curation edits and flushes updated `catalog.html` artifacts asynchronously, with explicit synchronous flushing before opening the HTML view.
*Avoid:* Per-click HTML rebuild, manual save step

Debounced syncing preserves instant single-keystroke curation responsiveness while keeping standalone offline HTML catalogs up to date.

### NonMutatingReclassifyPreview
A dry-run reclassification path (`preview_reclassify`) that computes proposed species, confidence, and tier changes without writing to SQLite or mutating disk links, powering the GUI Review Diff view and safe `--dry-run` previews.
*Avoid:* Read-only reclassify hack, destructive preview

Separating preview computation from mutation lets reviewers inspect proposed `Take`/`Keep` diffs while guaranteeing human overrides remain untouched until explicitly applied.

## Flagged ambiguities

- 'TaxonIdentifier' had been used interchangeably with 'FolderSlug' — these are distinct: the identifier is an immutable upstream key, while the slug is a human-readable, mutable folder name.
- 'AssetBundle' had been confused with single image files — an AssetBundle is an atomic group encompassing both the primary image and all its associated sidecars.
- 'NoSubjectDetected' had been conflated with unclassified birds — it is a distinct top-level category signifying that no identifiable focal subject exists in the frame.
