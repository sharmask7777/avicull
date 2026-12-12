//! # Species Classification & Bayesian Spatio-Temporal Prior Integration
//!
//! This module orchestrates neural species inference, regional checklist caching, and
//! Bayesian posterior calibration:
//!
//! ## Mathematical Bayesian Fusion
//!
//! Neural vision classifiers output raw uncalibrated probabilities $P_{\text{vis}}(s \mid I)$ for candidate
//! avian species $s$ given an image crop $I$. However, species occurrence varies dramatically by geographic
//! location $\ell = (\text{lat}, \text{lon})$ and season/month $t$.
//!
//! We combine visual evidence with location priors using a Bayesian formulation with temperature/prior weighting $\alpha$:
//!
//! $$P_{\text{unnorm}}(s \mid I, \ell, t) = P_{\text{vis}}(s \mid I) \cdot \left[\max(P_{\text{geo}}(s \mid \ell, t), \epsilon)\right]^\alpha$$
//!
//! $$P_{\text{post}}(s \mid I, \ell, t) = \frac{P_{\text{unnorm}}(s \mid I, \ell, t)}{\sum_{s'} P_{\text{unnorm}}(s' \mid I, \ell, t)}$$
//!
//! where:
//! - $\epsilon = 0.01$ provides a nonzero floor so that unprecedented species sightings (e.g. rare vagrants)
//!   are never zeroed out entirely by imperfect local checklists.
//! - $\alpha = \text{geo\_weight} \in [0.0, 2.0]$ controls geographic prior influence ($\alpha = 0.0$ disables priors).
//!
//! ## Regional Checklist Attenuation
//!
//! When a trip or image is mapped to a specific ISO 3166-2 regional checklist code (e.g. `"IN-RJ"` for Rajasthan, India),
//! any biological taxon (bird, mammal, insect, reptile, amphibian) absent from that region's checklist receives a soft
//! $0.05\times$ multiplier, while listed taxa and photographic genres (scenery, architecture, portrait, abstract) keep
//! a neutral $1.0\times$ multiplier. Missing or unrecognized regions are always neutral.

pub mod assets;
pub mod inat_client;
pub mod models;
pub mod posterior;
pub mod region_cache;

pub use crate::types::TaxonPrediction;
pub use assets::{
    load_embedded_regional_checklists, resolve_build_taxonomy_script,
    resolve_build_taxonomy_script_in, resolve_embedded_script_in, resolve_inference_script,
    resolve_inference_script_in, resolve_script_cache_dir_from, sync_regional_checklists,
    EMBEDDED_BUILD_TAXONOMY_SCRIPT, EMBEDDED_INFERENCE_SCRIPT, EMBEDDED_REGIONAL_CHECKLISTS,
    EMBEDDED_REGIONAL_CHECKLISTS_JSON,
};
pub use inat_client::{
    fetch_ebird_region_checklist, fetch_inat_species_names, fetch_url_text, inat_gateway_open,
    inat_gateway_open_with, paginate_inat_species_names, parse_ebird_spplist,
    parse_inat_species_counts, reset_inat_gateway,
};
pub use models::{
    MockSpeciesClassifier, MockSpeciesClassifier as MockTaxonClassifier, OrtSpeciesClassifier,
    TaxonClassifier, TaxonClassifier as SpeciesClassifier,
};
pub use posterior::{
    apply_regional_priors_and_sort, compute_posterior, get_regional_prior_multiplier,
};
pub use region_cache::{
    ensure_region_checklist, ensure_region_checklist_outcome, is_region_cache_fresh,
    is_region_cache_fresh_ensure_static, load_cached_region, load_embedded_taxonomy_records,
    map_scientific_names_to_taxon_ids, merge_region_sources, region_cache_dir, region_cache_path,
    write_region_cache, RegionCacheEntry, RegionRefreshOutcome, RegionRefreshSummary,
    TaxonomyRecord, REGION_CACHE_TTL_SECS, REGION_FETCH_MAX_PER_RUN, REGION_SOURCE_STATIC,
};
