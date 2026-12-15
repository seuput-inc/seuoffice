//! Calculated-field formulas (pivot-formula): arithmetic, parentheses and
//! field references, bare or single-quoted, the subset of Excel's
//! cacheField@formula. Field references resolve case-insensitively to the
//! names given and an unknown field fails.
//!
//! The TypeScript parsed by recursive descent. This parses with an operator
//! stack into an arena and walks it with explicit stacks, so no input depth
//! can overflow the stack of a wasm build. It builds the same tree and stops
//! at the same token with the same message as the descent did.
use std::collections::HashMap;

use crate::js::{lower, num_str, slice_units, to_number, trim};
use crate::wire::{PivotError, Result};

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Num(f64),
    Field(String),
    Neg(usize),
    Bin(char, usize, usize),
}

/// A parsed formula.
#[derive(Clone, Debug, PartialEq)]
pub struct Ast {
    nodes: Vec<Node>,
    root: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Num,
    Field,
    Op,
    LParen,
    RParen,
}

struct Token {
    kind: Kind,
    text: String,
}

fn formula_error(message: impl Into<String>) -> PivotError {
    PivotError::Formula(message.into())
}

fn is_bare(ch: char) -> bool {
    // /[^\s+\-*/()']/
    !(jscompat::is_js_space(ch) || matches!(ch, '+' | '-' | '*' | '/' | '(' | ')' | '\''))
}

/// The length of /^\d*\.?\d+(?:[eE][+-]?\d+)?/ at the start of `chars`.
fn number_prefix(chars: &[char]) -> Option<usize> {
    let digits_from = |from: usize| {
        chars.get(from..).map_or(0, |tail| {
            tail.iter().take_while(|c| c.is_ascii_digit()).count()
        })
    };
    let leading = digits_from(0);
    let mut length = if chars.get(leading) == Some(&'.') && digits_from(leading + 1) > 0 {
        leading + 1 + digits_from(leading + 1)
    } else if leading > 0 {
        leading
    } else {
        return None;
    };
    if matches!(chars.get(length), Some('e' | 'E')) {
        let mut at = length + 1;
        if matches!(chars.get(at), Some('+' | '-')) {
            at += 1;
        }
        let exponent = digits_from(at);
        if exponent > 0 {
            length = at + exponent;
        }
    }
    Some(length)
}

fn tokenize(formula: &[char]) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < formula.len() {
        let ch = formula[at];
        if jscompat::is_js_space(ch) {
            at += 1;
            continue;
        }
        let kind = match ch {
            '+' | '-' | '*' | '/' => Some(Kind::Op),
            '(' => Some(Kind::LParen),
            ')' => Some(Kind::RParen),
            _ => None,
        };
        if let Some(kind) = kind {
            tokens.push(Token {
                kind,
                text: ch.to_string(),
            });
            at += 1;
            continue;
        }
        if ch == '\'' {
            // a quoted field name; '' is a quote inside it
            let mut name = String::new();
            at += 1;
            loop {
                let Some(&next) = formula.get(at) else {
                    return Err(formula_error("Unclosed quote in the formula."));
                };
                if next == '\'' {
                    if formula.get(at + 1) == Some(&'\'') {
                        name.push('\'');
                        at += 2;
                        continue;
                    }
                    at += 1;
                    break;
                }
                name.push(next);
                at += 1;
            }
            if trim(&name).is_empty() {
                return Err(formula_error("The formula references an empty field name."));
            }
            tokens.push(Token {
                kind: Kind::Field,
                text: trim(&name).to_owned(),
            });
            continue;
        }
        if ch.is_ascii_digit() || ch == '.' {
            if let Some(length) = number_prefix(&formula[at..]) {
                let text: String = formula[at..at + length].iter().collect();
                if to_number(&text).is_finite() {
                    tokens.push(Token {
                        kind: Kind::Num,
                        text,
                    });
                    at += length;
                    continue;
                }
            }
            return Err(formula_error(format!(
                "Cannot parse a number in the formula: \"{}\"",
                slice_units(&formula[at..], 0, 8)
            )));
        }
        if is_bare(ch) {
            let mut name = String::new();
            while at < formula.len() && is_bare(formula[at]) {
                name.push(formula[at]);
                at += 1;
            }
            tokens.push(Token {
                kind: Kind::Field,
                text: name,
            });
            continue;
        }
        return Err(formula_error(format!(
            "Unrecognized character in the formula: \"{ch}\""
        )));
    }
    Ok(tokens)
}

#[derive(Clone, Copy, PartialEq)]
enum Pending {
    Neg,
    Bin(char),
    LParen,
}

fn precedence(op: char) -> u8 {
    if op == '*' || op == '/' { 2 } else { 1 }
}

struct Builder {
    nodes: Vec<Node>,
    operands: Vec<usize>,
}

impl Builder {
    fn push(&mut self, node: Node) {
        self.nodes.push(node);
        self.operands.push(self.nodes.len() - 1);
    }

