//! # Photo Archive Scanning, Format Priority & Atomic Bundle Grouping
//!
//! Large photography archives contain diverse file formats for each shutter press:
//! - Uncompressed RAW files (`.CR2`, `.CR3`, `.ARW`, `.NEF`, `.RAF`, `.DNG`).
//! - Camera-generated fine JPEGs (`.JPG`, `.JPEG`).
//! - Apple High Efficiency formats (`.HEIC`).
//! - Non-destructive metadata sidecars (`.xmp`, `.CR2.xmp`, `.dop`, `.pp3`).
//!
//! This module recursively traverses photo archives while enforcing strict safety invariants:
//! 1. **Traverse Exclusion Rules**:
//!    Explicitly skips previously generated output trees (`birds_hierarchy`), catalog assets (`avicull_catalog_files`, legacy `.avicull`),
//!    Apple Photos library package bundles (`*.photoslibrary`), Synology indexing caches (`@eaDir`),
//!    and hidden Unix directories (`.*`).
//! 2. **Multi-File Bundle Aggregation**:
//!    Groups companion files sharing the same stem within a directory into an indivisible [`AssetBundle`],
//!    correctly stripping multi-extension compound sidecars (e.g. `DSC_0001.ARW.xmp`).
//! 3. **Format Priority Selection**:
//!    Elects the highest-fidelity image as the bundle's `primary_image` following the strict hierarchy:
//!    $$\text{RAW} > \text{JPEG} > \text{HEIC} > \text{PNG} > \text{TIFF}$$
//! 4. **Volume Disjointness & Sameness Validation**:
//!    Verifies that input and output directories reside on the same filesystem volume (`st_dev`) to permit
//!    APFS hard links, while asserting that neither path is nested inside the other.

use crate::types::AssetBundle;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub mod probe;

pub use probe::{
    compute_directory_signature, probe_directory_change_status,
    probe_directory_change_status_with_paths, ChangeReason, DirectoryProbeResult,
    DirectorySignature,
};

const RAW_EXTS: &[&str] = &[
    "arw", "cr2", "cr3", "nef", "orf", "rw2", "dng", "pef", "srw", "raf",
];
const JPEG_EXTS: &[&str] = &["jpg", "jpeg"];
const HEIC_EXTS: &[&str] = &["heic", "heif"];
const PNG_EXTS: &[&str] = &["png"];
const TIFF_EXTS: &[&str] = &["tif", "tiff"];
const SIDECAR_EXTS: &[&str] = &["xmp", "dop", "pp3", "acr", "on1"];

/// Validates that input and output directories are on the same filesystem volume
/// and neither path is an ancestor/nested within the other.
pub fn validate_volume_and_disjointness(input: &Path, output: &Path) -> Result<()> {
    if !input.exists() {
        return Err(anyhow!(
            "Input directory does not exist: {}",
            input.display()
        ));
    }

    // Verify input directory is readable
    if let Err(e) = fs::read_dir(input) {
        let is_permission_denied =
            e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(1); // EPERM: Operation not permitted
        let in_cloud_storage = input.components().any(|c| c.as_os_str() == "CloudStorage");
        if is_permission_denied && in_cloud_storage {
            return Err(crate::types::AvicullError::CloudStorageAccessDenied {
                path: input.to_path_buf(),
            }
            .into());
        } else if is_permission_denied {
            return Err(crate::types::AvicullError::DirectoryPermissionDenied {
                path: input.to_path_buf(),
            }
            .into());
        }
        return Err(anyhow!(
            "Cannot read input directory {}: {}",
            input.display(),
            e
        ));
    }

    let can_input = input
        .canonicalize()
        .with_context(|| format!("Failed to canonicalize input path: {}", input.display()))?;
    let can_output = if output.exists() {
        output
            .canonicalize()
            .with_context(|| format!("Failed to canonicalize output path: {}", output.display()))?
    } else if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        if parent.exists() {
            let can_parent = parent.canonicalize().with_context(|| {
                format!("Failed to canonicalize output parent: {}", parent.display())
            })?;
            match output.file_name() {
                Some(name) => can_parent.join(name),
                None => can_parent,
            }
        } else {
            output.to_path_buf()
        }
    } else {
        output.to_path_buf()
    };

    // Disjointness check:
    // Output cannot be identical to input, and input cannot be nested inside output
    if can_output == can_input {
        return Err(anyhow!(
            "Output directory '{}' cannot be the same as input directory '{}'. Paths must be distinct.",
            can_output.display(),
            can_input.display()
        ));
    }
    if can_input.starts_with(&can_output) {
        return Err(crate::types::AvicullError::NestedPathDisjointness {
            nested: can_input,
            parent: can_output,
        }
        .into());
    }

    // Volume (st_dev) check
    let in_meta = fs::metadata(&can_input)
        .with_context(|| format!("Failed to stat input directory: {}", can_input.display()))?;
    let stat_target = std::iter::successors(Some(can_output.as_path()), |p| p.parent())
        .find(|p| p.exists())
        .unwrap_or(can_output.as_path());
    let out_meta = fs::metadata(stat_target)
        .with_context(|| format!("Failed to stat output directory: {}", can_output.display()))?;

    if in_meta.dev() != out_meta.dev() {
        return Err(crate::types::AvicullError::VolumeMismatch {
            input_dev: in_meta.dev(),
            output_dev: out_meta.dev(),
        }
        .into());
    }

    // CloudStorage warning:
    if can_output
        .components()
        .any(|c| c.as_os_str() == "CloudStorage")
    {
        eprintln!(
            "⚠️  [CloudStorage Warning]: Output directory {} is inside a cloud-synchronized folder ('~/Library/CloudStorage/').\n\
               Placing 'birds_hierarchy' here will cause your cloud client (Proton Drive, OneDrive, Dropbox, etc.)\n\
               to detect and upload thousands of duplicate photos over the network to cloud storage!\n\
               Recommendation: Specify '--output' in a local non-synced directory on the same APFS volume (e.g. '--output ~/Pictures/birds_hierarchy').\n",
            output.display()
        );
    }

    Ok(())
}

