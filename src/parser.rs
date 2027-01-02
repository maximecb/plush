use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use crate::lexer::*;
use crate::ast::*;
use crate::symbols::Decl;

/// Parse an identifier that is not a reserved keyword
fn parse_name(input: &mut Lexer) -> Result<String, ParseError>
{
    let pos = input.get_pos();
    let ident = input.parse_ident()?;

    if is_reserved(&ident) {
        return ParseError::with_pos(
            &format!("`{}` is a reserved keyword and cannot be used as a name", ident),
            &pos
        );
    }

    Ok(ident)
}

/// Parse an atomic expression
fn parse_atom(input: &mut Lexer, prog: &mut Program) -> Result<ExprBox, ParseError>
{
    input.eat_ws()?;
    let ch = input.peek_ch();
    let pos = input.get_pos();

    match ch {
        '0'..='9' => {
            // Hexadecimal or binary integer literal
            if ch == '0' {
                let c1 = input.peek_ch_at(1);
                if c1 == 'x' {
                    input.advance_ascii(2);
                    let int_val = input.parse_int(16)?;
                    if int_val < i64::MIN.into() || int_val > i64::MAX.into() {
                        return input.parse_error("hex integer literal outside of int64 range");
                    }
                    return Ok(ExprBox::new(Expr::Int64(int_val as i64), pos));
                }
                if c1 == 'b' {
                    input.advance_ascii(2);
                    let int_val = input.parse_int(2)?;
                    if int_val < i64::MIN.into() || int_val > i64::MAX.into() {
                        return input.parse_error("binary integer literal outside of int64 range");
                    }
                    return Ok(ExprBox::new(Expr::Int64(int_val as i64), pos));
                }
            }

            // Decimal numeric value
            match input.parse_number()? {
                NumLit::Int64(int_val) => Ok(ExprBox::new(Expr::Int64(int_val), pos)),
                NumLit::Float64(float_val) => Ok(ExprBox::new(Expr::Float64(float_val), pos)),
            }
        }

        // String literal
        // Adjacent literals are not implicitly concatenated, so that a
        // missing comma in a list is an error and not a merged string
        '"' | '\'' => {
            let str_val = input.parse_str(ch)?;
            Ok(ExprBox::new(Expr::String(str_val), pos))
        }

        // Parenthesized expression
        '(' => {
            input.advance_ascii(1);
            let expr = parse_expr(input, prog)?;
            input.expect_token(")")?;
            Ok(expr)
        }

        // Array literal
        '[' => {
            input.advance_ascii(1);
            let exprs = parse_expr_list(input, prog, "]")?;
            Ok(ExprBox::new(Expr::Array { exprs }, pos))
        }

        // Dictionary literal
        '{' => {
            input.advance_ascii(1);
            parse_dict(input, prog, pos)
        }

        // Byte array literal
        '#' if input.peek_ch_at(1) == '[' => {
            input.advance_ascii(2);
            parse_bytearray(input, prog, pos)
        }

        // Host constant
        '$' => {
            input.advance_ascii(1);
            let name = input.parse_ident()?;
            ExprBox::new_ok(Expr::HostConst(name), pos)
        }

        // Lambda expression
        '|' => {
            let fun_id = parse_lambda(input, prog, pos)?;
            ExprBox::new_ok(
                Expr::Fun {
                    fun_id,
                    captured: Vec::default(),
                },
                pos,
            )
        }

        // Keyword literals (`true`, `false`, `nil`) or identifier
        'a'..='z' | 'A'..='Z' | '_' => {
            if ch == 't' && input.match_keyword("true")? {
                return Ok(ExprBox::new(Expr::True, pos));
            }
            if ch == 'f' && input.match_keyword("false")? {
                return Ok(ExprBox::new(Expr::False, pos));
            }
            if ch == 'n' && input.match_keyword("nil")? {
                return Ok(ExprBox::new(Expr::Nil, pos));
            }
            let ident = parse_name(input)?;
            Ok(ExprBox::new(Expr::Ident(ident), pos))
        }

        _ => input.parse_error("unknown atomic expression"),
    }
}

/// Parse a postfix expression
fn parse_postfix(input: &mut Lexer, prog: &mut Program) -> Result<ExprBox, ParseError>
{
    let mut base_expr = parse_atom(input, prog)?;

    loop
    {
        input.eat_ws()?;
        let pos = input.get_pos();

        match input.peek_ch() {
            // Function call
            '(' => {
                input.advance_ascii(1);
                let arg_exprs = parse_expr_list(input, prog, ")")?;

                // Add one to account for self in constructor and method calls
                if arg_exprs.len() + 1 > u8::MAX.into() {
                    return input.parse_error("too many arguments in function call");
                }

                base_expr = ExprBox::new(
                    Expr::Call {
                        callee: base_expr,
                        args: arg_exprs,
                    },
                    pos,
                );
            }

            // Array indexing
            '[' => {
                input.advance_ascii(1);
                let index_expr = parse_expr(input, prog)?;
                input.expect_token("]")?;

                base_expr = ExprBox::new(
                    Expr::Index {
                        base: base_expr,
                        index: index_expr,
                    },
                    pos,
                );
            }

            // Member operator (a.b)
            '.' => {
                input.advance_ascii(1);
                let field_name = input.parse_ident()?;

                base_expr = ExprBox::new(
                    Expr::Member {
                        base: base_expr,
                        field: field_name,
                    },
                    pos,
                );
            }

            // Instanceof operator
            'i' if input.match_keyword("instanceof")? => {
                input.eat_ws()?;
                let class_name = input.parse_ident()?;

                base_expr = ExprBox::new(
                    Expr::InstanceOf {
                        val: base_expr,
                        class_name,
                        class_id: ClassId::default(),
                    },
                    pos,
                );
            }

            // Postfix increment expression
            '+' if input.peek_ch_at(1) == '+' => {
                return input.parse_error(concat!(
                    "the postfix increment operator (i.e. i++) is not supported, ",
                    "use prefix increment (i.e. ++i) instead."
                ));
            }

            // Postfix decrement expression
            '-' if input.peek_ch_at(1) == '-' => {
                return input.parse_error(concat!(
                    "the postfix decrement operator (i.e. i--) is not supported, ",
                    "use prefix decrement (i.e. --i) instead."
                ));
            }

            _ => break,
        }
    }

    Ok(base_expr)
}

/// Check that an expression can be the target of an assignment.
/// Codegen only knows how to write to variables, fields and indices,
/// so anything else has to be rejected here.
fn check_assign_target(expr: &ExprBox) -> Result<(), ParseError>
{
    match expr.expr.as_ref() {
        Expr::Ident(_) | Expr::Member { .. } | Expr::Index { .. } => Ok(()),
        _ => ParseError::with_pos("invalid assignment target", &expr.pos)
    }
}

/// Parse an prefix expression
/// Note: this function should only call parse_postfix directly
/// to respect the priority of operations in C
fn parse_prefix(input: &mut Lexer, prog: &mut Program) -> Result<ExprBox, ParseError>
{
    input.eat_ws()?;
    let ch = input.peek_ch();
    let pos = input.get_pos();

    if input.peek_str("++") || input.peek_str("--") {
        return input.parse_error(
            "increment and decrement are statements and cannot be used as expressions"
        );
    }

    // Unary not expression (bitwise or logical not)
    if ch == '!' {
        input.eat_ch();
        let child = parse_prefix(input, prog)?;

        return ExprBox::new_ok(
            Expr::Unary {
                op: UnOp::Not,
                child
            },
            pos,
        );
    }

    // Unary minus expression
    if ch == '-' {
        input.eat_ch();
        let sub_expr = parse_prefix(input, prog)?;

        // If this is an integer or floating-point value, negate it
        let expr = match *sub_expr.expr {
            Expr::Int64(int_val) => Expr::Int64(-int_val),
            Expr::Float64(f_val) => Expr::Float64(-f_val),
            _ => Expr::Unary{
                op: UnOp::Minus,
                child: sub_expr.clone(),
            }
        };

        return ExprBox::new_ok(
            expr,
            sub_expr.pos
        );
    }

    // Unary plus expression
    if ch == '+' {
        input.eat_ch();
        let sub_expr = parse_prefix(input, prog)?;

        // If this is an integer or floating-point value, do nothing
        let expr = match sub_expr.expr.as_ref() {
            Expr::Int64(_) => sub_expr,
            Expr::Float64(_) => sub_expr,
            _ => return input.parse_error("unary plus operator applied to non-constant value")
        };

        return Ok(expr)
    }

    // Try to parse this as a postfix expression
    parse_postfix(input, prog)
}

/// Parse a list of argument expressions
fn parse_expr_list(input: &mut Lexer, prog: &mut Program, end_token: &str) -> Result<Vec<ExprBox>, ParseError>
{
    let mut arg_exprs = Vec::default();

    loop {
        input.eat_ws()?;

        if input.eof() {
            return input.parse_error("unexpected end of input in call expression");
        }

        if input.match_token(end_token)? {
            break;
        }

        // Parse one argument
        arg_exprs.push(parse_expr(input, prog)?);

        if input.match_token(end_token)? {
            break;
        }

        // If this isn't the last argument, there
        // has to be a comma separator
        input.expect_token(",")?;
    }

    Ok(arg_exprs)
}

// Parse a dictionary literal
fn parse_dict(
    input: &mut Lexer,
    prog: &mut Program,
    pos: SrcPos,
) -> Result<ExprBox, ParseError>
{
    // List of key, value pairs
    let mut pairs = Vec::default();

    loop
    {
        input.eat_ws()?;

        if input.eof() {
            return input.parse_error("unexpected end of input inside dictionary literal");
        }

        if input.match_token("}")? {
            break;
        }

        // Parse a field name
        input.eat_ws()?;
        let field_pos = input.get_pos();
        let ch = input.peek_ch();
        let quoted = ch == '\"' || ch == '\'';
        let field_name = if quoted {
            input.parse_str(ch)?
        } else {
            input.parse_ident()?
        };

        if pairs.iter().any(|(name, _)| *name == field_name) {
            return input.parse_error(&format!("duplicate field name \"{}\"", field_name));
        }

        // Parse the field value. Unquoted keys may omit `: expr`, which
        // evaluates the variable of the same name (`{ x }` -> `{ x: x }`).
        let field_expr = if input.match_token(":")? {
            parse_expr(input, prog)?
        } else if quoted {
            return input.parse_error("expected `:` after quoted dictionary key");
        } else if is_reserved(&field_name) {
            return ParseError::with_pos(
                &format!("`{}` is a reserved keyword and cannot be used as a name", field_name),
                &field_pos
            );
        } else {
            ExprBox::new(
                Expr::Ident(field_name.clone()),
                field_pos
            )
        };
        pairs.push((field_name, field_expr));

        // End of dict
        if input.match_token("}")? {
            break;
        }

        // If this isn't the last field, there
        // has to be a comma separator
        input.expect_token(",")?;
    }

    ExprBox::new_ok(
        Expr::Dict { pairs },
        pos
    )
}

// Maximum size of a bytearray literal in bytes
const MAX_BYTEARRAY_LITERAL_BYTES: usize = 32 * 1024 * 1024 * 1024;

