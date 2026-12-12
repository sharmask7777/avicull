//! Preview extraction, micro-thumbnail generation, and persistent thumbnail caching.

use super::model::CatalogItem;
use super::paths::to_relative_string;
use crate::preview_extractor::extract_embedded_jpeg_preview;
use crate::types::{CATALOG_FILES_DIR, LEGACY_CATALOG_FILES_DIR};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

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
    let preview_name = format!("{original_stem}.jpg");
    let target_file = output_root
        .join(CATALOG_FILES_DIR)
        .join("previews")
        .join(&preview_name);
    (preview_name, target_file)
}

/// Resolves the relative path to an extracted JPEG preview image, checking both
/// current (`avicull_catalog_files/previews/`) and legacy (`.avicull/previews/`) directories
/// across both root level (single-trip catalogs) and child trip levels (parent rollups).
///
/// # Arguments
/// * `output_root` - Root path where `catalog.html` resides.
/// * `stem` - Original stem of the image bundle.
/// * `subdirectory` - Optional relative subdirectory of the item (may be child trip or nested folder).
/// * `existing_previews` - Optional pre-scanned set of preview filenames at `output_root`.
///
/// # Returns
/// Relative path to the preview JPEG suitable for `thumb_src` and `preview_url`.
#[must_use]
pub fn resolve_relative_preview_path(
    output_root: &Path,
    stem: &str,
    subdirectory: Option<&str>,
    existing_previews: Option<&HashSet<String>>,
) -> String {
    let preview_name = format!("{stem}.jpg");

    // Tier 1: Check root level (single-trip catalogs where previews reside in output_root)
    let root_unhidden = output_root
        .join(CATALOG_FILES_DIR)
        .join("previews")
        .join(&preview_name);
    let root_legacy = output_root
        .join(LEGACY_CATALOG_FILES_DIR)
        .join("previews")
        .join(&preview_name);

    let root_has_preview = existing_previews.map_or_else(
        || root_unhidden.exists() || root_legacy.exists(),
        |set| set.contains(&preview_name) || root_unhidden.exists() || root_legacy.exists(),
    );

    if root_has_preview {
        if root_unhidden.exists() || !root_legacy.exists() {
            return format!("{CATALOG_FILES_DIR}/previews/{preview_name}");
        }
        return format!("{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}");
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
                let child_unhidden = output_root
                    .join(prefix)
                    .join(CATALOG_FILES_DIR)
                    .join("previews")
                    .join(&preview_name);
                let child_legacy = output_root
                    .join(prefix)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("previews")
                    .join(&preview_name);

                if child_unhidden.exists() {
                    return format!("{prefix}/{CATALOG_FILES_DIR}/previews/{preview_name}");
                }
                if child_legacy.exists() {
                    return format!("{prefix}/{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}");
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
                return format!("{top_sub}/{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}");
            }
            return format!("{top_sub}/{CATALOG_FILES_DIR}/previews/{preview_name}");
        }
    }

    // Default to root catalog files directory
    if !output_root.join(CATALOG_FILES_DIR).exists()
        && output_root.join(LEGACY_CATALOG_FILES_DIR).exists()
    {
        format!("{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}")
    } else {
        format!("{CATALOG_FILES_DIR}/previews/{preview_name}")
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
    // 1. Try reading an existing persistent preview thumbnail if present on disk
    let (preview_name, preview_path) = preview_path_and_name(output_root, &item.original_stem);
    let legacy_preview_path = output_root
        .join(LEGACY_CATALOG_FILES_DIR)
        .join("previews")
        .join(&preview_name);

    let preview_exists = existing_previews.map_or_else(
        || preview_path.exists() || legacy_preview_path.exists(),
        |set| set.contains(&preview_name) || preview_path.exists() || legacy_preview_path.exists(),
    );

    let preview_bytes_opt = if preview_exists {
        if preview_path.exists() {
            fs::read(&preview_path).ok()
        } else if legacy_preview_path.exists() {
            fs::read(&legacy_preview_path).ok()
        } else {
            None
        }
    } else if let Some(sub) = item.subdirectory.as_deref() {
        if !sub.is_empty() && sub != "." {
            let child_target = output_root
                .join(sub)
                .join(CATALOG_FILES_DIR)
                .join("previews")
                .join(&preview_name);
            let child_legacy = output_root
                .join(sub)
                .join(LEGACY_CATALOG_FILES_DIR)
                .join("previews")
                .join(&preview_name);
            if child_target.exists() {
                fs::read(&child_target).ok()
            } else if child_legacy.exists() {
                fs::read(&child_legacy).ok()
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

    // Now convert or downsample image into a compact JPEG byte buffer
    let micro_jpeg_bytes = if let Some(bytes) = raw_image_bytes {
        // If the bytes are already a compact JPEG (under 25KB), check dimension or use directly
        if bytes.len() <= 25 * 1024 {
            if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                if dyn_img.width() <= 320 && dyn_img.height() <= 320 {
                    bytes
                } else {
                    downsample_to_micro_jpeg(&dyn_img)?
                }
            } else {
                bytes
            }
        } else if let Ok(dyn_img) = image::load_from_memory(&bytes) {
            downsample_to_micro_jpeg(&dyn_img)?
        } else {
            return None;
        }
    } else {
        let src_path = candidate_path?;
        if let Ok(dyn_img) = image::open(src_path) {
            downsample_to_micro_jpeg(&dyn_img)?
        } else {
            return None;
        }
    };

    let b64 = encode_base64(&micro_jpeg_bytes);
    Some(format!("data:image/jpeg;base64,{b64}"))
}

fn downsample_to_micro_jpeg(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let thumb = img.thumbnail(300, 300);
    let mut buf = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, 68);
    encoder.encode_image(&thumb).ok()?;
    Some(buf)
}

/// Ensures a persistent web-displayable preview JPEG exists on disk inside
/// `<output_root>/avicull_catalog_files/previews/<original_stem>.jpg`.
///
/// Extracts the embedded JPEG preview from camera RAW files or generates an 800×800
/// thumbnail from companion/web images if no preview currently exists.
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
    let legacy_target_file = output_root
        .join(LEGACY_CATALOG_FILES_DIR)
        .join("previews")
        .join(&preview_name);

    let already_exists = existing_previews.map_or_else(
        || target_file.exists() || legacy_target_file.exists(),
        |set| set.contains(&preview_name) || target_file.exists() || legacy_target_file.exists(),
    );

    if already_exists {
        if target_file.exists() || !legacy_target_file.exists() {
            return Some(format!("{CATALOG_FILES_DIR}/previews/{preview_name}"));
        }
        return Some(format!(
            "{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}"
        ));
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
                let child_target = output_root
                    .join(prefix)
                    .join(CATALOG_FILES_DIR)
                    .join("previews")
                    .join(&preview_name);
                let child_legacy = output_root
                    .join(prefix)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("previews")
                    .join(&preview_name);
                if child_target.exists() {
                    return Some(format!(
                        "{prefix}/{CATALOG_FILES_DIR}/previews/{preview_name}"
                    ));
                }
                if child_legacy.exists() {
                    return Some(format!(
                        "{prefix}/{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}"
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
    let previews_dir = output_root.join(CATALOG_FILES_DIR).join("previews");

    // A. If standalone camera RAW file: extract embedded JPEG preview thumbnail
    if active_primary.exists() {
        if let Ok(raw_bytes) = fs::read(active_primary) {
            if let Some(preview_bytes) = extract_embedded_jpeg_preview(&raw_bytes) {
                if fs::create_dir_all(&previews_dir).is_ok()
                    && fs::write(&target_file, &preview_bytes).is_ok()
                {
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
            if let Ok(img) = image::open(src) {
                let thumb = img.thumbnail(800, 800);
                if fs::create_dir_all(&previews_dir).is_ok() {
                    let mut buf = Vec::new();
                    let mut cursor = std::io::Cursor::new(&mut buf);
                    if thumb
                        .write_to(&mut cursor, image::ImageFormat::Jpeg)
                        .is_ok()
                        && fs::write(&target_file, &buf).is_ok()
                    {
                        generated = true;
                    }
                }
            }
        }
    }

    if generated || target_file.exists() {
        Some(format!("{CATALOG_FILES_DIR}/previews/{preview_name}"))
    } else if legacy_target_file.exists() {
        Some(format!(
            "{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}"
        ))
    } else {
        None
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

    // 4. Standalone camera RAW file: check if precomputed preview already exists on disk
    let (preview_name, target_file) = preview_path_and_name(output_root, &item.original_stem);
    let legacy_target_file = output_root
        .join(LEGACY_CATALOG_FILES_DIR)
        .join("previews")
        .join(&preview_name);

    let preview_exists = existing_previews.map_or_else(
        || target_file.exists() || legacy_target_file.exists(),
        |set| set.contains(&preview_name) || target_file.exists() || legacy_target_file.exists(),
    );

    if preview_exists {
        if target_file.exists() || !legacy_target_file.exists() {
            return format!("{CATALOG_FILES_DIR}/previews/{preview_name}");
        }
        return format!("{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}");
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
                let child_target = output_root
                    .join(prefix)
                    .join(CATALOG_FILES_DIR)
                    .join("previews")
                    .join(&preview_name);
                let child_legacy = output_root
                    .join(prefix)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("previews")
                    .join(&preview_name);
                if child_target.exists() {
                    return format!("{prefix}/{CATALOG_FILES_DIR}/previews/{preview_name}");
                }
                if child_legacy.exists() {
                    return format!("{prefix}/{LEGACY_CATALOG_FILES_DIR}/previews/{preview_name}");
                }
            }
        }
    }

    // If cloud-evicted or non-local, do NOT eagerly read raw bytes
    if !is_local {
        return to_relative_string(active_primary, output_root);
    }

    // Extract embedded JPEG preview thumbnail from camera RAW file
    if active_primary.exists() {
        if let Ok(raw_bytes) = fs::read(active_primary) {
            if let Some(preview_bytes) = extract_embedded_jpeg_preview(&raw_bytes) {
                let previews_dir = output_root.join(CATALOG_FILES_DIR).join("previews");
                if fs::create_dir_all(&previews_dir).is_ok()
                    && fs::write(&target_file, &preview_bytes).is_ok()
                {
                    return format!("{CATALOG_FILES_DIR}/previews/{preview_name}");
                }
            }
        }
    }

    // 5. Fallback relative path (or string representation) for onerror browser fallback
    to_relative_string(active_primary, output_root)
}
