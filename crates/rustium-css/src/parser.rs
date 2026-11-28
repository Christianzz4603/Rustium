//! Rule and declaration parsing on top of component values (CSS Syntax
//! Level 3 "parse a list of declarations", "parse a stylesheet", and the
//! single-item entry points).
//!
//! These functions produce unparsed structure only: preludes, declaration
//! values and rule blocks stay as component values. Selectors, property
//! values and at-rule semantics are separate, later stages.
//!
//! Written from memory of the spec and checked against the css-parsing-tests
//! vectors (see docs/CONFORMANCE.md). The newer "block contents" algorithm
//! (nested rules) is not implemented.

use std::iter::Peekable;
use std::vec::IntoIter;

use crate::component::{parse_component_value_list, BlockKind, ComponentValue};
use crate::tokenizer::Token;

/// `name: value [!important]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    /// Property name as written (case is preserved).
    pub name: String,
    /// Value component values, including surrounding whitespace, minus a
    /// trailing `!important`.
    pub value: Vec<ComponentValue>,
    /// True if the value ended in `!important` (ASCII case-insensitive).
    pub important: bool,
}

/// `@name prelude;` or `@name prelude { block }`.
#[derive(Debug, Clone, PartialEq)]
pub struct AtRule {
    /// Name without the `@`.
    pub name: String,
    /// Component values between the name and the `;` or block.
    pub prelude: Vec<ComponentValue>,
    /// Contents of the `{}` block (without the braces), if there is one.
    pub block: Option<Vec<ComponentValue>>,
}

/// `prelude { block }` (a style rule before its prelude is read as selectors).
#[derive(Debug, Clone, PartialEq)]
pub struct QualifiedRule {
    /// Component values before the block.
    pub prelude: Vec<ComponentValue>,
    /// Contents of the `{}` block (without the braces).
    pub block: Vec<ComponentValue>,
}

/// A rule in a rule list or stylesheet.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// An at-rule.
    At(AtRule),
    /// A qualified rule.
    Qualified(QualifiedRule),
}

/// An item in a declaration list.
#[derive(Debug, Clone, PartialEq)]
pub enum DeclarationItem {
    /// A declaration.
    Declaration(Declaration),
    /// An at-rule.
    At(AtRule),
}

/// Why an item could not be produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    /// Nothing but whitespace where one item was required.
    Empty,
    /// The input is not a valid item of the requested kind.
    Invalid,
    /// A valid item was followed by more input.
    ExtraInput,
}

type Iter = Peekable<IntoIter<ComponentValue>>;

fn is_ws(v: &ComponentValue) -> bool {
    matches!(v, ComponentValue::Token(Token::Whitespace))
}

fn is_semicolon(v: &ComponentValue) -> bool {
    matches!(v, ComponentValue::Token(Token::Semicolon))
}

fn is_delim(v: &ComponentValue, c: char) -> bool {
    matches!(v, ComponentValue::Token(Token::Delim(d)) if *d == c)
}

fn is_ident_ci(v: &ComponentValue, s: &str) -> bool {
    matches!(v, ComponentValue::Token(Token::Ident(i)) if i.eq_ignore_ascii_case(s))
}

fn skip_ws(it: &mut Iter) {
    while it.peek().is_some_and(is_ws) {
        it.next();
    }
}

/// Moves the token out of a component value that is a plain token.
fn into_token(mut v: ComponentValue) -> Result<Token, ComponentValue> {
    match &mut v {
        ComponentValue::Token(t) => Ok(std::mem::replace(t, Token::Whitespace)),
        _ => Err(v),
    }
}

/// Moves the contents out of a `{}` block.
fn take_curly(v: &mut ComponentValue) -> Option<Vec<ComponentValue>> {
    match v {
        ComponentValue::Block {
            kind: BlockKind::Curly,
            values,
        } => Some(std::mem::take(values)),
        _ => None,
    }
}

fn consume_at_rule(it: &mut Iter) -> AtRule {
    let name = match it.next().map(into_token) {
        Some(Ok(Token::AtKeyword(n))) => n,
        _ => String::new(),
    };
    let mut prelude = Vec::new();
    for mut v in it.by_ref() {
        if is_semicolon(&v) {
            break;
        }
        if let Some(block) = take_curly(&mut v) {
            return AtRule {
                name,
                prelude,
                block: Some(block),
            };
        }
        prelude.push(v);
    }
    AtRule {
        name,
        prelude,
        block: None,
    }
}

fn consume_qualified_rule(it: &mut Iter) -> Option<QualifiedRule> {
    let mut prelude = Vec::new();
    for mut v in it.by_ref() {
        if let Some(block) = take_curly(&mut v) {
            return Some(QualifiedRule { prelude, block });
        }
        prelude.push(v);
    }
    None // end of input before a block: a parse error, and nothing is produced
}

