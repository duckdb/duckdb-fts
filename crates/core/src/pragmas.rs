//! The pragmas that create and drop indexes. Each expands to the SQL that does the work.

use duckdb_neo::{
    DuckDBType, Parameters, Result,
    bind_arguments::BindArguments,
    connection::Context,
    enums::LogicalTypeID,
    error::{DuckDBError, Error},
    extension::Extension,
    logical_type::LogicalType,
    pragma_function::{PragmaFunctionBuilder, PragmaQueryCallbacks, PragmaQueryInput},
    signature::{FunctionDocumentationBuilder, FunctionParameter, FunctionParameterKind, SignatureBuilder},
};

use crate::{
    TableName,
    catalog::{Catalog, Column},
    index_sql::{self, IndexConfig, Stopwords, Tokenizer},
};

const ENGLISH_STOPWORDS: &str = "english";
const NO_STOPWORDS: &str = "none";
const DEFAULT_IGNORE: &str = r#"[0-9!@#$%^&*()_+={}\[\]:;<>,.?~\\/\|''"`-]+"#;

const TEXT_OPTIONS: [&str; 4] = ["stemmer", "tokenizer", "stopwords", "ignore"];
const BOOLEAN_OPTIONS: [&str; 6] = [
    "strip_accents",
    "lower",
    "overwrite",
    "incremental",
    "cluster_terms",
    "layered_search",
];

/// The arguments of a call. A NULL option counts as not given.
struct Arguments<'a> {
    context: &'a Context,
    arguments: &'a BindArguments<'a>,
}

impl Arguments<'_> {
    fn text(&self, index: usize) -> Result<String> {
        self.arguments
            .arg(index)?
            .resolved_value()?
            .flatten()
            .ok_or_else(|| Error::invalid_input("value is NULL"))
    }

    fn text_option(&self, name: &str) -> Result<Option<String>> {
        match self.arguments.arg_by_name(name)? {
            Some(argument) => Ok(argument.resolved_value()?.flatten()),
            None => Ok(None),
        }
    }

    /// Accepts whatever casts to BOOLEAN, e.g. `overwrite = 1`.
    fn boolean_option(&self, name: &str) -> Result<Option<bool>> {
        let value = match self.arguments.arg_by_name(name)? {
            Some(argument) => argument.value()?,
            None => None,
        };
        let Some(value) = value.filter(|value| !matches!(value.is_null(), Ok(true))) else {
            return Ok(None);
        };

        let boolean = bool::logical_type(self.context)?;
        value.cast(self.context, &boolean).map_err(without_error_type)?.get()
    }
}

/// DuckDB names the type of an error that a callback returns, which an error from DuckDB itself already does.
fn without_error_type(mut error: Error) -> Error {
    if let Some(message) = error.message.strip_prefix("Invalid Input Error: ") {
        error.message = message.to_owned();
    }
    error
}

/// Expands a pragma to the SQL that the function returns.
struct Pragma(fn(&Catalog<'_>, &Arguments<'_>) -> Result<String>);

impl PragmaQueryCallbacks for Pragma {
    fn query(&self, context: &Context, input: PragmaQueryInput<'_>) -> Result<String> {
        let arguments = Arguments {
            context,
            arguments: input.arguments(),
        };
        context.with_connection_in_transaction(|connection| self.0(&Catalog::new(connection), &arguments))
    }
}

/// The named arguments of `create_fts_index`, with their defaults filled in.
struct IndexOptions {
    stemmer: String,
    tokenizer: Tokenizer,
    stopwords: String,
    ignore: String,
    strip_accents: bool,
    lower: bool,
    overwrite: bool,
    incremental: bool,
    cluster_terms: bool,
    layered_search: bool,
}

impl IndexOptions {
    fn new(arguments: &Arguments<'_>) -> Result<Self> {
        let text = |name: &str, default: &str| {
            let value = arguments.text_option(name)?;
            Ok::<_, Error>(value.unwrap_or_else(|| default.to_owned()))
        };
        let boolean = |name: &str| Ok::<_, Error>(arguments.boolean_option(name)?.unwrap_or(false));

        let tokenizer = match arguments.text_option("tokenizer")? {
            Some(name) => name.parse()?,
            None => Tokenizer::Regex,
        };
        let strip_accents = arguments.boolean_option("strip_accents")?;
        if tokenizer == Tokenizer::OpenSearchStandard && strip_accents == Some(true) {
            return Err(Error::invalid_input(
                "strip_accents=true is not supported with tokenizer 'opensearch_standard'. OpenSearch's standard \
                 analyzer lowercases tokens but does not strip accents; use strip_accents=false.",
            ));
        }

        let layered_search = boolean("layered_search")?;
        Ok(Self {
            stemmer: text("stemmer", "porter")?,
            tokenizer,
            stopwords: text("stopwords", ENGLISH_STOPWORDS)?,
            ignore: text("ignore", DEFAULT_IGNORE)?,
            strip_accents: strip_accents.unwrap_or(tokenizer == Tokenizer::Regex),
            lower: arguments.boolean_option("lower")?.unwrap_or(true),
            overwrite: boolean("overwrite")?,
            incremental: boolean("incremental")?,
            cluster_terms: boolean("cluster_terms")? || layered_search,
            layered_search,
        })
    }
}

