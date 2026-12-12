//! # Destination Naming, Slug Sanitization & Extension Splitting
//!
//! Pure functions for constructing destination filenames, splitting compound
//! extensions (e.g., `.CR2.xmp`), sanitizing species slugs, and normalizing
//! taxonomic category aliases.

use crate::scanner::decompose_filename;
use crate::types::RoutingTier;
use std::path::{Path, PathBuf};

/// Splits a filename into its base stem and compound extension.
///
/// Preserves compound sidecar extensions such as `.CR2.xmp` or `.JPG.xmp`
/// so collision suffixes (e.g., `_1`) are inserted before the entire compound
/// extension rather than between `.CR2` and `.xmp`.
///
/// # Arguments
/// * `filename` - The filename (without directory components) to split.
///
/// # Returns
/// A `(stem, remainder)` tuple where `remainder` includes the leading `.` (or
/// is empty if no extension exists).
#[must_use]
pub fn split_stem_and_compound_ext(filename: &str) -> (String, String) {
    if let Some((base_stem, _)) = decompose_filename(filename) {
        let rem = if filename.len() >= base_stem.len() {
            &filename[base_stem.len()..]
        } else {
            ""
        };
        (base_stem, rem.to_string())
    } else if let Some(pos) = filename.find('.') {
        (filename[..pos].to_string(), filename[pos..].to_string())
    } else {
        (filename.to_string(), String::new())
    }
}

/// Returns `true` if `slug` represents an unclassified or sentinel directory/species token.
///
/// # Arguments
/// * `slug` - The species or category slug to inspect.
///
/// # Returns
/// `true` for empty strings, `"Unknown"`, `"Unclassified"`, `"_No_Bird_Detected"`,
/// `"_No_Subject_Detected"`, or `"_Needs_Review"`.
#[must_use]
pub fn is_sentinel_or_unclassified(slug: &str) -> bool {
    let trimmed = slug.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("unknown")
        || trimmed.eq_ignore_ascii_case("unclassified")
        || trimmed.eq_ignore_ascii_case("_no_bird_detected")
        || trimmed.eq_ignore_ascii_case("_no_subject_detected")
        || trimmed.eq_ignore_ascii_case("_needs_review")
}

/// Normalizes plural or legacy category aliases into the canonical singular schema.
///
/// # Arguments
/// * `raw` - Raw category name (e.g., `"Birds"`, `"Mammals"`, `"bird"`).
///
/// # Returns
/// Canonical singular category string (e.g., `"Bird"`, `"Mammalia"`).
#[must_use]
pub fn normalize_category_alias(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("birds") || trimmed.eq_ignore_ascii_case("bird") {
        "Bird"
    } else if trimmed.eq_ignore_ascii_case("mammals") || trimmed.eq_ignore_ascii_case("mammalia") {
        "Mammalia"
    } else if trimmed.eq_ignore_ascii_case("reptiles") || trimmed.eq_ignore_ascii_case("reptilia") {
        "Reptilia"
    } else if trimmed.eq_ignore_ascii_case("amphibians") || trimmed.eq_ignore_ascii_case("amphibia")
    {
        "Amphibia"
    } else if trimmed.eq_ignore_ascii_case("insects") || trimmed.eq_ignore_ascii_case("insecta") {
        "Insecta"
    } else if trimmed.is_empty() {
        "Bird"
    } else {
        trimmed
    }
}

/// Sanitizes species common names into cross-platform directory slugs.
///
/// Replaces spaces with underscores, strips apostrophes, and replaces
/// non-alphanumeric characters (except `-` and `_`) with `_`.
///
/// # Arguments
/// * `name` - Common or scientific name to sanitize.
///
/// # Returns
/// A filesystem-safe slug string.
#[must_use]
pub fn sanitize_species_slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c == '\'' {
            continue;
        }
        if c == ' ' {
            out.push('_');
        } else if c.is_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    out.trim_matches('-').to_string()
}