fn consume_declaration(values: Vec<ComponentValue>) -> Option<Declaration> {
    let mut it: Iter = values.into_iter().peekable();
    skip_ws(&mut it);
    let name = match it.next().map(into_token) {
        Some(Ok(Token::Ident(n))) => n,
        _ => return None,
    };
    skip_ws(&mut it);
    match it.next().map(into_token) {
        Some(Ok(Token::Colon)) => {}
        _ => return None,
    }
    let mut value: Vec<ComponentValue> = it.collect();
    // `!important`: the last two non-whitespace values are `!` and `important`.
    let last = value.iter().rposition(|v| !is_ws(v));
    let mut important = false;
    if let Some(j) = last.filter(|&j| is_ident_ci(&value[j], "important")) {
        if let Some(m) = value[..j].iter().rposition(|v| !is_ws(v)) {
            if is_delim(&value[m], '!') {
                value.truncate(m);
                important = true;
            }
        }
    }
    Some(Declaration {
        name,
        value,
        important,
    })
}

fn consume_rules(it: &mut Iter, top_level: bool) -> Vec<Result<Rule, ParseError>> {
    let mut out = Vec::new();
    while let Some(v) = it.peek() {
        let cdo_cdc = matches!(
            v,
            ComponentValue::Token(Token::Cdo) | ComponentValue::Token(Token::Cdc)
        );
        if is_ws(v) || (cdo_cdc && top_level) {
            it.next();
        } else if matches!(v, ComponentValue::Token(Token::AtKeyword(_))) {
            out.push(Ok(Rule::At(consume_at_rule(it))));
        } else {
            out.push(match consume_qualified_rule(it) {
                Some(q) => Ok(Rule::Qualified(q)),
                None => Err(ParseError::Invalid),
            });
        }
    }
    out
}

/// Parses a list of declarations (the contents of a style attribute or a
/// declaration block). At-rules are allowed; anything else that is not a
/// declaration yields an `Invalid` error and is skipped up to the next `;`.
pub fn parse_declaration_list(src: &str) -> Vec<Result<DeclarationItem, ParseError>> {
    let mut it: Iter = parse_component_value_list(src)
        .values
        .into_iter()
        .peekable();
    let mut out = Vec::new();
    while let Some(v) = it.peek() {
        if is_ws(v) || is_semicolon(v) {
            it.next();
        } else if matches!(v, ComponentValue::Token(Token::AtKeyword(_))) {
            out.push(Ok(DeclarationItem::At(consume_at_rule(&mut it))));
        } else if matches!(v, ComponentValue::Token(Token::Ident(_))) {
            let mut temp = Vec::new();
            while let Some(v) = it.peek() {
                if is_semicolon(v) {
                    break;
                }
                temp.extend(it.next());
            }
            out.push(
                consume_declaration(temp)
                    .map(DeclarationItem::Declaration)
                    .ok_or(ParseError::Invalid),
            );
        } else {
            out.push(Err(ParseError::Invalid));
            while it.peek().is_some_and(|v| !is_semicolon(v)) {
                it.next();
            }
        }
    }
    out
}

/// Parses exactly one declaration (surrounding whitespace allowed).
pub fn parse_one_declaration(src: &str) -> Result<Declaration, ParseError> {
    let values = parse_component_value_list(src).values;
    if values.iter().all(is_ws) {
        return Err(ParseError::Empty);
    }
    consume_declaration(values).ok_or(ParseError::Invalid)
}

/// Parses a list of rules as found inside a block (CDO/CDC are not special).
pub fn parse_rule_list(src: &str) -> Vec<Result<Rule, ParseError>> {
    let mut it: Iter = parse_component_value_list(src)
        .values
        .into_iter()
        .peekable();
    consume_rules(&mut it, false)
}

/// Parses a stylesheet (CDO/CDC between rules are ignored).
pub fn parse_stylesheet(src: &str) -> Vec<Result<Rule, ParseError>> {
    let mut it: Iter = parse_component_value_list(src)
        .values
        .into_iter()
        .peekable();
    consume_rules(&mut it, true)
}

/// Parses exactly one rule (surrounding whitespace allowed).
pub fn parse_one_rule(src: &str) -> Result<Rule, ParseError> {
    let mut it: Iter = parse_component_value_list(src)
        .values
        .into_iter()
        .peekable();
    skip_ws(&mut it);
    let rule = match it.peek() {
        None => return Err(ParseError::Empty),
        Some(ComponentValue::Token(Token::AtKeyword(_))) => Rule::At(consume_at_rule(&mut it)),
        Some(_) => Rule::Qualified(consume_qualified_rule(&mut it).ok_or(ParseError::Invalid)?),
    };
    skip_ws(&mut it);
    if it.peek().is_some() {
        return Err(ParseError::ExtraInput);
    }
    Ok(rule)
}

/// Parses exactly one component value (surrounding whitespace allowed).
pub fn parse_one_component_value(src: &str) -> Result<ComponentValue, ParseError> {
    let mut it: Iter = parse_component_value_list(src)
        .values
        .into_iter()
        .peekable();
    skip_ws(&mut it);
    let v = it.next().ok_or(ParseError::Empty)?;
    skip_ws(&mut it);
    if it.peek().is_some() {
        return Err(ParseError::ExtraInput);
    }
    Ok(v)
}
