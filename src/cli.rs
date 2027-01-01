//! # Command Line Interface (CLI) Arguments & Commands
//!
//! Defines Clap subcommands, options, flags, and `ValueEnum` adapters for `avicull`:
//! - `scan`: Validates filesystem volumes, lists bundles, and checks gazetteer resolution.
//! - `organize`: Core end-to-end pipeline (detection, classification, burst consensus, hard links).
//! - `organize-all`: Sequentially organizes subdirectories into independent catalogs and rolls up root catalog.
//! - `render-catalog`: Standalone SQLite-to-HTML catalog projection without image I/O.
//! - `reclassify`: Re-scores species assignments and priors from stored visual embeddings.
//! - `correct`: Interactive or automated species mislabel override.
//! - `location`: Explicit geolocation assignment.
//! - `help`: Comprehensive built-in documentation reader.

use crate::types::{OrganizeAllConfig, OrganizeConfig, RenderCatalogConfig};
use clap::{builder::PossibleValue, Args, Parser, Subcommand, ValueEnum};
use std::borrow::Cow;
use std::path::PathBuf;

pub use crate::organizer::chunk::parse_size_budget;
pub use crate::types::{OrganizationMode, ReclassifyMode};

impl ValueEnum for OrganizationMode {
    fn value_variants<'a>() -> &'a [Self] {
        &[
            Self::InPlace,
            Self::InPlaceRename,
            Self::HierarchicalHardlinkHierarchy,
        ]
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        Some(match self {
            Self::InPlace => PossibleValue::new("in-place").alias("no-rename"),
            Self::InPlaceRename => PossibleValue::new("in-place-rename")
                .alias("in-place-file-rename-to-descriptive-names"),
            Self::HierarchicalHardlinkHierarchy => PossibleValue::new("hierarchy")
                .alias("hierarchical-hardlink-hierarchy")
                .alias("hardlink"),
        })
    }
}

impl ValueEnum for ReclassifyMode {
    fn value_variants<'a>() -> &'a [Self] {
        &[Self::Fast, Self::Forced, Self::ForcedAll]
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        Some(match self {
            Self::Fast => PossibleValue::new("fast"),
            Self::Forced => PossibleValue::new("forced"),
            Self::ForcedAll => PossibleValue::new("forced-all"),
        })
    }
}

/// Top-level `avicull` CLI parser.
#[derive(Parser, Debug)]
#[command(
    name = "avicull",
    author = "avicull contributors",
    version = env!("CARGO_PKG_VERSION"),
    about = "Local AI Bird Photo Organizer for macOS Apple Silicon",
    disable_help_subcommand = true
)]
pub struct Cli {
    /// Selected CLI subcommand.
    #[command(subcommand)]
    pub command: Commands,
}

/// Subcommands supported by the `avicull` binary.
#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Verify APFS same-volume hardlink compatibility, sidecar bundles & location resolution
    Scan(ScanArgs),

    /// Run detection, classification, burst smoothing, and populate hard-linked species tree
    Organize(OrganizeArgs),

    /// Sequentially organize immediate subdirectories into independent catalogs and produce an aggregated root catalog
    #[command(name = "organize-all")]
    OrganizeAll(OrganizeAllArgs),

    /// Regenerate or export standalone HTML catalog view directly from SQLite manifest
    #[command(name = "render-catalog", alias = "catalog")]
    RenderCatalog(RenderCatalogArgs),

    /// Compact legacy `.jpg`/`.jpeg` previews to 800px lossy WebP without running ML inference or touching SQLite
    #[command(name = "compact-previews")]
    CompactPreviews(CompactPreviewsArgs),

    /// Re-score species assignments and priors from stored visual embeddings in SQLite or forced neural inference
    Reclassify(ReclassifyArgs),

    /// Re-materialize hard links from cached SQLite predictions without re-running ML inference
    Relink(RelinkArgs),

    /// Unlink all generated hard links in --output for a given run_id (leaving --input untouched)
    Clean(CleanArgs),

    /// Export a CSV/JSON summary of species counts and _Needs_Review items
    Report(ReportArgs),

    /// Inspect status or update local eBird taxonomy and AI models cache (~/.cache/avicull/models)
    Models(ModelsArgs),

    /// Check for newer releases or self-update avicull to the latest prebuilt version
    Update(UpdateArgs),

    /// Override classification for a photo bundle, update SQLite manifest and disk structure
    Correct(CorrectArgs),

    /// Set or update the geographic location (GPS coordinates or gazetteer place name) for a directory
    Location(LocationArgs),

    /// Display interactive help topics, workflow manuals, and CLI reference
    Help(HelpArgs),

    /// Mount remote or local photo archive as a native taxonomic virtual WebDAV volume
    Mount(MountArgs),

    /// Unmount a previously mounted virtual taxonomic WebDAV volume
    Unmount(UnmountArgs),

    /// Generate an uncommitted minimal local test dataset from a user photo directory
    #[command(name = "create-mock-dataset")]
    CreateMockDataset(CreateMockDatasetArgs),
}

