//! Field math: what is typed into a number field.
//!
//! # What this module owns
//!
//! The arithmetic grammar every number field shares: a number, arithmetic
//! (`+ - * /` and brackets, with units like `px`, `°` or `%` after numbers), or
//! an edit relative to the value there now (`+10`, `*2` or `x2`, `/2`, and
//! `50%` where the field is not a percentage itself).
//!
//! There is no drawing here. A text field calls [`parse`] to read what was
//! typed, [`eval`] to turn it into the field's next value, and [`stepped`] for
//! an arrow-key nudge.
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/widgets/field_math.rs` is the specification;
//! this is a 1:1 port of its grammar, limits and arithmetic.
//!
//! # Where this differs from figcraft, and why
//!
//! [`parse`] takes a [`Percent`] instead of a `bool`. A bare `bool` at a call
//! site says nothing about what it means, and every caller of this grammar is
//! a field that either shows a percentage or does not.

/// An edit relative to the value a field has: what `+10`, `*2`, `/4` or `50%`
/// mean. On a field showing mixed values it applies to each layer's own value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rel {
    Add(f64),
    Mul(f64),
    Div(f64),
}

impl Rel {
    /// The value `cur` becomes (none when it isn't a number any more: a
    /// division by zero).
    pub fn apply(self, cur: f64) -> Option<f64> {
        let v = match self {
            Rel::Add(b) => cur + b,
            Rel::Mul(b) => cur * b,
            Rel::Div(b) if b != 0.0 => cur / b,
            Rel::Div(_) => return None,
        };
        v.is_finite().then_some(v)
    }
}

/// What a field's text means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typed {
    Value(f64),
    Rel(Rel),
}

/// What a `%` in the text means: the field's own unit, or an edit relative to
/// the value it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Percent {
    /// The field shows a percentage: `50%` is the value 50.
    Unit,
    /// The field is not a percentage: a trailing `%` makes the edit relative
    /// (`50%` is half the value, `+10%` a tenth more, `-10%` a tenth less).
    Relative,
}

/// Text longer than this isn't a number someone typed.
const MAX_LEN: usize = 256;
/// Brackets nest this deep at most.
const MAX_DEPTH: usize = 32;

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    /// `%` after a number is its unit (a percentage field); otherwise it isn't
    /// part of arithmetic.
    percent_unit: bool,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.chars.next_if(|c| c.is_whitespace()).is_some() {}
    }

    fn eat(&mut self, c: char) -> bool {
        self.space();
        self.chars.next_if_eq(&c).is_some()
    }

    /// Sums and differences of products.
    fn sum(&mut self, depth: usize) -> Option<f64> {
        let mut v = self.product(depth)?;
        loop {
            if self.eat('+') {
                v += self.product(depth)?;
            } else if self.eat('-') {
                v -= self.product(depth)?;
            } else {
                return v.is_finite().then_some(v);
            }
        }
    }

    fn product(&mut self, depth: usize) -> Option<f64> {
        let mut v = self.factor(depth)?;
        loop {
            if self.eat('*') {
                v *= self.factor(depth)?;
            } else if self.eat('/') {
                let d = self.factor(depth)?;
                if d == 0.0 {
                    return None;
                }
                v /= d;
            } else {
                return Some(v);
            }
        }
    }

    /// A number with its unit, a bracketed sum, or either negated.
    fn factor(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        if self.eat('-') {
            return self.factor(depth + 1).map(|v| -v);
        }
        if self.eat('(') {
            let v = self.sum(depth + 1)?;
            return self.eat(')').then_some(v);
        }
        let mut digits = String::new();
        while let Some(c) = self
            .chars
            .next_if(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
        {
            // A decimal comma is a decimal point.
            digits.push(if c == ',' { '.' } else { c });
        }
        let v = digits.parse::<f64>().ok().filter(|v| v.is_finite())?;
        // The unit: letters (px, pt, ms, x), a degree sign, and a percent sign
        // where that is one. It may follow spaces ("3 px"). Whitespace is
        // insignificant everywhere else in the grammar, so it is consumed here
        // whether or not a unit follows.
        let percent_unit = self.percent_unit;
        let is_unit =
            |c: &char| c.is_ascii_alphabetic() || *c == '°' || (*c == '%' && percent_unit);
        self.space();
        while self.chars.next_if(is_unit).is_some() {}
        Some(v)
    }

    fn end(&mut self) -> bool {
        self.space();
        self.chars.peek().is_none()
    }
}

/// What `text` typed into a number field means.
///
/// `percent` says what a `%` means in this field: in [`Percent::Unit`] it is
/// just the unit after a number; in [`Percent::Relative`] a `%` at the end
/// makes the edit relative (`50%`: half the value, `+10%`: a tenth more,
/// `-10%`: a tenth less).
pub fn parse(text: &str, percent: Percent) -> Option<Typed> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_LEN {
        return None;
    }
    let percent_unit = percent == Percent::Unit;
    let relative = (!percent_unit).then(|| text.strip_suffix('%')).flatten();
    let body = relative.unwrap_or(text).trim();
    // What it starts with decides whether it is relative ("-4" stays the
    // number minus four). A leading `x` or `×` multiplies as `*` does ("x2",
    // "×1.5"); "2x" stays the number 2.
    let (lead, rest) = match body.chars().next() {
        Some(c @ ('+' | '*' | '/' | 'x' | 'X' | '×')) => {
            let lead = if c == '+' || c == '/' { c } else { '*' };
            (Some(lead), body.get(c.len_utf8()..).unwrap_or(""))
        }
        _ => (None, body),
    };
    let mut p = Parser {
        chars: rest.chars().peekable(),
        percent_unit,
    };
    let v = p.sum(0).filter(|_| p.end())?;
    let rel = match (relative.is_some(), lead) {
        (false, None) => return Some(Typed::Value(v)),
        (false, Some('+')) => Rel::Add(v),
        (false, Some('*')) => Rel::Mul(v),
        (false, Some(_)) => Rel::Div(v),
        // "50%" of the value, "+10%" more (a typed minus is in `v`: "-10%" is
        // a tenth less).
        (true, None) if body.starts_with('-') => Rel::Mul(1.0 + v / 100.0),
        (true, None) => Rel::Mul(v / 100.0),
        (true, Some('+')) => Rel::Mul(1.0 + v / 100.0),
        (true, Some('*')) => Rel::Mul(v / 100.0),
        (true, Some(_)) => Rel::Div(v / 100.0),
    };
    Some(Typed::Rel(rel))
}

/// The number `text` gives a field whose value is `cur` (none: no single
/// value), with every unit read as a unit (`"50%"` is 50). Without a value,
/// `+4` is 4 and other relative edits are nothing.
pub fn eval(text: &str, cur: Option<f64>) -> Option<f64> {
    match (parse(text, Percent::Unit)?, cur) {
        (Typed::Value(v), _) => Some(v),
        (Typed::Rel(r), Some(c)) => r.apply(c),
        (Typed::Rel(Rel::Add(v)), None) => Some(v),
        (Typed::Rel(_), None) => None,
    }
}

/// `v` moved `steps` steps of `step` from `from`, without the dust of repeated
/// additions (0.1 + 0.2).
pub fn stepped(from: f64, steps: f64, step: f64) -> f64 {
    let v = from + steps * step;
    if !v.is_finite() {
        return from;
    }
    let rounded = (v * 1e6).round() / 1e6;
    // Past ~1.8e302 the scaling overflows; such a value has no dust to remove.
    if rounded.is_finite() {
        rounded
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_after_a_space() {
        assert_eq!(parse("3px", Percent::Unit), Some(Typed::Value(3.0)));
        assert_eq!(parse("3 px", Percent::Unit), Some(Typed::Value(3.0)));
        assert_eq!(parse("10 °", Percent::Unit), Some(Typed::Value(10.0)));
        assert_eq!(parse("50 %", Percent::Unit), Some(Typed::Value(50.0)));
        assert_eq!(parse("3 px + 2 px", Percent::Unit), Some(Typed::Value(5.0)));
    }

    #[test]
    fn arithmetic_and_brackets() {
        assert_eq!(
            parse("2 * (3 + 4)", Percent::Unit),
            Some(Typed::Value(14.0))
        );
        assert_eq!(parse("10 - 2 - 3", Percent::Unit), Some(Typed::Value(5.0)));
        assert_eq!(parse("8 / 2 / 2", Percent::Unit), Some(Typed::Value(2.0)));
        assert_eq!(parse("1,5", Percent::Unit), Some(Typed::Value(1.5)));
    }

    #[test]
    fn a_leading_minus_is_a_sign_not_an_edit() {
        assert_eq!(parse("-4", Percent::Unit), Some(Typed::Value(-4.0)));
        assert_eq!(parse("-(2 + 2)", Percent::Unit), Some(Typed::Value(-4.0)));
    }

    #[test]
    fn relative_edits() {
        assert_eq!(
            parse("+10", Percent::Relative),
            Some(Typed::Rel(Rel::Add(10.0)))
        );
        assert_eq!(
            parse("*2", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(2.0)))
        );
        assert_eq!(
            parse("x2", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(2.0)))
        );
        assert_eq!(
            parse("X2", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(2.0)))
        );
        assert_eq!(
            parse("×1.5", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(1.5)))
        );
        assert_eq!(
            parse("/4", Percent::Relative),
            Some(Typed::Rel(Rel::Div(4.0)))
        );
        assert_eq!(
            parse("2x", Percent::Unit),
            Some(Typed::Value(2.0)),
            "a trailing x is a unit"
        );
    }

    #[test]
    fn percent_is_a_unit_or_an_edit_of_the_value() {
        assert_eq!(parse("50%", Percent::Unit), Some(Typed::Value(50.0)));
        assert_eq!(
            parse("50%", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(0.5)))
        );
        assert_eq!(
            parse("*50%", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(0.5)))
        );
        assert_eq!(
            parse("/50%", Percent::Relative),
            Some(Typed::Rel(Rel::Div(0.5)))
        );
        assert!(matches!(
            parse("+10%", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(m))) if (m - 1.1).abs() < 1e-12
        ));
        assert!(matches!(
            parse("-10%", Percent::Relative),
            Some(Typed::Rel(Rel::Mul(m))) if (m - 0.9).abs() < 1e-12
        ));
    }

    #[test]
    fn division_by_zero_is_not_a_number() {
        assert_eq!(parse("1 / 0", Percent::Unit), None);
        assert_eq!(Rel::Div(0.0).apply(4.0), None);
    }

    #[test]
    fn an_edit_stays_a_number() {
        assert_eq!(Rel::Add(2.0).apply(3.0), Some(5.0));
        assert_eq!(Rel::Mul(2.0).apply(3.0), Some(6.0));
        assert_eq!(Rel::Div(2.0).apply(3.0), Some(1.5));
        assert_eq!(
            Rel::Add(f64::MAX).apply(f64::MAX),
            None,
            "an overflow is no number"
        );
    }

    #[test]
    fn eval_reads_a_value_or_applies_an_edit() {
        assert_eq!(eval("+10", Some(5.0)), Some(15.0));
        assert_eq!(eval("*2", Some(5.0)), Some(10.0));
        assert_eq!(
            eval("12", Some(5.0)),
            Some(12.0),
            "a value ignores what is there"
        );
        assert_eq!(
            eval("50%", Some(10.0)),
            Some(50.0),
            "every unit is a unit here"
        );
        assert_eq!(eval("+4", None), Some(4.0), "an add works without a value");
        assert_eq!(eval("*2", None), None, "a multiply has nothing to apply to");
        assert_eq!(eval("1 / 0", Some(5.0)), None);
    }

    #[test]
    fn what_is_not_a_number_is_none() {
        for text in ["", "   ", "abc", "3 +", "(3", "3)", "1..2", "+"] {
            assert_eq!(parse(text, Percent::Unit), None, "{text:?}");
        }
    }

    #[test]
    fn brackets_nest_no_deeper_than_the_limit() {
        let nested = |depth: usize| {
            let text = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
            parse(&text, Percent::Unit)
        };
        assert_eq!(nested(MAX_DEPTH), Some(Typed::Value(1.0)));
        assert_eq!(nested(MAX_DEPTH + 1), None);

        let negated = |depth: usize| parse(&format!("{}1", "-".repeat(depth)), Percent::Unit);
        assert_eq!(
            negated(MAX_DEPTH),
            Some(Typed::Value(1.0)),
            "an even number of negations"
        );
        assert_eq!(negated(MAX_DEPTH - 1), Some(Typed::Value(-1.0)));
        assert_eq!(negated(MAX_DEPTH + 1), None, "a negation nests too");
    }

    #[test]
    fn a_very_long_text_is_not_a_number() {
        assert!(parse(&"1".repeat(MAX_LEN), Percent::Unit).is_some());
        assert_eq!(parse(&"1".repeat(MAX_LEN + 1), Percent::Unit), None);
    }

    #[test]
    fn stepped_has_no_dust() {
        assert_eq!(stepped(0.1, 2.0, 0.1), 0.3);
        assert_eq!(stepped(1.0, 3.0, 1.0), 4.0);
        assert_eq!(
            stepped(5.0, 1.0, f64::INFINITY),
            5.0,
            "a step that is no number moves nothing"
        );
    }

    #[test]
    fn stepped_keeps_a_huge_finite_value_finite() {
        assert_eq!(stepped(1e305, 1.0, 1.0), 1e305);
        assert!(stepped(f64::MAX / 2.0, 0.0, 1.0).is_finite());
    }
}