fn image_priority(ext: &str) -> Option<u8> {
    let lower = ext.to_lowercase();
    if RAW_EXTS.contains(&lower.as_str()) {
        Some(5) // Highest priority
    } else if JPEG_EXTS.contains(&lower.as_str()) {
        Some(4)
    } else if HEIC_EXTS.contains(&lower.as_str()) {
        Some(3)
    } else if PNG_EXTS.contains(&lower.as_str()) {
        Some(2)
    } else if TIFF_EXTS.contains(&lower.as_str()) {
        Some(1)
    } else {
        None
    }
}

fn is_sidecar(ext: &str) -> bool {
    SIDECAR_EXTS.contains(&ext.to_lowercase().as_str())
}

/// Decomposes a filename into its base stem and sidecar/image status.
/// Handles compound sidecars like `DSC_0001.ARW.xmp` or `DSC_0001.JPG.XMP`.
pub fn decompose_filename(filename: &str) -> Option<(String, bool)> {
    let path = Path::new(filename);
    let ext1 = path.extension()?.to_str()?;

    if is_sidecar(ext1) {
        // May be a compound sidecar like DSC_0001.ARW.xmp
        let stem_path = Path::new(path.file_stem()?.to_str()?);
        if let Some(ext2) = stem_path.extension().and_then(|e| e.to_str()) {
            if image_priority(ext2).is_some() {
                // Compound sidecar! Strip image ext to reach root stem
                let root_stem = stem_path.file_stem()?.to_str()?.to_string();
                return Some((root_stem, true));
            }
        }
        let root_stem = path.file_stem()?.to_str()?.to_string();
        return Some((root_stem, true));
    }

    if image_priority(ext1).is_some() {
        let root_stem = path.file_stem()?.to_str()?.to_string();
        return Some((root_stem, false));
    }

    None
}

// Group files by (canonical_dir, stem_lowercase)
struct GroupAcc {
    trip_name: String,
    original_stem: String,
    images: Vec<(PathBuf, u8)>, // (path, priority)
    sidecars: Vec<PathBuf>,
}

/// Scans the input tree recursively and groups related photo and sidecar files into `AssetBundle`s.
pub fn scan_input_tree(input_dir: &Path) -> Result<Vec<AssetBundle>> {
    scan_input_tree_with_skip(input_dir, None)
}

