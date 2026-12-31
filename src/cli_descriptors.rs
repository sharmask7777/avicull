//! `clap`-derived command descriptors and shell-quoted CLI preview formatting.
//!
//! Covers all 15 non-deferred `avicull` CLI subcommands (`mount` and `unmount` are explicitly
//! deferred under `#115`; `update` is surfaced check-only under `#116`). Default values, long
//! flag names, requiredness, possible values, and help strings are derived directly from
//! [`Cli::command()`] wherever available so desktop command palettes never drift from the CLI.

use crate::cli::Cli;
use clap::{Arg, ArgAction, Command, CommandFactory};
use std::collections::BTreeMap;

/// Subcommands intentionally omitted from the desktop command palette, paired with tracking issue.
pub const DEFERRED_SUBCOMMANDS: &[(&str, &str)] = &[("mount", "#115"), ("unmount", "#115")];

/// Identifier for every active (non-deferred) `avicull` CLI subcommand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CommandId {
    Scan,
    Organize,
    OrganizeAll,
    Reclassify,
    RenderCatalog,
    Correct,
    Location,
    Relink,
    Clean,
    Report,
    CompactPreviews,
    Models,
    Update,
    CreateMockDataset,
    Help,
}

impl CommandId {
    /// All active command identifiers in display order.
    pub const ALL: &'static [Self] = &[
        Self::Scan,
        Self::Organize,
        Self::OrganizeAll,
        Self::Reclassify,
        Self::RenderCatalog,
        Self::Correct,
        Self::Location,
        Self::Relink,
        Self::Clean,
        Self::Report,
        Self::CompactPreviews,
        Self::Models,
        Self::Update,
        Self::CreateMockDataset,
        Self::Help,
    ];

    /// Exact `clap` subcommand name.
    #[must_use]
    pub const fn cli_name(self) -> &'static str {
        match self {
            Self::Scan => "scan",
            Self::Organize => "organize",
            Self::OrganizeAll => "organize-all",
            Self::Reclassify => "reclassify",
            Self::RenderCatalog => "render-catalog",
            Self::Correct => "correct",
            Self::Location => "location",
            Self::Relink => "relink",
            Self::Clean => "clean",
            Self::Report => "report",
            Self::CompactPreviews => "compact-previews",
            Self::Models => "models",
            Self::Update => "update",
            Self::CreateMockDataset => "create-mock-dataset",
            Self::Help => "help",
        }
    }
}

/// Functional grouping for organizing commands in desktop UI navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandGroup {
    Inspect,
    Organize,
    Curate,
    Maintenance,
}

/// Plain-English safety classification indicating how a command interacts with disk state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyBadge {
    /// Never modifies photos, manifests, or catalogs.
    ReadOnly,
    /// Writes only generated catalog/preview artifacts; source photos stay untouched.
    CatalogOnly,
    /// Modifies manifest or hardlink/rename output with SQLite journaling or rollback support.
    Reversible,
}

/// UI input control hint for a CLI field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Path,
    Directory,
    Bool,
    Number,
    Choice(Vec<String>),
}

/// Metadata describing a single `clap` flag or positional argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDescriptor {
    /// Argument identifier (matches clap `Arg::get_id()`).
    pub key: String,
    /// Human-friendly display label.
    pub label: String,
    /// Long CLI flag including `--` prefix, or `None` for positional arguments.
    pub long_flag: Option<String>,
    /// Whether clap requires this argument.
    pub required: bool,
    /// Default value reported by clap, if any.
    pub default_value: Option<String>,
    /// Plain-English help description.
    pub help: String,
    /// Suggested UI input widget kind.
    pub kind: FieldKind,
}

/// Full UI descriptor for an active `avicull` CLI subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDescriptor {
    /// Stable command identifier.
    pub id: CommandId,
    /// Exact clap subcommand name.
    pub cli_name: &'static str,
    /// Short display title.
    pub title: &'static str,
    /// Plain-English description of what the command does.
    pub description: &'static str,
    /// Navigation group.
    pub group: CommandGroup,
    /// Safety classification badge.
    pub safety: SafetyBadge,
    /// `true` when the desktop UI restricts this command to check-only execution (e.g. `update --check`).
    pub check_only: bool,
    /// Ordered field descriptors derived from clap.
    pub fields: Vec<FieldDescriptor>,
}

