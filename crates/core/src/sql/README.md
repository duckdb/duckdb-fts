# Embedded FTS SQL

The SQL files in this directory are the source of truth for generated FTS
schemas and macros. They are grouped by initial index construction, query
macros, and incremental maintenance. `sql_assets.rs` lists every file
explicitly; adding a file here also requires adding it to `templates!` there,
which a unit test checks.

`include_str!` embeds the files into the extension binary byte for byte. They
must have LF line endings on every platform: `.gitattributes` makes Git check
them out that way, and a carriage return in a template fails the build.

SQL uses `{{name}}` placeholders rendered by `Template::render`. Bind
identifiers, qualified names, string literals, integers, and booleans with the
corresponding `Sql` constructors. `Sql::trusted` is reserved for
extension-controlled fragments; never pass user input to it. The output of a
rendered template is an `Sql` that other templates can embed.

The renderer is intentionally one-pass and does not implement conditionals,
loops, or includes. Keep feature selection and repeated-clause construction in
the owning module of `index_sql`. A unit test there renders every template in
every configuration, so a missing or unknown binding cannot go unnoticed.