/// Returns whether a directory or file entry should be skipped during archive traversal.
///
/// Skips:
/// - Hidden directories (names starting with `.`)
/// - `birds_hierarchy` (avoids infinite loops or scanning previous hierarchy output)
/// - `@eaDir` (Synology NAS indexing metadata)
/// - Directories ending with `.photoslibrary` (Apple Photos packages)
/// - `avicull_catalog_files` (unhidden catalog assets directory)
/// - `.avicull` (legacy hidden catalog assets directory)
#[must_use]
pub fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || name == "@eaDir"
        || name == "birds_hierarchy"
        || name.ends_with(".photoslibrary")
        || name == crate::types::CATALOG_FILES_DIR
        || name == crate::types::LEGACY_CATALOG_FILES_DIR
}

/// Recursively traverses input directory, skipping hidden directories, `avicull_catalog_files`, legacy `.avicull`,
/// `birds_hierarchy`, `*.photoslibrary`, and any designated output skip directory.
pub fn scan_input_tree_with_skip(
    input_dir: &Path,
    skip_dir: Option<&Path>,
) -> Result<Vec<AssetBundle>> {
    let can_input = input_dir.canonicalize().with_context(|| {
        format!(
            "Failed to canonicalize input directory: {}",
            input_dir.display()
        )
    })?;

    let can_skip = skip_dir.and_then(|p| p.canonicalize().ok());

    let mut groups: HashMap<(PathBuf, String), GroupAcc> = HashMap::new();

    let walker = WalkDir::new(&can_input)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() > 0 {
                let name = entry.file_name().to_string_lossy();
                if should_skip_dir(&name) {
                    return false;
                }
            }
            if let Some(ref skip) = can_skip {
                if let Ok(entry_path) = entry.path().canonicalize() {
                    if &entry_path == skip || entry_path.starts_with(skip) {
                        return false;
                    }
                }
            }
            true
        });

    for entry_res in walker {
        let entry = match entry_res {
            Ok(e) => e,
            Err(e) => {
                let p = e
                    .path()
                    .map_or_else(|| "<unknown>".to_string(), |p| p.display().to_string());
                eprintln!("Warning: skipping unreadable filesystem entry {p}: {e}");
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }

        let path = entry.path().to_path_buf();
        let file_name = entry.file_name().to_string_lossy();

        if let Some((stem, is_sidecar_file)) = decompose_filename(&file_name) {
            let parent_dir = path
                .parent()
                .unwrap_or_else(|| Path::new("/"))
                .to_path_buf();
            let stem_lower = stem.to_lowercase();
            let key = (parent_dir.clone(), stem_lower);

            let trip_name = if parent_dir == can_input {
                can_input
                    .file_name()
                    .map_or_else(|| "Root".to_string(), |n| n.to_string_lossy().to_string())
            } else {
                // Find top-level folder relative to can_input
                let rel = parent_dir.strip_prefix(&can_input).unwrap_or(&parent_dir);
                let first_component = rel.components().next().map_or_else(
                    || "Unknown".to_string(),
                    |c| c.as_os_str().to_string_lossy().to_string(),
                );
                first_component
            };

            let group = groups.entry(key).or_insert_with(|| GroupAcc {
                trip_name,
                original_stem: stem.clone(),
                images: Vec::new(),
                sidecars: Vec::new(),
            });

            if is_sidecar_file {
                group.sidecars.push(path);
            } else {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default();
                let prio = image_priority(ext).unwrap_or(0);
                group.images.push((path, prio));
            }
        }
    }

    let mut bundles = Vec::new();

    for (_, mut group) in groups {
        if group.images.is_empty() {
            // Stray sidecar without any companion or primary image
            continue;
        }

        // Sort images by priority descending
        group.images.sort_by_key(|a| std::cmp::Reverse(a.1));

        let primary_image = group.images[0].0.clone();
        let companion_images = group.images[1..].iter().map(|(p, _)| p.clone()).collect();

        let can_primary = primary_image
            .canonicalize()
            .with_context(|| format!("Failed to canonicalize {}", primary_image.display()))?;
        let meta = fs::metadata(&can_primary)
            .with_context(|| format!("Failed to stat {}", can_primary.display()))?;

        let bundle_id = blake3::hash(can_primary.to_string_lossy().as_bytes())
            .to_hex()
            .to_string();
        let source_inode = meta.ino();
        let relative_path = primary_image
            .strip_prefix(&can_input)
            .or_else(|_| can_primary.strip_prefix(&can_input))
            .ok()
            .map(std::path::Path::to_path_buf);

        bundles.push(AssetBundle {
            bundle_id,
            source_inode,
            trip_folder_name: group.trip_name,
            original_stem: group.original_stem,
            primary_image,
            companion_images,
            sidecar_files: group.sidecars,
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: None,
            relative_path,
        });
    }

    // Sort bundles deterministically by primary_image path
    bundles.sort_by(|a, b| a.primary_image.cmp(&b.primary_image));

    Ok(bundles)
}

