cmake_minimum_required(VERSION 3.5...3.29)
set(TARGET_NAME fts)
set(EXTENSION_NAME ${TARGET_NAME}_extension)
set(LOADABLE_EXTENSION_NAME ${TARGET_NAME}_loadable_extension)

project(FTSExtension)

set(EXTENSION_BASE_FOLDER "src")
set(FTS_SQL_GENERATED_DIR "${CMAKE_CURRENT_BINARY_DIR}/generated")
set(FTS_SQL_ASSETS
    "SCHEMA_SETUP|crates/core/src/sql/index/schema_setup.sql"
    "ENGLISH_STOPWORDS|crates/core/src/sql/index/english_stopwords.sql"
    "IMPORT_STOPWORDS|crates/core/src/sql/index/import_stopwords.sql"
    "TOKENIZE_MACRO|crates/core/src/sql/index/tokenize_macro.sql"
    "HIGHLIGHT_MACROS|crates/core/src/sql/index/highlight_macros.sql"
    "QUERY_ANALYSIS_CTES|crates/core/src/sql/query/query_analysis_ctes.sql"
    "QUERY_TRAILING_STOPWORD|crates/core/src/sql/query/query_trailing_stopword.sql"
    "ANALYZE_TOKEN_STREAM|crates/core/src/sql/index/analyze_token_stream.sql"
    "ANALYZE_TEXT_MACRO|crates/core/src/sql/index/analyze_text_macro.sql"
    "INDEX_TABLES|crates/core/src/sql/index/index_tables.sql"
    "TOKENIZE_FIELD|crates/core/src/sql/index/tokenize_field.sql"
    "TOKENIZE_POSITIONAL_FIELD|crates/core/src/sql/index/tokenize_positional_field.sql"
    "BUILD_RAW_DICT|crates/core/src/sql/index/build_raw_dict.sql"
    "RAW_DICT_TABLE|crates/core/src/sql/index/raw_dict_table.sql"
    "INDEX_METADATA|crates/core/src/sql/index/index_metadata.sql"
    "LAYERED_SIDECARS|crates/core/src/sql/index/layered_sidecars.sql"
    "FIELD_SCORING_VALIDATION_CTES|crates/core/src/sql/query/field_scoring_validation_ctes.sql"
    "FIELD_SCORING_CONFIG_CTES|crates/core/src/sql/query/field_scoring_config_ctes.sql"
    "FIELD_SCORING_SCORE_CTES|crates/core/src/sql/query/field_scoring_score_ctes.sql"
    "MATCH_BM25|crates/core/src/sql/query/match_bm25.sql"
    "SEARCH_LAYERED_BM25|crates/core/src/sql/query/search_layered_bm25.sql"
    "SEARCH_LAYERED_PATTERN|crates/core/src/sql/query/search_layered_pattern.sql"
    "SEARCH_LAYERED_BM25_DISPATCH|crates/core/src/sql/query/search_layered_bm25_dispatch.sql"
    "MATCH_LAYERED_BM25|crates/core/src/sql/query/match_layered_bm25.sql"
    "SEARCH_LAYERED_BM25_QUERY|crates/core/src/sql/query/search_layered_bm25_query.sql"
    "MATCH_LAYERED_BM25_QUERY|crates/core/src/sql/query/match_layered_bm25_query.sql"
    "INCREMENTAL_INDEX_SETUP|crates/core/src/sql/maintenance/incremental_index_setup.sql"
    "CLUSTERED_INCREMENTAL_INDEX_SETUP|crates/core/src/sql/maintenance/clustered_incremental_index_setup.sql"
    "STATS_DELTA_UPDATE|crates/core/src/sql/maintenance/stats_delta_update.sql"
    "LAYERED_AFFECTED_TERM_IDS|crates/core/src/sql/maintenance/layered_affected_term_ids.sql"
    "LAYERED_INSERT_NEW_TERMS|crates/core/src/sql/maintenance/layered_insert_new_terms.sql"
    "LAYERED_INSERT_DF|crates/core/src/sql/maintenance/layered_insert_df.sql"
    "LAYERED_DELETE_BEFORE_TERMS|crates/core/src/sql/maintenance/layered_delete_before_terms.sql"
    "LAYERED_DELETE_AFTER_DF|crates/core/src/sql/maintenance/layered_delete_after_df.sql"
    "INSERT_DOCS_CTE|crates/core/src/sql/maintenance/insert_docs_cte.sql"
    "INSERT_TOKEN_DOCS_CTE|crates/core/src/sql/maintenance/insert_token_docs_cte.sql"
    "TOKENIZE_INSERTED_FIELD|crates/core/src/sql/maintenance/tokenize_inserted_field.sql"
    "TOKENIZE_INSERTED_POSITIONAL_FIELD|crates/core/src/sql/maintenance/tokenize_inserted_positional_field.sql"
    "LAYERED_INSERT_TOKEN_CTES|crates/core/src/sql/maintenance/layered_insert_token_ctes.sql"
    "INSERT_TRIGGERS|crates/core/src/sql/maintenance/insert_triggers.sql"
    "CLUSTERED_INSERT_TOKEN_CTES|crates/core/src/sql/maintenance/clustered_insert_token_ctes.sql"
    "CLUSTERED_INSERT_TRIGGERS|crates/core/src/sql/maintenance/clustered_insert_triggers.sql"
    "TOKENIZE_DELETED_FIELD|crates/core/src/sql/maintenance/tokenize_deleted_field.sql"
    "DELETE_TOKEN_CTES|crates/core/src/sql/maintenance/delete_token_ctes.sql"
    "DELETE_TRIGGERS|crates/core/src/sql/maintenance/delete_triggers.sql"
    "CLUSTERED_DELETE_TRIGGERS|crates/core/src/sql/maintenance/clustered_delete_triggers.sql"
)
include(cmake/GenerateFTSSQLAssets.cmake)
generate_fts_sql_assets("${FTS_SQL_GENERATED_DIR}" ${FTS_SQL_ASSETS})