struct CommandMeta {
    id: CommandId,
    title: &'static str,
    description: &'static str,
    group: CommandGroup,
    safety: SafetyBadge,
    check_only: bool,
}

const COMMAND_META: &[CommandMeta] = &[
    CommandMeta {
        id: CommandId::Scan,
        title: "Scan Archive",
        description: "Inspect folders, verify APFS hardlink compatibility, group RAW/JPEG/sidecar bundles, and check location resolution without changing files.",
        group: CommandGroup::Inspect,
        safety: SafetyBadge::ReadOnly,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Organize,
        title: "Organize Folder",
        description: "Run bird detection, species classification, burst consensus, and build the catalog or hard-linked species tree.",
        group: CommandGroup::Organize,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::OrganizeAll,
        title: "Organize All Subfolders",
        description: "Sequentially organize immediate trip subfolders into independent catalogs and roll them up into a parent catalog.",
        group: CommandGroup::Organize,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Reclassify,
        title: "Reclassify",
        description: "Re-score species assignments and geographic priors from stored embeddings (fast) or re-run neural inference (forced).",
        group: CommandGroup::Organize,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::RenderCatalog,
        title: "Render Catalog",
        description: "Regenerate the standalone HTML catalog view directly from manifest.sqlite without scanning photos or running ML.",
        group: CommandGroup::Organize,
        safety: SafetyBadge::CatalogOnly,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Correct,
        title: "Correct Species",
        description: "Override or validate the classification for a photo bundle (and optionally its burst) in SQLite and on disk.",
        group: CommandGroup::Curate,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Location,
        title: "Set Location",
        description: "Assign GPS coordinates or a gazetteer place name to a directory or specific photo bundle.",
        group: CommandGroup::Curate,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Relink,
        title: "Relink Hardlinks",
        description: "Rebuild hard-linked output folders from cached SQLite predictions without re-running ML inference.",
        group: CommandGroup::Maintenance,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Clean,
        title: "Clean Run",
        description: "Roll back generated hard links or journaled in-place renames for a recorded run while leaving source photos safe.",
        group: CommandGroup::Maintenance,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Report,
        title: "Export Report",
        description: "Export a JSON, CSV, or table summary of species counts and items needing review.",
        group: CommandGroup::Inspect,
        safety: SafetyBadge::ReadOnly,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::CompactPreviews,
        title: "Compact Previews",
        description: "Convert legacy JPEG previews to compact 800px WebP files without running ML inference or modifying SQLite.",
        group: CommandGroup::Organize,
        safety: SafetyBadge::CatalogOnly,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Models,
        title: "Manage Models",
        description: "Inspect status or update the local eBird taxonomy and AI model cache.",
        group: CommandGroup::Inspect,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Update,
        title: "Check for Updates",
        description: "Check whether a newer avicull release is available (check-only in the desktop app; #116).",
        group: CommandGroup::Maintenance,
        safety: SafetyBadge::ReadOnly,
        check_only: true,
    },
    CommandMeta {
        id: CommandId::CreateMockDataset,
        title: "Create Mock Dataset",
        description: "Build a minimal uncommitted local test dataset from a sample photo directory.",
        group: CommandGroup::Maintenance,
        safety: SafetyBadge::Reversible,
        check_only: false,
    },
    CommandMeta {
        id: CommandId::Help,
        title: "Help Topics",
        description: "Display built-in quickstart guides, invariants, workflow manuals, and CLI reference.",
        group: CommandGroup::Inspect,
        safety: SafetyBadge::ReadOnly,
        check_only: false,
    },
];

/// Builds descriptors for all 15 active CLI subcommands by introspecting [`Cli::command()`].
#[must_use]
pub fn all_command_descriptors() -> Vec<CommandDescriptor> {
    let root_cmd = Cli::command();
    COMMAND_META
        .iter()
        .map(|meta| {
            let subcmd = root_cmd
                .get_subcommands()
                .find(|s| s.get_name() == meta.id.cli_name());
            let fields = subcmd.map_or_else(Vec::new, extract_fields);
            CommandDescriptor {
                id: meta.id,
                cli_name: meta.id.cli_name(),
                title: meta.title,
                description: meta.description,
                group: meta.group,
                safety: meta.safety,
                check_only: meta.check_only,
                fields,
            }
        })
        .collect()
}