// Parse a byte array literal
fn parse_bytearray(
    input: &mut Lexer,
    _prog: &mut Program,
    pos: SrcPos,
) -> Result<ExprBox, ParseError>
{
    let mut bytes: Vec<u8> = Vec::default();

    // Verify that a bytearray literal item is followed by whitespace,
    // a comment, a closing bracket, or end of input
    fn expect_delim(input: &Lexer) -> Result<(), ParseError>
    {
        if input.eof() {
            return Ok(());
        }

        let ch = input.peek_ch();

        if ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' || ch == ']' {
            return Ok(());
        }

        if input.peek_str("//") || input.peek_str("/*") {
            return Ok(());
        }

        input.parse_error("unexpected character in bytearray literal")
    }

    // Parse one or more unsigned decimal integers for .u8/.u16/.u32/.u64
    fn parse_uint_items<F>(
        input: &mut Lexer,
        max: i128,
        mut push: F,
    ) -> Result<(), ParseError>
    where
        F: FnMut(u64),
    {
        let mut count: usize = 0;

        // Read decimal integers until the next directive or closing bracket
        loop {
            input.eat_ws()?;

            let ch = input.peek_ch();

            if ch == ']' || ch == '.' || input.eof() {
                break;
            }

            if !ch.is_ascii_digit() {
                return input.parse_error("expected unsigned decimal integer in bytearray literal");
            }

            let val = input.parse_int(10)?;
            expect_delim(input)?;

            if val < 0 || val > max {
                return input.parse_error("integer out of range for bytearray directive");
            }

            push(val as u64);
            count += 1;
        }

        if count == 0 {
            return input.parse_error("expected at least one integer after bytearray directive");
        }

        Ok(())
    }

    // Parse one or more signed decimal integers for .i8/.i16/.i32/.i64
    fn parse_sint_items<F>(
        input: &mut Lexer,
        min: i128,
        max: i128,
        mut push: F,
    ) -> Result<(), ParseError>
    where
        F: FnMut(i64),
    {
        let mut count: usize = 0;

        // Read signed decimal integers until the next directive or closing bracket
        loop {
            input.eat_ws()?;

            let ch = input.peek_ch();

            if ch == ']' || ch == '.' || input.eof() {
                break;
            }

            let neg = if ch == '-' {
                input.eat_ch();
                true
            } else {
                false
            };

            if !input.peek_ch().is_ascii_digit() {
                return input.parse_error("expected signed decimal integer in bytearray literal");
            }

            let mag = input.parse_int(10)?;
            expect_delim(input)?;

            let val = if neg { -mag } else { mag };

            if val < min || val > max {
                return input.parse_error("integer out of range for bytearray directive");
            }

            push(val as i64);
            count += 1;
        }

        if count == 0 {
            return input.parse_error("expected at least one integer after bytearray directive");
        }

        Ok(())
    }

    // Parse one or more floating-point numbers for .f32/.f64
    fn parse_float_items(
        input: &mut Lexer,
        bytes: &mut Vec<u8>,
        is_f32: bool,
    ) -> Result<(), ParseError>
    {
        let mut count: usize = 0;

        // Read floating-point numbers until the next directive or closing bracket
        loop {
            input.eat_ws()?;

            let ch = input.peek_ch();

            if ch == ']' || ch == '.' || input.eof() {
                break;
            }

            let starts_num = ch.is_ascii_digit()
                || (ch == '-' && input.peek_ch_at(1).is_ascii_digit());

            if !starts_num {
                return input.parse_error("expected floating-point number in bytearray literal");
            }

            let num_str = input.read_numeric()?;
            expect_delim(input)?;

            if is_f32 {
                let val: f32 = match num_str.parse::<f32>() {
                    Ok(v) if v.is_finite() => v,
                    _ => return input.parse_error("invalid or out-of-range f32 in bytearray literal"),
                };
                bytes.extend_from_slice(&val.to_le_bytes());
            } else {
                let val: f64 = match num_str.parse::<f64>() {
                    Ok(v) if v.is_finite() => v,
                    _ => return input.parse_error("invalid or out-of-range f64 in bytearray literal"),
                };
                bytes.extend_from_slice(&val.to_le_bytes());
            }

            count += 1;
        }

        if count == 0 {
            return input.parse_error("expected at least one number after bytearray directive");
        }

        Ok(())
    }

    // Parse pairs of hexadecimal digits grouped on byte boundaries
    fn parse_hex(input: &mut Lexer, bytes: &mut Vec<u8>) -> Result<(), ParseError>
    {
        let mut num_bytes: usize = 0;

        // Read groups of hex digit pairs until the next directive or closing bracket
        loop {
            input.eat_ws()?;

            let ch = input.peek_ch();

            if ch == ']' || ch == '.' || input.eof() {
                break;
            }

            if !ch.is_ascii_hexdigit() {
                return input.parse_error("invalid hex digit in bytearray literal");
            }

            // Consume an even number of contiguous hex digits
            while input.peek_ch().is_ascii_hexdigit() {
                let d0 = input.eat_ch().to_digit(16).unwrap();

                let d1 = match input.peek_ch().to_digit(16) {
                    Some(d) => {
                        input.eat_ch();
                        d
                    }
                    None => return input.parse_error("invalid or incomplete hex byte"),
                };

                let byte = (d0 * 16 + d1) as u8;
                bytes.push(byte);
                num_bytes += 1;
            }

            expect_delim(input)?;
        }

        if num_bytes == 0 {
            return input.parse_error("expected hex bytes after .hex");
        }

        Ok(())
    }

    // Parse binary digits grouped in multiples of 4 bits, adding up to whole bytes
    fn parse_bin(input: &mut Lexer, bytes: &mut Vec<u8>) -> Result<(), ParseError>
    {
        let mut pending_hi: Option<u8> = None;
        let mut num_bytes: usize = 0;

        // Read nibble-aligned runs of binary digits until the next directive or closing bracket
        loop {
            input.eat_ws()?;

            let ch = input.peek_ch();

            if ch == ']' || ch == '.' || input.eof() {
                break;
            }

            if ch != '0' && ch != '1' {
                return input.parse_error("invalid binary digit in bytearray literal");
            }

            // Consume one or more contiguous 4-bit nibbles
            while input.peek_ch() == '0' || input.peek_ch() == '1' {
                let mut nibble: u8 = 0;

                for _ in 0..4 {
                    let d = input.eat_ch().to_digit(2);

                    if d.is_none() {
                        return input.parse_error("binary digits must be grouped in multiples of 4 bits");
                    }

                    nibble = (nibble << 1) + d.unwrap() as u8;
                }

                if let Some(hi) = pending_hi.take() {
                    bytes.push((hi << 4) | nibble);
                    num_bytes += 1;
                } else {
                    pending_hi = Some(nibble);
                }
            }

            expect_delim(input)?;
        }

        if pending_hi.is_some() {
            return input.parse_error("binary sequence must contain a whole number of bytes");
        }

        if num_bytes == 0 {
            return input.parse_error("expected binary digits after .bin");
        }

        Ok(())
    }

    // Parse a non-negative byte count for .zero
    fn parse_zero(input: &mut Lexer, bytes: &mut Vec<u8>) -> Result<(), ParseError>
    {
        input.eat_ws()?;

        if !input.peek_ch().is_ascii_digit() {
            return input.parse_error("expected non-negative byte count after .zero");
        }

        let count = input.parse_int(10)?;
        expect_delim(input)?;

        if count < 0 || count > MAX_BYTEARRAY_LITERAL_BYTES as i128 {
            return input.parse_error("bytearray literal exceeds maximum size");
        }

        let new_len = bytes.len().saturating_add(count as usize);

        if new_len > MAX_BYTEARRAY_LITERAL_BYTES {
            return input.parse_error("bytearray literal exceeds maximum size");
        }

        bytes.resize(new_len, 0);
        Ok(())
    }

    // Parse a double-quoted UTF-8 string literal for .utf8
    fn parse_utf8(input: &mut Lexer, bytes: &mut Vec<u8>) -> Result<(), ParseError>
    {
        input.eat_ws()?;

        if input.peek_ch() != '"' {
            return input.parse_error("expected double-quoted string literal after .utf8");
        }

        let s = input.parse_str('"')?;
        bytes.extend_from_slice(s.as_bytes());
        Ok(())
    }

    // Parse directives until the closing bracket
    loop {
        input.eat_ws()?;

        if input.eof() {
            return input.parse_error("unexpected end of input inside byte array literal");
        }

        if input.match_token("]")? {
            break;
        }

        if !input.match_char('.') {
            return input.parse_error("expected directive inside bytearray literal");
        }

        let dir = input.parse_ident()?;

        match dir.as_str() {
            "u8" => parse_uint_items(input, u8::MAX as i128, |v| bytes.push(v as u8))?,
            "u16" => parse_uint_items(input, u16::MAX as i128, |v| bytes.extend_from_slice(&(v as u16).to_le_bytes()))?,
            "u32" => parse_uint_items(input, u32::MAX as i128, |v| bytes.extend_from_slice(&(v as u32).to_le_bytes()))?,
            "u64" => parse_uint_items(input, u64::MAX as i128, |v| bytes.extend_from_slice(&v.to_le_bytes()))?,
            "i8" => parse_sint_items(input, i8::MIN as i128, i8::MAX as i128, |v| bytes.push(v as i8 as u8))?,
            "i16" => parse_sint_items(input, i16::MIN as i128, i16::MAX as i128, |v| bytes.extend_from_slice(&(v as i16).to_le_bytes()))?,
            "i32" => parse_sint_items(input, i32::MIN as i128, i32::MAX as i128, |v| bytes.extend_from_slice(&(v as i32).to_le_bytes()))?,
            "i64" => parse_sint_items(input, i64::MIN as i128, i64::MAX as i128, |v| bytes.extend_from_slice(&v.to_le_bytes()))?,
            "f32" => parse_float_items(input, &mut bytes, true)?,
            "f64" => parse_float_items(input, &mut bytes, false)?,
            "hex" => parse_hex(input, &mut bytes)?,
            "bin" => parse_bin(input, &mut bytes)?,
            "zero" => parse_zero(input, &mut bytes)?,
            "utf8" => parse_utf8(input, &mut bytes)?,
            _ => return input.parse_error(&format!("unknown directive '.{}' in bytearray literal", dir)),
        }
    }

    ExprBox::new_ok(
        Expr::ByteArray(bytes),
        pos
    )
}

struct OpInfo
{
    prec: usize,
    op: BinOp,
    len: usize,
}

/// Precedence level shared by all comparison operators (non-associative)
const CMP_PREC: usize = 9;

struct AssignOpInfo
{
    op: Option<BinOp>,
    len: usize,
}

#[inline(always)]
fn peek_assign_op(input: &Lexer) -> Option<AssignOpInfo>
{
    let c0 = input.peek_ch();
    let c1 = input.peek_ch_at(1);
    match c0 {
        '=' if c1 != '=' => Some(AssignOpInfo { op: None, len: 1 }),
        '+' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::Add), len: 2 }),
        '-' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::Sub), len: 2 }),
        '*' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::Mul), len: 2 }),
        '/' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::Div), len: 2 }),
        '%' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::Mod), len: 2 }),
        '&' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::BitAnd), len: 2 }),
        '^' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::BitXor), len: 2 }),
        '|' if c1 == '=' => Some(AssignOpInfo { op: Some(BinOp::BitOr), len: 2 }),
        '<' if c1 == '<' && input.peek_ch_at(2) == '=' => {
            Some(AssignOpInfo { op: Some(BinOp::LShift), len: 3 })
        }
        '>' if c1 == '>' && input.peek_ch_at(2) == '=' => {
            Some(AssignOpInfo { op: Some(BinOp::RShift), len: 3 })
        }
        _ => None,
    }
}

fn match_assign_op(input: &mut Lexer) -> Result<Option<AssignOpInfo>, ParseError>
{
    input.eat_ws()?;
    let Some(op) = peek_assign_op(input) else {
        return Ok(None);
    };
    input.advance_ascii(op.len);
    Ok(Some(op))
}

/// Precedence level of the ternary operator (a? b:c)
const TERNARY_PREC: usize = 12;