    fn apply(&mut self, pending: Pending) {
        match pending {
            Pending::Neg => {
                let operand = self.operands.pop().unwrap_or(0);
                self.push(Node::Neg(operand));
            }
            Pending::Bin(op) => {
                let right = self.operands.pop().unwrap_or(0);
                let left = self.operands.pop().unwrap_or(0);
                self.push(Node::Bin(op, left, right));
            }
            Pending::LParen => {}
        }
    }
}

/// `parsePivotFormula(formula, fieldNames)`: an optional leading `=`; field
/// references are normalized to the names given (the last of names that
/// differ only by case and surrounding spaces).
pub fn parse(formula: &str, field_names: &[String]) -> Result<Ast> {
    let mut canonical: HashMap<String, &str> = HashMap::new();
    for name in field_names {
        canonical.insert(lower(trim(name)), name);
    }
    // formula.replace(/^\s*=/, '')
    let rest = jscompat::trim_start(formula);
    let body = rest.strip_prefix('=').unwrap_or(formula);
    let chars: Vec<char> = body.chars().collect();
    let tokens = tokenize(&chars)?;

    let mut builder = Builder {
        nodes: Vec::new(),
        operands: Vec::new(),
    };
    let mut pending: Vec<Pending> = Vec::new();
    let mut expect_operand = true;
    let mut at = 0;
    loop {
        let token = tokens.get(at);
        if expect_operand {
            let Some(token) = token else {
                return Err(formula_error("The formula ended unexpectedly."));
            };
            at += 1;
            match (token.kind, token.text.as_str()) {
                (Kind::Op, "-") => pending.push(Pending::Neg),
                (Kind::Op, "+") => {}
                (Kind::LParen, _) => pending.push(Pending::LParen),
                (Kind::Num, text) => {
                    builder.push(Node::Num(to_number(text)));
                    expect_operand = false;
                }
                (Kind::Field, text) => {
                    let Some(name) = canonical.get(&lower(trim(text))) else {
                        return Err(formula_error(format!(
                            "The formula references a nonexistent field \"{text}\"."
                        )));
                    };
                    builder.push(Node::Field((*name).to_owned()));
                    expect_operand = false;
                }
                (_, text) => {
                    return Err(formula_error(format!(
                        "Unexpected \"{text}\" in the formula."
                    )));
                }
            }
            continue;
        }
        let open = pending.contains(&Pending::LParen);
        let Some(token) = token else {
            if open {
                // the descent asked for the closing parenthesis past the end
                return Err(formula_error("The formula ended unexpectedly."));
            }
            while let Some(top) = pending.pop() {
                builder.apply(top);
            }
            break;
        };
        match token.kind {
            Kind::Op => {
                let op = token.text.chars().next().unwrap_or('+');
                while let Some(&top) = pending.last() {
                    let binds = match top {
                        Pending::Neg => true,
                        Pending::Bin(other) => precedence(other) >= precedence(op),
                        Pending::LParen => false,
                    };
                    if !binds {
                        break;
                    }
                    pending.pop();
                    builder.apply(top);
                }
                pending.push(Pending::Bin(op));
                expect_operand = true;
                at += 1;
            }
            Kind::RParen if open => {
                while let Some(top) = pending.pop() {
                    if top == Pending::LParen {
                        break;
                    }
                    builder.apply(top);
                }
                at += 1;
            }
            _ if open => {
                return Err(formula_error("Unclosed parenthesis in the formula."));
            }
            _ => {
                return Err(formula_error(format!(
                    "The formula cannot be parsed further at \"{}\".",
                    token.text
                )));
            }
        }
    }
    let root = builder.operands.pop().unwrap_or(0);
    Ok(Ast {
        nodes: builder.nodes,
        root,
    })
}

enum Step {
    Visit(usize),
    Neg,
    Bin(char),
}

impl Ast {
    /// `formatPivotFormula(ast)`: field references single-quoted (a quote
    /// doubled), every operation parenthesized.
    pub fn format(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        let mut steps = vec![Step::Visit(self.root)];
        while let Some(step) = steps.pop() {
            match step {
                Step::Visit(id) => match &self.nodes[id] {
                    Node::Num(value) => out.push(num_str(*value)),
                    Node::Field(name) => out.push(format!("'{}'", name.replace('\'', "''"))),
                    Node::Neg(operand) => {
                        steps.push(Step::Neg);
                        steps.push(Step::Visit(*operand));
                    }
                    Node::Bin(op, left, right) => {
                        steps.push(Step::Bin(*op));
                        steps.push(Step::Visit(*right));
                        steps.push(Step::Visit(*left));
                    }
                },
                Step::Neg => {
                    let operand = out.pop().unwrap_or_default();
                    out.push(format!("(-{operand})"));
                }
                Step::Bin(op) => {
                    let right = out.pop().unwrap_or_default();
                    let left = out.pop().unwrap_or_default();
                    out.push(format!("({left}{op}{right})"));
                }
            }
        }
        out.pop().unwrap_or_default()
    }

