//! CSS tokenizer for the Rustium engine, following the CSS Syntax Module
//! Level 3 tokenization algorithm.
//!
//! Scope: tokenization, grouping into component values, and the generic rule
//! and declaration parser (preludes, blocks and values stay unparsed). There
//! are no selectors, property values or at-rule semantics yet (see
//! docs/ROADMAP.md).
//!
//! Behaviour notes:
//! - Input preprocessing: CR, CRLF and FF become LF, and NUL becomes U+FFFD.
//! - Comments are consumed and produce no token.
//! - Every parse error the spec names is recorded in [`Tokenized::errors`]
//!   (the tokenizer always recovers and keeps going, as the spec requires).
//! - Token positions are not recorded yet; when they are added they will refer
//!   to the preprocessed text, because preprocessing can change byte lengths.
//! - Numbers that overflow `f64` are clamped to `±f64::MAX`.

mod component;
mod parser;
mod tokenizer;

pub use component::{
    component_values, parse_component_value_list, BlockKind, ComponentValue, ParsedValues,
};
pub use parser::{
    parse_declaration_list, parse_one_component_value, parse_one_declaration, parse_one_rule,
    parse_rule_list, parse_stylesheet, AtRule, Declaration, DeclarationItem, ParseError,
    QualifiedRule, Rule,
};
pub use tokenizer::{tokenize, NumericKind, Token, Tokenized};
