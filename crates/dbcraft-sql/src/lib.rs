pub mod completion;
pub mod dialect;
pub mod highlight;
pub mod mask;
pub mod placeholders;
pub mod safety;
pub mod snippet_template;
pub mod split;
pub mod tsql;

pub use completion::*;
pub use dialect::Dialect;
pub use highlight::{
    HighlightKind, HighlightState, HighlightToken, highlight_line, highlight_sql,
};
pub use mask::mask_sql;
pub use placeholders::{mssql_placeholders, rewrite_placeholders};
pub use snippet_template::{SnippetTemplate, expand_snippet_template};
pub use safety::{SafetyIssue, SafetyKind, check_statement};
pub use split::{
    split_batches, split_statement_spans, split_statements, statement_at,
};
pub use tsql::{
    TsqlAnalysis, TsqlCte, TsqlDerivedTable, TsqlStatementKind, TsqlTable, TsqlTableRole,
    Token as TsqlToken, TokenKind as TsqlTokenKind, analyze_statement as analyze_tsql_statement,
    lex_tsql,
};