/// Peek a binary operator without consuming it using 1-byte dispatch.
/// Lower `prec` numbers mean higher precedence.
/// Follows C precedence except that bitwise &, ^, | bind tighter than
/// comparisons (like Python/Lua), so `x & 1 == 0` parses as `(x & 1) == 0`,
/// and all comparison operators share one non-associative level (`CMP_PREC`).
#[inline(always)]
fn peek_bin_op(input: &Lexer) -> Option<OpInfo>
{
    let c0 = input.peek_ch();
    let c1 = input.peek_ch_at(1);

    let (op, prec, len) = match c0 {
        '*' if c1 != '=' => (BinOp::Mul, 3, 1),
        '/' if c1 != '=' => (BinOp::Div, 3, 1),
        '%' if c1 != '=' => (BinOp::Mod, 3, 1),
        '+' if c1 != '=' => (BinOp::Add, 4, 1),
        '-' if c1 != '=' => (BinOp::Sub, 4, 1),
        '<' => match c1 {
            '<' if input.peek_ch_at(2) != '=' => (BinOp::LShift, 5, 2),
            '=' => (BinOp::Le, CMP_PREC, 2),
            '<' => return None,
            _ => (BinOp::Lt, CMP_PREC, 1),
        },
        '>' => match c1 {
            '>' if input.peek_ch_at(2) != '=' => (BinOp::RShift, 5, 2),
            '=' => (BinOp::Ge, CMP_PREC, 2),
            '>' => return None,
            _ => (BinOp::Gt, CMP_PREC, 1),
        },
        '&' => match c1 {
            '&' => (BinOp::And, 10, 2),
            '=' => return None,
            _ => (BinOp::BitAnd, 6, 1),
        },
        '^' if c1 != '=' => (BinOp::BitXor, 7, 1),
        '|' => match c1 {
            '|' => (BinOp::Or, 11, 2),
            '=' => return None,
            _ => (BinOp::BitOr, 8, 1),
        },
        '=' if c1 == '=' => (BinOp::Eq, CMP_PREC, 2),
        '!' if c1 == '=' => (BinOp::Ne, CMP_PREC, 2),
        _ => return None,
    };

    Some(OpInfo { prec, op, len })
}

/// Parse a complex infix expression using precedence climbing (zero heap Vecs).
fn parse_expr(input: &mut Lexer, prog: &mut Program) -> Result<ExprBox, ParseError>
{
    parse_expr_inner(input, prog, false)
}

fn parse_expr_before_assignment(input: &mut Lexer, prog: &mut Program) -> Result<ExprBox, ParseError>
{
    parse_expr_inner(input, prog, true)
}

fn parse_bin_expr(
    input: &mut Lexer,
    prog: &mut Program,
    max_prec: usize,
) -> Result<ExprBox, ParseError>
{
    let mut lhs = parse_prefix(input, prog)?;
    let mut last_was_cmp = false;

    loop {
        input.eat_ws()?;
        if input.eof() {
            break;
        }

        let Some(op_info) = peek_bin_op(input) else {
            break;
        };

        if op_info.prec > max_prec {
            break;
        }

        // Comparisons are non-associative, so reject chaining them without
        // parentheses (e.g. `a < b < c` or `1 == 2 == false`).
        if op_info.prec == CMP_PREC && last_was_cmp {
            return input.parse_error(
                "comparison operators cannot be chained without parentheses"
            );
        }

        input.advance_ascii(op_info.len);

        let rhs = parse_bin_expr(input, prog, op_info.prec - 1)?;
        let pos = lhs.pos;
        lhs = ExprBox::new(
            Expr::Binary {
                op: op_info.op,
                lhs,
                rhs,
            },
            pos,
        );
        last_was_cmp = op_info.prec == CMP_PREC;
    }

    Ok(lhs)
}

fn parse_expr_inner(
    input: &mut Lexer,
    prog: &mut Program,
    allow_assignment: bool,
) -> Result<ExprBox, ParseError>
{
    let mut lhs = parse_bin_expr(input, prog, TERNARY_PREC - 1)?;

    // Ternary operator (parse_bin_expr already consumed trailing whitespace)
    if input.peek_ch() == '?' {
        input.advance_ascii(1);
        let then_expr = parse_expr(input, prog)?;
        input.expect_token(":")?;
        let else_expr = parse_expr(input, prog)?;

        let pos = lhs.pos;
        lhs = ExprBox::new(
            Expr::Ternary {
                test_expr: lhs,
                then_expr,
                else_expr,
            },
            pos,
        );
        return Ok(lhs);
    }

    if !allow_assignment && peek_assign_op(input).is_some() {
        return input.parse_error(
            "assignment is a statement and cannot be used as an expression"
        );
    }

    Ok(lhs)
}

/// Parse an expression statement or assignment statement.
fn parse_expr_or_assign_stmt(input: &mut Lexer, prog: &mut Program, end_token: &str) -> Result<StmtBox, ParseError>
{
    input.eat_ws()?;
    let pos = input.get_pos();

    let inc_op = if input.match_token("++")? {
        Some(BinOp::Add)
    } else if input.match_token("--")? {
        Some(BinOp::Sub)
    } else {
        None
    };

    if let Some(op) = inc_op {
        let lhs = parse_postfix(input, prog)?;
        check_assign_target(&lhs)?;
        input.expect_token(end_token)?;

        let rhs = ExprBox::new(
            Expr::Binary {
                op,
                lhs: lhs.clone(),
                rhs: ExprBox::new(Expr::Int64(1), lhs.pos),
            },
            lhs.pos,
        );

        return StmtBox::new_ok(Stmt::Assign { lhs, rhs }, pos);
    }

    let lhs = parse_expr_before_assignment(input, prog)?;

    if let Some(op) = match_assign_op(input)? {
        check_assign_target(&lhs)?;
        let value = parse_expr(input, prog)?;
        input.expect_token(end_token)?;

        let rhs = match op.op {
            Some(op) => ExprBox::new(
                Expr::Binary {
                    op,
                    lhs: lhs.clone(),
                    rhs: value,
                },
                lhs.pos,
            ),
            None => value,
        };

        return StmtBox::new_ok(Stmt::Assign { lhs, rhs }, pos);
    }

    input.expect_token(end_token)?;

    // The REPL accepts any expression, so that its value can be printed
    if !prog.repl && !matches!(lhs.expr.as_ref(), Expr::Call { .. }) {
        return ParseError::with_pos(
            "only calls can be used as expression statements",
            &lhs.pos
        );
    }

    StmtBox::new_ok(Stmt::Expr(lhs), pos)
}

/// Parse a block statement
fn parse_block_stmt(input: &mut Lexer, prog: &mut Program) -> Result<StmtBox, ParseError>
{
    input.eat_ws()?;
    let pos = input.get_pos();
    input.expect_token("{")?;

    let mut stmts = Vec::default();

    loop
    {
        if input.eof() {
            return input.parse_error("unexpected end of input in block statement");
        }

        if input.match_token("}")? {
            break;
        }

        stmts.push(parse_stmt(input, prog)?);
    }

    return StmtBox::new_ok(
        Stmt::Block(stmts),
        pos,
    );
}

/// Parse a control-flow body (if/else/for/while/loop)
fn parse_control_body(input: &mut Lexer, prog: &mut Program) -> Result<StmtBox, ParseError>
{
    let stmt = parse_stmt(input, prog)?;

    if matches!(stmt.stmt.as_ref(), Stmt::Let { .. }) {
        return ParseError::with_pos(
            "declarations in control-flow bodies must be enclosed in curly braces",
            &stmt.pos,
        );
    }

    Ok(stmt)
}

/// Parse a statement
fn parse_stmt(input: &mut Lexer, prog: &mut Program) -> Result<StmtBox, ParseError>
{
    input.eat_ws()?;
    let pos = input.get_pos();

    match input.peek_ch() {
        '{' => return parse_block_stmt(input, prog),
        ';' => return input.parse_error("extraneous semicolon `;`"),

        'r' if input.match_keyword("return")? => {
            if input.match_token(";")? {
                return StmtBox::new_ok(Stmt::Return(ExprBox::new(Expr::Nil, pos)), pos);
            } else {
                let expr = parse_expr(input, prog)?;
                input.expect_token(";")?;
                return StmtBox::new_ok(Stmt::Return(expr), pos);
            }
        }

        'b' if input.match_keyword("break")? => {
            input.expect_token(";")?;
            return StmtBox::new_ok(Stmt::Break, pos);
        }

        'c' if input.match_keyword("continue")? => {
            input.expect_token(";")?;
            return StmtBox::new_ok(Stmt::Continue, pos);
        }

        'i' if input.match_keyword("if")? => {
            input.expect_token("(")?;
            let test_expr = parse_expr(input, prog)?;
            input.expect_token(")")?;

            let then_stmt = parse_control_body(input, prog)?;

            if input.match_keyword("else")? {
                let else_stmt = parse_control_body(input, prog)?;
                return StmtBox::new_ok(
                    Stmt::If {
                        test_expr,
                        then_stmt,
                        else_stmt: Some(else_stmt),
                    },
                    pos,
                );
            } else {
                return StmtBox::new_ok(
                    Stmt::If {
                        test_expr,
                        then_stmt,
                        else_stmt: None,
                    },
                    pos,
                );
            }
        }

        'l' if input.match_keyword("let")? => {
            let mutable = input.match_keyword("var")?;
            input.eat_ws()?;
            let var_name = parse_name(input)?;
            input.expect_token("=")?;
            let init_expr = parse_expr(input, prog)?;
            input.expect_token(";")?;

            return StmtBox::new_ok(
                Stmt::Let {
                    mutable,
                    var_name,
                    init_expr,
                    decl: None,
                },
                pos,
            );
        }

        'l' if input.match_keyword("loop")? => {
            let body_stmt = parse_control_body(input, prog)?;
            return StmtBox::new_ok(
                Stmt::For {
                    init_stmt: StmtBox::default(),
                    test_expr: ExprBox::new(Expr::True, pos),
                    incr_stmt: StmtBox::default(),
                    body_stmt,
                },
                pos,
            );
        }

        'w' if input.match_keyword("while")? => {
            input.expect_token("(")?;
            let test_expr = parse_expr(input, prog)?;
            input.expect_token(")")?;
            let body_stmt = parse_control_body(input, prog)?;
            return StmtBox::new_ok(
                Stmt::For {
                    init_stmt: StmtBox::default(),
                    test_expr,
                    incr_stmt: StmtBox::default(),
                    body_stmt,
                },
                pos,
            );
        }

        'f' if input.match_keyword("for")? => {
            input.expect_token("(")?;

            let init_stmt = if input.match_token(";")? {
                StmtBox::default()
            } else {
                parse_stmt(input, prog)?
            };

            let test_expr = if input.match_token(";")? {
                ExprBox::new(Expr::True, pos)
            } else {
                let expr = parse_expr(input, prog)?;
                input.expect_token(";")?;
                expr
            };

            let incr_stmt = if input.match_token(")")? {
                StmtBox::default()
            } else {
                parse_expr_or_assign_stmt(input, prog, ")")?
            };

            let body_stmt = parse_control_body(input, prog)?;

            return StmtBox::new_ok(
                Stmt::For {
                    init_stmt,
                    test_expr,
                    incr_stmt,
                    body_stmt,
                },
                pos,
            );
        }

        'f' if input.match_keyword("fun")? => {
            input.eat_ws()?;
            let name = parse_name(input)?;
            let fun_id = parse_function(input, prog, name, pos)?;
            let fun_name = prog.funs[&fun_id].name.clone();

            let fun_expr = ExprBox::new(
                Expr::Fun {
                    fun_id,
                    captured: Vec::default(),
                },
                pos,
            );

            return StmtBox::new_ok(
                Stmt::Let {
                    mutable: false,
                    var_name: fun_name,
                    init_expr: fun_expr,
                    decl: None,
                },
                pos,
            );
        }

        'a' if input.match_keyword("assert")? => {
            input.expect_token("(")?;
            let test_expr = parse_expr(input, prog)?;
            input.expect_token(")")?;
            input.expect_token(";")?;
            return StmtBox::new_ok(Stmt::Assert { test_expr }, pos);
        }

        't' if input.match_keyword("throw")? => {
            let expr = parse_expr(input, prog)?;
            input.expect_token(";")?;
            return StmtBox::new_ok(Stmt::Throw(expr), pos);
        }

        't' if input.match_keyword("try")? => {
            input.eat_ws()?;
            if input.peek_ch() != '{' {
                return input.parse_error("expected `{` after `try`");
            }
            let try_stmt = parse_block_stmt(input, prog)?;

            if !input.match_keyword("catch")? {
                return input.parse_error("expected `catch` after `try` block");
            }

            let catch_var = if input.match_token("(")? {
                input.eat_ws()?;
                let name = parse_name(input)?;
                input.expect_token(")")?;
                Some(name)
            } else {
                None
            };

            input.eat_ws()?;
            if input.peek_ch() != '{' {
                return input.parse_error("expected `{` for `catch` block");
            }
            let catch_stmt = parse_block_stmt(input, prog)?;

            return StmtBox::new_ok(
                Stmt::Try {
                    try_stmt,
                    catch_var,
                    catch_decl: None,
                    catch_stmt,
                },
                pos,
            );
        }

        'e' if input.peek_keyword("export") => {
            return ParseError::with_pos(
                "`export` is only allowed at the top level of a unit",
                &pos,
            );
        }

        _ => {}
    }

    parse_expr_or_assign_stmt(input, prog, ";")
}

