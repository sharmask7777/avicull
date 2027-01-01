//! Preview extraction, micro-thumbnail generation, and persistent thumbnail caching.

use super::model::CatalogItem;
use super::paths::to_relative_string;
use crate::preview_extractor::extract_embedded_jpeg_preview;
use crate::types::{CATALOG_FILES_DIR, LEGACY_CATALOG_FILES_DIR};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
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

/// Result of safely loading displayable preview image bytes for a [`super::service::CatalogRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewBytesResult {
    /// Decodable image bytes loaded from a local preview cache, companion image, or RAW embedded JPEG.
    Bytes {
        /// Raw encoded image bytes.
        data: Vec<u8>,
        /// MIME type matching `data` (e.g. `"image/webp"`, `"image/jpeg"`, `"image/png"`).
        mime: &'static str,
        /// Identifier describing which fallback tier produced `data`.
        source_label: &'static str,
    },
    /// No local cached preview was readable and at least one source candidate is cloud-evicted (`SF_DATALESS`).
    CloudEvicted,
    /// No readable preview or local image source was found.
    Missing,
}

fn mime_for_image_format(format: image::ImageFormat) -> &'static str {
    match format {
        image::ImageFormat::WebP => "image/webp",
        image::ImageFormat::Jpeg => "image/jpeg",
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Tiff => "image/tiff",
        _ => "application/octet-stream",
    }
}

fn validate_encoded_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.is_empty() {
        return None;
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    reader.decode().ok()?;
    Some(mime_for_image_format(format))
}

type DatalessPredicate<'a> = &'a dyn Fn(&Path) -> bool;

fn is_regular_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn is_safe_rooted_candidate(candidate: &Path, canonical_root: &Path) -> bool {
    if !is_regular_non_symlink(candidate) {
        return false;
    }
    fs::canonicalize(candidate).is_ok_and(|resolved| resolved.starts_with(canonical_root))
}

fn read_regular_file_no_follow(path: &Path) -> Option<Vec<u8>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(bytes)
}

fn try_read_validated_image(
    path: &Path,
    canonical_root: &Path,
    source_label: &'static str,
    seen_evicted: &mut bool,
    is_dataless: DatalessPredicate<'_>,
) -> Option<PreviewBytesResult> {
    // Check Darwin SF_DATALESS before any open() call to avoid FileProvider hydration faults.
    // This runs before symlink rejection so a symlink to a dataless placeholder still
    // surfaces CloudEvicted rather than silently degrading to Missing.
    if is_dataless(path) {
        *seen_evicted = true;
        return None;
    }
    if !is_safe_rooted_candidate(path, canonical_root) {
        return None;
    }
    let bytes = read_regular_file_no_follow(path)?;
    let mime = validate_encoded_image(&bytes)?;
    Some(PreviewBytesResult::Bytes {
        data: bytes,
        mime,
        source_label,
    })
}

fn is_web_renderable_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp"
        )
    })
}

fn is_safe_single_component(name: &str) -> bool {
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
}