/// Formats a shell-quoted `avicull <subcommand> ...` command preview string for `id`.
///
/// Keys in `values` match [`FieldDescriptor::key`] (e.g. `"input"`, `"min_confidence"`,
/// `"propagate_burst"`). For [`CommandId::Update`], `--check` is emitted by default unless
/// explicitly set to `"false"` (`#116`).
#[must_use]
pub fn format_cli_preview(id: CommandId, values: &BTreeMap<String, String>) -> String {
    let mut parts = vec!["avicull".to_string(), id.cli_name().to_string()];
    let root_cmd = Cli::command();
    let Some(subcmd) = root_cmd
        .get_subcommands()
        .find(|s| s.get_name() == id.cli_name())
    else {
        return parts.join(" ");
    };

    let check_only = COMMAND_META
        .iter()
        .find(|m| m.id == id)
        .is_some_and(|m| m.check_only);
    let mut positionals = Vec::new();
    for arg in subcmd.get_arguments() {
        let key = arg.get_id().as_str();
        if matches!(key, "help" | "version") {
            continue;
        }
        let is_bool = matches!(arg.get_action(), ArgAction::SetTrue | ArgAction::SetFalse);
        let value_opt = values.get(key).map(String::as_str);

        if let Some(long) = arg.get_long() {
            if is_bool {
                let enabled = if check_only && key == "check" {
                    true
                } else {
                    value_opt.is_some_and(is_truthy)
                };
                if enabled {
                    parts.push(format!("--{long}"));
                }
            } else if let Some(val) = value_opt.filter(|v| !v.is_empty()) {
                if val.starts_with('-') {
                    parts.push(format!("--{long}={}", shell_quote(val)));
                } else {
                    parts.push(format!("--{long}"));
                    parts.push(shell_quote(val));
                }
            }
        } else if let Some(val) = value_opt.filter(|v| !v.is_empty()) {
            positionals.push(shell_quote(val));
        }
    }

    parts.extend(positionals);
    parts.join(" ")
}

fn extract_fields(subcmd: &Command) -> Vec<FieldDescriptor> {
    subcmd
        .get_arguments()
        .filter(|arg| !matches!(arg.get_id().as_str(), "help" | "version"))
        .map(build_field_descriptor)
        .collect()
}

fn build_field_descriptor(arg: &Arg) -> FieldDescriptor {
    let key = arg.get_id().as_str().to_string();
    let label = humanize_key(&key);
    let long_flag = arg.get_long().map(|l| format!("--{l}"));
    let required = arg.is_required_set();
    let default_value = arg
        .get_default_values()
        .first()
        .and_then(|v| v.to_str())
        .map(str::to_string);
    let help = arg
        .get_help()
        .map(|h| h.to_string().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Value for {label}."));
    let kind = infer_field_kind(arg, &key);

    FieldDescriptor {
        key,
        label,
        long_flag,
        required,
        default_value,
        help,
        kind,
    }
}

fn infer_field_kind(arg: &Arg, key: &str) -> FieldKind {
    if matches!(arg.get_action(), ArgAction::SetTrue | ArgAction::SetFalse) {
        return FieldKind::Bool;
    }
    let possible: Vec<String> = arg
        .get_possible_values()
        .iter()
        .filter(|v| !v.is_hide_set())
        .map(|v| v.get_name().to_string())
        .collect();
    if !possible.is_empty() {
        return FieldKind::Choice(possible);
    }
    match key {
        "input" | "output" | "dir" | "cache_dir" | "models_dir" | "source" | "target" => {
            FieldKind::Directory
        }
        "db" | "output_file" | "locations_file" | "manifest" => FieldKind::Path,
        "min_confidence" | "min_detect" | "geo_prior_weight" | "default_lat" | "default_lon"
        | "burst_window_ms" | "threads" => FieldKind::Number,
        _ => FieldKind::Text,
    }
}

fn humanize_key(key: &str) -> String {
    key.split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = first.to_uppercase().to_string();
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

fn shell_quote(value: &str) -> String {
    let safe = !value.is_empty()
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_' | b':' | b'+' | b'=')
        });
    if safe {
        return value.to_string();
    }
    let escaped = value.replace('\'', "'\\''");
    format!("'{escaped}'")
}