/// Parse a function declaration
fn parse_function(input: &mut Lexer, prog: &mut Program, name: String, pos: SrcPos) -> Result<FunId, ParseError>
{
    let mut params = Vec::default();

    input.expect_token("(")?;

    loop
    {
        input.eat_ws()?;

        if input.eof() {
            return input.parse_error("unexpected end of input inside function parameter list");
        }

        if input.match_token(")")? {
            break;
        }

        // Parse one parameter
        let param_name = parse_name(input)?;

        if params.contains(&param_name) {
            return input.parse_error(&format!("duplicate parameter name \"{}\"", param_name));
        }

        params.push(param_name);

        if input.match_token(")")? {
            break;
        }

        // If this isn't the last argument, there
        // has to be a comma separator
        input.expect_token(",")?;
    }

    if params.len() > u8::MAX.into() {
        return input.parse_error("too many function parameters");
    }

    // Parse the function body (must be a block statement)
    let body = parse_block_stmt(input, prog)?;

    let fun = Function {
        name,
        params,
        body,
        num_locals: 0,
        captured: Default::default(),
        escaping: Default::default(),
        is_unit: false,
        pos,
        id: Default::default(),
        class_id: Default::default(),
    };

    let fun_id = prog.reg_fun(fun);
    Ok(fun_id)
}

/// Parse a lambda expression
fn parse_lambda(input: &mut Lexer, prog: &mut Program, pos: SrcPos) -> Result<FunId, ParseError>
{
    let mut params = Vec::default();

    input.expect_token("|")?;

    loop
    {
        input.eat_ws()?;

        if input.eof() {
            return input.parse_error("unexpected end of input inside lambda parameter list");
        }

        if input.match_token("|")? {
            break;
        }

        // Parse one parameter
        let param_name = parse_name(input)?;

        if params.contains(&param_name) {
            return input.parse_error(&format!("duplicate parameter name \"{}\"", param_name));
        }

        params.push(param_name);

        if input.match_token("|")? {
            break;
        }

        // If this isn't the last argument, there
        // has to be a comma separator
        input.expect_token(",")?;
    }

    if params.len() > u8::MAX.into() {
        return input.parse_error("too many function parameters");
    }

    input.eat_ws()?;

    let body = if input.peek_ch() == '{' {
        // Parse the function body (must be a block statement)
        parse_block_stmt(input, prog)?
    } else {
        let expr = parse_expr(input, prog)?;
        StmtBox::new(
            Stmt::Return(expr),
            pos
        )
    };

    let fun = Function {
        name: "lambda".to_owned(),
        params,
        body,
        num_locals: 0,
        captured: Default::default(),
        escaping: Default::default(),
        is_unit: false,
        pos,
        id: Default::default(),
        class_id: Default::default(),
    };

    let fun_id = prog.reg_fun(fun);
    Ok(fun_id)
}

/// Parse a class declaration
fn parse_class(
    input: &mut Lexer,
    prog: &mut Program,
    classes: &HashMap<String, ClassId>,
    pos: SrcPos
) -> Result<(String, ClassId), ParseError>
{
    input.eat_ws()?;
    let class_name = parse_name(input)?;

    if classes.contains_key(&class_name) {
        return ParseError::with_pos(
            &format!("duplicate class name \"{}\"", class_name),
            &pos
        );
    }

    // Parse the parent class name if present
    let parent_name = if input.match_keyword("extends")? {
        input.eat_ws()?;
        Some(parse_name(input)?)
    } else {
        None
    };

    input.expect_token("{")?;

    let mut methods = HashMap::default();

    loop
    {
        input.eat_ws()?;

        if input.eof() {
            return input.parse_error("unexpected end of input inside class declaration");
        }

        if input.match_token("}")? {
            break;
        }

        // Parse a method declaration
        let pos = input.get_pos();
        let method_name = input.parse_ident()?;

        if methods.contains_key(&method_name) {
            return input.parse_error(&format!("duplicate method name \"{}\"", method_name));
        }

        let fun_id = parse_function(input, prog, method_name.clone(), pos)?;

        if method_name == "init" && prog.funs[&fun_id].params.len() == 0 {
            return input.parse_error("the init method must have a `self` parameter");
        }

        methods.insert(method_name, fun_id);
    }

    let class_id = prog.reg_class(Class {
        name: class_name.clone(),
        parent_name,
        parent_id: ClassId::default(),
        has_children: false,
        fields: HashMap::default(),
        methods: methods.clone(),
        pos,
        id: ClassId::default(),
    });

    // Tag each method with the class id
    for (_, fun_id) in methods {
        prog.funs.get_mut(&fun_id).unwrap().class_id = class_id;
    }

    Ok((class_name, class_id))
}

/// Key under which a unit is registered in the program.
/// Imports resolve to canonical paths, so units have to be keyed the same
/// way. Keying them by the name the lexer was handed would let the entry
/// file, usually named by a relative path, slip past the import cycle
/// check and get parsed a second time under its canonical name.
pub fn unit_key(src_name: &str) -> String
{
    match std::fs::canonicalize(src_name) {
        Ok(path) => path.display().to_string(),

        // Not a file on disk, as is the case for an eval string
        Err(_) => src_name.to_string()
    }
}

/// Parse a single unit of source code (e.g. one source file)
pub fn parse_unit(input: &mut Lexer, prog: &mut Program) -> Result<FunId, ParseError>
{
    let unit_key = unit_key(&input.get_src_name());

    // Add a dummy unit to the map so we can avoid infinite import cycles
    prog.units.insert(unit_key.clone(), Unit::default());

    input.eat_ws()?;
    let unit_pos = input.get_pos();

    let mut imports = Vec::default();
    let mut classes = HashMap::default();
    let mut fun_names = HashSet::default();
    let mut exports = HashMap::default();
    let mut private = HashSet::default();
    let mut stmts = Vec::default();

    // Parse imports, which must be at the top of the unit
    loop
    {
        input.eat_ws()?;
        let pos = input.get_pos();

        if !input.match_keyword("from")? {
            break;
        }

        let mut import_path = String::new();

        // A path starting with `./` is relative to the importing file,
        // anything else names a standard library module
        input.eat_ws()?;
        let relative = input.match_token("./")?;

        // Parse path elements
        loop {
            // Path elements must be identifiers
            // We explicitly don't accept ".."
            let ident = input.parse_ident()?;
            import_path += &ident;

            // Start of imported symbols
            if input.match_keyword("import")? {
                break;
            }

            input.expect_token("/")?;
            import_path += "/";
        }

        // Assemble the key of the imported unit
        let full_path = if relative {
            let unit_path = unit_pos.get_src_name();
            let mut base_path = std::path::PathBuf::from(unit_path);
            base_path.pop();
            let mut full_path = base_path.join(&import_path);
            full_path.set_extension("psh");

            match std::fs::canonicalize(&full_path) {
                Ok(path) => path.display().to_string(),
                Err(_) => return ParseError::with_pos(
                    &format!("could not find imported file \"{}\"", full_path.display()),
                    &pos
                )
            }
        } else {
            let unit_key = crate::libstd::unit_key(&import_path);

            if crate::libstd::get_source(&unit_key).is_none() {
                return ParseError::with_pos(
                    &format!("unknown standard library module \"{}\"", import_path),
                    &pos
                );
            }

            unit_key
        };

        let mut symbols = Vec::new();
        let mut import_all = false;

        // Check if we should import all available symbols
        input.eat_ws()?;
        if input.match_token("*")? {
            import_all = true;
            input.expect_token(";")?;
        } else {
            // Parse list of imported symbols
            loop {
                input.eat_ws()?;
                symbols.push(parse_name(input)?);

                // End of import directive
                if input.match_token(";")? {
                    break;
                }

                input.expect_token(",")?;
            }
        }

        let import = Import {
            full_path,
            symbols,
            import_all,
            pos,
        };
        imports.push(import);
    }

    // Parse the imported units
    for import in &imports
    {
        if prog.units.contains_key(&import.full_path) {
            continue;
        }

        // Standard library modules are baked into the binary
        let mut input = match crate::libstd::get_source(&import.full_path) {
            Some(src) => Lexer::new(src, &import.full_path)?,
            None => Lexer::from_file(&import.full_path)?
        };

        parse_unit(&mut input, prog)?;
    }

    // Parse the unit body
    loop
    {
        input.eat_ws()?;
        let pos = input.get_pos();

        if input.eof() {
            break;
        }

        let export = input.match_keyword("export")?;
        input.eat_ws()?;

        if export && !input.peek_keyword("class") && !input.peek_keyword("let") && !input.peek_keyword("fun") {
            return ParseError::with_pos(
                "only `let`, `fun` and `class` declarations can be exported",
                &pos
            );
        }

        // Name and declaration of what this statement declares, if anything
        let mut declared = None;

        if input.match_keyword("class")? {
            let (name, id) = parse_class(input, prog, &classes, pos)?;
            classes.insert(name.clone(), id);
            declared = Some((name, Some(Decl::Class { id })));
            stmts.push(StmtBox::new(
                Stmt::ClassDecl { class_id: id },
                pos
            ));
        } else {
            let mut stmt = parse_stmt(input, prog)?;

            // If this is a top-level declaration
            if let Stmt::Let { init_expr, var_name, mutable, decl } = stmt.stmt.as_mut() {
                if export && *mutable {
                    return ParseError::with_pos(
                        "mutable globals declared with `let var` can't be exported",
                        &pos
                    );
                }

                // If this is a function declaration, add it to the
                // list of functions declared in this unit
                if let Expr::Fun { fun_id, .. } = init_expr.expr.as_ref() {
                    if !fun_names.insert(var_name.clone()) {
                        return ParseError::with_pos(
                            &format!("duplicate function name \"{}\"", var_name),
                            &stmt.pos
                        );
                    }

                    let fun_decl = if *mutable { None } else { Some(Decl::Fun { id: *fun_id }) };
                    declared = Some((var_name.clone(), fun_decl));
                }
                // If this is an immutable global (potentially exportable)
                else if *mutable == false {
                    // Assign a global index for the global variable
                    // We do this now so this is accessible during symbol resolution
                    let global_idx = prog.num_globals;
                    prog.num_globals += 1;
                    let global_decl = Decl::Global {
                        idx: global_idx,
                        mutable: false,
                    };
                    *decl = Some(global_decl);
                    declared = Some((var_name.clone(), Some(global_decl)));
                }
                else {
                    declared = Some((var_name.clone(), None));
                }
            }

            stmts.push(stmt);
        }

        match declared {
            Some((name, Some(decl))) if export => {
                if exports.insert(name.clone(), decl).is_some() {
                    return ParseError::with_pos(
                        &format!("duplicate exported name \"{}\"", name),
                        &pos
                    );
                }
            }
            Some((name, _)) => { private.insert(name); }
            None => {}
        }
    }

    let body = StmtBox::new(
        Stmt::Block(stmts),
        unit_pos
    );

    let mut name = input.get_src_name();
    if name == "" {
        name = "eval_str".into()
    }

    let unit_fn = Function {
        name,
        params: Default::default(),
        body,
        num_locals: 0,
        captured: Default::default(),
        escaping: Default::default(),
        is_unit: true,
        pos: unit_pos,
        id: Default::default(),
        class_id: Default::default(),
    };

    // Register the unit function in the initialization order
    // Imported units get initialized before the importer
    let unit_fn_id = prog.reg_fun(unit_fn);
    prog.init_order.push(unit_fn_id);

    let unit = Unit {
        imports,
        classes,
        exports,
        private,
        unit_fn: unit_fn_id,
    };

    // Add the unit to the program
    prog.units.insert(unit_key, unit);

    Ok(unit_fn_id)
}