fn sanitize_subdirectory(sub: &str) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in Path::new(sub).components() {
        match comp {
            std::path::Component::Normal(part) => clean.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn preview_cache_candidates(
    output_root: &Path,
    stem: &str,
    subdirectory: Option<&str>,
) -> Vec<(PathBuf, &'static str)> {
    if !is_safe_single_component(stem) {
        return Vec::new();
    }

    let mut candidates = Vec::with_capacity(8);
    let webp_name = format!("{stem}.webp");
    let jpg_name = format!("{stem}.jpg");

    let root_unhidden = output_root.join(CATALOG_FILES_DIR).join("previews");
    let root_legacy = output_root.join(LEGACY_CATALOG_FILES_DIR).join("previews");
    candidates.push((root_unhidden.join(&webp_name), "preview_webp"));
    candidates.push((root_legacy.join(&webp_name), "legacy_preview_webp"));
    candidates.push((root_unhidden.join(&jpg_name), "preview_jpg"));
    candidates.push((root_legacy.join(&jpg_name), "legacy_preview_jpg"));

    if let Some(sub) = subdirectory.and_then(sanitize_subdirectory) {
        let top_sub = sub
            .components()
            .next()
            .map_or_else(|| sub.clone(), |c| PathBuf::from(c.as_os_str()));
        let prefixes = if top_sub == sub {
            vec![sub]
        } else {
            vec![sub, top_sub]
        };
        for prefix in prefixes {
            let child_unhidden = output_root
                .join(&prefix)
                .join(CATALOG_FILES_DIR)
                .join("previews");
            let child_legacy = output_root
                .join(&prefix)
                .join(LEGACY_CATALOG_FILES_DIR)
                .join("previews");
            candidates.push((child_unhidden.join(&webp_name), "child_preview_webp"));
            candidates.push((child_legacy.join(&webp_name), "child_legacy_preview_webp"));
            candidates.push((child_unhidden.join(&jpg_name), "child_preview_jpg"));
            candidates.push((child_legacy.join(&jpg_name), "child_legacy_preview_jpg"));
        }
    }

    candidates
}

fn try_read_cached_preview(
    row: &super::service::CatalogRow,
    output_root: &Path,
    canonical_root: &Path,
    seen_evicted: &mut bool,
    is_dataless: DatalessPredicate<'_>,
) -> Option<PreviewBytesResult> {
    for (candidate, label) in
        preview_cache_candidates(output_root, &row.original_stem, row.subdirectory.as_deref())
    {
        if let Some(res) =
            try_read_validated_image(&candidate, canonical_root, label, seen_evicted, is_dataless)
        {
            return Some(res);
        }
    }
    None
}

fn try_read_local_source_image(
    row: &super::service::CatalogRow,
    canonical_root: &Path,
    seen_evicted: &mut bool,
    is_dataless: DatalessPredicate<'_>,
) -> Option<PreviewBytesResult> {
    // Try local companion image first (e.g. paired JPEG alongside RAW).
    for companion in &row.companion_images {
        if let Some(res) = try_read_validated_image(
            companion,
            canonical_root,
            "companion_image",
            seen_evicted,
            is_dataless,
        ) {
            return Some(res);
        }
    }

    if row.is_evicted {
        *seen_evicted = true;
        return None;
    }

    let active_primary = row.active_primary_path();
    if is_dataless(active_primary) {
        *seen_evicted = true;
        return None;
    }

    if is_web_renderable_path(active_primary) {
        return try_read_validated_image(
            active_primary,
            canonical_root,
            "primary_image",
            seen_evicted,
            is_dataless,
        );
    }

    // On-demand embedded JPEG preview extraction from local camera RAW files.
    if !is_safe_rooted_candidate(active_primary, canonical_root) {
        return None;
    }
    let raw_bytes = read_regular_file_no_follow(active_primary)?;
    let embedded = extract_embedded_jpeg_preview(&raw_bytes)?;
    let mime = validate_encoded_image(&embedded)?;
    Some(PreviewBytesResult::Bytes {
        data: embedded,
        mime,
        source_label: "raw_embedded_preview",
    })
}

/// Resolves displayable preview bytes for `row` without opening any `SF_DATALESS` file.
///
/// For standard previews (`high_res == false`), prioritizes:
/// 1. `avicull_catalog_files/previews/{stem}.webp`
/// 2. Legacy `.avicull/previews/{stem}.webp`, `.jpg`, and child-rollup equivalents
/// 3. Local companion JPEG / web-renderable primary image
/// 4. On-demand embedded JPEG extracted from a local camera RAW file
///
/// When `high_res == true`, checks local companion/source images before cached WebP previews.
/// Cache and source candidates that are symlinks or resolve outside the canonical `output_root`
/// are rejected; corrupt or truncated preview files fall through gracefully without panicking.
#[must_use]
pub fn resolve_preview_bytes(
    row: &super::service::CatalogRow,
    output_root: &Path,
    high_res: bool,
) -> PreviewBytesResult {
    resolve_preview_bytes_with_dataless(row, output_root, high_res, &crate::types::is_dataless_file)
}

fn resolve_preview_bytes_with_dataless(
    row: &super::service::CatalogRow,
    output_root: &Path,
    high_res: bool,
    is_dataless: DatalessPredicate<'_>,
) -> PreviewBytesResult {
    let mut seen_evicted = row.is_evicted;
    let canonical_root = fs::canonicalize(output_root).ok();

    let result = if let Some(root) = canonical_root.as_deref() {
        if high_res {
            try_read_local_source_image(row, root, &mut seen_evicted, is_dataless).or_else(|| {
                try_read_cached_preview(row, output_root, root, &mut seen_evicted, is_dataless)
            })
        } else {
            try_read_cached_preview(row, output_root, root, &mut seen_evicted, is_dataless)
                .or_else(|| try_read_local_source_image(row, root, &mut seen_evicted, is_dataless))
        }
    } else {
        None
    };

    if let Some(bytes) = result {
        bytes
    } else if seen_evicted {
        PreviewBytesResult::CloudEvicted
    } else {
        PreviewBytesResult::Missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::service::CatalogRow;
    use crate::types::{AssetCategory, ReviewState, RoutingTier};
    use image::{ImageBuffer, Rgb};
    use std::fs;
    use tempfile::TempDir;

    fn sample_image_bytes(format: image::ImageFormat) -> Vec<u8> {
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_fn(8, 6, |x, y| Rgb([(x * 20) as u8, (y * 30) as u8, 96]));
        let dyn_img = image::DynamicImage::ImageRgb8(img);
        if format == image::ImageFormat::WebP {
            webp::Encoder::from_image(&dyn_img)
                .unwrap()
                .encode(75.0)
                .to_vec()
        } else {
            let mut cursor = std::io::Cursor::new(Vec::new());
            dyn_img.write_to(&mut cursor, format).unwrap();
            cursor.into_inner()
        }
    }

    fn test_row(root: &Path, stem: &str) -> CatalogRow {
        CatalogRow {
            bundle_id: format!("b-{stem}"),
            original_stem: stem.to_string(),
            primary_image: root.join(format!("{stem}.ARW")),
            current_path: root.join(format!("{stem}.ARW")),
            companion_images: vec![],
            sidecar_files: vec![],
            relative_path: Some(PathBuf::from(format!("{stem}.ARW"))),
            trip_folder_name: "Trip".to_string(),
            subdirectory: None,
            capture_timestamp_ms: None,
            capture_date: None,
            location_name: None,
            location_source: None,
            burst_id: None,
            assigned_species: "Painted Stork".to_string(),
            assigned_species_slug: "Painted_Stork".to_string(),
            scientific_name: None,
            category: AssetCategory::Bird,
            routing_tier: RoutingTier::ConfirmedSpecies,
            frame_confidence: 0.9,
            confidence: 0.9,
            detection_confidence: 0.9,
            is_user_override: false,
            review_state: ReviewState::None,
            top_predictions: vec![],
            is_local: false,
            is_evicted: false,
        }
    }

    #[test]
    fn test_preview_checks_symlink_target_dataless_before_rejecting_symlink() {
        let temp = TempDir::new().unwrap();
        let root = temp.path().join("archive");
        let previews_dir = root.join(CATALOG_FILES_DIR).join("previews");
        fs::create_dir_all(&previews_dir).unwrap();

        let target = temp.path().join("evicted.webp");
        fs::write(&target, sample_image_bytes(image::ImageFormat::WebP)).unwrap();
        let link = previews_dir.join("IMG_DATALESS.webp");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let target_canon = fs::canonicalize(&target).unwrap();
        let predicate =
            |path: &Path| fs::canonicalize(path).is_ok_and(|resolved| resolved == target_canon);

        let row = test_row(&root, "IMG_DATALESS");
        assert_eq!(
            resolve_preview_bytes_with_dataless(&row, &root, false, &predicate),
            PreviewBytesResult::CloudEvicted
        );

        let target_jpg = temp.path().join("evicted_source.jpg");
        fs::write(&target_jpg, sample_image_bytes(image::ImageFormat::Jpeg)).unwrap();
        let companion = root.join("IMG_SOURCE.JPG");
        std::os::unix::fs::symlink(&target_jpg, &companion).unwrap();
        let target_jpg_canon = fs::canonicalize(&target_jpg).unwrap();
        let source_predicate =
            |path: &Path| fs::canonicalize(path).is_ok_and(|resolved| resolved == target_jpg_canon);

        let mut source_row = test_row(&root, "IMG_SOURCE");
        source_row.companion_images = vec![companion];
        assert_eq!(
            resolve_preview_bytes_with_dataless(&source_row, &root, false, &source_predicate),
            PreviewBytesResult::CloudEvicted
        );
    }
}