    /// The field references in the order evaluation reads them.
    pub fn fields(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            match &self.nodes[id] {
                Node::Num(_) => {}
                Node::Field(name) => out.push(name.clone()),
                Node::Neg(operand) => stack.push(*operand),
                Node::Bin(_, left, right) => {
                    stack.push(*right);
                    stack.push(*left);
                }
            }
        }
        out
    }

    /// `evaluatePivotFormula(ast, valueOf)`: a field is `valueOf(name) ?? 0`;
    /// division by 0 is None (a blank cell), and None spreads upward.
    pub fn evaluate(&self, value_of: &mut dyn FnMut(&str) -> Option<f64>) -> Option<f64> {
        let mut out: Vec<Option<f64>> = Vec::new();
        let mut steps = vec![Step::Visit(self.root)];
        while let Some(step) = steps.pop() {
            match step {
                Step::Visit(id) => match &self.nodes[id] {
                    Node::Num(value) => out.push(Some(*value)),
                    Node::Field(name) => out.push(Some(value_of(name).unwrap_or(0.0))),
                    Node::Neg(operand) => {
                        steps.push(Step::Neg);
                        steps.push(Step::Visit(*operand));
                    }
                    Node::Bin(op, left, right) => {
                        steps.push(Step::Bin(*op));
                        steps.push(Step::Visit(*right));
                        steps.push(Step::Visit(*left));
                    }
                },
                Step::Neg => {
                    let operand = out.pop().flatten();
                    out.push(operand.map(|value| -value));
                }
                Step::Bin(op) => {
                    let right = out.pop().flatten();
                    let left = out.pop().flatten();
                    out.push(match (left, right) {
                        (Some(left), Some(right)) => match op {
                            '+' => Some(left + right),
                            '-' => Some(left - right),
                            '*' => Some(left * right),
                            _ if right == 0.0 => None,
                            _ => Some(left / right),
                        },
                        _ => None,
                    });
                }
            }
        }
        out.pop().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    fn format(text: &str) -> String {
        parse(text, &names(&["Revenue", "Cost", "Order Count"]))
            .map(|ast| ast.format())
            .unwrap_or_else(|error| format!("error: {}", error.message()))
    }

    #[test]
    fn builds_the_descent_tree() {
        assert_eq!(format("Revenue-Cost*2"), "('Revenue'-('Cost'*2))");
        assert_eq!(format("-Cost+Revenue"), "((-'Cost')+'Revenue')");
        assert_eq!(
            format("a*-b"),
            "error: The formula references a nonexistent field \"a\"."
        );
        assert_eq!(format("Cost*-Cost*2"), "(('Cost'*(-'Cost'))*2)");
        assert_eq!(format("+-+Cost"), "(-'Cost')");
        assert_eq!(format("-(Cost+1)*2"), "((-('Cost'+1))*2)");
        assert_eq!(format(" ='Order Count'*1.5e3"), "('Order Count'*1500)");
        assert_eq!(format("revenue - cost - 1"), "(('Revenue'-'Cost')-1)");
        assert_eq!(
            format("1.+2"),
            "error: Cannot parse a number in the formula: \".+2\""
        );
    }

    #[test]
    fn stops_where_the_descent_stopped() {
        assert_eq!(format(""), "error: The formula ended unexpectedly.");
        assert_eq!(format("Revenue+"), "error: The formula ended unexpectedly.");
        assert_eq!(format("(Revenue"), "error: The formula ended unexpectedly.");
        assert_eq!(
            format("(Revenue Cost"),
            "error: Unclosed parenthesis in the formula."
        );
        assert_eq!(
            format("Revenue Cost"),
            "error: The formula cannot be parsed further at \"Cost\"."
        );
        assert_eq!(
            format("Revenue)"),
            "error: The formula cannot be parsed further at \")\"."
        );
        assert_eq!(format("*Cost"), "error: Unexpected \"*\" in the formula.");
        assert_eq!(format("()"), "error: Unexpected \")\" in the formula.");
        assert_eq!(format("'Cost"), "error: Unclosed quote in the formula.");
        assert_eq!(
            format("' '"),
            "error: The formula references an empty field name."
        );
        assert_eq!(
            format("1e999"),
            "error: Cannot parse a number in the formula: \"1e999\""
        );
    }

    #[test]
    fn evaluates_with_blank_division() {
        let ast = parse("(Revenue-Cost)/Cost", &names(&["Revenue", "Cost"])).unwrap();
        assert_eq!(ast.fields(), ["Revenue", "Cost", "Cost"]);
        let mut values = [Some(100.0), Some(40.0), Some(40.0)].into_iter();
        assert_eq!(ast.evaluate(&mut |_| values.next().flatten()), Some(1.5));
        let mut zero = [Some(1.0), None, None].into_iter();
        assert_eq!(ast.evaluate(&mut |_| zero.next().flatten()), None);
    }

    #[test]
    fn deep_nesting_stays_iterative() {
        let depth = 200_000;
        let text = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let ast = parse(&text, &[]).unwrap();
        assert_eq!(ast.format(), "1");
        let chain = format!("1{}", "+1".repeat(depth));
        let ast = parse(&chain, &[]).unwrap();
        assert_eq!(ast.evaluate(&mut |_| None), Some((depth + 1) as f64));
    }
}