pub fn parse_program(input: &mut Lexer) -> Result<Program, ParseError>
{
    let main_pos = input.get_pos();
    let mut prog = Program::new();
    let main_fn = parse_unit(input, &mut prog)?;
    prog.main_fn = main_fn;

    // The main unit function should be last in the initialization order
    assert!(prog.init_order.pop().unwrap() == main_fn);

    let mut init_stmts = Vec::new();

    // For each unit in the initialization order
    for fun_id in &prog.init_order {
        // Reference to this unit function
        let callee_expr = ExprBox::new(
            Expr::Ref {
                name: prog.funs[fun_id].name.clone(),
                decl: crate::symbols::Decl::Fun { id: *fun_id },
            },
            main_pos
        );

        // Call to the unit function
        let call_expr = ExprBox::new(
            Expr::Call {
                callee: callee_expr,
                args: vec![]
            },
            main_pos
        );

        init_stmts.push(StmtBox::new(
            Stmt::Expr(call_expr),
            main_pos
        ));
    }

    // Prepend the initialization code to the main unit function's body
    let main_fn = prog.funs.get_mut(&main_fn).unwrap();
    if let Stmt::Block(stmts) = main_fn.body.stmt.as_mut() {
        stmts.splice(0..0, init_stmts.iter().cloned());
    }

    Ok(prog)
}

pub fn parse_str(src: &str) -> Result<Program, ParseError>
{
    let mut input = Lexer::new(&src, "")?;
    parse_program(&mut input)
}

pub fn parse_file(file_name: &str) -> Result<Program, ParseError>
{
    let mut input = Lexer::from_file(file_name)?;

    // If a shebang line is present, treat it as a comment
    if input.match_chars(&['#', '!']) {
        input.eat_comment();
    }

    parse_program(&mut input)
}

#[cfg(test)]
mod tests
{
    use super::*;

    fn parse_ok(src: &str)
    {
        dbg!(src);
        let mut input = Lexer::new(&src, "").unwrap();
        parse_program(&mut input).unwrap();
    }

    fn parse_fails(src: &str)
    {
        dbg!(src);
        let result = Lexer::new(&src, "").and_then(|mut input| parse_program(&mut input));
        assert!(result.is_err());
    }

    fn parse_fails_with(src: &str, msg: &str)
    {
        dbg!(src);
        let result = Lexer::new(&src, "").and_then(|mut input| parse_program(&mut input));
        let err = result.unwrap_err();
        assert_eq!(err.msg, msg);
    }

    fn parse_file(file_name: &str)
    {
        dbg!(file_name);
        super::parse_file(file_name).unwrap();
    }

    #[test]
    fn simple_unit()
    {
        parse_ok("");
        parse_ok(" ");
        parse_ok("// Hi!\n ");
        parse_ok("/* Hi! */");
        parse_ok("/* Hi\nthere */");
        parse_ok("/* Hi\n/*there*/ */");
        let msg = "only calls can be used as expression statements";
        parse_fails_with("x;", msg);
        parse_fails_with("1;", msg);
        parse_fails_with("1; ", msg);
        parse_fails_with(" \"foobar\";", msg);
        parse_fails_with("'foo\\tbar\nbif';", msg);
        parse_fails_with("1_000_000;", msg);
        parse_fails_with("+3;", msg);
        parse_fails_with("+3.5;", msg);
        parse_fails_with("foo() + 1;", msg);
        parse_fails_with("flag && foo();", msg);

        // No semicolon
        parse_fails("x");
    }

    #[test]
    fn imports()
    {
        parse_ok("from ./examples/hershey_font import draw_thick_line;");
        parse_ok("from datetime import DateTime;");
        //parse_ok("from ./graphics import Vec3, Matrix;");
        //parse_ok("from ./csv import parse_csv;");
        //parse_ok("from ./foo/bar/bif import a, b, c;");
        //parse_ok("from audio import audio_open_device;");

        // An import that doesn't resolve to a file is an error, not a panic
        parse_fails("from ./no_such_file_anywhere import x;");
    }

    #[test]
    fn reserved_keywords()
    {
        let msg = |kw: &str| format!("`{}` is a reserved keyword and cannot be used as a name", kw);
        parse_fails_with("let true = 7;", &msg("true"));
        parse_fails_with("let export = 7;", &msg("export"));
        parse_fails_with("let try = 7;", &msg("try"));
        parse_fails_with("let catch = 7;", &msg("catch"));
        parse_fails_with("let throw = 7;", &msg("throw"));
        parse_fails_with("let var var = 5;", &msg("var"));
        parse_fails_with("fun if() {}", &msg("if"));
        parse_fails_with("fun f(x, nil) {}", &msg("nil"));
        parse_fails_with("let f = |x, class| x;", &msg("class"));
        parse_fails_with("class while {}", &msg("while"));
        parse_fails_with("class Foo extends class {}", &msg("class"));
        parse_fails_with("from ./examples/hershey_font import return;", &msg("return"));
        parse_fails_with("$println(instanceof);", &msg("instanceof"));
        parse_fails_with("let x = import;", &msg("import"));

        // Keywords reserved for future use
        parse_fails_with("let try = 1;", &msg("try"));
        parse_fails_with("fun f(match) {}", &msg("match"));
        parse_fails_with("let x = yield;", &msg("yield"));
        parse_fails_with("let f = |in| in;", &msg("in"));
        parse_fails_with("let typeof = 1;", &msg("typeof"));
        parse_fails_with("let const = 1;", &msg("const"));
        parse_fails_with("let as = 1;", &msg("as"));
        parse_fails_with("let super = 1;", &msg("super"));

        // Keywords are allowed as field and method names
        parse_ok("let x = { if: 1, class: 2 }; let y = x.if + x.class;");
        parse_ok("class Foo { loop(self) {} }");

        // Identifiers that merely start with a keyword
        parse_ok("let trueish = 1; let from_x = trueish;");

        // The from keyword is only special at the top of a unit
        parse_ok("fun f(from, to) { let x = from; }");
    }

    #[test]
    fn infix_exprs()
    {
        // Should parse
        parse_ok("let x = 1 + 2;");
        parse_ok("let x = 1 + 2 * 3;");
        parse_ok("let x = 1 + 2 + 3;");
        parse_ok("let x = 1 + 2 + 3 + 4;");
        parse_ok("let x = (1) + 2 + 3 * 4;");
        parse_ok("let x = 1 * -3;");

        // Parenthesized comparisons and comparisons joined by && / || are fine
        parse_ok("let x = (1 == 2) == false;");
        parse_ok("let x = (a < b) == (c < d);");
        parse_ok("let x = a < b && b < c;");
        parse_ok("let x = a == b || c != d;");
        parse_ok("let x = a < b ? c == d : e != f;");

        // Should not parse
        parse_fails("1 + 2 +;");
        let chain_err = "comparison operators cannot be chained without parentheses";
        parse_fails_with("let x = 1 == 2 == false;", chain_err);
        parse_fails_with("let x = a < b < c;", chain_err);
        parse_fails_with("let x = a <= b < c;", chain_err);
        parse_fails_with("let x = a < b == true;", chain_err);
        parse_fails_with("let x = a == b != c;", chain_err);
        parse_fails_with("let x = a + 1 < b + 2 == c;", chain_err);
        parse_fails_with("let x = a < b && c == d == e;", chain_err);
    }

    /// Format an expression with explicit parentheses around every compound
    /// node so tests can verify exact operator precedence and associativity
    fn fmt_expr(expr: &ExprBox) -> String
    {
        match expr.expr.as_ref() {
            Expr::True => "true".to_string(),
            Expr::False => "false".to_string(),
            Expr::Nil => "nil".to_string(),
            Expr::Int64(v) => v.to_string(),
            Expr::Float64(v) => v.to_string(),
            Expr::Ident(name) => name.clone(),

            Expr::Index { base, index } => {
                format!("{}[{}]", fmt_expr(base), fmt_expr(index))
            }

            Expr::Member { base, field } => {
                format!("{}.{}", fmt_expr(base), field)
            }

            Expr::InstanceOf { val, class_name, .. } => {
                format!("({} instanceof {})", fmt_expr(val), class_name)
            }

            Expr::Call { callee, args } => {
                let args_str = args.iter().map(fmt_expr).collect::<Vec<_>>().join(", ");
                format!("{}({})", fmt_expr(callee), args_str)
            }

            Expr::Unary { op, child } => {
                let op_str = match op {
                    UnOp::Minus => "-",
                    UnOp::Not => "!",
                };
                format!("({}{})", op_str, fmt_expr(child))
            }

            Expr::Binary { op, lhs, rhs } => {
                let op_str = match op {
                    BinOp::Mul => "*",
                    BinOp::Div => "/",
                    BinOp::Mod => "%",
                    BinOp::Add => "+",
                    BinOp::Sub => "-",
                    BinOp::LShift => "<<",
                    BinOp::RShift => ">>",
                    BinOp::BitAnd => "&",
                    BinOp::BitXor => "^",
                    BinOp::BitOr => "|",
                    BinOp::Le => "<=",
                    BinOp::Lt => "<",
                    BinOp::Ge => ">=",
                    BinOp::Gt => ">",
                    BinOp::Eq => "==",
                    BinOp::Ne => "!=",
                    BinOp::And => "&&",
                    BinOp::Or => "||",
                };
                format!("({} {} {})", fmt_expr(lhs), op_str, fmt_expr(rhs))
            }

            Expr::Ternary { test_expr, then_expr, else_expr } => {
                format!(
                    "({} ? {} : {})",
                    fmt_expr(test_expr),
                    fmt_expr(then_expr),
                    fmt_expr(else_expr),
                )
            }

            other => panic!("unexpected expr in fmt_expr: {:?}", other),
        }
    }

    /// Parse a single expression and assert its fully parenthesized AST shape
    fn assert_expr_parses_as(src: &str, expected: &str)
    {
        let mut input = Lexer::new(src, "").unwrap();
        let mut prog = Program::new();
        let expr = parse_expr(&mut input, &mut prog).unwrap();
        input.eat_ws().unwrap();
        assert!(input.eof(), "unparsed trailing input in {:?}", src);
        assert_eq!(fmt_expr(&expr), expected, "for input {:?}", src);
    }

    #[test]
    fn ternary_expr()
    {
        parse_ok("let a = 1? 2:3;");
        parse_ok("let a = 1? (2+3):4;");
        parse_ok("let a = c1 ? c2 ? 1 : 2 : 3;");
        parse_ok("let a = c1 ? 1 : c2 ? 2 : 3;");
        parse_ok("let a = (c1 ? x : y) + (c2 ? z : w);");
    }

