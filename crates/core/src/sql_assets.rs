//! The SQL templates, embedded from the files in `sql/`.

use crate::sql_template::Template;

macro_rules! templates {
    ($($name:ident = $path:literal;)*) => {
        $(
            pub(crate) const $name: Template = Template::new(
                concat!("src/sql/", $path),
                include_str!(concat!("sql/", $path)),
            );
        )*

        #[cfg(test)]
        pub(crate) const ALL: &[Template] = &[$($name),*];
    };
}

templates! {
    SCHEMA_SETUP = "index/schema_setup.sql";
    ENGLISH_STOPWORDS = "index/english_stopwords.sql";
    IMPORT_STOPWORDS = "index/import_stopwords.sql";
    TOKENIZE_MACRO = "index/tokenize_macro.sql";
    HIGHLIGHT_MACROS = "index/highlight_macros.sql";
    ANALYZE_TOKEN_STREAM = "index/analyze_token_stream.sql";
    ANALYZE_TEXT_MACRO = "index/analyze_text_macro.sql";
    INDEX_TABLES = "index/index_tables.sql";
    TOKENIZE_FIELD = "index/tokenize_field.sql";
    TOKENIZE_POSITIONAL_FIELD = "index/tokenize_positional_field.sql";
    BUILD_RAW_DICT = "index/build_raw_dict.sql";
    RAW_DICT_TABLE = "index/raw_dict_table.sql";
    INDEX_METADATA = "index/index_metadata.sql";
    LAYERED_SIDECARS = "index/layered_sidecars.sql";

    QUERY_ANALYSIS_CTES = "query/query_analysis_ctes.sql";
    QUERY_TRAILING_STOPWORD = "query/query_trailing_stopword.sql";
    FIELD_SCORING_VALIDATION_CTES = "query/field_scoring_validation_ctes.sql";
    FIELD_SCORING_CONFIG_CTES = "query/field_scoring_config_ctes.sql";
    FIELD_SCORING_SCORE_CTES = "query/field_scoring_score_ctes.sql";
    MATCH_BM25 = "query/match_bm25.sql";
    SEARCH_LAYERED_BM25 = "query/search_layered_bm25.sql";
    SEARCH_LAYERED_PATTERN = "query/search_layered_pattern.sql";
    SEARCH_LAYERED_BM25_DISPATCH = "query/search_layered_bm25_dispatch.sql";
    MATCH_LAYERED_BM25 = "query/match_layered_bm25.sql";
    SEARCH_LAYERED_BM25_QUERY = "query/search_layered_bm25_query.sql";
    MATCH_LAYERED_BM25_QUERY = "query/match_layered_bm25_query.sql";

    INCREMENTAL_INDEX_SETUP = "maintenance/incremental_index_setup.sql";
    CLUSTERED_INCREMENTAL_INDEX_SETUP = "maintenance/clustered_incremental_index_setup.sql";
    STATS_DELTA_UPDATE = "maintenance/stats_delta_update.sql";
    LAYERED_AFFECTED_TERM_IDS = "maintenance/layered_affected_term_ids.sql";
    LAYERED_INSERT_NEW_TERMS = "maintenance/layered_insert_new_terms.sql";
    LAYERED_INSERT_DF = "maintenance/layered_insert_df.sql";
    LAYERED_DELETE_BEFORE_TERMS = "maintenance/layered_delete_before_terms.sql";
    LAYERED_DELETE_AFTER_DF = "maintenance/layered_delete_after_df.sql";
    INSERT_DOCS_CTE = "maintenance/insert_docs_cte.sql";
    INSERT_TOKEN_DOCS_CTE = "maintenance/insert_token_docs_cte.sql";
    TOKENIZE_INSERTED_FIELD = "maintenance/tokenize_inserted_field.sql";
    TOKENIZE_INSERTED_POSITIONAL_FIELD = "maintenance/tokenize_inserted_positional_field.sql";
    LAYERED_INSERT_TOKEN_CTES = "maintenance/layered_insert_token_ctes.sql";
    INSERT_TRIGGERS = "maintenance/insert_triggers.sql";
    CLUSTERED_INSERT_TOKEN_CTES = "maintenance/clustered_insert_token_ctes.sql";
    CLUSTERED_INSERT_TRIGGERS = "maintenance/clustered_insert_triggers.sql";
    TOKENIZE_DELETED_FIELD = "maintenance/tokenize_deleted_field.sql";
    DELETE_TOKEN_CTES = "maintenance/delete_token_ctes.sql";
    DELETE_TRIGGERS = "maintenance/delete_triggers.sql";
    CLUSTERED_DELETE_TRIGGERS = "maintenance/clustered_delete_triggers.sql";
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs, path::Path};

    use super::*;

    #[test]
    fn every_sql_file_is_embedded_once() {
        let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = BTreeSet::new();
        for directory in ["index", "query", "maintenance"] {
            for entry in fs::read_dir(crate_root.join("src/sql").join(directory)).unwrap() {
                let file = entry.unwrap().file_name().into_string().unwrap();
                files.insert(format!("src/sql/{directory}/{file}"));
            }
        }

        let embedded: BTreeSet<String> = ALL.iter().map(|template| template.source().to_owned()).collect();
        assert_eq!(embedded, files);
        assert_eq!(embedded.len(), ALL.len());
    }
}