/// Shared input, output, and SQLite manifest path arguments for archive-scoped commands.
#[derive(Args, Debug, Clone, Default)]
pub struct ArchiveIoArgs {
    /// Read-only source directory of trip photos (hierarchy mode) or photo root (in-place mode)
    #[arg(short, long)]
    pub input: Option<PathBuf>,

    /// Target root directory (defaults to `<INPUT>/birds_hierarchy`)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Path to SQLite manifest database (defaults to `<OUTPUT>/avicull_catalog_files/manifest.sqlite`)
    #[arg(long)]
    pub db: Option<PathBuf>,
}

/// Shared detection, classification, geolocation, and execution options across organize and reclassify commands.
#[derive(Args, Debug, Clone)]
pub struct SharedOrganizeOptions {
    /// Reclassification mode: [fast | forced | forced-all] (default: fast). `fast` and `forced` preserve human-reviewed decisions; `forced-all` overwrites them.
    #[arg(long, value_enum, default_value_t = ReclassifyMode::Fast)]
    pub reclassify_mode: ReclassifyMode,

    /// Threshold for Confirmed vs _Needs_Review (default: 0.65)
    #[arg(long, default_value_t = 0.65)]
    pub min_confidence: f32,

    /// YOLO11 bird detection confidence floor (default: 0.25)
    #[arg(long, default_value_t = 0.25)]
    pub min_detect: f32,

    /// Optional TOML file mapping trip folder keywords to {lat, lon}
    #[arg(long)]
    pub locations_file: Option<PathBuf>,

    /// Fallback default latitude
    #[arg(long)]
    pub default_lat: Option<f64>,

    /// Fallback default longitude
    #[arg(long)]
    pub default_lon: Option<f64>,

    /// Directory containing exported .onnx and .safetensors files
    #[arg(long)]
    pub models_dir: Option<PathBuf>,

    /// Rayon worker thread count for I/O and preprocessing
    #[arg(long)]
    pub threads: Option<usize>,

    /// Run non-interactively without prompting
    #[arg(long, default_value_t = false)]
    pub no_prompt: bool,

    /// Enable verbose progress output
    #[arg(short, long, default_value_t = false)]
    pub verbose: bool,

    /// Force refreshing the dynamic regional checklist cache from eBird/iNaturalist
    #[arg(long, default_value_t = false)]
    pub update_region_cache: bool,
}

impl Default for SharedOrganizeOptions {
    fn default() -> Self {
        Self {
            reclassify_mode: ReclassifyMode::Fast,
            min_confidence: 0.65,
            min_detect: 0.25,
            locations_file: None,
            default_lat: None,
            default_lon: None,
            models_dir: None,
            threads: None,
            no_prompt: false,
            verbose: false,
            update_region_cache: false,
        }
    }
}

/// Arguments and options for the core `organize` pipeline.
#[derive(Args, Debug, Clone)]
pub struct OrganizeArgs {
    /// Read-only root directory of trip-based bird photos
    #[arg(short, long)]
    pub input: PathBuf,

    /// Target root directory (defaults to `<INPUT>/birds_hierarchy`)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Compute classifications and write SQLite plan without creating filesystem hard links
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,

    /// Force re-running ML detection and classification on all bundles, bypassing SQLite cache
    #[arg(long, default_value_t = false)]
    pub force: bool,

    /// Re-evaluate species classifications and priors across photo bundles. Defaults to fast software re-scoring from stored visual embeddings (--reclassify-mode fast). Pass '--reclassify-mode forced' to re-run neural detection on raw images.
    #[arg(long, default_value_t = false)]
    pub reclassify: bool,

    /// Regenerate HTML catalog view directly from SQLite manifest without re-scanning or running ML inference
    #[arg(long, default_value_t = false)]
    pub view_only: bool,

