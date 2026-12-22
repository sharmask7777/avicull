//! Preview extraction, micro-thumbnail generation, and persistent thumbnail caching.

use super::model::CatalogItem;
use super::paths::to_relative_string;
use crate::preview_extractor::extract_embedded_jpeg_preview;
use crate::types::{CATALOG_FILES_DIR, LEGACY_CATALOG_FILES_DIR};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Maximum long-edge dimension in pixels for disk previews in `avicull_catalog_files/previews/`.
pub const PREVIEW_MAX_EDGE: u32 = 800;
/// Lossy WebP quality (0–100) for disk previews.
pub const PREVIEW_WEBP_QUALITY: f32 = 75.0;
/// Maximum long-edge dimension in pixels for embedded base64 micro-thumbnails.
pub const MICRO_THUMB_MAX_EDGE: u32 = 300;
/// Lossy WebP quality (0–100) for embedded base64 micro-thumbnails.
pub const MICRO_THUMB_WEBP_QUALITY: f32 = 68.0;

/// Summary counts returned by [`migrate_legacy_jpg_previews`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PreviewMigrationStats {
    pub converted: usize,
    pub skipped: usize,
    pub failed: usize,
}

pub fn encode_base64(bytes: &[u8]) -> String {
    const STANDARD_CHARS: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        match chunk.len() {
            3 => {
                let n =
                    (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
                encoded.push(STANDARD_CHARS[((n >> 18) & 63) as usize] as char);
                encoded.push(STANDARD_CHARS[((n >> 12) & 63) as usize] as char);
                encoded.push(STANDARD_CHARS[((n >> 6) & 63) as usize] as char);
                encoded.push(STANDARD_CHARS[(n & 63) as usize] as char);
            }
            2 => {
                let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8);
                encoded.push(STANDARD_CHARS[((n >> 18) & 63) as usize] as char);
                encoded.push(STANDARD_CHARS[((n >> 12) & 63) as usize] as char);
                encoded.push(STANDARD_CHARS[((n >> 6) & 63) as usize] as char);
                encoded.push('=');
            }
            1 => {
                let n = u32::from(chunk[0]) << 16;
                encoded.push(STANDARD_CHARS[((n >> 18) & 63) as usize] as char);
                encoded.push(STANDARD_CHARS[((n >> 12) & 63) as usize] as char);
                encoded.push('=');
                encoded.push('=');
            }
            _ => unreachable!(),
        }
    }

    encoded
}

/// Resolves the preview file name and target path inside `<output_root>/avicull_catalog_files/previews/`.
#[must_use]
pub fn preview_path_and_name(output_root: &Path, original_stem: &str) -> (String, PathBuf) {
    let preview_name = format!("{original_stem}.webp");
    let target_file = output_root
        .join(CATALOG_FILES_DIR)
        .join("previews")
        .join(&preview_name);
    (preview_name, target_file)
}

/// Applies the EXIF orientation tag embedded in `image_bytes` to a decoded image.
fn apply_exif_orientation(img: image::DynamicImage, image_bytes: &[u8]) -> image::DynamicImage {
    let mut cursor = std::io::Cursor::new(image_bytes);
    let orientation = exif::Reader::new()
        .read_from_container(&mut cursor)
        .ok()
        .and_then(|exif| {
            exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
        });

    match orientation {
        Some(2) => img.fliph(),
        Some(3) => img.rotate180(),
        Some(4) => img.flipv(),
        Some(5) => img.rotate90().fliph(),
        Some(6) => img.rotate90(),
        Some(7) => img.rotate270().fliph(),
        Some(8) => img.rotate270(),
        _ => img,
    }
}

/// Resizes `img` to fit within `max_edge`×`max_edge` (never upscaling) and encodes lossy WebP.
fn encode_lossy_webp(img: &image::DynamicImage, max_edge: u32, quality: f32) -> Option<Vec<u8>> {
    let thumb = if img.width() > max_edge || img.height() > max_edge {
        img.thumbnail(max_edge, max_edge)
    } else {
        img.clone()
    };
    let normalized = match thumb {
        image::DynamicImage::ImageRgb8(_) | image::DynamicImage::ImageRgba8(_) => thumb,
        other => image::DynamicImage::ImageRgb8(other.to_rgb8()),
    };
    let encoder = webp::Encoder::from_image(&normalized).ok()?;
    let encoded = encoder.encode(quality);
    if encoded.is_empty() {
        return None;
    }
    Some(encoded.to_vec())
}