    #[test]
    fn expr_operator_combinations()
    {
        // Arithmetic, shift, and left-associativity
        assert_expr_parses_as("a - b - c", "((a - b) - c)");
        assert_expr_parses_as("a / b * c % d", "(((a / b) * c) % d)");
        assert_expr_parses_as("a + b * c - d / e", "((a + (b * c)) - (d / e))");
        assert_expr_parses_as("a + b << c - d >> e", "(((a + b) << (c - d)) >> e)");

        // Bitwise precedence between shifts and comparisons
        assert_expr_parses_as("a | b ^ c & d", "(a | (b ^ (c & d)))");
        assert_expr_parses_as("a << 1 & b >> 2 ^ c | d", "((((a << 1) & (b >> 2)) ^ c) | d)");
        assert_expr_parses_as("a + b & c << d", "((a + b) & (c << d))");
        assert_expr_parses_as("x & 1 == 0", "((x & 1) == 0)");
        assert_expr_parses_as("a | b != c ^ d", "((a | b) != (c ^ d))");
        assert_expr_parses_as("a & b < c + d", "((a & b) < (c + d))");

        // Full chain from arithmetic through bitwise, comparisons, logical, and ternary
        assert_expr_parses_as(
            "a & 1 == 0 && b | 2 != 3 || c ^ 4 < 5",
            "((((a & 1) == 0) && ((b | 2) != 3)) || ((c ^ 4) < 5))",
        );
        assert_expr_parses_as(
            "a * 2 + 1 <= b << 1 && c >> 2 >= d - 1",
            "((((a * 2) + 1) <= (b << 1)) && ((c >> 2) >= (d - 1)))",
        );
        assert_expr_parses_as(
            "a && b || c ? d & 1 == 0 : e | 2 != 3",
            "(((a && b) || c) ? ((d & 1) == 0) : ((e | 2) != 3))",
        );
        assert_expr_parses_as(
            "a < 0 ? -1 : a > 0 ? 1 : 0",
            "((a < 0) ? -1 : ((a > 0) ? 1 : 0))",
        );
        assert_expr_parses_as(
            "a ? b ? 1 : 2 : 3",
            "(a ? (b ? 1 : 2) : 3)",
        );

        // Unary, postfix, and instanceof mixed with binary operators
        assert_expr_parses_as("!a && !b || !(c == d)", "(((!a) && (!b)) || (!(c == d)))");
        assert_expr_parses_as("!!a == !b", "((!(!a)) == (!b))");
        assert_expr_parses_as("-a * -b + -c", "(((-a) * (-b)) + (-c))");
        assert_expr_parses_as(
            "!a && b == -c.d[0]",
            "((!a) && (b == (-c.d[0])))",
        );
        assert_expr_parses_as(
            "a instanceof Foo && !b instanceof Bar",
            "((a instanceof Foo) && (!(b instanceof Bar)))",
        );
        assert_expr_parses_as(
            "a instanceof Int64 == true",
            "((a instanceof Int64) == true)",
        );
        assert_expr_parses_as(
            "f(a < b, c & 1 == 0) == g(d != e)",
            "(f((a < b), ((c & 1) == 0)) == g((d != e)))",
        );
        assert_expr_parses_as("(a < b) == (c < d)", "((a < b) == (c < d))");

        // Adjacent operators without whitespace
        assert_expr_parses_as("1+-2", "(1 + -2)");
        assert_expr_parses_as("a*-b/-c", "((a * (-b)) / (-c))");
        assert_expr_parses_as("a&1==0&&b|2!=3", "(((a & 1) == 0) && ((b | 2) != 3))");
        assert_expr_parses_as("a<<1|b>>2", "((a << 1) | (b >> 2))");
        assert_expr_parses_as("a==!b&&c!=!d", "((a == (!b)) && (c != (!d)))");
        assert_expr_parses_as("x<=-1||x>=-1", "((x <= -1) || (x >= -1))");
        assert_expr_parses_as("x==-1&&y!=-1", "((x == -1) && (y != -1))");

        // Compound expressions in assignments, indexing, literals, and lambdas
        parse_ok("x = a == b && c <= d || e >= f;");
        parse_ok("x += a << 1 | b & 3;");
        parse_ok("x &= a + b * c;");
        parse_ok("x <<= a & 3;");
        parse_ok("x >>= a + 1;");
        parse_ok("arr[i & 7] |= 1 << (k & 3);");
        parse_ok("let r = arr[i << 1 | 1] + obj.m(x & 3 == 0 ? 1 : 2);");
        parse_ok("let xs = [a < b, c == d, e & 1 != 0, f ? g : h];");
        parse_ok("let obj = { ok: a & 1 == 0 && b > 0, val: x << 2 | y & 3 };");
        parse_ok("let f = |x, y| x & 1 == 0 && y > 0 ? x + y : x - y;");
        parse_ok("let v = (a == 1 ? b : c) == d;");
    }

    #[test]
    fn globals()
    {
        parse_ok("let x = 1;");
        parse_ok("let x = 20;");
        parse_ok("let x = true; let y = false;");
        parse_ok("let var x = 1;");
        parse_ok("let var x = 2; fun main() {}");
        parse_ok("let v = -1;");
        parse_ok("let str = \"FOO\n\";");
        parse_ok("let str = 'foo\nbar';");

        // Regressions
        parse_ok("let g0 = 1;//\n//\n//\nlet g1 = 2;");

        // Missing semicolon
        parse_fails("let g = 2");
    }

    #[test]
    fn numeric_literals()
    {
        parse_ok("let g = 400_000;");
        parse_ok("let g = 1_000_000;");
        parse_ok("let f = 0.2;");
        parse_ok("let f = 4.567;");
        parse_ok("let f = 4.56e78;");
        parse_ok("let f = 4.5_6e8_0;");
        parse_ok("let g = 0xAA_BB_CC_DD;");

        // Separators must be single underscores between digits
        parse_fails("let g = 1__2;");
        parse_fails("let g = 1_;");
        parse_fails("let g = 0xF__F;");
        parse_fails("let g = 0xFF_;");
        parse_fails("let g = 0x_FF;");
        parse_fails("let f = 1__2.0;");
        parse_fails("let f = 1_.2;");
        parse_fails("let f = 1._2;");
        parse_fails("let f = 1.2__3;");
        parse_fails("let f = 1.2_;");
        parse_fails("let f = 10_e6;");
        parse_fails("let f = 10e_6;");
        parse_fails("let f = 1e2__3;");
        parse_fails("let f = 1e2_;");

        // A dot only starts a fractional part when a digit follows it, so
        // that a method can be called on an integer literal directly
        parse_ok("let g = 10.idiv(3);");
        parse_ok("let g = 3.max(7);");
        parse_ok("let g = 255.to_hex(2);");
        parse_ok("let g = 10.idiv(3).max(0);");
        parse_ok("let g = 400_000.idiv(7);");
        parse_ok("let g = -7.idiv(2);");

        // Floats keep their methods too, and the fractional part still wins
        parse_ok("let f = 4.5.floor();");
        parse_ok("let f = 4.56e78.floor();");

        // An `e` only starts an exponent within the number itself, so a
        // method starting with `e` can still be called on an int literal
        parse_ok("let f = 5.exp();");
        parse_ok("let f = 5.0.exp();");

        // An integer literal that doesn't fit in an int64 is an error,
        // rather than silently turning into a float
        parse_ok("let g = 9223372036854775807;");
        parse_fails("let g = 9223372036854775808;");
        parse_fails("let g = 10000000000000000000;");
        parse_fails("let g = 9_223_372_036_854_775_808;");

        // Too long to fit in any fixed-width accumulator either
        parse_fails(&format!("let g = {};", "9".repeat(50)));
        parse_fails(&format!("let g = {};", "9".repeat(400)));

        // Invalid format
        parse_fails("let f = 4..5;");
        parse_fails("let f = 4.5.;");

        // An exponent must have digits, and can't be silently truncated
        parse_fails("let f = 1e;");
        parse_fails("let f = 0e;");
        parse_fails("let f = 1E;");
        parse_fails("let f = 1e+;");
        parse_fails("let f = 1e-;");
        parse_fails("let f = 1e_5;");
        parse_fails("5exp;");
        parse_fails("let f = 4.5e;");
    }

    #[test]
    fn strings()
    {
        parse_ok("let c = 'f';");
        parse_ok("let c = '\n';");
        parse_ok("let s = \"foo\";");
        parse_ok("let s = \"foo\" + \"bar\";");

        // Hexadecimal escapes are limited to ASCII
        parse_ok("let s = \"\\x00\\x41\\x7F\";");
        parse_fails("let s = \"\\x80\";");
        parse_fails("let s = \"\\xFF\";");
        parse_fails("let s = \"\\x4\";");
        parse_fails("let s = \"\\x");

        // Unicode escapes
        parse_ok("let s = \"\\u{0}\\u{41}\\u{ff}\\u{1F600}\\u{10FFFF}\";");
        parse_ok("let s = '\\u{E9}';");
        parse_fails("let s = \"\\u41\";");
        parse_fails("let s = \"\\u{}\";");
        parse_fails("let s = \"\\u{41\";");
        parse_fails("let s = \"\\u{G}\";");
        parse_fails("let s = \"\\u{0000041}\";");
        parse_fails("let s = \"\\u{D800}\";");
        parse_fails("let s = \"\\u{110000}\";");
        parse_fails("let s = \"\\u{");

        // Adjacent string literals are not implicitly concatenated, so
        // that a missing comma is an error and not a merged string
        parse_fails("let s = \"foo\" \"bar\";");
        parse_fails("let s = \"foo\"\n\"bar\";");
        parse_fails("let s = 'foo' 'bar';");
        parse_fails("let a = [\"foo\" \"bar\"];");
        parse_fails("let a = [\"foo\"\n\"bar\"];");
        parse_fails("foo(\"a\" \"b\");");
        parse_fails("let d = { x: \"a\" \"b\" };");
    }

    #[test]
    fn call_expr()
    {
        parse_ok("foo();");
        parse_ok("foo(0);");
        parse_ok("foo(0,);");
        parse_ok("foo(0,1);");
        parse_ok("foo( 0 , 1 , 2 , );");
        parse_ok("let x = foo(0,1,2) + 3;");
        parse_ok("let x = foo(0,1,2) + bar();");
    }

    #[test]
    fn host_call()
    {
        parse_ok("$println(123);");
    }

    #[test]
    fn duplicate_top_level_functions()
    {
        parse_ok("fun first() {} fun second() {}");
        parse_fails_with(
            "fun first() {} fun first() {}",
            "duplicate function name \"first\""
        );
        parse_fails("let first = || {}; fun first() {}");

        let mut input = Lexer::new("fun first() {}\nfun first() {}", "src").unwrap();
        let err = parse_program(&mut input).unwrap_err();
        assert_eq!(err.pos.line_no(), 2);
        assert_eq!(err.pos.col_no(), 1);
    }

    #[test]
    fn fun_decl()
    {
        parse_ok("fun main() {}");
        parse_ok("fun main(argc, argv) { return 0; }");
        parse_ok("fun main(argc, argv) {}");

        parse_ok("fun foo() { /* hello! */}");
        parse_ok("fun foo() { {} }");
        parse_ok("fun foo() { return (0); }");
        parse_ok("fun foo() { return 0; }");
        parse_ok("fun foo() { return -2; }");
        parse_ok("fun foo() { return !1; }");
        parse_ok("fun foo() { let s = \"foo\"; return 77; }");
        parse_ok("fun foo() { let n = 333; return 77; }");
        parse_ok("fun foo() { return none; }");
        parse_ok("fun foo( a , b ) { return 77; }");

        // Should fail to parse
        parse_fails("fun foo();");
        parse_fails("fun foo() return 0;");
        parse_fails("fun f foo();");
        parse_fails("funx() {}");
    }

    #[test]
    fn local_vars()
    {
        parse_ok("fun main() { let x = 0; return; }");
        parse_ok("fun main() { let crc = 0xFFFFFFFF; return; }");
        parse_ok("fun main() { let x = 0; let y = x + 1; return; }");
        parse_ok("fun main() { let x = 0; foo(x); return; }");
        parse_ok("let global = 1; fun main() { let p = global + 1; return; }");
    }

    #[test]
    fn stmts()
    {
        parse_ok("let x = 3;");
        parse_ok("let str = 'foo';");
        parse_ok("let x = 3; let y = 5;");
        parse_ok("{ let x = 3; foo(x); } let y = 4;");

        parse_ok("let x = 3;");
        parse_ok("let x = 3; return x;");
        parse_ok("let x = 3; if (!x) x = 1;");
    }

    #[test]
    fn fun_expr()
    {
        parse_ok("let f = || {};");
        parse_ok("let f = |x| {};");
        parse_ok("let f = |x| x;");
        parse_ok("let f = |x| x + 1;");
        parse_ok("let f = |x| (x+1);");
        parse_ok("let f = |x,| {};");
        parse_ok("let f = |x,y| {};");
        parse_ok("let f = |x, y| { return 1; };");
        parse_fails("let f = |x,y,1| {};");
    }

