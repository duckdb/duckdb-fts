use std::collections::{BTreeSet, HashSet};

use proptest::prelude::*;

use super::*;
use crate::sql_template::rendered;

pub(super) fn sample_config() -> IndexConfig {
    IndexConfig {
        input_table: TableName {
            catalog: None,
            schema: "main".into(),
            name: "docs".into(),
        },
        input_id: "id".into(),
        input_values: vec!["title".into(), "body".into()],
        stemmer: "porter".into(),
        stopwords: Stopwords::English,
        tokenizer: Tokenizer::Regex,
        ignore: "[^a-z]+".into(),
        strip_accents: true,
        lower: true,
        incremental: false,
        cluster_terms: false,
        layered_search: false,
        structured_queries: false,
    }
}

/// The sample config with every combination of the settings that select templates.
fn all_configs() -> Vec<IndexConfig> {
    let words = TableName {
        catalog: Some("memory".into()),
        schema: "main".into(),
        name: "words".into(),
    };
    let mut configs = Vec::new();
    for flags in 0..32 {
        for stopwords in [Stopwords::None, Stopwords::English, Stopwords::Table(words.clone())] {
            configs.push(IndexConfig {
                stopwords,
                stemmer: if flags & 1 == 0 { "none" } else { "porter" }.into(),
                incremental: flags & 2 != 0,
                cluster_terms: flags & 4 != 0,
                layered_search: flags & 8 != 0,
                structured_queries: flags & 16 != 0,
                ..sample_config()
            });
        }
    }
    configs
}

fn drop_triggers_sql(input_table: &TableName) -> String {
    triggers::drop_triggers(&IndexNames::new(input_table)).into_string()
}

/// The quoted names that follow a phrase in a script without quotes in its names.
fn names_after<'a>(sql: &'a str, phrase: &str) -> Vec<&'a str> {
    let occurrences = sql.split(phrase).skip(1);
    occurrences.map(|rest| rest.split('"').nth(1).unwrap()).collect()
}

fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[test]
fn every_template_renders_in_every_configuration() {
    rendered::take();

    for config in all_configs() {
        for drop_existing_triggers in [false, true] {
            let sql = create_index_sql(&config, drop_existing_triggers)
                .unwrap_or_else(|error| panic!("{}: {config:?}", error.message));
            assert!(!sql.contains("{{") && !sql.contains("}}"), "{config:?}");
        }
    }
    structured_query_macros_sql(&sample_config().input_table).unwrap();

    let templates: BTreeSet<&str> = sql_assets::ALL.iter().map(|template| template.source()).collect();
    assert_eq!(rendered::take(), templates);
}

#[test]
fn every_created_trigger_is_dropped() {
    let drop_script = drop_triggers_sql(&sample_config().input_table);
    let dropped: HashSet<&str> = names_after(&drop_script, "DROP TRIGGER IF EXISTS ")
        .into_iter()
        .collect();
    let mut created = HashSet::new();

    let scripts: Vec<String> = all_configs()
        .iter()
        .map(|config| create_index_sql(config, false).unwrap())
        .collect();
    for script in &scripts {
        created.extend(names_after(script, "CREATE TRIGGER "));
    }

    assert!(created.is_subset(&dropped), "{:?}", created.difference(&dropped));
    let obsolete: Vec<_> = dropped.difference(&created).collect();
    assert_eq!(obsolete, [&"__fts_fts_main_docs_ad_40_stats"]);
}

#[test]
fn triggers_are_dropped_in_a_fixed_order() {
    let insert_steps = [
        "00_docs",
        "10_dict_insert",
        "20_terms",
        "30_dict_df",
        "40_stats",
        "15_term_stats",
        "16_term_stats_by_len",
        "17_term_grams",
        "18_raw_dict",
        "19_term_prefixes",
        "19_raw_term_grams",
        "35_term_stats_df",
        "36_term_stats_by_len_df",
        "37_raw_dict_df",
        "00_docs",
        "10_dict_insert",
        "20_terms_store",
        "30_dict_df",
        "40_stats",
    ];
    let delete_steps = [
        "00_dict_df",
        "10_terms",
        "15_stats",
        "20_docs",
        "30_dict_prune",
        "00_dict_df",
        "10_terms_store",
        "15_stats",
        "20_docs",
        "30_dict_prune",
        "05_raw_dict_df",
        "21_term_prefixes_prune",
        "21_raw_term_grams_prune",
        "22_raw_dict_prune",
        "23_term_stats_df",
        "24_term_stats_by_len_df",
        "25_term_grams_prune",
        "26_term_stats_by_len_prune",
        "27_term_stats_prune",
    ];
    let mut expected = Vec::new();
    for (infix, steps) in [
        ("ai", insert_steps),
        ("au_ins", insert_steps),
        ("ad", delete_steps),
        ("au_del", delete_steps),
    ] {
        expected.extend(steps.map(|step| format!("__fts_fts_main_docs_{infix}_{step}")));
    }
    expected.push("__fts_fts_main_docs_ad_40_stats".to_owned());

    let sql = drop_triggers_sql(&sample_config().input_table);
    assert_eq!(names_after(&sql, "DROP TRIGGER IF EXISTS "), expected);
}