fn write_bytes_atomically(target_file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = target_file
        .parent()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no parent dir"))?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.flush()?;
    temp.as_file().sync_data().ok();
    temp.persist(target_file).map_err(|e| e.error)?;
    Ok(())
}

/// Decodes raw image bytes, applies EXIF orientation, resizes to `PREVIEW_MAX_EDGE` (800px),
/// and atomically writes a lossy WebP preview (`PREVIEW_WEBP_QUALITY` = 75) to `target_file`.
///
/// # Errors
/// Returns an `io::Error` if decoding, WebP encoding, or atomic file persistence fails.
pub fn write_webp_preview_from_bytes(
    image_bytes: &[u8],
    target_file: &Path,
) -> std::io::Result<()> {
    let decoded = image::load_from_memory(image_bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let oriented = apply_exif_orientation(decoded, image_bytes);
    write_webp_preview_from_image(&oriented, target_file)
}

/// Resizes an already-decoded image to `PREVIEW_MAX_EDGE` (800px) and atomically writes
/// a lossy WebP preview (`PREVIEW_WEBP_QUALITY` = 75) to `target_file`.
///
/// # Errors
/// Returns an `io::Error` if WebP encoding or atomic file persistence fails.
pub fn write_webp_preview_from_image(
    img: &image::DynamicImage,
    target_file: &Path,
) -> std::io::Result<()> {
    let webp_bytes = encode_lossy_webp(img, PREVIEW_MAX_EDGE, PREVIEW_WEBP_QUALITY)
        .ok_or_else(|| std::io::Error::other("WebP encoding produced empty output"))?;
    write_bytes_atomically(target_file, &webp_bytes)
}

/// Converts all legacy `.jpg`/`.jpeg` previews inside `previews_dir` to 800px lossy WebP Q75.
///
/// Each `.webp` is written atomically via a temporary file and rename; the old `.jpg` is
/// deleted only after verifying the resulting `.webp` exists and is non-empty. Failed
/// conversions leave the original `.jpg` intact.
#[must_use]
pub fn migrate_legacy_jpg_previews(previews_dir: &Path) -> PreviewMigrationStats {
    if !previews_dir.is_dir() {
        return PreviewMigrationStats::default();
    }

    let jpg_paths: Vec<PathBuf> = fs::read_dir(previews_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
        })
        .collect();

    if jpg_paths.is_empty() {
        return PreviewMigrationStats::default();
    }

    jpg_paths
        .par_iter()
        .map(|jpg_path| {
            let Some(stem) = jpg_path.file_stem() else {
                return (0usize, 0usize, 1usize);
            };
            let webp_path = previews_dir.join(format!("{}.webp", stem.to_string_lossy()));

            // If target .webp already exists and is non-empty, just remove the stale .jpg
            if webp_path.metadata().is_ok_and(|m| m.len() > 0) {
                let _ = fs::remove_file(jpg_path);
                return (0, 1, 0);
            }

            let Ok(bytes) = fs::read(jpg_path) else {
                return (0, 0, 1);
            };
            if write_webp_preview_from_bytes(&bytes, &webp_path).is_err() {
                return (0, 0, 1);
            }
            if webp_path.metadata().is_ok_and(|m| m.len() > 0) {
                let _ = fs::remove_file(jpg_path);
                (1, 0, 0)
            } else {
                let _ = fs::remove_file(&webp_path);
                (0, 0, 1)
            }
        })
        .reduce(|| (0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2))
        .pipe(|(converted, skipped, failed)| PreviewMigrationStats {
            converted,
            skipped,
            failed,
        })
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

fn find_existing_preview_filename(
    dir: &Path,
    stem: &str,
    existing_previews: Option<&HashSet<String>>,
) -> Option<String> {
    let webp_name = format!("{stem}.webp");
    let jpg_name = format!("{stem}.jpg");

    let may_have_webp = existing_previews.is_none_or(|set| set.contains(&webp_name));
    if may_have_webp && dir.join(&webp_name).exists() {
        return Some(webp_name);
    }
    let may_have_jpg = existing_previews.is_none_or(|set| set.contains(&jpg_name));
    if may_have_jpg && dir.join(&jpg_name).exists() {
        return Some(jpg_name);
    }
    None
}

/// Resolves the relative path to an extracted preview image, preferring `.webp` over legacy `.jpg`
/// across both current (`avicull_catalog_files/previews/`) and legacy (`.avicull/previews/`)
/// directories at root level (single-trip catalogs) and child trip levels (parent rollups).
#[must_use]
pub fn resolve_relative_preview_path(
    output_root: &Path,
    stem: &str,
    subdirectory: Option<&str>,
    existing_previews: Option<&HashSet<String>>,
) -> String {
    let default_preview_name = format!("{stem}.webp");

    // Tier 1: Check root level (single-trip catalogs where previews reside in output_root)
    let root_unhidden_dir = output_root.join(CATALOG_FILES_DIR).join("previews");
    let root_legacy_dir = output_root.join(LEGACY_CATALOG_FILES_DIR).join("previews");

    if let Some(name) = find_existing_preview_filename(&root_unhidden_dir, stem, existing_previews)
    {
        return format!("{CATALOG_FILES_DIR}/previews/{name}");
    }
    if let Some(name) = find_existing_preview_filename(&root_legacy_dir, stem, existing_previews) {
        return format!("{LEGACY_CATALOG_FILES_DIR}/previews/{name}");
    }

    // Tier 2: Check child directories (parent rollup catalogs)
    if let Some(sub) = subdirectory {
        let trimmed = sub.trim_matches('/');
        if !trimmed.is_empty() && trimmed != "." {
            let top_sub = trimmed.split('/').next().unwrap_or(trimmed);
            let candidates = if top_sub == trimmed {
                vec![trimmed]
            } else {
                vec![trimmed, top_sub]
            };

            for prefix in candidates {
                let child_unhidden_dir = output_root
                    .join(prefix)
                    .join(CATALOG_FILES_DIR)
                    .join("previews");
                if let Some(name) = find_existing_preview_filename(&child_unhidden_dir, stem, None)
                {
                    return format!("{prefix}/{CATALOG_FILES_DIR}/previews/{name}");
                }
                let child_legacy_dir = output_root
                    .join(prefix)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("previews");
                if let Some(name) = find_existing_preview_filename(&child_legacy_dir, stem, None) {
                    return format!("{prefix}/{LEGACY_CATALOG_FILES_DIR}/previews/{name}");
                }
            }
        }
    }

    // Tier 3: Fallback when preview file does not yet exist on disk
    if let Some(sub) = subdirectory {
        let trimmed = sub.trim_matches('/');
        if !trimmed.is_empty() && trimmed != "." {
            let top_sub = trimmed.split('/').next().unwrap_or(trimmed);
            if !output_root.join(top_sub).join(CATALOG_FILES_DIR).exists()
                && output_root
                    .join(top_sub)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .exists()
            {
                return format!(
                    "{top_sub}/{LEGACY_CATALOG_FILES_DIR}/previews/{default_preview_name}"
                );
            }
            return format!("{top_sub}/{CATALOG_FILES_DIR}/previews/{default_preview_name}");
        }
    }

    // Default to root catalog files directory
    if !output_root.join(CATALOG_FILES_DIR).exists()
        && output_root.join(LEGACY_CATALOG_FILES_DIR).exists()
    {
        format!("{LEGACY_CATALOG_FILES_DIR}/previews/{default_preview_name}")
    } else {
        format!("{CATALOG_FILES_DIR}/previews/{default_preview_name}")
    }
}

pub fn generate_base64_micro_thumbnail(item: &CatalogItem, output_root: &Path) -> Option<String> {
    generate_base64_micro_thumbnail_with_previews(
        item,
        output_root,
        None,
        item.is_local.unwrap_or(true),
    )
}

pub(super) fn generate_base64_micro_thumbnail_with_previews(
    item: &CatalogItem,
    output_root: &Path,
    existing_previews: Option<&HashSet<String>>,
    is_local: bool,
) -> Option<String> {
    // 1. Try reading an existing persistent preview thumbnail if present on disk (.webp preferred, .jpg fallback)
    let root_unhidden_dir = output_root.join(CATALOG_FILES_DIR).join("previews");
    let root_legacy_dir = output_root.join(LEGACY_CATALOG_FILES_DIR).join("previews");

    let preview_bytes_opt = if let Some(name) =
        find_existing_preview_filename(&root_unhidden_dir, &item.original_stem, existing_previews)
    {
        fs::read(root_unhidden_dir.join(name)).ok()
    } else if let Some(name) =
        find_existing_preview_filename(&root_legacy_dir, &item.original_stem, existing_previews)
    {
        fs::read(root_legacy_dir.join(name)).ok()
    } else if let Some(sub) = item.subdirectory.as_deref() {
        if !sub.is_empty() && sub != "." {
            let child_unhidden_dir = output_root
                .join(sub)
                .join(CATALOG_FILES_DIR)
                .join("previews");
            let child_legacy_dir = output_root
                .join(sub)
                .join(LEGACY_CATALOG_FILES_DIR)
                .join("previews");
            if let Some(name) =
                find_existing_preview_filename(&child_unhidden_dir, &item.original_stem, None)
            {
                fs::read(child_unhidden_dir.join(name)).ok()
            } else if let Some(name) =
                find_existing_preview_filename(&child_legacy_dir, &item.original_stem, None)
            {
                fs::read(child_legacy_dir.join(name)).ok()
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    // If cloud-evicted or dataless and no preview is cached, do not eagerly hydrate
    if preview_bytes_opt.is_none() && !is_local {
        return None;
    }

    // 2. If no persistent preview, try extracting embedded JPEG from RAW, or opening image
    let (raw_image_bytes, candidate_path) = if let Some(bytes) = preview_bytes_opt {
        (Some(bytes), None)
    } else {
        let active_primary = if item.current_path.exists() {
            &item.current_path
        } else {
            &item.primary_image
        };

        if active_primary.exists() {
            if let Ok(file_bytes) = fs::read(active_primary) {
                if let Some(preview_bytes) = extract_embedded_jpeg_preview(&file_bytes) {
                    (Some(preview_bytes), None)
                } else {
                    // Check companion or readable image path
                    let candidate = if let Some(comp) = item.companion_images.first() {
                        if comp.exists() {
                            Some(comp.as_path())
                        } else {
                            None
                        }
                    } else {
                        let is_web = active_primary
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| {
                                matches!(e.to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp")
                            });
                        if is_web {
                            Some(active_primary.as_path())
                        } else {
                            None
                        }
                    };
                    (None, candidate)
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        }
    };

    // Now convert or downsample image into a compact lossy WebP byte buffer
    let micro_webp_bytes = if let Some(bytes) = raw_image_bytes {
        let is_webp = bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
        if is_webp && bytes.len() <= 20 * 1024 {
            if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                if dyn_img.width() <= MICRO_THUMB_MAX_EDGE
                    && dyn_img.height() <= MICRO_THUMB_MAX_EDGE
                {
                    bytes
                } else {
                    downsample_to_micro_webp(&dyn_img)?
                }
            } else {
                bytes
            }
        } else if let Ok(dyn_img) = image::load_from_memory(&bytes) {
            let oriented = apply_exif_orientation(dyn_img, &bytes);
            downsample_to_micro_webp(&oriented)?
        } else {
            return None;
        }
    } else {
        let src_path = candidate_path?;
        if let Ok(file_bytes) = fs::read(src_path) {
            let dyn_img = image::load_from_memory(&file_bytes).ok()?;
            let oriented = apply_exif_orientation(dyn_img, &file_bytes);
            downsample_to_micro_webp(&oriented)?
        } else {
            return None;
        }
    };

    let b64 = encode_base64(&micro_webp_bytes);
    Some(format!("data:image/webp;base64,{b64}"))
}

fn downsample_to_micro_webp(img: &image::DynamicImage) -> Option<Vec<u8>> {
    encode_lossy_webp(img, MICRO_THUMB_MAX_EDGE, MICRO_THUMB_WEBP_QUALITY)
}

/// Ensures a persistent web-displayable preview WebP exists on disk inside
/// `<output_root>/avicull_catalog_files/previews/<original_stem>.webp`.
///
/// Reuses an existing `.webp` (or legacy `.jpg`) preview when present; otherwise extracts
/// the embedded JPEG preview from camera RAW files or opens companion/web images, applies
/// EXIF orientation, resizes to `800×800`, and writes a lossy WebP preview (Q75).
///
/// # Arguments
/// * `item` - Catalog item containing asset paths and metadata.
/// * `output_root` - Root destination directory containing `avicull_catalog_files/previews/`.
///
/// # Returns
/// `Some(path)` relative to `output_root` if the persistent preview exists or was created,
/// or `None` if extraction/generation was not possible.
///
/// # Invariants
/// Guaranteed non-panicking and strictly read-only with respect to primary source images.
pub fn ensure_persistent_thumbnail(item: &CatalogItem, output_root: &Path) -> Option<String> {
    ensure_persistent_thumbnail_with_previews(
        item,
        output_root,
        None,
        item.is_local.unwrap_or(true),
    )
}

pub(super) fn ensure_persistent_thumbnail_with_previews(
    item: &CatalogItem,
    output_root: &Path,
    existing_previews: Option<&HashSet<String>>,
    is_local: bool,
) -> Option<String> {
    let (preview_name, target_file) = preview_path_and_name(output_root, &item.original_stem);
    let root_unhidden_dir = output_root.join(CATALOG_FILES_DIR).join("previews");
    let root_legacy_dir = output_root.join(LEGACY_CATALOG_FILES_DIR).join("previews");

    if let Some(name) =
        find_existing_preview_filename(&root_unhidden_dir, &item.original_stem, existing_previews)
    {
        return Some(format!("{CATALOG_FILES_DIR}/previews/{name}"));
    }
    if let Some(name) =
        find_existing_preview_filename(&root_legacy_dir, &item.original_stem, existing_previews)
    {
        return Some(format!("{LEGACY_CATALOG_FILES_DIR}/previews/{name}"));
    }

    // Check if child preview already exists on disk (read-only lookup for rollups / subdirectories)
    if let Some(sub) = item.subdirectory.as_deref() {
        let trimmed = sub.trim_matches('/');
        if !trimmed.is_empty() && trimmed != "." {
            let top_sub = trimmed.split('/').next().unwrap_or(trimmed);
            let candidates = if top_sub == trimmed {
                vec![trimmed]
            } else {
                vec![trimmed, top_sub]
            };
            for prefix in candidates {
                let child_unhidden_dir = output_root
                    .join(prefix)
                    .join(CATALOG_FILES_DIR)
                    .join("previews");
                if let Some(name) =
                    find_existing_preview_filename(&child_unhidden_dir, &item.original_stem, None)
                {
                    return Some(format!("{prefix}/{CATALOG_FILES_DIR}/previews/{name}"));
                }
                let child_legacy_dir = output_root
                    .join(prefix)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("previews");
                if let Some(name) =
                    find_existing_preview_filename(&child_legacy_dir, &item.original_stem, None)
                {
                    return Some(format!(
                        "{prefix}/{LEGACY_CATALOG_FILES_DIR}/previews/{name}"
                    ));
                }
            }
        }
    }

    if !is_local {
        return None;
    }

    let active_primary = item.active_primary_path();
    let mut generated = false;

    // A. If standalone camera RAW file: extract embedded JPEG and transcode to 800px WebP
    if active_primary.exists() {
        if let Ok(raw_bytes) = fs::read(active_primary) {
            if let Some(preview_bytes) = extract_embedded_jpeg_preview(&raw_bytes) {
                if write_webp_preview_from_bytes(&preview_bytes, &target_file).is_ok() {
                    generated = true;
                }
            }
        }
    }

    // B. If not generated from RAW, try companion JPEG or readable web image
    if !generated {
        let candidate_img = if let Some(comp) = item.companion_images.first() {
            if comp.exists() {
                Some(comp.as_path())
            } else {
                None
            }
        } else if active_primary.exists() {
            let is_web = active_primary
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| {
                    matches!(e.to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp")
                });
            if is_web {
                Some(active_primary)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(src) = candidate_img {
            if let Ok(src_bytes) = fs::read(src) {
                if write_webp_preview_from_bytes(&src_bytes, &target_file).is_ok() {
                    generated = true;
                }
            }
        }
    }

    if generated || target_file.exists() {
        Some(format!("{CATALOG_FILES_DIR}/previews/{preview_name}"))
    } else {
        find_existing_preview_filename(&root_legacy_dir, &item.original_stem, None)
            .map(|name| format!("{LEGACY_CATALOG_FILES_DIR}/previews/{name}"))
    }
}

/// Resolves or extracts preview thumbnail path for an item relative to output_root.
pub(super) fn resolve_or_extract_preview(
    item: &CatalogItem,
    output_root: &Path,
    existing_previews: Option<&HashSet<String>>,
    is_local: bool,
) -> String {
    // 1. Explicit preview already provided
    if let Some(ref p) = item.relative_preview_path {
        if !p.is_empty() {
            return p.clone();
        }
    }

    // 2. Companion JPEG file
    if let Some(comp) = item.companion_images.first() {
        if comp.exists() {
            return to_relative_string(comp, output_root);
        }
    }

    let active_primary = item.active_primary_path();

    // 3. Web-renderable primary image
    let is_web_img = active_primary
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            let lower = e.to_lowercase();
            matches!(lower.as_str(), "jpg" | "jpeg" | "png" | "webp")
        });

    if is_web_img && active_primary.exists() {
        return to_relative_string(active_primary, output_root);
    }

    // 4. Standalone camera RAW file: check if precomputed preview already exists (.webp preferred, .jpg fallback)
    let (preview_name, target_file) = preview_path_and_name(output_root, &item.original_stem);
    let root_unhidden_dir = output_root.join(CATALOG_FILES_DIR).join("previews");
    let root_legacy_dir = output_root.join(LEGACY_CATALOG_FILES_DIR).join("previews");

    if let Some(name) =
        find_existing_preview_filename(&root_unhidden_dir, &item.original_stem, existing_previews)
    {
        return format!("{CATALOG_FILES_DIR}/previews/{name}");
    }
    if let Some(name) =
        find_existing_preview_filename(&root_legacy_dir, &item.original_stem, existing_previews)
    {
        return format!("{LEGACY_CATALOG_FILES_DIR}/previews/{name}");
    }

    // Check if child preview already exists on disk (read-only lookup for rollups / subdirectories)
    if let Some(sub) = item.subdirectory.as_deref() {
        let trimmed = sub.trim_matches('/');
        if !trimmed.is_empty() && trimmed != "." {
            let top_sub = trimmed.split('/').next().unwrap_or(trimmed);
            let candidates = if top_sub == trimmed {
                vec![trimmed]
            } else {
                vec![trimmed, top_sub]
            };
            for prefix in candidates {
                let child_unhidden_dir = output_root
                    .join(prefix)
                    .join(CATALOG_FILES_DIR)
                    .join("previews");
                if let Some(name) =
                    find_existing_preview_filename(&child_unhidden_dir, &item.original_stem, None)
                {
                    return format!("{prefix}/{CATALOG_FILES_DIR}/previews/{name}");
                }
                let child_legacy_dir = output_root
                    .join(prefix)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("previews");
                if let Some(name) =
                    find_existing_preview_filename(&child_legacy_dir, &item.original_stem, None)
                {
                    return format!("{prefix}/{LEGACY_CATALOG_FILES_DIR}/previews/{name}");
                }
            }
        }
    }

    // If cloud-evicted or non-local, do NOT eagerly read raw bytes
    if !is_local {
        return to_relative_string(active_primary, output_root);
    }

    // Extract embedded JPEG preview from camera RAW file and save as 800px WebP
    if active_primary.exists() {
        if let Ok(raw_bytes) = fs::read(active_primary) {
            if let Some(preview_bytes) = extract_embedded_jpeg_preview(&raw_bytes) {
                if write_webp_preview_from_bytes(&preview_bytes, &target_file).is_ok() {
                    return format!("{CATALOG_FILES_DIR}/previews/{preview_name}");
                }
            }
        }
    }

    // 5. Fallback relative path (or string representation) for onerror browser fallback
    to_relative_string(active_primary, output_root)
}