set(SNOWBALL_BASE_FOLDER "${CMAKE_CURRENT_SOURCE_DIR}/third_party/snowball")

file(GLOB SNOWBALL_STEMMER_SOURCES CONFIGURE_DEPENDS
     ${SNOWBALL_BASE_FOLDER}/src_c/stem_*.c)

# The extension is written against DuckDB's stable C++ API only: it includes
# duckdb_cpp.hpp (and duckdb_cpp_extension.hpp for its entrypoint) and the
# headers of RE2 and utf8proc, and links the C++ API archive, RE2 and utf8proc.
# It does not depend on the internals of the DuckDB it is built into. It is
# built twice from the same sources: fts_extension, a static archive linked into
# the DuckDB binaries, and fts_loadable_extension (fts.duckdb_extension).
set(EXTENSION_SOURCES
    ${EXTENSION_BASE_FOLDER}/fts_extension.cpp
    ${EXTENSION_BASE_FOLDER}/fts_index_builder.cpp
    ${EXTENSION_BASE_FOLDER}/fts_index_common.cpp
    ${EXTENSION_BASE_FOLDER}/fts_index_maintenance.cpp
    ${EXTENSION_BASE_FOLDER}/fts_indexing.cpp
    ${EXTENSION_BASE_FOLDER}/fts_near.cpp
    ${EXTENSION_BASE_FOLDER}/fts_pattern.cpp
    ${EXTENSION_BASE_FOLDER}/fts_highlight.cpp
    ${EXTENSION_BASE_FOLDER}/fts_sql_template.cpp
    ${EXTENSION_BASE_FOLDER}/fts_tokenizer.cpp
    ${EXTENSION_BASE_FOLDER}/fts_unicode_classifier.cpp
    ${FTS_SQL_ASSETS_SOURCE}
    ${SNOWBALL_BASE_FOLDER}/libstemmer/libstemmer.c
    ${SNOWBALL_BASE_FOLDER}/runtime/api.c
    ${SNOWBALL_BASE_FOLDER}/runtime/utilities.c
    ${SNOWBALL_STEMMER_SOURCES})

set(FTS_INCLUDE_DIRS
    ${CMAKE_CURRENT_LIST_DIR}/${EXTENSION_BASE_FOLDER}/include
    ${FTS_SQL_GENERATED_DIR}
    ${SNOWBALL_BASE_FOLDER}/include
    ${SNOWBALL_BASE_FOLDER}/libstemmer
    ${SNOWBALL_BASE_FOLDER}/runtime
    ${DUCKDB_MODULE_BASE_DIR}/tools/cpp
    ${DUCKDB_MODULE_BASE_DIR}/third_party/re2
    ${DUCKDB_MODULE_BASE_DIR}/third_party/utf8proc/include)

build_static_extension_capi_unstable(${TARGET_NAME} "" ${EXTENSION_SOURCES})
target_include_directories(${EXTENSION_NAME} PRIVATE ${FTS_INCLUDE_DIRS})
target_link_libraries(${EXTENSION_NAME} duckdb_cpp_api duckdb_re2
                      duckdb_utf8proc)

if(EMSCRIPTEN OR WASM_LOADABLE_EXTENSIONS)
  # The wasm side module is linked from the loadable target's own objects, so it
  # compiles the C++ API itself instead of linking its archive
  build_loadable_extension_capi_unstable(
    ${TARGET_NAME} "" ${EXTENSION_SOURCES}
    ${DUCKDB_MODULE_BASE_DIR}/tools/cpp/duckdb_cpp.cpp)
  target_link_libraries(${LOADABLE_EXTENSION_NAME} duckdb_re2 duckdb_utf8proc)
else()
  build_loadable_extension_capi_unstable(${TARGET_NAME} "" ${EXTENSION_SOURCES})
  target_link_libraries(${LOADABLE_EXTENSION_NAME} duckdb_cpp_api_loadable
                        duckdb_re2 duckdb_utf8proc)
endif()
target_compile_definitions(${LOADABLE_EXTENSION_NAME}
                           PRIVATE DUCKDB_CPP_API_LOADABLE)
target_include_directories(${LOADABLE_EXTENSION_NAME}
                           PRIVATE ${FTS_INCLUDE_DIRS})

if(MSVC)
  target_compile_options(${LOADABLE_EXTENSION_NAME} PRIVATE /bigobj)
endif()

install(
  TARGETS ${EXTENSION_NAME}
  EXPORT "${DUCKDB_EXPORT_SET}"
  LIBRARY DESTINATION "${INSTALL_LIB_DIR}"
  ARCHIVE DESTINATION "${INSTALL_LIB_DIR}")
