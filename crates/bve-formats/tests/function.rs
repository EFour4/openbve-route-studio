//! Integration tests for the openBVE `.animated` formula engine.

use std::f64::consts::{FRAC_PI_4, PI};

use bve_formats::function::{
    parse_function, tokenize_function, validate_function, FunctionContext, FunctionError,
    FunctionExpr, FunctionTokenKind,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Parses and evaluates a formula with the all-zero context.
fn eval(source: &str) -> Result<f64, FunctionError> {
    Ok(parse_function(source)?.evaluate_zero())
}

/// Parses and evaluates a formula against an explicit context.
fn eval_with(source: &str, context: &FunctionContext) -> Result<f64, FunctionError> {
    Ok(parse_function(source)?.evaluate(context))
}

/// Asserts approximate floating-point equality with a generous tolerance.
fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

/// Requires that parsing `source` fails and returns the error.
fn expect_error(source: &str) -> Result<FunctionError, Box<dyn std::error::Error>> {
    match parse_function(source) {
        Ok(_) => {
            Err(std::io::Error::other(format!("expected a parse error for `{source}`")).into())
        }
        Err(error) => Ok(error),
    }
}

/// Checks an error's position, message fragment and accessors.
fn assert_error(source: &str, position: usize, fragment: &str) -> TestResult {
    let error = expect_error(source)?;
    assert_eq!(
        error.position, position,
        "unexpected position for `{source}`: {}",
        error.message
    );
    assert!(
        error.message.contains(fragment),
        "message for `{source}` was `{}`, expected fragment `{fragment}`",
        error.message
    );
    assert_eq!(error.position(), position);
    assert_eq!(error.message(), error.message.as_str());
    let rendered = error.to_string();
    assert!(rendered.contains(fragment));
    assert!(rendered.contains("byte"));
    let dynamic: &dyn std::error::Error = &error;
    assert!(!dynamic.to_string().is_empty());
    Ok(())
}

/// Returns just the token kinds of a tokenised formula.
fn kinds(source: &str) -> Result<Vec<FunctionTokenKind>, FunctionError> {
    Ok(tokenize_function(source)?
        .into_iter()
        .map(|token| token.kind)
        .collect())
}

#[test]
fn tokenizes_numbers_identifiers_and_operators() -> TestResult {
    let tokens = tokenize_function("1 + 2.5")?;
    assert_eq!(
        kinds("1 + 2.5")?,
        vec![
            FunctionTokenKind::Number(1.0),
            FunctionTokenKind::Plus,
            FunctionTokenKind::Number(2.5),
        ]
    );
    let offsets: Vec<(usize, usize)> = tokens
        .iter()
        .map(|token| (token.offset, token.length))
        .collect();
    assert_eq!(offsets, vec![(0, 1), (2, 1), (4, 3)]);

    assert_eq!(
        kinds("speed[0]")?,
        vec![
            FunctionTokenKind::Identifier("speed".to_owned()),
            FunctionTokenKind::LeftBracket,
            FunctionTokenKind::Number(0.0),
            FunctionTokenKind::RightBracket,
        ]
    );
    // Identifiers keep their original spelling for diagnostics.
    assert_eq!(
        kinds("Speed")?,
        vec![FunctionTokenKind::Identifier("Speed".to_owned())]
    );

    assert_eq!(
        kinds("1e-3 + .5 + 5.")?,
        vec![
            FunctionTokenKind::Number(0.001),
            FunctionTokenKind::Plus,
            FunctionTokenKind::Number(0.5),
            FunctionTokenKind::Plus,
            FunctionTokenKind::Number(5.0),
        ]
    );

    assert_eq!(tokenize_function("")?.len(), 0);
    assert_eq!(tokenize_function(" \t\r\n")?.len(), 0);
    Ok(())
}

#[test]
fn tokenizes_every_operator_with_offsets_and_lengths() -> TestResult {
    let source = "== != <= >= < > ! & | ^ + - * / ( ) [ ] ,";
    let tokens = tokenize_function(source)?;
    let expected = vec![
        FunctionTokenKind::Equal,
        FunctionTokenKind::NotEqual,
        FunctionTokenKind::LessEqual,
        FunctionTokenKind::GreaterEqual,
        FunctionTokenKind::Less,
        FunctionTokenKind::Greater,
        FunctionTokenKind::Not,
        FunctionTokenKind::And,
        FunctionTokenKind::Or,
        FunctionTokenKind::Xor,
        FunctionTokenKind::Plus,
        FunctionTokenKind::Minus,
        FunctionTokenKind::Star,
        FunctionTokenKind::Slash,
        FunctionTokenKind::LeftParen,
        FunctionTokenKind::RightParen,
        FunctionTokenKind::LeftBracket,
        FunctionTokenKind::RightBracket,
        FunctionTokenKind::Comma,
    ];
    let actual: Vec<FunctionTokenKind> = tokens.iter().map(|token| token.kind.clone()).collect();
    assert_eq!(actual, expected);
    let expected_offsets = [
        0usize, 3, 6, 9, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40,
    ];
    for (token, offset) in tokens.iter().zip(expected_offsets) {
        assert_eq!(token.offset, offset);
        let length: usize = match token.kind {
            FunctionTokenKind::Equal
            | FunctionTokenKind::NotEqual
            | FunctionTokenKind::LessEqual
            | FunctionTokenKind::GreaterEqual => 2,
            _ => 1,
        };
        assert_eq!(token.length, length);
        assert_eq!(
            source[token.offset..token.offset + token.length].len(),
            length
        );
    }
    Ok(())
}

#[test]
fn token_offsets_are_byte_offsets() -> TestResult {
    // U+00A0 is two bytes, U+3000 is three bytes and both are whitespace.
    let tokens = tokenize_function("1\u{00a0}+\u{3000}2")?;
    let offsets: Vec<(usize, usize)> = tokens
        .iter()
        .map(|token| (token.offset, token.length))
        .collect();
    assert_eq!(offsets, vec![(0, 1), (3, 1), (7, 1)]);
    assert_eq!(eval("1\u{00a0}+\u{3000}2")?, 3.0);

    // A non-ASCII character that is not whitespace is reported by byte offset.
    let error = expect_error("1 + 你")?;
    assert_eq!(error.position, 4);
    assert!(error.message.contains("unexpected character `你`"));
    Ok(())
}

#[test]
fn precedence_and_left_associativity() -> TestResult {
    assert_eq!(eval("1 + 2 * 3")?, 7.0);
    assert_eq!(eval("10 - 3 - 2")?, 5.0);
    assert_eq!(eval("100 / 10 / 2")?, 5.0);
    assert_eq!(eval("2 * 6 / 3")?, 4.0);
    assert_eq!(eval("1 / 2 * 3")?, 1.5);
    assert_eq!(eval("2 * 3 / 4")?, 1.5);
    assert_eq!(eval("2 + 3 * 4 - 5 / 5")?, 13.0);

    // Comparisons sit below additive operators and associate left to right.
    assert_eq!(eval("1 + 2 == 3")?, 1.0);
    assert_eq!(eval("1 == 2 + 3")?, 0.0);
    assert_eq!(eval("3 > 2 > 1")?, 0.0);
    assert_eq!(eval("2 > 1 == 1")?, 1.0);

    // Logical precedence: ! > & > ^ > |.
    assert_eq!(eval("1 < 2 & 2 < 3")?, 1.0);
    assert_eq!(eval("1 < 2 & 2 > 3")?, 0.0);
    assert_eq!(eval("1 | 0 & 0")?, 1.0);
    assert_eq!(eval("0 & 1 | 1")?, 1.0);
    assert_eq!(eval("1 ^ 1 | 1")?, 1.0);
    assert_eq!(eval("0 & 1 ^ 1")?, 1.0);
    assert_eq!(eval("1 ^ 1 & 0")?, 1.0);
    assert_eq!(eval("1 ^ 0 | 1")?, 1.0);
    assert_eq!(eval("!0 & 0")?, 0.0);
    assert_eq!(eval("!1 | 1")?, 1.0);
    assert_eq!(eval("!2")?, 0.0);
    assert_eq!(eval("!!2")?, 1.0);
    assert_eq!(eval("!(1 == 1)")?, 0.0);
    assert_eq!(eval("!(1 == 2)")?, 1.0);
    assert_eq!(eval("!1 == 2")?, 1.0);

    // Unary minus binds tighter than every binary operator.
    assert_eq!(eval("-2 * 3")?, -6.0);
    assert_eq!(eval("2 * -3")?, -6.0);
    assert_eq!(eval("-2 / 2")?, -1.0);
    assert_eq!(eval("2 / -2")?, -1.0);
    assert_eq!(eval("--3")?, 3.0);
    assert_eq!(eval("-(1 + 2)")?, -3.0);
    assert_eq!(eval("10 - -2")?, 12.0);
    assert_eq!(eval("!-1")?, 0.0);
    assert_eq!(eval("2 * -(3 + 1)")?, -8.0);
    Ok(())
}

#[test]
fn functional_and_infix_notations_are_equivalent() -> TestResult {
    let pairs = [
        ("Plus[1, 2]", "1 + 2"),
        ("Subtract[10, 4]", "10 - 4"),
        ("Times[2, 3]", "2 * 3"),
        ("Divide[8, 2]", "8 / 2"),
        ("Equal[1, 1]", "1 == 1"),
        ("Unequal[1, 2]", "1 != 2"),
        ("Less[1, 2]", "1 < 2"),
        ("Greater[2, 1]", "2 > 1"),
        ("LessEqual[1, 1]", "1 <= 1"),
        ("GreaterEqual[2, 2]", "2 >= 2"),
        ("Not[0]", "!0"),
        ("And[1, 1]", "1 & 1"),
        ("Or[0, 1]", "0 | 1"),
        ("Xor[1, 0]", "1 ^ 0"),
        ("Minus[3]", "-3"),
    ];
    for (functional, infix) in pairs {
        let functional_expr: FunctionExpr = parse_function(functional)?;
        let infix_expr: FunctionExpr = parse_function(infix)?;
        assert_eq!(
            functional_expr, infix_expr,
            "expected `{functional}` and `{infix}` to share a syntax tree"
        );
        assert_eq!(
            functional_expr.evaluate_zero(),
            infix_expr.evaluate_zero(),
            "expected equal values for `{functional}` and `{infix}`"
        );
    }

    // Variadic functional calls evaluate like their chained infix forms.
    for (functional, infix) in [
        ("Plus[1, 2, 3, 4]", "1 + 2 + 3 + 4"),
        ("Plus[]", "0"),
        ("Plus[7]", "7"),
        ("Times[2, 3, 4]", "2 * 3 * 4"),
        ("Times[]", "1"),
        ("And[1, 1, 1]", "1 & 1 & 1"),
        ("Or[0, 0, 1]", "0 | 0 | 1"),
        ("Xor[1, 0, 1]", "1 ^ 0 ^ 1"),
    ] {
        assert_eq!(
            eval(functional)?,
            eval(infix)?,
            "expected equal values for `{functional}` and `{infix}`"
        );
    }

    // Names, variables and function names are case-insensitive.
    assert_eq!(
        parse_function("VALUE + delta * SPEED[0]")?,
        parse_function("value+delta*speed[0]")?
    );
    assert_eq!(parse_function("mIn[1, 2]")?, parse_function("MIN[1,2]")?);
    assert_eq!(
        parse_function("If[value > 0.5, Min[value, 1], Max[value, 0]]")?.evaluate_zero(),
        parse_function("if[value>0.5,min[value,1],max[value,0]]")?.evaluate_zero()
    );

    // Parenthesisation changes the tree, and redundant parentheses do not.
    assert_ne!(parse_function("1 + (2 + 3)")?, parse_function("1 + 2 + 3")?);
    assert_eq!(parse_function("(1 + 2) + 3")?, parse_function("1 + 2 + 3")?);
    // Whitespace between a name and its bracket list is accepted.
    assert_eq!(eval("Min [1, 2]")?, 1.0);
    Ok(())
}

#[test]
fn basic_arithmetic_functions() -> TestResult {
    assert_eq!(eval("Plus[]")?, 0.0);
    assert_eq!(eval("Plus[7]")?, 7.0);
    assert_eq!(eval("Plus[1, 2, 3, 4]")?, 10.0);

    assert_eq!(eval("Times[]")?, 1.0);
    assert_eq!(eval("Times[5]")?, 5.0);
    assert_eq!(eval("Times[2, 3, 4]")?, 24.0);

    assert_eq!(eval("Subtract[12, 5]")?, 7.0);
    assert_eq!(eval("Divide[12, 5]")?, 2.4);
    assert_eq!(eval("Divide[1, 0]")?, 0.0);
    assert_eq!(eval("Divide[0, 0]")?, 0.0);
    assert_eq!(eval("Reciprocal[4]")?, 0.25);
    assert_eq!(eval("Reciprocal[0]")?, 0.0);
    assert_eq!(eval("Reciprocal[-2]")?, -0.5);
    assert_eq!(eval("Minus[3.5]")?, -3.5);
    Ok(())
}

#[test]
fn power_rules_and_chains() -> TestResult {
    assert_eq!(eval("Power[2, 10]")?, 1024.0);
    assert_eq!(eval("Power[2, 0.5]")?, std::f64::consts::SQRT_2);
    assert_eq!(eval("Power[2, 0]")?, 1.0);
    assert_eq!(eval("Power[2, -1]")?, 0.0);
    assert_eq!(eval("Power[0, 5]")?, 1.0);
    assert_eq!(eval("Power[0, 0]")?, 1.0);
    assert_eq!(eval("Power[0, -2]")?, 1.0);
    assert_eq!(eval("Power[-2, 2]")?, 0.0);
    assert_eq!(eval("Power[-2, 0]")?, 0.0);
    assert_eq!(eval("Power[-2, 0.5]")?, 0.0);
    assert_eq!(eval("Power[]")?, 1.0);
    assert_eq!(eval("Power[3]")?, 3.0);

    // Extra arguments create a right-associative chain: a^(b^c).
    assert_eq!(eval("Power[2, 3, 2]")?, 512.0);
    assert_eq!(eval("Power[2, 2, 0]")?, 2.0);
    assert_eq!(eval("Power[0, 2, 3]")?, 1.0);
    assert_eq!(eval("Power[2, 3, -1]")?, 1.0);
    // 3^-1 is 0, so 2^(3^-1) = 2^0 = 1.
    // (-1)^2 is 0 (negative base), so 2^((-1)^2) = 2^0 = 1.
    assert_eq!(eval("Power[2, -1, 2]")?, 1.0);
    Ok(())
}

#[test]
fn quotient_mod_and_rounding() -> TestResult {
    assert_eq!(eval("Quotient[7, 2]")?, 3.0);
    assert_eq!(eval("Quotient[-7, 2]")?, -4.0);
    assert_eq!(eval("Quotient[7, -2]")?, -4.0);
    assert_eq!(eval("Quotient[-7, -2]")?, 3.0);
    assert_eq!(eval("Quotient[1, 0]")?, 0.0);

    assert_eq!(eval("Mod[7, 2]")?, 1.0);
    assert_eq!(eval("Mod[-7, 2]")?, 1.0);
    assert_eq!(eval("Mod[7, -2]")?, -1.0);
    assert_eq!(eval("Mod[-7, -2]")?, -1.0);
    assert_eq!(eval("Mod[2, 2]")?, 0.0);
    assert_eq!(eval("Mod[1, 0]")?, 0.0);

    // Round uses ties-to-even.
    assert_eq!(eval("Round[2.5]")?, 2.0);
    assert_eq!(eval("Round[3.5]")?, 4.0);
    assert_eq!(eval("Round[-2.5]")?, -2.0);
    assert_eq!(eval("Round[-3.5]")?, -4.0);
    assert_eq!(eval("Round[2.4]")?, 2.0);
    assert_eq!(eval("Round[2.6]")?, 3.0);
    assert_eq!(eval("Floor[-1.2]")?, -2.0);
    assert_eq!(eval("Ceiling[-1.2]")?, -1.0);
    assert_eq!(eval("Floor[1.9]")?, 1.0);
    assert_eq!(eval("Ceiling[1.1]")?, 2.0);
    Ok(())
}

#[test]
fn min_max_abs_and_sign() -> TestResult {
    assert_eq!(eval("Min[3, 1, 2]")?, 1.0);
    assert_eq!(eval("Max[3, 1, 2]")?, 3.0);
    assert_eq!(eval("Min[-5, -2, -9]")?, -9.0);
    assert_eq!(eval("Max[-5, -2, -9]")?, -2.0);
    assert_eq!(eval("Min[4, 4]")?, 4.0);
    assert_eq!(eval("Max[4, 4]")?, 4.0);

    assert_eq!(eval("Abs[-2.5]")?, 2.5);
    assert_eq!(eval("Abs[2.5]")?, 2.5);
    assert_eq!(eval("Sign[-3]")?, -1.0);
    assert_eq!(eval("Sign[0]")?, 0.0);
    assert_eq!(eval("Sign[2]")?, 1.0);
    Ok(())
}

#[test]
fn elementary_functions_and_domain_guards() -> TestResult {
    assert_eq!(eval("Exp[0]")?, 1.0);
    assert_close(eval("Exp[1]")?, std::f64::consts::E);

    assert_eq!(eval("Log[1]")?, 0.0);
    assert_close(eval("Log[2.718281828459045]")?, 1.0);
    assert_eq!(eval("Log[0]")?, 0.0);
    assert_eq!(eval("Log[-1]")?, 0.0);

    assert_eq!(eval("Sqrt[9]")?, 3.0);
    assert_eq!(eval("Sqrt[0]")?, 0.0);
    assert_eq!(eval("Sqrt[-1]")?, 0.0);

    assert_eq!(eval("Sin[0]")?, 0.0);
    assert_close(eval("Sin[1.5707963267948966]")?, 1.0);
    assert_eq!(eval("Cos[0]")?, 1.0);
    assert_close(eval("Cos[3.141592653589793]")?, -1.0);
    assert_eq!(eval("Tan[0]")?, 0.0);
    assert_close(eval("Tan[0.7853981633974483]")?, 1.0);
    assert_eq!(eval("Tan[1.5707963267948966]")?, 0.0);
    assert_close(eval("ArcTan[1]")?, FRAC_PI_4);
    assert_eq!(eval("ArcTan[0]")?, 0.0);

    // Overflow and indeterminate results become zero.
    assert_eq!(eval("Exp[1000]")?, 0.0);
    assert_eq!(eval("Exp[1e308]")?, 0.0);
    assert_eq!(eval("1e308 * 10")?, 0.0);
    assert_eq!(eval("1e308 + 1e308")?, 0.0);
    assert_eq!(eval("Power[2, 1e308]")?, 0.0);
    assert_eq!(eval("Divide[1e308, 1e-308]")?, 0.0);
    assert_eq!(eval("Quotient[1e308, 1e-308]")?, 0.0);
    assert_eq!(eval("Mod[1e308, 1e-308]")?, 0.0);
    Ok(())
}

#[test]
fn comparisons_and_logical_operators() -> TestResult {
    assert_eq!(eval("Equal[1, 1]")?, 1.0);
    assert_eq!(eval("Equal[1, 1.0000001]")?, 0.0);
    assert_eq!(eval("Unequal[1, 2]")?, 1.0);
    assert_eq!(eval("Unequal[2, 2]")?, 0.0);
    assert_eq!(eval("Less[1, 2]")?, 1.0);
    assert_eq!(eval("Less[2, 2]")?, 0.0);
    assert_eq!(eval("Greater[2, 1]")?, 1.0);
    assert_eq!(eval("Greater[2, 2]")?, 0.0);
    assert_eq!(eval("LessEqual[2, 2]")?, 1.0);
    assert_eq!(eval("LessEqual[3, 2]")?, 0.0);
    assert_eq!(eval("GreaterEqual[2, 2]")?, 1.0);
    assert_eq!(eval("GreaterEqual[1, 2]")?, 0.0);
    assert_eq!(eval("Equal[-0.0, 0.0]")?, 1.0);
    assert_eq!(eval("Less[-1, 0]")?, 1.0);

    assert_eq!(eval("And[]")?, 1.0);
    assert_eq!(eval("And[5]")?, 1.0);
    assert_eq!(eval("And[0]")?, 0.0);
    assert_eq!(eval("And[1, 2]")?, 1.0);
    assert_eq!(eval("And[1, 0]")?, 0.0);
    assert_eq!(eval("And[1, 1, 0]")?, 0.0);
    assert_eq!(eval("And[1, 1, 1]")?, 1.0);

    assert_eq!(eval("Or[]")?, 0.0);
    assert_eq!(eval("Or[5]")?, 1.0);
    assert_eq!(eval("Or[0]")?, 0.0);
    assert_eq!(eval("Or[0, 1]")?, 1.0);
    assert_eq!(eval("Or[0, 0]")?, 0.0);

    assert_eq!(eval("Xor[]")?, 0.0);
    assert_eq!(eval("Xor[5]")?, 1.0);
    assert_eq!(eval("Xor[0]")?, 0.0);
    assert_eq!(eval("Xor[1, 0]")?, 1.0);
    assert_eq!(eval("Xor[1, 1]")?, 0.0);
    assert_eq!(eval("Xor[1, 1, 1]")?, 1.0);
    assert_eq!(eval("Xor[1, 0, 1]")?, 0.0);
    assert_eq!(eval("Xor[1, 2]")?, 0.0);

    assert_eq!(eval("Not[0]")?, 1.0);
    assert_eq!(eval("Not[5]")?, 0.0);
    assert_eq!(eval("Not[-0.0]")?, 1.0);
    assert_eq!(eval("Not[0.0001]")?, 0.0);
    Ok(())
}

#[test]
fn if_only_evaluates_the_selected_branch() -> TestResult {
    assert_eq!(eval("If[1, 42, 1 / 0]")?, 42.0);
    assert_eq!(eval("If[0, 1 / 0, 42]")?, 42.0);
    assert_eq!(eval("If[2, 10, 20]")?, 10.0);
    assert_eq!(eval("If[-1, 10, 20]")?, 10.0);
    assert_eq!(eval("If[0, 10, 20]")?, 20.0);
    assert_eq!(eval("If[Sin[0], 1, 2]")?, 2.0);
    assert_eq!(eval("If[1, 42, Sqrt[-1]]")?, 42.0);
    assert_eq!(eval("If[0, Sqrt[-1], 7]")?, 7.0);
    assert_eq!(eval("If[1, Sqrt[-1], 7]")?, 0.0);
    assert_eq!(eval("If[1, If[0, 99, 5], If[1, 100, 200]]")?, 5.0);
    assert_eq!(eval("If[0, If[0, 99, 5], If[1, 100, 200]]")?, 100.0);
    Ok(())
}

#[test]
fn random_functions_are_deterministic() -> TestResult {
    assert_eq!(eval("Random[2, 5]")?, 2.0);
    assert_eq!(eval("Random[2, 5]")?, 2.0);
    assert_eq!(eval("Random[-3, 5]")?, -3.0);
    assert_eq!(eval("Random[1.5, 2.5]")?, 1.5);
    assert_eq!(eval("Random[1, 2, 1]")?, 1.0);
    assert_eq!(eval("Random[]")?, 0.0);

    assert_eq!(eval("RandomInt[3, 9]")?, 3.0);
    assert_eq!(eval("RandomInt[3, 9]")?, 3.0);
    assert_eq!(eval("RandomInt[-4, 4]")?, -4.0);
    assert_eq!(eval("RandomInt[0, 1]")?, 0.0);
    assert_eq!(eval("RandomInt[]")?, 0.0);
    // Identical formulas in separate parse trees agree.
    let first = parse_function("Random[7, 100]")?;
    let second = parse_function("Random[7, 100]")?;
    assert_eq!(first.evaluate_zero(), second.evaluate_zero());
    Ok(())
}

#[test]
fn variables_default_to_zero_and_come_from_the_context() -> TestResult {
    let all_zero = [
        "value",
        "currentState",
        "delta",
        "time",
        "section",
        "speed",
        "leftDoors",
        "doors[-1]",
        "pluginState[271]",
        "trackDistance",
        "totallyUnknown",
        "unknown[42]",
        "value + currentState + delta + time + section + speed + doors",
    ];
    for source in all_zero {
        assert_eq!(eval(source)?, 0.0, "`{source}` should default to zero");
    }

    // `pi` is openBVE's built-in constant; context can override it explicitly.
    assert_close(eval("pi")?, PI);
    assert_close(eval("Sin[pi / 2]")?, 1.0);
    assert_close(eval("Cos[PI]")?, -1.0);
    let overridden = FunctionContext::new().with_variable("pi", 3.0);
    assert_eq!(eval_with("pi", &overridden)?, 3.0);
    assert_eq!(FunctionContext::new().get_variable("pi"), 0.0);

    let context = FunctionContext::new()
        .with_variable("value", 2.0)
        .with_variable("delta", 0.5)
        .with_variable("speed", 10.0)
        .with_variable("speed[0]", 4.0)
        .with_variable("doors[-1]", 0.75)
        .with_variable("pluginState[271]", 3.0)
        .with_variable("section", 4.0);

    assert_eq!(eval_with("value", &context)?, 2.0);
    assert_eq!(eval_with("delta", &context)?, 0.5);
    assert_eq!(eval_with("speed", &context)?, 10.0);
    assert_eq!(eval_with("speed[0]", &context)?, 4.0);
    assert_eq!(eval_with("doors[-1]", &context)?, 0.75);
    assert_eq!(eval_with("pluginState[271]", &context)?, 3.0);
    assert_eq!(eval_with("section", &context)?, 4.0);
    assert_eq!(eval_with("value + delta * 2", &context)?, 3.0);
    assert_eq!(
        eval_with("if[doors[-1] > 0.5, pluginState[271], 0]", &context)?,
        3.0
    );
    assert_eq!(eval_with("speed[1]", &context)?, 0.0);
    assert_eq!(eval_with("unknownVariable", &context)?, 0.0);

    // Variable and key casing is ignored.
    let upper = FunctionContext::new()
        .with_variable("VALUE", 2.5)
        .with_variable("Speed[0]", 3.0);
    assert_eq!(eval_with("value", &upper)?, 2.5);
    assert_eq!(eval_with("speed[0]", &upper)?, 3.0);
    assert_eq!(upper.get_variable("value"), 2.5);
    assert_eq!(upper.get_variable("VaLuE"), 2.5);
    assert_eq!(upper.get_variable("missing"), 0.0);
    assert_eq!(upper.get_indexed_variable("speed", 0), 3.0);
    assert_eq!(upper.get_indexed_variable("speed", 1), 0.0);

    // set_variable mutates and replaces existing values.
    let mut mutable = FunctionContext::new();
    mutable.set_variable("value", 1.0);
    assert_eq!(eval_with("value", &mutable)?, 1.0);
    mutable.set_variable("value", 7.0);
    assert_eq!(eval_with("value", &mutable)?, 7.0);
    mutable.set_indexed_variable("doors", -1, 0.25);
    assert_eq!(eval_with("doors[-1]", &mutable)?, 0.25);
    mutable.set_indexed_variable("doors", -1, 0.5);
    assert_eq!(eval_with("doors[-1]", &mutable)?, 0.5);
    assert_eq!(
        mutable,
        FunctionContext::new()
            .with_variable("value", 7.0)
            .with_variable("doors[-1]", 0.5)
    );
    Ok(())
}

#[test]
fn indexed_variables_support_expressions_and_rounding() -> TestResult {
    let context = FunctionContext::new()
        .with_variable("car", 2.0)
        .with_variable("speed[0]", 1.0)
        .with_variable("speed[1]", 7.0)
        .with_variable("speed[2]", 9.0)
        .with_variable("speed[-1]", 4.0)
        .with_variable("trackDistance[2]", 20.0);

    assert_eq!(eval_with("speed[car]", &context)?, 9.0);
    assert_eq!(eval_with("speed[car - 1]", &context)?, 7.0);
    assert_eq!(eval_with("speed[0 - 1]", &context)?, 4.0);
    assert_eq!(eval_with("trackDistance[car]", &context)?, 20.0);
    // Indices round to the nearest integer, ties to even.
    assert_eq!(eval_with("speed[0.6]", &context)?, 7.0);
    assert_eq!(eval_with("speed[0.5]", &context)?, 1.0);
    // 1.5 rounds to the even integer 2, which selects speed[2].
    assert_eq!(eval_with("speed[1.5]", &context)?, 9.0);
    assert_eq!(eval_with("speed[1.6]", &context)?, 9.0);
    // A division by zero inside the index becomes 0, selecting speed[0].
    assert_eq!(eval_with("speed[1 / 0]", &context)?, 1.0);
    // Out-of-range index expressions read as zero.
    assert_eq!(eval_with("speed[1e308]", &context)?, 0.0);
    Ok(())
}

#[test]
fn non_finite_context_values_are_guarded() -> TestResult {
    let nan = FunctionContext::new()
        .with_variable("value", f64::NAN)
        .with_variable("delta", f64::INFINITY)
        .with_variable("speed[0]", f64::NEG_INFINITY);
    assert_eq!(eval_with("value", &nan)?, 0.0);
    assert_eq!(eval_with("delta", &nan)?, 0.0);
    assert_eq!(eval_with("speed[0]", &nan)?, 0.0);
    assert_eq!(eval_with("value + 1", &nan)?, 1.0);
    assert_eq!(eval_with("if[value == 0, 5, 6]", &nan)?, 5.0);
    Ok(())
}

#[test]
fn state_function_rounds_and_checks_bounds() -> TestResult {
    let state = |source: &str, count: usize| -> Result<Option<usize>, FunctionError> {
        Ok(parse_function(source)?.evaluate_state_zero(count))
    };

    // Ties round to even: 0.5 -> 0, 1.5 -> 2, 2.5 -> 2.
    assert_eq!(state("0.5", 2)?, Some(0));
    assert_eq!(state("1.5", 2)?, None);
    assert_eq!(state("1.5", 3)?, Some(2));
    assert_eq!(state("2.5", 4)?, Some(2));
    assert_eq!(state("2.49", 3)?, Some(2));
    assert_eq!(state("2.51", 3)?, None);
    assert_eq!(state("0", 1)?, Some(0));
    assert_eq!(state("0", 0)?, None);
    assert_eq!(state("1", 1)?, None);
    assert_eq!(state("-0.4", 2)?, Some(0));
    assert_eq!(state("-0.5", 2)?, Some(0));
    assert_eq!(state("-0.6", 2)?, None);
    assert_eq!(state("-1", 5)?, None);
    assert_eq!(state("5", 5)?, None);
    assert_eq!(state("4.499", 5)?, Some(4));
    assert_eq!(state("4.5", 5)?, Some(4));
    assert_eq!(state("4.6", 5)?, None);
    assert_eq!(state("if[doors > 0.5, 1, 0]", 2)?, Some(0));

    let context = FunctionContext::new()
        .with_variable("value", 0.5)
        .with_variable("doors", 1.0);
    let formula = parse_function("value")?;
    assert_eq!(formula.evaluate_state(&context, 2), Some(0));
    let open = parse_function("if[doors > 0.5, 1, 0]")?;
    assert_eq!(open.evaluate_state(&context, 2), Some(1));

    let mut context = context;
    context.set_variable("value", 1.5);
    assert_eq!(formula.evaluate_state(&context, 2), None);
    assert_eq!(formula.evaluate_state(&context, 3), Some(2));
    let cycling = parse_function("Mod[value * 2, 3]")?;
    // value = 1.5 -> 3 -> 0, which is in range for three states.
    assert_eq!(cycling.evaluate_state(&context, 3), Some(0));
    Ok(())
}

#[test]
fn errors_carry_message_and_byte_offsets() -> TestResult {
    let cases: &[(&str, usize, &str)] = &[
        ("", 0, "empty"),
        ("   ", 0, "empty"),
        ("1 +", 3, "expected an expression"),
        ("1  ==  ", 7, "expected an expression"),
        ("* 1", 0, "expected an expression"),
        ("1 2", 2, "after the end"),
        ("(1 + 2", 6, "`)`"),
        ("1 + (2 * 3", 10, "`)`"),
        ("1 + 2)", 5, "after the end"),
        ("Min[1, 2", 8, "`]`"),
        ("a[1", 3, "`,` or `]`"),
        ("a[", 2, "expected an expression"),
        ("Min[1 2]", 6, "`,` or `]`"),
        ("Min[1, 2)", 8, "`,` or `]`"),
        ("Min[1,,2]", 6, "expected an expression"),
        ("Min[,1]", 4, "expected an expression"),
        ("Min[1,]", 6, "expected an expression"),
        ("Min[]", 0, "at least 2"),
        ("Min[1]", 0, "at least 2"),
        ("If[1,2]", 0, "exactly 3"),
        ("Subtract[1]", 0, "exactly 2"),
        ("Sqrt[1,2]", 0, "exactly 1"),
        ("Random[1]", 0, "0, 2, or 3"),
        ("foo[1,2]", 0, "unknown function"),
        ("foo[]", 0, "unknown function"),
        ("1..2", 0, "malformed number"),
        ("1e", 0, "malformed number"),
        ("1e+", 0, "malformed number"),
        ("12abc", 0, "malformed number"),
        ("1 = 2", 2, "`=`"),
        ("1 @ 2", 2, "unexpected character"),
        ("1 && 2", 3, "expected an expression"),
        ("a[0][1]", 4, "after the end"),
        ("a[1] b", 5, "after the end"),
        ("()", 1, "expected an expression"),
        ("[1]", 0, "expected an expression"),
        ("!", 1, "expected an expression"),
        ("-", 1, "expected an expression"),
        ("Min[1, 2]]", 9, "after the end"),
        ("1.2.3", 0, "malformed number"),
        ("1e3x", 0, "malformed number"),
        ("1 + )", 4, "expected an expression"),
        ("+ 1", 0, "expected an expression"),
        ("1 +", 3, "expected an expression"),
    ];
    for (source, position, fragment) in cases {
        assert_error(source, *position, fragment)?;
    }
    Ok(())
}

#[test]
fn validate_and_error_types_are_consistent() -> TestResult {
    assert!(validate_function("value + 1").is_ok());
    assert!(validate_function("Min[1, 2]").is_ok());
    assert!(validate_function("speed[0] >= 1 & !doors").is_ok());
    assert!(validate_function("").is_err());
    assert!(validate_function("Min[1,").is_err());
    assert!(validate_function("TranslateXFunction = value").is_err());

    let parse_error = expect_error("1 + * 2")?;
    let validate_error = match validate_function("1 + * 2") {
        Ok(()) => return Err("expected validation to fail".into()),
        Err(error) => error,
    };
    assert_eq!(parse_error, validate_error);
    assert_eq!(parse_error.position, 4);

    // Unknown one-argument bracket forms are indexed variables, known
    // functions must not be used as such.
    assert!(parse_function("foo[1]").is_ok());
    assert!(parse_function("foo[bar + 1]").is_ok());
    assert_eq!(eval("foo[1]")?, 0.0);
    assert_eq!(eval("foo[bar + 1]")?, 0.0);
    assert!(parse_function("Min[1, 2, 3]").is_ok());

    // A lone identifier (including a function name without arguments) is a
    // variable and therefore zero unless supplied by the context.
    assert_eq!(eval("Plus")?, 0.0);
    assert_eq!(eval("min")?, 0.0);
    Ok(())
}

#[test]
fn syntax_accepts_documented_edge_cases() -> TestResult {
    // Spaces around operators and commas.
    assert_eq!(eval("  Min [ 1 , 2 ]  ")?, 1.0);
    assert_eq!(eval("If[ 1 , 2 , 3 ]")?, 2.0);
    assert_eq!(eval("( ( 1 + 2 ) * 3 )")?, 9.0);
    // Deeply nested calls and chained comparisons.
    assert_eq!(eval("Max[Min[1, 2], Min[3, 4], 0.5]")?, 3.0);
    assert_eq!(eval("1 + 2 * 3 == 7 & 4 / 2 == 2")?, 1.0);
    assert_eq!(eval("!(1 > 2 | 3 < 2)")?, 1.0);
    // Exponents, leading dots and trailing dots in literals.
    assert_eq!(eval("1e3")?, 1000.0);
    assert_eq!(eval("1E-2")?, 0.01);
    assert_eq!(eval(".5")?, 0.5);
    assert_eq!(eval("5.")?, 5.0);
    // A long chain of the same operator remains left-associative.
    assert_eq!(eval("1 - 1 - 1 - 1 - 1")?, -3.0);
    assert_eq!(eval("1 | 0 | 0 | 0")?, 1.0);
    assert_eq!(eval("0 ^ 1 ^ 1 ^ 1")?, 1.0);
    // Unknown variables can be indexed with arbitrary expressions.
    assert_eq!(eval("pluginState[256 + 15]")?, 0.0);
    Ok(())
}

#[test]
fn realistic_animated_formulas_parse_and_evaluate() -> TestResult {
    // Mirrors the constructs found in real `.animated` assets: mixed-case
    // function names, `abs[...]`, `If[...]`, `Max[...]`, indexed train
    // variables and a bare `trackdistance` variable.
    let context = FunctionContext::new()
        .with_variable("leftDoors[0]", 1.0)
        .with_variable("trackDistance", 5.0)
        .with_variable("value", -2.0);
    let rotate_z = parse_function("Abs[value] + If[leftDoors[0] > 0.5, Max[trackDistance, 1], 0]")?;
    assert_eq!(rotate_z.evaluate(&context), 7.0);
    // With the all-zero context every variable (including `value`) is zero and
    // the `If` condition is false, so the formula evaluates to zero as well.
    assert_eq!(rotate_z.evaluate_zero(), 0.0);
    assert_eq!(rotate_z.evaluate_state_zero(8), Some(0));

    let translate_x = parse_function("if[doors == 0, 0, -0.5 * (value + delta * speedometer)]")?;
    let context = FunctionContext::new()
        .with_variable("doors", 1.0)
        .with_variable("value", 1.0)
        .with_variable("delta", 0.5)
        .with_variable("speedometer", 2.0);
    assert_eq!(translate_x.evaluate(&context), -1.0);
    assert_eq!(translate_x.evaluate_zero(), 0.0);

    // The obsolete RPN spelling is not valid infix notation; the animated
    // document parser preserves such keys without passing them here.
    assert!(validate_function("value 2 *").is_err());
    assert!(validate_function("doors 0.5 > 1 0 ?").is_err());
    Ok(())
}
