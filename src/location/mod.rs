//! # Location Inference, Gazetteer Matching & Directory Heuristics
//!
//! Provides the submodules responsible for geographic location resolution:
//! - [`coord_parser`]: Parses Google Maps URLs, cardinal degrees, DMS, and signed decimals.
//! - [`gazetteer`]: Fast in-memory spatial index and trigram fuzzy matching for global avian biodiversity hotspots.
//! - [`path_parser`]: Extracts candidate location tokens from folder hierarchies, stripping dates, camera models, and noise words.
//! - [`resolver`]: Coordinates the multi-level cascade from GPS coordinates to directory gazetteers.

pub mod coord_parser;
pub mod gazetteer;
pub mod path_parser;
pub mod resolver;

pub use coord_parser::*;
pub use gazetteer::*;
pub use path_parser::*;
pub use resolver::*;
