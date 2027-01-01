//! Shared embedded taxonomy search index (11,167+ eBird species + curated multi-taxa).
//!
//! Combines exact, prefix, word-prefix, substring, and trigram fuzzy matching with a fallback
//! to [`crate::organizer::correct::find_species_typo_suggestion`] for probable misspellings.

use crate::location::trigram_similarity;
use crate::organizer::correct::{find_species_typo_suggestion, TaxonomyEntry};
use crate::organizer::sanitize_species_slug;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone)]
struct IndexedTaxon {
    taxon_id: String,
    category: String,
    category_lower: String,
    common_name: String,
    folder_slug: String,
    scientific_name: Option<String>,
    common_norm: String,
    slug_norm: String,
    scientific_norm: Option<String>,
    aliases_norm: Vec<String>,
    words: Vec<String>,
}

/// Ranked taxonomy search match returned by [`TaxonomyIndex::search`].
#[derive(Debug, Clone, PartialEq)]
pub struct TaxonomyMatch {
    /// Stable taxon or motif identifier.
    pub taxon_id: String,
    /// Taxonomic domain or photographic genre category (e.g. `"Bird"`, `"Mammalia"`).
    pub category: String,
    /// Human-readable common name.
    pub common_name: String,
    /// Filesystem-safe folder slug.
    pub folder_slug: String,
    /// Optional scientific binomial name.
    pub scientific_name: Option<String>,
    /// Match score in `[0.0, 1.0]`.
    pub score: f64,
    /// `true` when surfaced via fuzzy / typo-suggestion fallback rather than exact/prefix/substring match.
    pub is_typo_suggestion: bool,
}

/// Cached read-only search index over the embedded eBird bird taxonomy and curated multi-taxa.
#[derive(Debug, Clone)]
pub struct TaxonomyIndex {
    entries: Arc<[IndexedTaxon]>,
    typo_entries: Arc<[TaxonomyEntry]>,
    typo_by_category: Arc<HashMap<String, Vec<TaxonomyEntry>>>,
}

static EMBEDDED_INDEX: OnceLock<TaxonomyIndex> = OnceLock::new();

impl TaxonomyIndex {
    /// Loads (or reuses the cached) embedded eBird taxonomy plus curated multi-taxa entries.
    #[must_use]
    pub fn load_embedded() -> Self {
        EMBEDDED_INDEX.get_or_init(build_embedded_index).clone()
    }

    /// Returns the total number of indexed taxa.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the index contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Searches indexed taxa by common name, slug, scientific name, or alias.
    ///
    /// When no exact, prefix, word-prefix, or substring match is found, falls back to
    /// [`find_species_typo_suggestion`] and trigram fuzzy matching with
    /// `is_typo_suggestion = true`.
    #[must_use]
    pub fn search(
        &self,
        query: &str,
        category_filter: Option<&str>,
        limit: usize,
    ) -> Vec<TaxonomyMatch> {
        if limit == 0 {
            return Vec::new();
        }
        let cat_lower = category_filter
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_lowercase);
        let q_norm = normalize_search_text(query);

        if q_norm.is_empty() {
            return self
                .entries
                .iter()
                .filter(|e| matches_category(e, cat_lower.as_deref()))
                .take(limit)
                .map(|e| to_match(e, 0.0, false))
                .collect();
        }

        let q_tokens: Vec<&str> = q_norm.split_whitespace().collect();
        let mut direct_hits: Vec<TaxonomyMatch> = Vec::new();

        for entry in self.entries.iter() {
            if !matches_category(entry, cat_lower.as_deref()) {
                continue;
            }
            if let Some(score) = score_direct(entry, &q_norm, &q_tokens) {
                direct_hits.push(to_match(entry, score, false));
            }
        }

        if !direct_hits.is_empty() {
            sort_matches(&mut direct_hits);
            direct_hits.truncate(limit);
            return direct_hits;
        }

        let mut fuzzy_hits: Vec<TaxonomyMatch> = Vec::new();
        for entry in self.entries.iter() {
            if !matches_category(entry, cat_lower.as_deref()) {
                continue;
            }
            if let Some(score) = score_fuzzy(entry, &q_norm) {
                fuzzy_hits.push(to_match(entry, score, true));
            }
        }