    /// Max timestamp gap for burst clustering in ms (default: 3000)
    #[arg(long, default_value_t = 3000)]
    pub burst_window_ms: i64,

    /// Filename score: [burst-consensus | per-frame] (default: burst-consensus)
    #[arg(long, default_value = "burst-consensus")]
    pub confidence_mode: String,

    /// Organization mode: [in-place | in-place-rename | hierarchy] (default: in-place)
    #[arg(long, value_enum, default_value_t = OrganizationMode::InPlace)]
    pub mode: OrganizationMode,

    /// Strength of SINR geographical prior [0.0..2.0] (default: 1.0)
    #[arg(long, default_value_t = 1.0)]
    pub geo_prior_weight: f32,

    /// Override location name or coordinates (lat,lon) for photos lacking GPS
    #[arg(short = 'l', long)]
    pub location: Option<String>,

    /// Maximum cache size budget for chunked processing loop (default: 5GB)
    #[arg(long, default_value = "5GB")]
    pub max_cache_size: String,

    /// Shared detection, geolocation, and runtime options.
    #[command(flatten)]
    pub shared: SharedOrganizeOptions,
}

impl Default for OrganizeArgs {
    fn default() -> Self {
        Self {
            input: PathBuf::from("."),
            output: None,
            dry_run: false,
            force: false,
            reclassify: false,
            view_only: false,
            burst_window_ms: 3000,
            confidence_mode: "burst-consensus".to_string(),
            mode: OrganizationMode::InPlace,
            geo_prior_weight: 1.0,
            location: None,
            max_cache_size: "5GB".to_string(),
            shared: SharedOrganizeOptions::default(),
        }
    }
}

impl From<&OrganizeArgs> for OrganizeConfig {
    fn from(args: &OrganizeArgs) -> Self {
        Self {
            input: args.input.clone(),
            output: args.output.clone(),
            dry_run: args.dry_run,
            force: args.force,
            reclassify: args.reclassify,
            reclassify_mode: args.shared.reclassify_mode,
            view_only: args.view_only,
            min_confidence: args.shared.min_confidence,
            min_detect: args.shared.min_detect,
            burst_window_ms: args.burst_window_ms,
            confidence_mode: args.confidence_mode.clone(),
            mode: args.mode,
            geo_prior_weight: args.geo_prior_weight,
            locations_file: args.shared.locations_file.clone(),
            default_lat: args.shared.default_lat,
            default_lon: args.shared.default_lon,
            models_dir: args.shared.models_dir.clone(),
            threads: args.shared.threads,
            location: args.location.clone(),
            no_prompt: args.shared.no_prompt,
            max_cache_size: args.max_cache_size.clone(),
            verbose: args.shared.verbose,
            update_region_cache: args.shared.update_region_cache,
        }
    }
}

impl<'a> From<&'a OrganizeArgs> for Cow<'a, OrganizeConfig> {
    fn from(args: &'a OrganizeArgs) -> Self {
        Cow::Owned(OrganizeConfig::from(args))
    }
}

/// Arguments for the `organize-all` batch subcommand.
#[derive(Args, Debug, Clone)]
pub struct OrganizeAllArgs {
    /// Read-only root directory containing trip subdirectories (defaults to current directory)
    #[arg(short, long, default_value = ".")]
    pub input: PathBuf,

    /// Target root directory in hierarchy mode (defaults to `<INPUT>/birds_hierarchy`)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Skip generating the aggregated root catalog after all subdirectories finish
    #[arg(long, default_value_t = false)]
    pub no_parent_catalog: bool,

    /// Organization mode: [in-place | in-place-rename | hierarchy] (default: in-place)
    #[arg(long, value_enum, default_value_t = OrganizationMode::InPlace)]
    pub mode: OrganizationMode,

    /// Force re-running detection and classification even if subdirectories are already organized
    #[arg(long, default_value_t = false)]
    pub force: bool,

    /// Regenerate all child and parent HTML catalogs directly from SQLite manifests without re-scanning or running ML inference
    #[arg(long, default_value_t = false)]
    pub view_only: bool,

    /// Shared detection, geolocation, and runtime options.
    #[command(flatten)]
    pub shared: SharedOrganizeOptions,
}