fn create_index(catalog: &Catalog<'_>, arguments: &Arguments<'_>) -> Result<String> {
    let table = resolve_table(catalog, &arguments.text(0)?)?;
    let options = IndexOptions::new(arguments)?;
    let stopwords = match options.stopwords.as_str() {
        ENGLISH_STOPWORDS => Stopwords::English,
        NO_STOPWORDS => Stopwords::None,
        name => Stopwords::Table(resolve_table(catalog, name)?),
    };

    if !options.overwrite && catalog.index_exists(&table)? {
        return Err(catalog_error(format!(
            "a FTS index already exists on table '{}'. Supply 'overwrite=1' to overwrite, or drop the existing index \
             with 'PRAGMA drop_fts_index()' before creating a new one.",
            display_name(&table)
        )));
    }

    let columns = TableColumns {
        table: &table,
        columns: catalog.columns(&table)?,
    };
    let input_id = arguments.text(1)?;
    let id_not_null = columns.find(&input_id)?.not_null;
    let input_values = indexed_columns(&columns, arguments)?;

    let supports_triggers = catalog.supports_triggers(table.catalog.as_deref())?;
    if options.incremental {
        check_incremental(supports_triggers, id_not_null)?;
    }

    let config = IndexConfig {
        input_table: table,
        input_id,
        input_values,
        stemmer: options.stemmer,
        stopwords,
        tokenizer: options.tokenizer,
        ignore: options.ignore,
        strip_accents: options.strip_accents,
        lower: options.lower,
        incremental: options.incremental,
        cluster_terms: options.cluster_terms,
        layered_search: options.layered_search,
        structured_queries: catalog.json_is_loaded()?,
    };
    index_sql::create_index_sql(&config, supports_triggers)
}

fn check_incremental(supports_triggers: bool, id_not_null: bool) -> Result<()> {
    if !supports_triggers {
        return Err(Error::invalid_input(
            "incremental FTS indexes require trigger support. Persistent DuckDB databases must use storage version \
             v2.0.0 or higher; reattach/create the database with STORAGE_VERSION 'v2.0.0', or omit incremental=true to \
             create a rebuild-only FTS index.",
        ));
    }
    if !id_not_null {
        return Err(Error::invalid_input(
            "incremental FTS indexes require the document id column to be NOT NULL",
        ));
    }
    Ok(())
}

/// The columns to index, in the order given; `*` stands for every VARCHAR column and ends the list.
fn indexed_columns(columns: &TableColumns<'_>, arguments: &Arguments<'_>) -> Result<Vec<String>> {
    let counts = arguments.arguments.counts()?;
    let first = counts.positional_fixed;

    let mut names = Vec::with_capacity(counts.positional_variadic);
    for index in first..first + counts.positional_variadic {
        let name = arguments.text(index)?;
        if name == "*" {
            names = columns.text_columns();
            break;
        }
        columns.find(&name)?;
        names.push(name);
    }

    if names.is_empty() {
        return Err(Error::invalid_input(
            "at least one column must be supplied for indexing!",
        ));
    }
    Ok(names)
}

struct TableColumns<'t> {
    table: &'t TableName,
    columns: Vec<Column>,
}

impl TableColumns<'_> {
    fn find(&self, name: &str) -> Result<&Column> {
        self.columns
            .iter()
            .find(|column| column.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                catalog_error(format!(
                    "Table '{}' does not have a column named '{name}'!",
                    display_name(self.table)
                ))
            })
    }

    fn text_columns(&self) -> Vec<String> {
        self.columns
            .iter()
            .filter(|column| column.logical_type == "VARCHAR")
            .map(|column| column.name.clone())
            .collect()
    }
}