#[test]
fn drop_statements_quote_and_qualify_names() {
    let table = TableName {
        catalog: Some("my.db".into()),
        schema: "s".into(),
        name: "a\"b".into(),
    };
    let sql = drop_triggers_sql(&table);
    assert_eq!(
        sql.lines().next().unwrap(),
        r#"DROP TRIGGER IF EXISTS "__fts_fts_s_a""b_ai_00_docs" ON "my.db"."s"."a""b";"#
    );
    assert!(sql.ends_with(r#""__fts_fts_s_a""b_ad_40_stats" ON "my.db"."s"."a""b";"#));
}

#[test]
fn the_triggers_are_dropped_before_the_index() {
    let table = sample_config().input_table;
    let drop_schema = r#"DROP SCHEMA "fts_main_docs" CASCADE;"#;
    assert_eq!(drop_index_sql(&table, false), drop_schema);
    assert_eq!(
        drop_index_sql(&table, true),
        format!("{}\n{drop_schema}", drop_triggers_sql(&table))
    );
}

#[test]
fn updates_reindex_changed_rows_only() {
    let mut config = sample_config();
    config.incremental = true;
    config.input_values = vec!["Body".into(), "ID".into()];
    let changed = concat!(
        r#"(SELECT "id", "Body" FROM (SELECT "id", encode("id"::VARCHAR), "Body", encode("Body"::VARCHAR) "#,
        r#"FROM fts_old_rows EXCEPT ALL SELECT "id", encode("id"::VARCHAR), "Body", encode("Body"::VARCHAR) "#,
        r#"FROM fts_new_rows))"#
    );
    assert!(create_index_sql(&config, false).unwrap().contains(changed));
}

/// Indexes persist these scripts, so a change here affects existing databases.
#[test]
fn scripts_are_stable() {
    let plain = sample_config();
    let clustered = IndexConfig {
        incremental: true,
        cluster_terms: true,
        stopwords: Stopwords::None,
        ..sample_config()
    };
    let layered = IndexConfig {
        incremental: true,
        cluster_terms: true,
        layered_search: true,
        structured_queries: true,
        ..sample_config()
    };
    let scripts = [
        create_index_sql(&plain, false).unwrap(),
        create_index_sql(&clustered, true).unwrap(),
        create_index_sql(&layered, true).unwrap(),
        structured_query_macros_sql(&plain.input_table).unwrap(),
        drop_triggers_sql(&plain.input_table),
    ];
    let digests = scripts.map(|script| (script.len(), fnv1a(&script)));
    assert_eq!(
        digests,
        [
            (33007, 0xa72c_c90b_9882_fde5),
            (56437, 0xfaf5_9b92_2149_169a),
            (203129, 0x518b_64fc_f0a8_a32f),
            (28688, 0x1606_3ba5_b379_34ed),
            (6358, 0xad88_e72f_23f3_8de1),
        ]
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn any_name_can_be_indexed(schema in any::<String>(), name in any::<String>(), column in any::<String>()) {
        let mut config = sample_config();
        config.input_table.schema = schema;
        config.input_table.name = name;
        config.input_values = vec![column.clone()];
        config.incremental = true;
        config.layered_search = true;

        let sql = create_index_sql(&config, true).unwrap();
        let fields = format!(
            "INSERT INTO {}.fields VALUES (0, {});",
            config.input_table.fts_schema_sql(),
            crate::quote::quote_literal(&column),
        );
        prop_assert!(sql.contains(&fields));
    }
}
