pub mod completion;
pub mod dialect;
pub mod mask;
pub mod placeholders;
pub mod safety;
pub mod snippet_template;
pub mod split;

pub use completion::*;
pub use dialect::Dialect;
pub use mask::mask_sql;
pub use placeholders::{mssql_placeholders, rewrite_placeholders};
pub use snippet_template::{SnippetTemplate, expand_snippet_template};
pub use safety::{SafetyIssue, SafetyKind, check_statement};
pub use split::{split_statement_spans, split_statements, statement_at};