impl Default for OrganizeAllArgs {
    fn default() -> Self {
        Self {
            input: PathBuf::from("."),
            output: None,
            no_parent_catalog: false,
            mode: OrganizationMode::InPlace,
            force: false,
            view_only: false,
            shared: SharedOrganizeOptions::default(),
        }
    }
}

impl From<&OrganizeAllArgs> for OrganizeAllConfig {
    fn from(args: &OrganizeAllArgs) -> Self {
        Self {
            input: args.input.clone(),
            output: args.output.clone(),
            no_parent_catalog: args.no_parent_catalog,
            mode: args.mode,
            no_prompt: args.shared.no_prompt,
            force: args.force,
            reclassify_mode: args.shared.reclassify_mode,
            view_only: args.view_only,
            verbose: args.shared.verbose,
            threads: args.shared.threads,
            models_dir: args.shared.models_dir.clone(),
            default_lat: args.shared.default_lat,
            default_lon: args.shared.default_lon,
            locations_file: args.shared.locations_file.clone(),
            min_confidence: args.shared.min_confidence,
            min_detect: args.shared.min_detect,
            update_region_cache: args.shared.update_region_cache,
        }
    }
}

impl<'a> From<&'a OrganizeAllArgs> for Cow<'a, OrganizeAllConfig> {
    fn from(args: &'a OrganizeAllArgs) -> Self {
        Cow::Owned(OrganizeAllConfig::from(args))
    }
}

/// Arguments for the `render-catalog` (alias `catalog`) standalone view generator subcommand.
#[derive(Args, Debug, Clone, Default)]
pub struct RenderCatalogArgs {
    /// Source directory containing avicull_catalog_files/manifest.sqlite
    #[arg(short, long, default_value = ".")]
    pub input: PathBuf,

    /// Destination path for catalog HTML (defaults to <INPUT>/catalog.html)
    #[arg(short, long)]
    pub output_file: Option<PathBuf>,

    /// Custom gallery title display name
    #[arg(short, long)]
    pub trip_name: Option<String>,

    /// Organization mode override
    #[arg(short, long, value_enum)]
    pub mode: Option<OrganizationMode>,

    /// Omit base64 micro-thumbnails to minimize HTML file size
    #[arg(long, default_value_t = false)]
    pub no_thumbnails: bool,
}

impl From<&RenderCatalogArgs> for RenderCatalogConfig {
    fn from(args: &RenderCatalogArgs) -> Self {
        Self {
            input: args.input.clone(),
            output_file: args.output_file.clone(),
            trip_name: args.trip_name.clone(),
            mode: args.mode,
            no_thumbnails: args.no_thumbnails,
        }
    }
}

impl<'a> From<&'a RenderCatalogArgs> for Cow<'a, RenderCatalogConfig> {
    fn from(args: &'a RenderCatalogArgs) -> Self {
        Cow::Owned(RenderCatalogConfig::from(args))
    }
}

/// Arguments for the `create-mock-dataset` subcommand.
#[derive(Args, Debug, Clone)]
pub struct CreateMockDatasetArgs {
    /// Source photo directory containing user trip photos
    #[arg(short, long)]
    pub source: PathBuf,

    /// Target destination directory (defaults to tests/fixtures/local_user_samples)
    #[arg(short, long)]
    pub target: Option<PathBuf>,

    /// Overwrite existing target directory if present
    #[arg(short, long, default_value_t = false)]
    pub force: bool,
}

/// Arguments for the `mount` virtual WebDAV filesystem subcommand.
#[derive(Args, Debug, Clone)]
pub struct MountArgs {
    /// Remote object store URI (e.g. `s3://bucket/path`) or local directory
    pub source: String,

    /// Target mount point directory (defaults to `/Volumes/avicull_birds`)
    pub mount_point: Option<PathBuf>,

    /// Port to bind the loopback WebDAV server (defaults to 0 for ephemeral port)
    #[arg(short, long, default_value_t = 0)]
    pub port: u16,

    /// Serve WebDAV only without invoking OS `mount_webdav`
    #[arg(long, default_value_t = false)]
    pub serve_only: bool,

    /// Explicit path to SQLite classification manifest (defaults to auto-discovery)
    #[arg(short, long)]
    pub manifest: Option<PathBuf>,

    /// Directory for caching extracted previews locally to eliminate egress costs
    #[arg(long)]
    pub cache_dir: Option<PathBuf>,

