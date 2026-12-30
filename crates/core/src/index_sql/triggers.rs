//! The triggers that keep an index up to date, and their names.

use super::names::IndexNames;
use crate::{
    sql_assets,
    sql_template::{Sql, Template},
};

/// One round of index maintenance. An UPDATE removes the old rows in one phase and then indexes
/// the new ones in another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TriggerPhase {
    Insert,
    Delete,
    UpdateDelete,
    UpdateInsert,
}

/// Whether a phase adds documents to the index or removes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PhaseAction {
    Index,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TriggerEvent {
    Insert,
    Delete,
    Update,
}

impl TriggerPhase {
    pub(super) const ALL: [Self; 4] = [Self::Insert, Self::Delete, Self::UpdateDelete, Self::UpdateInsert];

    pub(super) fn action(self) -> PhaseAction {
        match self {
            Self::Insert | Self::UpdateInsert => PhaseAction::Index,
            Self::Delete | Self::UpdateDelete => PhaseAction::Remove,
        }
    }

    pub(super) fn event(self) -> TriggerEvent {
        match self {
            Self::Insert => TriggerEvent::Insert,
            Self::Delete => TriggerEvent::Delete,
            Self::UpdateDelete | Self::UpdateInsert => TriggerEvent::Update,
        }
    }

    /// DuckDB fires the triggers of an event in name order, so `au_del` runs before `au_ins`.
    fn name_infix(self) -> &'static str {
        match self {
            Self::Insert => "ai",
            Self::Delete => "ad",
            Self::UpdateDelete => "au_del",
            Self::UpdateInsert => "au_ins",
        }
    }

    pub(super) fn trigger_name(self, names: &IndexNames, step: &str) -> Sql {
        names.object(&format!("{}_{step}", self.name_infix()))
    }
}

impl TriggerEvent {
    pub(super) fn sql(self) -> Sql {
        Sql::trusted(match self {
            Self::Insert => "INSERT",
            Self::Delete => "DELETE",
            Self::Update => "UPDATE",
        })
    }

    pub(super) fn transition_tables(self) -> Sql {
        Sql::trusted(match self {
            Self::Insert => "NEW TABLE AS fts_new_rows",
            Self::Delete => "OLD TABLE AS fts_old_rows",
            Self::Update => "OLD TABLE AS fts_old_rows NEW TABLE AS fts_new_rows",
        })
    }
}

/// A template that creates triggers, and the step each of them performs. A step is the end of the
/// trigger name, starting with its order in the phase, and `trigger_<step>` is its placeholder.
pub(super) struct TriggerGroup {
    pub(super) template: Template,
    pub(super) steps: &'static [&'static str],
}

pub(super) const INSERT: TriggerGroup = TriggerGroup {
    template: sql_assets::INSERT_TRIGGERS,
    steps: &["00_docs", "10_dict_insert", "20_terms", "30_dict_df", "40_stats"],
};

pub(super) const LAYERED_INSERT_NEW_TERMS: TriggerGroup = TriggerGroup {
    template: sql_assets::LAYERED_INSERT_NEW_TERMS,
    steps: &[
        "15_term_stats",
        "16_term_stats_by_len",
        "17_term_grams",
        "18_raw_dict",
        "19_term_prefixes",
        "19_raw_term_grams",
    ],
};

pub(super) const LAYERED_INSERT_DF: TriggerGroup = TriggerGroup {
    template: sql_assets::LAYERED_INSERT_DF,
    steps: &["35_term_stats_df", "36_term_stats_by_len_df", "37_raw_dict_df"],
};

pub(super) const CLUSTERED_INSERT: TriggerGroup = TriggerGroup {
    template: sql_assets::CLUSTERED_INSERT_TRIGGERS,
    steps: &["00_docs", "10_dict_insert", "20_terms_store", "30_dict_df", "40_stats"],
};

pub(super) const DELETE: TriggerGroup = TriggerGroup {
    template: sql_assets::DELETE_TRIGGERS,
    steps: &["00_dict_df", "10_terms", "15_stats", "20_docs", "30_dict_prune"],
};

pub(super) const CLUSTERED_DELETE: TriggerGroup = TriggerGroup {
    template: sql_assets::CLUSTERED_DELETE_TRIGGERS,
    steps: &["00_dict_df", "10_terms_store", "15_stats", "20_docs", "30_dict_prune"],
};

pub(super) const LAYERED_DELETE_BEFORE_TERMS: TriggerGroup = TriggerGroup {
    template: sql_assets::LAYERED_DELETE_BEFORE_TERMS,
    steps: &["05_raw_dict_df"],
};

pub(super) const LAYERED_DELETE_AFTER_DF: TriggerGroup = TriggerGroup {
    template: sql_assets::LAYERED_DELETE_AFTER_DF,
    steps: &[
        "21_term_prefixes_prune",
        "21_raw_term_grams_prune",
        "22_raw_dict_prune",
        "23_term_stats_df",
        "24_term_stats_by_len_df",
        "25_term_grams_prune",
        "26_term_stats_by_len_prune",
        "27_term_stats_prune",
    ],
};

const INDEX_GROUPS: [&TriggerGroup; 4] = [
    &INSERT,
    &LAYERED_INSERT_NEW_TERMS,
    &LAYERED_INSERT_DF,
    &CLUSTERED_INSERT,
];

const REMOVE_GROUPS: [&TriggerGroup; 4] = [
    &DELETE,
    &CLUSTERED_DELETE,
    &LAYERED_DELETE_BEFORE_TERMS,
    &LAYERED_DELETE_AFTER_DF,
];

/// Indexes created before delta statistics have a delete trigger with this step.
const LEGACY_DELETE_STATS_STEP: &str = "40_stats";

/// Drops the triggers of every kind of index, because the kind of the existing one is not known.
pub(super) fn drop_triggers(names: &IndexNames) -> Sql {
    let phases = [
        (TriggerPhase::Insert, INDEX_GROUPS),
        (TriggerPhase::UpdateInsert, INDEX_GROUPS),
        (TriggerPhase::Delete, REMOVE_GROUPS),
        (TriggerPhase::UpdateDelete, REMOVE_GROUPS),
    ];
    let steps = phases.into_iter().flat_map(|(phase, groups)| {
        let steps = groups.into_iter().flat_map(|group| group.steps);
        steps.map(move |step| (phase, *step))
    });

    let statements: Vec<Sql> = steps
        .chain([(TriggerPhase::Delete, LEGACY_DELETE_STATS_STEP)])
        .map(|(phase, step)| {
            let trigger = phase.trigger_name(names, step);
            Sql::trusted(format!("DROP TRIGGER IF EXISTS {trigger} ON {};", names.input_table))
        })
        .collect();
    Sql::join(&statements, "\n")
}