        // Fallback to precomputed typo-suggestion slice to avoid cloning the taxonomy per keystroke.
        let typo_slice: &[TaxonomyEntry] = match cat_lower.as_deref() {
            Some(cat) => self.typo_by_category.get(cat).map_or(&[], Vec::as_slice),
            None => &self.typo_entries,
        };

        if let Some(suggestion) = find_species_typo_suggestion(query, typo_slice) {
            if let Some(found) = self.entries.iter().find(|e| {
                matches_category(e, cat_lower.as_deref()) && e.folder_slug == suggestion.folder_slug
            }) {
                let mut results = vec![to_match(found, suggestion.similarity, true)];
                sort_matches(&mut fuzzy_hits);
                for hit in fuzzy_hits {
                    if results.len() >= limit {
                        break;
                    }
                    if hit.folder_slug != found.folder_slug || hit.category != found.category {
                        results.push(hit);
                    }
                }
                return results;
            }
        }

        sort_matches(&mut fuzzy_hits);
        fuzzy_hits.truncate(limit);
        fuzzy_hits
    }
}

fn build_embedded_index() -> TaxonomyIndex {
    let mut entries = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    if let Ok(parsed) =
        serde_json::from_str::<Vec<serde_json::Value>>(crate::types::raw_taxonomy_json())
    {
        for obj in parsed {
            let Some(common_name) = obj.get("common_name").and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            let category = obj
                .get("category")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Bird");
            let taxon_id = obj
                .get("taxon_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let folder_slug = obj
                .get("folder_slug")
                .and_then(serde_json::Value::as_str)
                .map_or_else(|| sanitize_species_slug(common_name), str::to_string);
            let scientific_name = obj
                .get("scientific_name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            push_unique(
                &mut entries,
                &mut seen,
                taxon_id,
                category,
                common_name,
                folder_slug,
                scientific_name,
                &[],
            );
        }
    }

    if let Ok(multi) =
        serde_json::from_str::<Vec<serde_json::Value>>(crate::types::CURATED_MULTI_TAXA_JSON)
    {
        for obj in multi {
            let Some(common_name) = obj.get("common_name").and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            let category = obj
                .get("category")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Other");
            let taxon_id = obj
                .get("taxon_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let scientific_name = obj
                .get("scientific_name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let aliases: Vec<String> = obj
                .get("aliases")
                .and_then(serde_json::Value::as_array)
                .map_or_default(|arr| {
                    arr.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                });
            push_unique(
                &mut entries,
                &mut seen,
                taxon_id,
                category,
                common_name,
                sanitize_species_slug(common_name),
                scientific_name,
                &aliases,
            );
        }
    }

    let mut typo_entries: Vec<TaxonomyEntry> = Vec::with_capacity(entries.len());
    let mut typo_by_category: HashMap<String, Vec<TaxonomyEntry>> = HashMap::new();
    for entry in &entries {
        let typo_entry = TaxonomyEntry {
            category: entry.category.clone(),
            common_name: entry.common_name.clone(),
            folder_slug: entry.folder_slug.clone(),
            scientific_name: entry.scientific_name.clone(),
        };
        typo_by_category
            .entry(entry.category_lower.clone())
            .or_default()
            .push(typo_entry.clone());
        typo_entries.push(typo_entry);
    }

    TaxonomyIndex {
        entries: Arc::from(entries),
        typo_entries: Arc::from(typo_entries),
        typo_by_category: Arc::new(typo_by_category),
    }
}

fn is_apostrophe(c: char) -> bool {
    matches!(
        c,
        '\'' | '\u{2018}' | '\u{2019}' | '\u{02BC}' | '`' | '\u{00B4}'
    )
}

fn normalize_search_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for c in raw.chars() {
        if is_apostrophe(c) {
            continue;
        }
        for lower in c.to_lowercase() {
            if lower.is_alphanumeric() {
                if pending_space && !out.is_empty() {
                    out.push(' ');
                }
                pending_space = false;
                out.push(lower);
            } else {
                pending_space = true;
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn push_unique(
    entries: &mut Vec<IndexedTaxon>,
    seen: &mut HashSet<(String, String)>,
    taxon_id: &str,
    category: &str,
    common_name: &str,
    folder_slug: String,
    scientific_name: Option<String>,
    aliases: &[String],
) {
    let category_lower = category.to_lowercase();
    let common_key = normalize_search_text(common_name);
    if !seen.insert((category_lower.clone(), common_key.clone())) {
        return;
    }
    let common_norm = common_key;
    let slug_norm = normalize_search_text(&folder_slug);
    let scientific_norm = scientific_name.as_deref().map(normalize_search_text);
    let aliases_norm: Vec<String> = aliases.iter().map(|a| normalize_search_text(a)).collect();
    let mut words = Vec::new();
    for form in std::iter::once(common_norm.as_str())
        .chain(scientific_norm.as_deref())
        .chain(aliases_norm.iter().map(String::as_str))
    {
        words.extend(form.split_whitespace().map(str::to_string));
    }
    words.sort();
    words.dedup();
    entries.push(IndexedTaxon {
        taxon_id: taxon_id.to_string(),
        category: category.to_string(),
        category_lower,
        common_name: common_name.to_string(),
        folder_slug,
        scientific_name,
        common_norm,
        slug_norm,
        scientific_norm,
        aliases_norm,
        words,
    });
}

fn matches_category(entry: &IndexedTaxon, category_lower: Option<&str>) -> bool {
    category_lower.is_none_or(|c| entry.category_lower == c)
}

fn to_match(entry: &IndexedTaxon, score: f64, is_typo_suggestion: bool) -> TaxonomyMatch {
    TaxonomyMatch {
        taxon_id: entry.taxon_id.clone(),
        category: entry.category.clone(),
        common_name: entry.common_name.clone(),
        folder_slug: entry.folder_slug.clone(),
        scientific_name: entry.scientific_name.clone(),
        score,
        is_typo_suggestion,
    }
}

fn score_direct(entry: &IndexedTaxon, q_norm: &str, q_tokens: &[&str]) -> Option<f64> {
    if entry.common_norm == q_norm
        || entry.slug_norm == q_norm
        || entry.scientific_norm.as_deref() == Some(q_norm)
        || entry.aliases_norm.iter().any(|a| a == q_norm)
    {
        return Some(1.0);
    }
    if entry.common_norm.starts_with(q_norm) {
        return Some(prefix_score(q_norm.len(), entry.common_norm.len()));
    }
    if entry
        .scientific_norm
        .as_deref()
        .is_some_and(|s| s.starts_with(q_norm))
        || entry.aliases_norm.iter().any(|a| a.starts_with(q_norm))
    {
        return Some(0.90);
    }
    if !q_tokens.is_empty() && all_tokens_match_word_prefix(entry, q_tokens) {
        return Some(0.86);
    }
    if entry.common_norm.contains(q_norm)
        || entry
            .scientific_norm
            .as_deref()
            .is_some_and(|s| s.contains(q_norm))
        || entry.aliases_norm.iter().any(|a| a.contains(q_norm))
    {
        return Some(0.75);
    }
    None
}

fn prefix_score(query_len: usize, name_len: usize) -> f64 {
    let ratio = (query_len as f64 / name_len.max(1) as f64).clamp(0.0, 1.0);
    0.92 + ratio * 0.06
}

fn all_tokens_match_word_prefix(entry: &IndexedTaxon, q_tokens: &[&str]) -> bool {
    q_tokens
        .iter()
        .all(|tok| entry.words.iter().any(|w| w.starts_with(tok)))
}

fn score_fuzzy(entry: &IndexedTaxon, q_norm: &str) -> Option<f64> {
    let mut best = trigram_similarity(q_norm, &entry.common_norm);
    best = best.max(trigram_similarity(q_norm, &entry.slug_norm));
    if let Some(ref sci) = entry.scientific_norm {
        best = best.max(trigram_similarity(q_norm, sci));
    }
    for alias in &entry.aliases_norm {
        best = best.max(trigram_similarity(q_norm, alias));
    }
    if best >= 0.45 {
        Some(best * 0.70)
    } else {
        None
    }
}

fn sort_matches(matches: &mut [TaxonomyMatch]) {
    matches.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.common_name.len().cmp(&b.common_name.len()))
            .then_with(|| a.common_name.cmp(&b.common_name))
    });
}