fn drop_index(catalog: &Catalog<'_>, arguments: &Arguments<'_>) -> Result<String> {
    let table = catalog.resolve(&arguments.text(0)?)?;
    require_index(catalog, &table)?;

    let drop_schema = format!("DROP SCHEMA {} CASCADE;", table.quoted_fts_schema());
    if catalog.table_exists(&table)? && catalog.supports_triggers(table.catalog.as_deref())? {
        Ok(format!("{}\n{drop_schema}", index_sql::drop_triggers_sql(&table)))
    } else {
        Ok(drop_schema)
    }
}

fn create_boolean_query_macros(catalog: &Catalog<'_>, arguments: &Arguments<'_>) -> Result<String> {
    if !catalog.json_is_loaded()? {
        return Err(Error::invalid_input(
            "create_fts_boolean_query_macros requires the json extension to be loaded first",
        ));
    }

    let table = catalog.resolve(&arguments.text(0)?)?;
    require_index(catalog, &table)?;

    let in_index = |name: &str| TableName {
        catalog: table.catalog.clone(),
        schema: table.fts_schema_name(),
        name: name.to_owned(),
    };
    if !catalog.table_exists(&in_index("term_stats"))? {
        return Err(Error::invalid_input(
            "create_fts_boolean_query_macros requires an FTS index created with layered_search=true",
        ));
    }
    if !catalog.table_exists(&in_index("raw_term_grams"))?
        || !catalog.table_macro_exists(&in_index("__search_layered_bm25_non_pattern"))?
    {
        return Err(Error::invalid_input(
            "create_fts_boolean_query_macros requires an FTS index using the current layered index format; drop and \
             recreate the index with layered_search=true",
        ));
    }
    index_sql::structured_query_macros_sql(&table)
}

fn resolve_table(catalog: &Catalog<'_>, text: &str) -> Result<TableName> {
    let table = catalog.resolve(text)?;
    if catalog.table_exists(&table)? {
        Ok(table)
    } else {
        Err(catalog_error(format!(
            "Table with name {} does not exist!",
            display_name(&table)
        )))
    }
}

fn require_index(catalog: &Catalog<'_>, table: &TableName) -> Result<()> {
    if catalog.index_exists(table)? {
        Ok(())
    } else {
        Err(catalog_error(format!(
            "a FTS index does not exist on table '{}'. Create one with 'PRAGMA create_fts_index()'.",
            display_name(table)
        )))
    }
}

fn display_name(table: &TableName) -> String {
    format!("{}.{}", table.schema, table.name)
}

fn catalog_error(message: String) -> Error {
    Error {
        code: DuckDBError::DatabaseCatalog,
        message,
    }
}

fn documentation(description: &str, example: &str) -> FunctionDocumentationBuilder {
    FunctionDocumentationBuilder::new()
        .description(description)
        .add_example("", example)
}

fn create_index_signature(extension: &Extension) -> Result<SignatureBuilder> {
    let mut signature = SignatureBuilder::new()
        .param(FunctionParameter::new::<String>("input_table"))
        .param(FunctionParameter::new::<String>("input_id"))
        .param(FunctionParameter::vararg::<String>("input_values"))
        .documentation(documentation(
            "Create a full-text search index on columns of a table.",
            "PRAGMA create_fts_index('documents', 'id', 'title', 'body')",
        ));

    for name in TEXT_OPTIONS {
        signature =
            signature.param(FunctionParameter::with_default(name, None::<String>).kind(FunctionParameterKind::Named));
    }
    for name in BOOLEAN_OPTIONS {
        let any = LogicalType::create_from_id(extension, LogicalTypeID::Any, Parameters::None)?;
        signature = signature.param(
            FunctionParameter::with_type(name, any)
                .default_value(None::<bool>)
                .kind(FunctionParameterKind::Named),
        );
    }
    Ok(signature)
}

pub fn register(extension: &Extension) -> Result<()> {
    PragmaFunctionBuilder::query(
        "create_fts_index",
        create_index_signature(extension)?,
        Pragma(create_index),
    )
    .register(extension)?;

    let on_table = |documentation| {
        SignatureBuilder::new()
            .param(FunctionParameter::new::<String>("input_table"))
            .documentation(documentation)
    };
    let drop_documentation = documentation(
        "Drop the full-text search index of a table.",
        "PRAGMA drop_fts_index('documents')",
    );
    PragmaFunctionBuilder::query("drop_fts_index", on_table(drop_documentation), Pragma(drop_index))
        .register(extension)?;

    let macros_documentation = documentation(
        "Add the structured query macros, which need the json extension, to a layered index.",
        "PRAGMA create_fts_boolean_query_macros('documents')",
    );
    PragmaFunctionBuilder::query(
        "create_fts_boolean_query_macros",
        on_table(macros_documentation),
        Pragma(create_boolean_query_macros),
    )
    .register(extension)
}