    /// Stream mode: `preview` (fast embedded JPEGs) or `full` (proxy full RAWs)
    #[arg(long, default_value = "preview")]
    pub stream_mode: String,

    /// AWS named profile for S3 authentication (e.g. `wildlife`)
    #[arg(long)]
    pub profile: Option<String>,

    /// Custom endpoint URL for S3-compatible providers (MinIO, R2, B2)
    #[arg(long)]
    pub endpoint: Option<String>,

    /// AWS region override (e.g. `us-west-2`)
    #[arg(long)]
    pub region: Option<String>,

    /// Automatically open Finder to the mount point once mounted
    #[arg(long, default_value_t = false)]
    pub open: bool,
}

/// Arguments for the `unmount` subcommand.
#[derive(Args, Debug, Clone)]
pub struct UnmountArgs {
    /// Mount point directory to unmount
    pub mount_point: PathBuf,
}

/// Arguments for the `location` subcommand.
#[derive(Args, Debug, Clone)]
pub struct LocationArgs {
    /// Shared input, output, and SQLite manifest path arguments.
    #[command(flatten)]
    pub io: ArchiveIoArgs,

    /// Directory or trip folder key to assign the location to
    #[arg(short, long)]
    pub dir: Option<String>,

    /// Filename, stem, or bundle ID of a specific photo asset to assign the location to
    #[arg(short, long)]
    pub file: Option<String>,

    /// Location name or GPS coordinates (e.g. "Leh" or "34.1526, 77.5771")
    #[arg(short, long)]
    pub location: String,

    /// Trigger reclassification of affected photos using the updated location priors
    #[arg(short, long, default_value_t = false)]
    pub reclassify: bool,
}

/// Arguments for the `scan` subcommand.
#[derive(Args, Debug, Clone)]
pub struct ScanArgs {
    /// Read-only root directory of trip-based bird photos
    #[arg(short, long)]
    pub input: PathBuf,

    /// Target root directory (defaults to <INPUT>/birds_hierarchy)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Optional TOML file mapping trip folder keywords to {lat, lon}
    #[arg(long)]
    pub locations_file: Option<PathBuf>,

    /// Fallback default latitude
    #[arg(long)]
    pub default_lat: Option<f64>,

    /// Fallback default longitude
    #[arg(long)]
    pub default_lon: Option<f64>,

    /// Enable verbose progress output
    #[arg(short, long, default_value_t = false)]
    pub verbose: bool,
}

/// Arguments for the `reclassify` subcommand.
#[derive(Args, Debug, Clone)]
pub struct ReclassifyArgs {
    /// Read-only source directory of trip photos (defaults to current directory)
    #[arg(short, long, default_value = ".")]
    pub input: PathBuf,

    /// Target root directory (defaults to <INPUT>/birds_hierarchy in hierarchy mode)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Max timestamp gap for burst clustering in ms (default: 3000)
    #[arg(long, default_value_t = 3000)]
    pub burst_window_ms: i64,

    /// Filename score: [burst-consensus | per-frame] (default: burst-consensus)
    #[arg(long, default_value = "burst-consensus")]
    pub confidence_mode: String,

    /// Organization mode override
    #[arg(long, value_enum)]
    pub mode: Option<OrganizationMode>,

    /// Path to manifest.sqlite database directly
    #[arg(long)]
    pub db: Option<PathBuf>,

    /// Strength of SINR geographical prior [0.0..2.0] (default: 1.0)
    #[arg(long, default_value_t = 1.0)]
    pub geo_prior_weight: f32,

    /// Override location name or coordinates (lat,lon) for photos lacking GPS
    #[arg(short = 'l', long)]
    pub location: Option<String>,

    /// Shared detection, geolocation, and runtime options.
    #[command(flatten)]
    pub shared: SharedOrganizeOptions,
}

impl From<ReclassifyArgs> for OrganizeArgs {
    fn from(args: ReclassifyArgs) -> Self {
        Self {
            input: args.input,
            output: args.output,
            dry_run: false,
            force: false,
            reclassify: true,
            view_only: false,
            burst_window_ms: args.burst_window_ms,
            confidence_mode: args.confidence_mode,
            mode: args.mode.unwrap_or(OrganizationMode::InPlace),
            geo_prior_weight: args.geo_prior_weight,
            location: args.location,
            max_cache_size: "5GB".to_string(),
            shared: args.shared,
        }
    }
}