    #[test]
    fn dicts()
    {
        // Literals
        parse_ok("let o = {};");
        parse_ok("let o = { x: 1, y: 2};");
        parse_ok("let o = { x: 1, y: 2, };");
        parse_ok("let o = { x: 1, y: 2, z };");
        parse_ok("let o = { A, B, C };");

        // With quoted field names
        parse_ok("let o = { 'x': 1, \"y\": 2, 'z w': 3 };");

        // A repeated field name silently overwrote the earlier one
        parse_fails("let o = { x: 1, x: 2 };");
        parse_fails("let o = { x: 1, y: 2, x: 3 };");
        parse_fails("let o = { x: 1, 'x': 2 };");

        // Shorthand only applies to non-keyword unquoted identifiers
        parse_fails("let o = { 'x' };");
        parse_fails("let o = { \"x\" };");
        parse_fails("let o = { class };");
        parse_fails("let o = { true };");
        parse_fails("let o = { A, B, A };");

        // Member operator
        parse_ok("let v = a.b;");
        parse_ok("a.b = c;");
    }

    #[test]
    fn arrays()
    {
        // Literals
        parse_ok("let a = [];");
        parse_ok("let a = [1];");
        parse_ok("let a = [1, 2];");
        parse_ok("let a = [ 1 , 2, 3 ];");

        // Single and double indexing
        parse_ok("let a = nil; let b = a[0];");
        parse_ok("let a = nil; let b = a[0][0];");
        parse_ok("let a = nil; a[0][0]();");

        // Methods
        parse_ok("let a = []; a.push(1);");
    }

    #[test]
    fn bytearrays()
    {
        parse_ok("let a = #[];");
        parse_ok("let a = #[ ];");

        // UTF-8 string directives
        parse_ok("let a = #[.utf8 \"ascii string foobar\"];");
        parse_ok("let a = #[.utf8 \"ascii string\\tfoobar\"];");
        parse_ok("let a = #[.utf8 \"hello\\u{E9}]//\"];");
        parse_ok("let a = #[.utf8 \"line 1\"\n  .utf8 \"line 2\"];");

        // Hex sequences
        parse_ok("let a = #[.hex FF];");
        parse_ok("let a = #[.hex FF AA BB];");
        parse_ok("let a = #[.hex 89504e47];");
        parse_ok("let a = #[.hex FF\n AA\n BB];");
        parse_ok("let a = #[.hex FF\n AA\n BB\n .utf8 \"ascii string\"];");
        parse_ok("let a = #[.hex FF\n .utf8 \"ascii string\"\n .hex CC];");
        parse_ok("let a = #[.hex\nFF\nAA\nBB\nCC];");

        // Binary sequences (8-bit and 4-bit nibble groups)
        parse_ok("let a = #[.bin 00000000];");
        parse_ok("let a = #[.bin 1000 0001];");
        parse_ok("let a = #[.bin 00000000 00000001];");
        parse_ok("let a = #[.bin 1000 0001 .hex FF .utf8 \"foobar\"];");

        // Integer directives
        parse_ok("let a = #[.u8 0 1 255];");
        parse_ok("let a = #[.u16 0 1_000 65_535];");
        parse_ok("let a = #[.u32 0 1_000_000 4_294_967_295];");
        parse_ok("let a = #[.u64 0 18_446_744_073_709_551_615];");
        parse_ok("let a = #[.i8 -128 0 127];");
        parse_ok("let a = #[.i16 -32_768 0 32_767];");
        parse_ok("let a = #[.i32 -2_147_483_648 0 2_147_483_647];");
        parse_ok("let a = #[.i64 -9_223_372_036_854_775_808 0 9_223_372_036_854_775_807];");

        // Floating-point and zero directives
        parse_ok("let a = #[.f32 0 1 -1 0.5 -3.14 1.5e-2];");
        parse_ok("let a = #[.f64 0.0 -0.0 1_000.25 1e100];");
        parse_ok("let a = #[.zero 0 .zero 4_096];");

        // Comments inside bytearray literals
        parse_ok("let a = #[ .u8 1 // comment\n 2 /* block */ 3 ];");

        // Old backslash commands are rejected
        parse_fails("let a = #[\\x FF];");
        parse_fails("let a = #[\\a hello];");
        parse_fails("let a = #[\\b 00000000];");

        // Unknown or empty directives
        parse_fails("let a = #[.foo 1];");
        parse_fails("let a = #[.hex];");
        parse_fails("let a = #[.bin];");
        parse_fails("let a = #[.u8];");
        parse_fails("let a = #[.i8];");
        parse_fails("let a = #[.f32];");
        parse_fails("let a = #[.zero];");
        parse_fails("let a = #[.utf8];");
        parse_fails("let a = #[.u8 .u16 1];");
        parse_fails("let a = #[. u8 1];");

        // Single-quoted strings are not allowed in .utf8
        parse_fails("let a = #[.utf8 'hello'];");

        // Adjacent strings without another .utf8 directive
        parse_fails("let a = #[.utf8 \"a\" \"b\"];");

        // Multiple counts after .zero
        parse_fails("let a = #[.zero 4 4];");

        // Hex/binary prefixes are not allowed in integer directives
        parse_fails("let a = #[.u8 0xFF];");
        parse_fails("let a = #[.u8 0b1010];");
        parse_fails("let a = #[.i32 0x10];");
        parse_fails("let a = #[.zero 0x10];");

        // Out-of-range integers
        parse_fails("let a = #[.u8 256];");
        parse_fails("let a = #[.u8 -1];");
        parse_fails("let a = #[.u16 65536];");
        parse_fails("let a = #[.u32 4294967296];");
        parse_fails("let a = #[.u64 18446744073709551616];");
        parse_fails("let a = #[.i8 -129];");
        parse_fails("let a = #[.i8 128];");
        parse_fails("let a = #[.i64 -9223372036854775809];");
        parse_fails("let a = #[.i64 9223372036854775808];");
        parse_fails("let a = #[.zero -1];");
        parse_fails(&format!("let a = #[.zero {}];", MAX_BYTEARRAY_LITERAL_BYTES + 1));

        // Invalid floats
        parse_fails("let a = #[.f32 .5];");
        parse_fails("let a = #[.f32 1.];");
        parse_fails("let a = #[.f32 1e40];");
        parse_fails("let a = #[.f64 1e400];");
        parse_fails("let a = #[.u8 1.5];");

        // Incomplete or badly grouped hex bytes
        parse_fails("let a = #[.hex F];");
        parse_fails("let a = #[.hex 8 9];");
        parse_fails("let a = #[.hex FF_AA];");
        parse_fails("let a = #[.hex 0xFF];");
        parse_fails("let a = #[.hex GG];");

        // Incomplete or badly grouped binary bytes
        parse_fails("let a = #[.bin 0000];");
        parse_fails("let a = #[.bin 100 00001];");
        parse_fails("let a = #[.bin 1000 0001 0000];");
        parse_fails("let a = #[.bin 1000_0001];");
        parse_fails("let a = #[.bin 10002000];");
    }

    #[test]
    fn classes()
    {
        parse_ok("class Foo {}");
        parse_ok("class Foo extends Bar {}");
        parse_ok("let x = 1; class Foo {} let y = 2;");
        parse_ok("class Foo { init(self) {} }");
        parse_ok("class Foo { init(self) { self.x = 1; } }");
        parse_ok("class Foo { init(self) { self.x = 1; } inc(self) { ++self.x; } }");
        parse_ok("let o = Foo();");
        parse_ok("let o = Foo(1, 2, 3);");

        parse_fails_with(
            "class Foo {} class Foo {}",
            "duplicate class name \"Foo\""
        );

        // A repeated method name silently overwrote the earlier one
        parse_fails("class Foo { m(self) {} m(self) {} }");
        parse_fails("class Foo { m(self) {} n(self) {} m(self) {} }");
        parse_fails("class Foo { init(self) {} init(self) {} }");

        // Distinct names in the same class are fine
        parse_ok("class Foo { init(self) {} m(self) {} n(self) {} }");
    }

    #[test]
    fn instanceof()
    {
        parse_ok("let value = a instanceof Foo;");
    }

    #[test]
    fn assign_stmt()
    {
        parse_ok("let var x = 1; x = 2;");
        parse_ok("let var x = 2; let var y = 3; x = 1; y = 2; x = x + y;");

        let msg = "assignment is a statement and cannot be used as an expression";
        parse_fails_with("let var a = 1; let b = (a = 3);", msg);
        parse_fails_with("let var flag = false; if (flag = true) {}", msg);
        parse_fails_with("let var a = 1; f(a = 3);", msg);
        parse_fails_with("let var a = 1; return a = 3;", msg);
        parse_fails_with("let var a = 1; let b = (a += 3);", msg);
        parse_fails_with("let var a = 1; a = b = 3;", msg);

        let msg = "increment and decrement are statements and cannot be used as expressions";
        parse_fails_with("let var a = 1; let b = ++a;", msg);
        parse_fails_with("let var a = 1; let b = --a;", msg);
    }

    #[test]
    fn extraneous_semicolons()
    {
        // A stray semicolon is an error everywhere a statement can appear,
        // not just at the top level of a unit
        parse_fails(";");
        parse_fails(";;;");
        parse_fails("let x = 1;;");
        parse_fails("{ ; }");
        parse_fails("fun f() { ; }");
        parse_fails("fun f() { ;;; }");
        parse_fails("fun f() { let x = 1;; }");
        parse_fails("fun f() { { ; } }");
        parse_fails("class C { m(self) { ; } }");

        // Including after statements that carry no semicolon of their own
        parse_fails("fun f() {};");
        parse_fails("if (1) {};");
        parse_fails("fun g() { fun f() {}; }");
        parse_fails("fun g() { if (1) {}; }");
        parse_fails("fun g() { while (1) { break; }; }");

        // An empty body still has to be written as a block
        parse_fails("while (1);");
        parse_fails("for (;;);");
        parse_fails("if (1);");
        parse_ok("while (1) {}");
        parse_ok("for (;;) {}");
        parse_ok("if (1) {}");
        parse_ok("fun f() {}");
        parse_ok("fun f() { {} }");

        // The semicolons a for loop owns are still its own
        parse_ok("for (let var i = 0; i < 10; ++i) {}");
    }

    #[test]
    fn if_stmt()
    {
        parse_ok("if (1) {}");
        parse_ok("if (1) {} else {}");
        parse_ok("if (1) { foo(); }");
        parse_ok("if (1) { foo(); } else { bar(); }");
    }

    #[test]
    fn control_flow_body_declarations()
    {
        let msg = "declarations in control-flow bodies must be enclosed in curly braces";

        parse_fails_with("if (true) let x = 1;", msg);
        parse_fails_with("if (true) {} else let x = 1;", msg);
        parse_fails_with("if (true) fun f() {}", msg);
        parse_fails_with("loop let x = 1;", msg);
        parse_fails_with("while (true) let x = 1;", msg);
        parse_fails_with("for (;;) let x = 1;", msg);

        parse_ok("if (true) { let x = 1; }");
        parse_ok("if (true) {} else if (false) {}");
        parse_ok("loop { let x = 1; break; }");
        parse_ok("while (false) { let x = 1; }");
        parse_ok("for (let var i = 0; i < 1; ++i) { let x = i; }");
    }

    #[test]
    fn loop_stmt()
    {
        parse_ok("loop { break; }");
    }

    #[test]
    fn while_stmt()
    {
        parse_ok("while (1) { foo(); }");
        parse_ok("let i = 0; while (i < n) { foo(); i = i + 1; }");

        // Common error, don't accept
        parse_fails("while (1);");
    }

    #[test]
    fn for_stmt()
    {
        parse_ok("for (let var i = 0; i < 10; ++i) {}");
        parse_ok("for (let var i = 0; i < 10; i = i + 1) {}");
        parse_ok("for (;; f()) {}");
        parse_ok("for (;;) {}");

        parse_fails_with(
            "for (;; i + 1) {}",
            "only calls can be used as expression statements"
        );

        // Common error, don't accept
        parse_fails("for (;;);");
    }

    #[test]
    fn regress_prefix_postfix()
    {
        parse_ok("return !a instanceof B;");
        parse_ok("return f() instanceof F;");
        parse_ok("return !f() instanceof F;");
    }

    #[test]
    fn regress_instanceof_keyword()
    {
        parse_ok("let value = a instanceof Foo;");
        parse_ok("let value = a instanceof\nFoo;");

        // `instanceof` must not match an identifier that merely starts with it
        parse_fails("a instanceofFoo;");
        parse_fails("a instanceof_t;");
        parse_fails("a instanceof2;");
    }