/// Constructs a formatted destination filename for hierarchy mode.
///
/// Format: `<TripPrefix__><OriginalStem>_<Date>_<Location>_<Confidence:0.2>.<OriginalExt>`.
/// Preserves compound sidecar extensions (e.g. `DSC_4011.JPG.xmp` ->
/// `DSC_4011_2025-01-26_Saul_Kere_0.96.JPG.xmp`).
///
/// # Arguments
/// * `original_filename` - Source filename including extension(s).
/// * `confidence` - Classification confidence score in `[0.0, 1.0]`.
/// * `trip_prefix` - Optional trip folder prefix for cross-trip collision disambiguation.
/// * `capture_date` - Optional formatted capture date (`YYYY-MM-DD`).
/// * `inferred_location` - Optional sanitized location name.
///
/// # Returns
/// Formatted destination filename preserving compound extensions.
#[must_use]
pub fn format_destination_filename(
    original_filename: &str,
    confidence: f32,
    trip_prefix: Option<&str>,
    capture_date: Option<&str>,
    inferred_location: Option<&str>,
) -> String {
    let conf_str = format!("{confidence:.2}");
    let (stem, remainder) = split_stem_and_compound_ext(original_filename);

    let mut tags = Vec::new();
    if let Some(d) = capture_date {
        let trimmed = d.trim();
        if !trimmed.is_empty() {
            tags.push(trimmed);
        }
    }
    if let Some(loc) = inferred_location {
        let trimmed = loc.trim_matches(|c: char| c.is_whitespace() || c == '_');
        if !trimmed.is_empty() {
            tags.push(trimmed);
        }
    }

    let base_stem_with_tags = if tags.is_empty() {
        format!("{stem}_{conf_str}")
    } else {
        let tags_str = tags.join("_");
        format!("{stem}_{tags_str}_{conf_str}")
    };

    let filename = format!("{base_stem_with_tags}{remainder}");

    if let Some(prefix) = trip_prefix {
        format!("{prefix}__{filename}")
    } else {
        filename
    }
}

/// Constructs the destination directory path for an asset in hierarchy mode.
///
/// Hierarchy paths follow the singular multi-taxa schema:
/// - [`RoutingTier::ConfirmedSpecies`] -> `<output_root>/<Category>/<SubjectSlug>`
/// - [`RoutingTier::NeedsReview`] -> `<output_root>/_Needs_Review/<SubjectSlug>`
/// - [`RoutingTier::NoBirdDetected`] -> `<output_root>/_No_Subject_Detected`
///
/// # Arguments
/// * `output_root` - Root hierarchy directory (e.g. `birds_hierarchy`).
/// * `category` - Singular taxonomic or genre category (e.g. `"Bird"`, `"Mammalia"`).
/// * `subject_slug` - Sanitized subject or species directory slug (e.g. `"White_throated_Kingfisher"`).
/// * `routing_tier` - Destination sorting tier ([`RoutingTier`]).
///
/// # Returns
/// A [`PathBuf`] pointing to the target directory.
#[must_use]
pub fn build_output_destination_path(
    output_root: &Path,
    category: &str,
    subject_slug: &str,
    routing_tier: RoutingTier,
) -> PathBuf {
    let cat = normalize_category_alias(category);
    let clean_slug = subject_slug.trim();
    let effective_subject = if let Some(stripped) = clean_slug.strip_prefix(&format!("{cat}_")) {
        stripped
    } else if let Some(stripped) = clean_slug.strip_prefix(&format!("{cat}/")) {
        stripped
    } else if clean_slug.eq_ignore_ascii_case(cat) {
        ""
    } else {
        clean_slug
    };

    match routing_tier {
        RoutingTier::ConfirmedSpecies => {
            if effective_subject.is_empty() {
                output_root.join(cat)
            } else {
                output_root.join(cat).join(effective_subject)
            }
        }
        RoutingTier::NeedsReview => {
            if effective_subject.is_empty() {
                output_root.join("_Needs_Review").join(cat)
            } else {
                output_root.join("_Needs_Review").join(effective_subject)
            }
        }
        RoutingTier::NoBirdDetected => output_root.join("_No_Subject_Detected"),
    }
}