/// Arguments for the `relink` subcommand.
#[derive(Args, Debug, Clone)]
pub struct RelinkArgs {
    /// Shared input, output, and SQLite manifest path arguments.
    #[command(flatten)]
    pub io: ArchiveIoArgs,

    /// New threshold for Confirmed vs _Needs_Review (default: 0.65)
    #[arg(long, default_value_t = 0.65)]
    pub min_confidence: f32,

    /// Specific run_id to relink (defaults to latest run)
    #[arg(long)]
    pub run_id: Option<String>,

    /// Enable verbose progress output
    #[arg(short, long, default_value_t = false)]
    pub verbose: bool,
}

/// Arguments for the `clean` subcommand.
#[derive(Args, Debug, Clone)]
pub struct CleanArgs {
    /// Shared input, output, and SQLite manifest path arguments.
    #[command(flatten)]
    pub io: ArchiveIoArgs,

    /// Specific run_id to clean (defaults to latest run)
    #[arg(long)]
    pub run_id: Option<String>,

    /// Enable verbose progress output
    #[arg(short, long, default_value_t = false)]
    pub verbose: bool,
}

/// Arguments for the `report` subcommand.
#[derive(Args, Debug, Clone)]
pub struct ReportArgs {
    /// Shared input, output, and SQLite manifest path arguments.
    #[command(flatten)]
    pub io: ArchiveIoArgs,

    /// Specific run_id to report on (defaults to latest run)
    #[arg(long)]
    pub run_id: Option<String>,

    /// Output format: json, csv, or table (default: json)
    #[arg(long, default_value = "json")]
    pub format: String,
}

/// Arguments for the `models` subcommand.
#[derive(Args, Debug, Clone)]
pub struct ModelsArgs {
    /// Action: [status | update] (default: status)
    #[arg(default_value = "status")]
    pub action: String,

    /// Target cache directory (defaults to ~/.cache/avicull/models)
    #[arg(long)]
    pub cache_dir: Option<PathBuf>,
}

/// Arguments for the `update` subcommand.
#[derive(Args, Debug, Clone)]
pub struct UpdateArgs {
    /// Only check if an update is available without downloading or replacing the binary
    #[arg(long, default_value_t = false)]
    pub check: bool,
}

/// Arguments for the `correct` subcommand.
#[derive(Args, Debug, Clone)]
pub struct CorrectArgs {
    /// Shared input, output, and SQLite manifest path arguments.
    #[command(flatten)]
    pub io: ArchiveIoArgs,

    /// Filename, stem, or bundle ID of the photo asset to reclassify
    #[arg(short, long)]
    pub file: String,

    /// Correct species name or directory slug (e.g. "Painted Stork" or "Painted_Stork")
    #[arg(short, long, default_value = "")]
    pub species: String,

    /// Correct category (e.g. "Bird", "Mammalia", "Insecta", "Scenery") (default: "Bird")
    #[arg(short = 'c', long, default_value = "Bird")]
    pub category: String,

    /// Organization mode: [in-place | in-place-rename | hierarchy]
    #[arg(long, value_enum)]
    pub mode: Option<OrganizationMode>,

    /// Propagate correction to all frames in the same burst
    #[arg(
        short = 'b',
        long = "propagate-burst",
        visible_alias = "burst",
        default_value_t = false
    )]
    pub propagate_burst: bool,

    /// Validate the current AI classification as human-approved without changing species
    #[arg(long, default_value_t = false)]
    pub validate: bool,

    /// Run non-interactively without prompting for ambiguous queries or spellings
    #[arg(long, default_value_t = false)]
    pub no_prompt: bool,
}

/// Arguments for the `compact-previews` subcommand.
#[derive(Args, Debug, Clone)]
pub struct CompactPreviewsArgs {
    /// Root archive or trip directory containing `avicull_catalog_files/previews/` or `.avicull/previews/`
    #[arg(short, long, default_value = ".")]
    pub input: PathBuf,

    /// Report legacy JPEG previews and disk usage without converting or deleting any files
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,
}

/// Arguments for the `help` subcommand.
#[derive(Args, Debug, Clone)]
pub struct HelpArgs {
    /// Topic or command to display: [quickstart | organize | scan | invariants | models | update | all]
    #[arg(value_name = "TOPIC")]
    pub topic: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn test_cli_command_debug_assert_has_no_flag_conflicts() {
        Cli::command().debug_assert();
    }
}