    #[test]
    fn assign_targets()
    {
        parse_ok("let var x = 1; x = 2;");
        parse_ok("let var x = 1; x += 2;");
        parse_ok("o.x = 2;");
        parse_ok("o.x.y += 2;");
        parse_ok("a[0] = 2;");
        parse_ok("a[0][1] <<= 2;");
        parse_ok("let var i = 0; ++i;");
        parse_ok("--o.x;");
        parse_ok("++a[i];");

        // Only variables, fields and indices can be assigned to
        parse_fails("1 = 2;");
        parse_fails("1 += 2;");
        parse_fails("'foo' = 2;");
        parse_fails("f() = 2;");
        parse_fails("(a + b) = 2;");
        parse_fails("nil = 2;");
        parse_fails("$println = 2;");
        parse_fails("++1;");
        parse_fails("--1;");
        parse_fails("++f();");

        // The lhs can't be part of a larger binary expression, which is
        // usually a `==` that was typed as `=`
        parse_fails("a * b = c;");
        parse_fails("a + b = c;");
        parse_fails("a == b = c;");
        parse_fails("a < b = c;");
        parse_fails("a && b = c;");
        parse_fails("a * b += c;");
        parse_fails("a + b * c = d;");

        // These still reach the assignment with a whole operand
        parse_ok("let var a = 1; a = b + c;");
        parse_ok("let var a = 1; a += b + c;");
        parse_ok("o.x[i + 1] = b * c;");
        parse_ok("(a) = b;");

        // Assignments cannot be nested inside expressions or assignments
        parse_fails("let var a = 1; a = b = c;");
        parse_fails("a ? b : c = d;");
    }

    #[test]
    fn dup_params()
    {
        parse_ok("fun f(a, b) {} fun g(a, b) {}");
        parse_ok("let f = |a, b| {};");

        parse_fails("fun f(a, a) {}");
        parse_fails("fun f(a, b, a) {}");
        parse_fails("let f = |a, a| {};");
        parse_fails("class C { m(self, x, x) {} }");
    }

    #[test]
    fn int_literal_overflow()
    {
        parse_ok("let x = 0x7FFFFFFFFFFFFFFF;");
        parse_ok("let x = 0b111111111111111111111111111111111111111111111111111111111111111;");

        // Just outside the int64 range
        parse_fails("let x = 0x8000000000000000;");

        // Literals too long for the accumulator must not overflow it
        parse_fails("let x = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF;");
        parse_fails(&format!("let x = 0b{};", "1".repeat(200)));
        parse_fails(&format!("let x = 0x{};", "F".repeat(1000)));
    }

    #[test]
    fn std_imports()
    {
        // Standard library modules are baked into the binary and
        // imported without a leading `./`
        parse_ok("from random import *;");
        parse_ok("from random import Xoshiro128;");
        parse_ok("from math import PI, deg_to_rad, rad_to_deg;");
        parse_ok("from fft import fft, ifft, hann_window;");

        parse_fails("from nosuchmodule import *;");
        parse_fails("from ./random import *;");
    }

    #[test]
    fn regress_import_cycle_parsed_once()
    {
        // The entry file is named by a relative path here, but the import
        // that cycles back to it resolves to a canonical one. Both have to
        // land on the same unit, otherwise it gets parsed twice and its
        // top-level body runs twice.
        let mut input = Lexer::from_file("tests/import_circ1.psh").unwrap();
        let prog = parse_program(&mut input).unwrap();

        assert!(prog.units.len() == 2);

        // parse_program pops the main unit, leaving only the imported one
        assert!(prog.init_order.len() == 1);
    }

    #[test]
    fn exports()
    {
        // Valid top-level exports
        parse_ok("export let X = 1;");
        parse_ok("export let f = || 1;");
        parse_ok("export fun foo(a) { return a; }");
        parse_ok("export class Foo { init(self) {} }");
        parse_ok("export /* comment */ fun foo() {}");

        // Identifiers starting with `export` remain valid
        parse_ok("let exported = 1; fun export_val() { return exported; }");

        // Mutable globals cannot be exported
        let mut_msg = "mutable globals declared with `let var` can't be exported";
        parse_fails_with("export let var x = 1;", mut_msg);
        parse_fails_with("export let var f = || {};", mut_msg);

        // Only declarations can be exported
        let decl_msg = "only `let`, `fun` and `class` declarations can be exported";
        parse_fails_with("export if (true) {}", decl_msg);
        parse_fails_with("export foo();", decl_msg);
        parse_fails_with("export return 1;", decl_msg);
        parse_fails_with("export {}", decl_msg);
        parse_fails_with("export;", decl_msg);
        parse_fails_with("export", decl_msg);

        // Exports are only allowed at the top level
        let top_msg = "`export` is only allowed at the top level of a unit";
        parse_fails_with("{ export let x = 1; }", top_msg);
        parse_fails_with("fun f() { export let x = 1; }", top_msg);
        parse_fails_with("if (true) export let x = 1;", top_msg);
        parse_fails_with("while (false) { export fun g() {} }", top_msg);

        // Duplicate exported names are rejected
        parse_fails_with("export let x = 1; export let x = 2;", "duplicate exported name \"x\"");
        parse_fails_with("export class Foo {} export let Foo = 1;", "duplicate exported name \"Foo\"");
        parse_fails_with("export fun f() {} export let f = 1;", "duplicate exported name \"f\"");
        parse_fails_with("export fun f() {} export fun f() {}", "duplicate function name \"f\"");
    }

    #[test]
    fn try_catch_throw()
    {
        // Valid forms
        parse_ok("throw 1;");
        parse_ok("throw 'err';");
        parse_ok("throw foo(1, 2);");
        parse_ok("try {} catch (e) {}");
        parse_ok("try {} catch {}");
        parse_ok("try { throw 1; } catch (e) { throw e; }");
        parse_ok("try { try { throw 1; } catch (a) { throw a; } } catch (b) {}");

        // Invalid forms
        parse_fails("throw;");
        parse_fails("try {}");
        parse_fails("try foo(); catch (e) {}");
        parse_fails("try {} catch (e) foo();");
        parse_fails("try {} catch () {}");
        parse_fails("try {} catch (if) {}");
        parse_fails("catch (e) {}");
    }

    #[test]
    fn tests_examples()
    {
        // Make sure that we can parse our test and example files
        parse_file("tests/empty.psh");
        parse_file("tests/fact.psh");
        parse_file("examples/helloworld.psh");
        parse_file("examples/fib.psh");
    }

    #[test]
    fn numeric_literal_values_and_edges()
    {
        // Verify exact parsed AST values (not just parse_ok)
        assert_expr_parses_as("0", "0");
        assert_expr_parses_as("400_000", "400000");
        assert_expr_parses_as("9223372036854775807", "9223372036854775807");
        assert_expr_parses_as("0xFF_00", "65280");
        assert_expr_parses_as("0b1010_0101", "165");
        assert_expr_parses_as("0.2", "0.2");
        assert_expr_parses_as("4.5_6e2", "456");
        assert_expr_parses_as("1e-5", "0.00001");
        assert_expr_parses_as("1.5E+3", "1500");
        assert_expr_parses_as("10.idiv(3)", "10.idiv(3)");

        // An integer part exceeding i64::MAX still becomes Float64 if followed by `.` or `e`/`E`
        assert_expr_parses_as("100000000000000000000.0", "100000000000000000000");
        assert_expr_parses_as("100000000000000000000e0", "100000000000000000000");
        parse_ok("let f = 9_999_999_999_999_999_999_999.5;");
        parse_fails_with(
            "let g = 9223372036854775808;",
            "integer literal outside of int64 range",
        );

        // Hex and binary literal edge cases
        parse_fails("let x = 0x;");
        parse_fails("let x = 0b;");
        parse_fails("let x = 0b1__0;");
        parse_fails("let x = 0b_1;");
        parse_fails("let x = 0b1_;");
        parse_fails("let x = 0b2;");
        parse_fails("let x = 0X10;");
        parse_fails("let x = 0B10;");
        parse_fails_with(
            "let x = 0b1000000000000000000000000000000000000000000000000000000000000000;",
            "binary integer literal outside of int64 range",
        );
    }

    #[test]
    fn stmt_keyword_prefixes()
    {
        // Identifiers starting with statement keywords must fall through to
        // expression/assignment statements rather than triggering keyword dispatch
        for name in [
            "return_val",
            "break_it",
            "continue_fn",
            "iffy",
            "let_go",
            "loop_it",
            "while_x",
            "for_each",
            "fun_time",
            "assert_eq",
            "throw_up",
            "try_it",
            "export_it",
        ] {
            parse_ok(&format!("{}();", name));
            parse_ok(&format!("{} = 1;", name));
            parse_ok(&format!("{} += 2;", name));
        }
    }

    #[test]
    fn postfix_inc_dec_and_unary_plus()
    {
        let inc_msg = concat!(
            "the postfix increment operator (i.e. i++) is not supported, ",
            "use prefix increment (i.e. ++i) instead."
        );
        let dec_msg = concat!(
            "the postfix decrement operator (i.e. i--) is not supported, ",
            "use prefix decrement (i.e. --i) instead."
        );

        parse_fails_with("i++;", inc_msg);
        parse_fails_with("let x = i++;", inc_msg);
        parse_fails_with("a.b++;", inc_msg);
        parse_fails_with("i--;", dec_msg);
        parse_fails_with("let x = i--;", dec_msg);
        parse_fails_with("a[0]--;", dec_msg);

        // Unary plus only folds numeric literals
        assert_expr_parses_as("+3", "3");
        assert_expr_parses_as("+3.5", "3.5");
        assert_expr_parses_as("-+3", "-3");
        let plus_msg = "unary plus operator applied to non-constant value";
        parse_fails_with("let x = +a;", plus_msg);
        parse_fails_with("let x = +(1 + 2);", plus_msg);
        parse_fails_with("let x = +true;", plus_msg);
    }

    #[test]
    fn compound_assign_ops()
    {
        let ops = ["=", "+=", "-=", "*=", "/=", "%=", "&=", "^=", "|=", "<<=", ">>="];
        let expr_msg = "assignment is a statement and cannot be used as an expression";

        for op in ops {
            parse_ok(&format!("x {} 1;", op));
            parse_ok(&format!("x{}1;", op));
            parse_fails_with(&format!("let b = (a {} 1);", op), expr_msg);
            parse_fails_with(&format!("f(a {} 1);", op), expr_msg);
        }

        // Split operators with whitespace must not parse as compound assignments
        parse_fails("x + = 1;");
        parse_fails("x << = 1;");
        parse_fails("x >> = 1;");
    }

    #[test]
    fn incomplete_and_boundary_errors()
    {
        // Ternary precedence and incomplete ternaries
        assert_expr_parses_as("1 + a ? b : c", "((1 + a) ? b : c)");
        parse_fails("let x = a ? b;");
        parse_fails("let x = a ? b :;");
        parse_fails("let x = a ? : c;");
        parse_fails("let x = a ? b = 1 : c;");

        // Unterminated delimiters and missing operands
        for src in [
            "let x = (1 + 2;",
            "let x = [1, 2;",
            "let x = { a: 1;",
            "let x = #[.u8 1;",
            "fun f(a, b",
            "fun f() {",
            "class C {",
            "let f = |a, b",
            "let x = a +;",
            "let x = !;",
        ] {
            parse_fails(src);
        }

        // Class init method requires self
        parse_fails_with(
            "class Foo { init() {} }",
            "the init method must have a `self` parameter",
        );

        // Call argument and parameter limits
        let too_many_args = (0..255).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
        parse_fails_with(
            &format!("f({});", too_many_args),
            "too many arguments in function call",
        );

        let too_many_params = (0..256).map(|i| format!("p{}", i)).collect::<Vec<_>>().join(", ");
        parse_fails_with(
            &format!("fun f({}) {{}}", too_many_params),
            "too many function parameters",
        );
        parse_fails_with(
            &format!("let f = |{}| 0;", too_many_params),
            "too many function parameters",
        );
    }
}