/// Extracts embedded full-size JPEG preview bytes from a RAW file.
///
/// Scans raw bytes for embedded JPEG preview markers `0xFFD8`..`0xFFD9`,
/// parses JPEG segment markers and lengths (skipping APP1 EXIF thumbnails),
/// and returns the largest complete preview stream found.
pub fn extract_embedded_jpeg_preview(raw_bytes: &[u8]) -> Option<Vec<u8>> {
    let len = raw_bytes.len();
    if len < 4 {
        return None;
    }

    // Fast-path: Check Canon CR2 / TIFF container header (II or MM)
    // In Canon RAW files, IFD0 contains the exact offset and byte count of the full-resolution
    // embedded JPEG preview via StripOffsets (0x0111) and StripByteCounts (0x0117).
    if len >= 32 && (raw_bytes.starts_with(b"II\x2a\x00") || raw_bytes.starts_with(b"MM\x00\x2a")) {
        let is_le = raw_bytes[0] == b'I';
        let read_u16 = |buf: &[u8]| -> u16 {
            if is_le {
                u16::from_le_bytes([buf[0], buf[1]])
            } else {
                u16::from_be_bytes([buf[0], buf[1]])
            }
        };
        let read_u32 = |buf: &[u8]| -> u32 {
            if is_le {
                u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])
            } else {
                u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]])
            }
        };

        let ifd0_offset = read_u32(&raw_bytes[4..8]) as usize;
        if ifd0_offset + 2 <= len {
            let num_entries = read_u16(&raw_bytes[ifd0_offset..ifd0_offset + 2]) as usize;
            let mut strip_offset: Option<usize> = None;
            let mut strip_byte_counts: Option<usize> = None;

            let mut entry_pos = ifd0_offset + 2;
            for _ in 0..num_entries {
                if entry_pos + 12 > len {
                    break;
                }
                let tag = read_u16(&raw_bytes[entry_pos..entry_pos + 2]);
                let val_slice = &raw_bytes[entry_pos + 8..entry_pos + 12];
                if tag == 0x0111 {
                    strip_offset = Some(read_u32(val_slice) as usize);
                } else if tag == 0x0117 {
                    strip_byte_counts = Some(read_u32(val_slice) as usize);
                }
                entry_pos += 12;
            }

            if let (Some(off), Some(count)) = (strip_offset, strip_byte_counts) {
                if off + count <= len && count > 4 {
                    let candidate = &raw_bytes[off..off + count];
                    if candidate.starts_with(&[0xFF, 0xD8]) && candidate.ends_with(&[0xFF, 0xD9]) {
                        return Some(candidate.to_vec());
                    }
                }
            }
        }
    }

    let mut largest: Option<Vec<u8>> = None;
    let mut max_len = 0;

    // Helper to find the end of a valid JPEG starting at an SOI offset
    let parse_jpeg_end = |start: usize| -> Option<usize> {
        if start + 2 >= len || raw_bytes[start] != 0xFF || raw_bytes[start + 1] != 0xD8 {
            return None;
        }

        let mut pos = start + 2;
        while pos + 1 < len {
            // Find next marker prefix 0xFF
            if raw_bytes[pos] != 0xFF {
                pos += 1;
                continue;
            }

            // Skip consecutive 0xFF fill bytes
            while pos + 1 < len && raw_bytes[pos + 1] == 0xFF {
                pos += 1;
            }
            if pos + 1 >= len {
                break;
            }

            let marker = raw_bytes[pos + 1];

            // EOI: End of Image
            if marker == 0xD9 {
                return Some(pos + 2);
            }

            // Standalone markers without payload
            if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || marker == 0x00 {
                pos += 2;
                continue;
            }

            // Reject lossless / RAW sensor JPEG streams with lossless frame markers (SOF3 / 0xC3)
            if marker == 0xC3 {
                return None;
            }

            // Start of Scan (SOS): scan data follows until EOI
            if marker == 0xDA {
                if pos + 3 >= len {
                    break;
                }
                let sos_len = ((raw_bytes[pos + 2] as usize) << 8) | (raw_bytes[pos + 3] as usize);
                if sos_len < 2 || pos + 2 + sos_len > len {
                    break;
                }
                pos += 2 + sos_len;

                // Scan entropy-coded data until EOI (0xFF, 0xD9)
                while pos + 1 < len {
                    if raw_bytes[pos] == 0xFF {
                        let m = raw_bytes[pos + 1];
                        if m == 0xD9 {
                            return Some(pos + 2);
                        } else if m != 0x00 && !(0xD0..=0xD7).contains(&m) {
                            // Marker in scan data
                            break;
                        }
                    }
                    pos += 1;
                }
                continue;
            }

            // Segment with 16-bit big-endian length
            if pos + 3 >= len {
                break;
            }
            let seg_len = ((raw_bytes[pos + 2] as usize) << 8) | (raw_bytes[pos + 3] as usize);
            if seg_len < 2 || pos + 2 + seg_len > len {
                break;
            }
            pos += 2 + seg_len;
        }

        None
    };

    // Scan for SOI markers (0xFF, 0xD8) and parse their extent
    let mut i = 0;
    while i + 3 < len {
        if raw_bytes[i] == 0xFF && raw_bytes[i + 1] == 0xD8 {
            if let Some(end) = parse_jpeg_end(i) {
                let stream_len = end - i;
                if stream_len > max_len {
                    max_len = stream_len;
                    largest = Some(raw_bytes[i..end].to_vec());
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }

    largest
}

/// Recursively discovers manifest database files (`manifest.sqlite`) in subdirectories
/// beneath `input_dir`, checking `avicull_catalog_files` first with fallback to `.avicull`,
/// excluding the root's own direct catalog files or `birds_hierarchy` catalog files.
/// Returns a list of `(manifest_path, relative_subdir)`.
pub fn discover_child_manifests(input_dir: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    let mut results = Vec::new();
    let can_input = input_dir.canonicalize().with_context(|| {
        format!(
            "Failed to canonicalize input directory: {}",
            input_dir.display()
        )
    })?;

    // Walk child directories, looking for avicull_catalog_files/manifest.sqlite or .avicull/manifest.sqlite
    for entry in WalkDir::new(&can_input)
        .min_depth(1)
        .max_depth(8)
        .into_iter()
        .filter_entry(|e| {
            if !e.file_type().is_dir() {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            name == crate::types::CATALOG_FILES_DIR
                || name == crate::types::LEGACY_CATALOG_FILES_DIR
                || !should_skip_dir(&name)
        })
        .filter_map(std::result::Result::ok)
    {
        if entry.file_type().is_file() && entry.file_name() == "manifest.sqlite" {
            let path = entry.path();
            if let Some(parent) = path.parent() {
                if parent.file_name().is_some_and(|n| {
                    n == crate::types::CATALOG_FILES_DIR
                        || n == crate::types::LEGACY_CATALOG_FILES_DIR
                }) {
                    if let Some(grandparent) = parent.parent() {
                        let can_gp = grandparent
                            .canonicalize()
                            .unwrap_or_else(|_| grandparent.to_path_buf());
                        let can_root_hier = can_input.join("birds_hierarchy");
                        // Skip root's own direct catalog files or birds_hierarchy catalog files
                        if can_gp == can_input || can_gp == can_root_hier {
                            continue;
                        }

                        // Determine the relative subdirectory corresponding to this child
                        let rel_dir = if can_gp.file_name().is_some_and(|n| n == "birds_hierarchy")
                        {
                            can_gp.parent().unwrap_or(&can_gp)
                        } else {
                            &can_gp
                        };

                        if let Ok(rel) = rel_dir.strip_prefix(&can_input) {
                            if !rel.as_os_str().is_empty() {
                                let can_path =
                                    path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
                                results.push((can_path, rel.to_path_buf()));
                            }
                        }
                    }
                }
            }
        }
    }

    // Sort by relative subdir, then prioritize CATALOG_FILES_DIR over LEGACY_CATALOG_FILES_DIR
    results.sort_by(|a, b| {
        a.1.cmp(&b.1).then_with(|| {
            let a_is_unhidden =
                a.0.to_string_lossy()
                    .contains(crate::types::CATALOG_FILES_DIR);
            let b_is_unhidden =
                b.0.to_string_lossy()
                    .contains(crate::types::CATALOG_FILES_DIR);
            b_is_unhidden.cmp(&a_is_unhidden)
        })
    });
    results.dedup_by(|a, b| a.1 == b.1);
    Ok(results)
}
