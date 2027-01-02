use crate::array::Array;
use crate::dict::Dict;
use crate::ast::*;
use crate::vm::Actor;
use crate::value::*;
use crate::str::Str;
use crate::*;
use crate::host::{HostFnId, HostResult};

pub(crate) fn identity_method(_actor: &mut Actor, self_val: Value) -> HostResult
{
    self_val.into()
}

// `to_f` on a float and `to_s` on a string both hand back self. They are
// named here so that the host function table can find them by id
pub(crate) use self::identity_method as float64_to_f;
pub(crate) use self::identity_method as string_to_s;

pub(crate) fn true_to_s(actor: &mut Actor, _v: Value) -> HostResult
{
    actor.intern_str("true").into()
}

pub(crate) fn false_to_s(actor: &mut Actor, _v: Value) -> HostResult
{
    actor.intern_str("false").into()
}

pub(crate) fn nil_to_s(actor: &mut Actor, _v: Value) -> HostResult
{
    actor.intern_str("nil").into()
}

pub(crate) fn int64_abs(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    match v.checked_abs() {
        Some(abs) => actor.int64(abs).into(),
        None => error!("integer overflow in abs()"),
    }
}

/// Return -1, 0, or 1 according to the sign of the integer
pub(crate) fn int64_sign(_actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    Value::fixnum(v.signum()).into()
}

pub(crate) fn int64_min(actor: &mut Actor, v: Value, other: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    let other = unwrap_i64!(other);
    actor.int64(v.min(other)).into()
}

pub(crate) fn int64_max(actor: &mut Actor, v: Value, other: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    let other = unwrap_i64!(other);
    actor.int64(v.max(other)).into()
}

/// Truncated integer division. The `/` operator always yields a float, so
/// this is how integer code divides without leaving the integer domain.
pub(crate) fn int64_idiv(actor: &mut Actor, v: Value, other: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    let other = unwrap_i64!(other);

    match v.checked_div(other) {
        Some(q) => actor.int64(q).into(),
        None if other == 0 => error!("division by zero in idiv()"),
        None => error!("integer overflow in idiv()"),
    }
}

pub(crate) fn int64_clip(actor: &mut Actor, v: Value, min: Value, max: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    let min = unwrap_i64!(min);
    let max = unwrap_i64!(max);

    if min > max {
        error!("min must be less than or equal to max in clip()");
    }

    actor.int64(v.clamp(min, max)).into()
}

pub(crate) fn int64_to_f(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    actor.float64(v as f64).into()
}

pub(crate) fn int64_to_s(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    let s = format!("{}", v);

    actor.gc_check(Str::alloc_size(32), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

pub(crate) fn int64_comma_sep(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    let s = utils::thousands_sep(v);

    actor.gc_check(Str::alloc_size(s.len()), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

pub(crate) fn int64_to_hex(actor: &mut Actor, v: Value, digits: Value) -> HostResult
{
    let v = unwrap_i64!(v);
    let digits = unwrap_usize!(digits);
    let s = format!("{:0width$x}", v, width = digits);

    actor.gc_check(Str::alloc_size(32 + digits), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

pub(crate) fn float64_abs(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(if v > 0.0 { v } else { -v }).into()
}

/// Return -1, 0, or 1 as an integer according to the sign of the float.
/// Rejects NaN, which has no sign.
pub(crate) fn float64_sign(_actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);

    if v.is_nan() {
        error!("cannot compute sign of NaN");
    }

    let s = if v > 0.0 { 1 } else if v < 0.0 { -1 } else { 0 };
    Value::fixnum(s).into()
}

/// Convert an already rounded float into an integer value, rejecting NaN
/// and values that don't fit in the integer range
fn rounded_to_int(actor: &mut Actor, v: f64) -> HostResult
{
    // i64::MIN is exactly representable as a float, but i64::MAX isn't,
    // so the upper bound is 2^63 and exclusive
    const LOWER_BOUND: f64 = i64::MIN as f64;
    const UPPER_BOUND: f64 = -LOWER_BOUND;

    // Written as a negated test so that NaN is rejected too
    if !(v >= LOWER_BOUND && v < UPPER_BOUND) {
        error!("float value {} not in integer range", v);
    }

    actor.int64(v as i64).into()
}

pub(crate) fn float64_ceil(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    rounded_to_int(actor, v.ceil())
}

pub(crate) fn float64_floor(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    rounded_to_int(actor, v.floor())
}

pub(crate) fn float64_trunc(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    rounded_to_int(actor, v.trunc())
}

pub(crate) fn float64_sin(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(v.sin()).into()
}

pub(crate) fn float64_cos(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(v.cos()).into()
}

pub(crate) fn float64_tan(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(v.tan()).into()
}

pub(crate) fn float64_atan(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(v.atan()).into()
}

pub(crate) fn float64_sqrt(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(v.sqrt()).into()
}

pub(crate) fn float64_min(actor: &mut Actor, v: Value, other: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    let other = unwrap_f64!(other);
    actor.float64(v.min(other)).into()
}

pub(crate) fn float64_max(actor: &mut Actor, v: Value, other: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    let other = unwrap_f64!(other);
    actor.float64(v.max(other)).into()
}

pub(crate) fn float64_clip(actor: &mut Actor, v: Value, min: Value, max: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    let min = unwrap_f64!(min);
    let max = unwrap_f64!(max);

    // Also rejects NaN bounds, which make clamp panic
    if !(min <= max) {
        error!("min must be less than or equal to max in clip()");
    }

    actor.float64(v.clamp(min, max)).into()
}

pub(crate) fn float64_pow(actor: &mut Actor, v: Value, exponent: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    let exponent = unwrap_f64!(exponent);
    actor.float64(v.powf(exponent)).into()
}

pub(crate) fn float64_exp(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(v.exp()).into()
}

pub(crate) fn float64_ln(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    actor.float64(v.ln()).into()
}

pub(crate) fn float64_to_s(actor: &mut Actor, v: Value) -> HostResult
{
    let v = unwrap_f64!(v);
    let s = format!("{}", v);
    actor.gc_check(Str::alloc_size(1024), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

pub(crate) fn float64_format_decimals(actor: &mut Actor, v: Value, decimals: Value) -> HostResult
{
    let num = unwrap_f64!(v);
    let decimals = unwrap_usize!(decimals);
    let s = format!("{:.*}", decimals, num);
    actor.gc_check(Str::alloc_size(std::cmp::max(1024, decimals)), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

/// Create a single-character string from a codepoint integer value
pub(crate) fn string_from_codepoint(actor: &mut Actor, _class: Value, codepoint: Value) -> HostResult
{
    // TODO: eventually we can add caching for this,
    // at least for ASCII character values, we can
    // easily intern those strings

    let codepoint = unwrap_u32!(codepoint);
    let ch = match char::from_u32(codepoint) {
        Some(ch) => ch,
        None => error!("invalid Unicode codepoint {} in from_codepoint()", codepoint),
    };

    let mut s = String::new();
    s.push(ch);

    actor.gc_check(Str::alloc_size(s.len()), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

/// Decode a run of bytes from a ByteArray as UTF-8.
/// Returns nil if the bytes are not valid UTF-8
pub(crate) fn string_from_utf8(actor: &mut Actor, _class: Value, ba: Value, start: Value, len: Value) -> HostResult
{
    let ba = unwrap_ba!(ba);
    let start = unwrap_usize!(start);
    let len = unwrap_usize!(len);

    if start + len > ba.num_bytes() {
        error!(
            "String.from_utf8 asked for bytes {}..{} of a byte array of {} bytes",
            start,
            start + len,
            ba.num_bytes()
        );
    }

    let bytes: &[u8] = unsafe { ba.get_slice(start, len) };

    let s = match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => return Value::NIL.into(),
    };

    actor.gc_check(Str::alloc_size(s.len()), &mut []);
    Str::new(s, &mut actor.alloc).into()
}

/// Get the UTF-8 byte at the given index
pub(crate) fn string_byte_at(_actor: &mut Actor, s: Value, idx: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let idx = unwrap_usize!(idx);
    match s.as_bytes().get(idx) {
        Some(byte) => return Value::from(*byte).into(),
        None => error!("string byte index out of bounds"),
    }
}

/// Copy the `[start, end)` byte range of a string into a new string
pub(crate) fn string_slice(actor: &mut Actor, s: Value, start: Value, end: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let start = unwrap_usize!(start);
    let end = unwrap_usize!(end);

    if start > end || end > s.len() {
        error!("slice range {}..{} is out of bounds for a string of length {}", start, end, s.len());
    }

    if !s.is_char_boundary(start) || !s.is_char_boundary(end) {
        error!("slice range {}..{} is not on a character boundary", start, end);
    }

    // Copy the bytes out in case we have to trigger GC
    let sub = s[start..end].to_owned();
    actor.gc_check(Str::alloc_size(sub.len()), &mut []);
    Str::new(&sub, &mut actor.alloc).into()
}

/// Get a string containing the single character at the given byte index.
/// Returns nil when `byte_idx` falls on a UTF-8 continuation byte rather
/// than throwing, so callers can scan a string byte-by-byte and skip
/// non-boundary indices without tracking character widths
pub(crate) fn string_char_at(actor: &mut Actor, s: Value, byte_idx: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let byte_idx = unwrap_usize!(byte_idx);

    if byte_idx >= s.len() {
        error!("string byte index out of bounds");
    }

    // Return nil on continuation bytes so byte-by-byte scans can skip them
    if !s.is_char_boundary(byte_idx) {
        return Value::NIL.into();
    }

    let ch = s[byte_idx..].chars().next();

    let ch = match ch {
        // Not a valid character
        None => return Value::NIL.into(),
        Some(ch) => ch,
    };

    let ch_s = ch.to_string();
    actor.gc_check(Str::alloc_size(ch_s.len()), &mut []);
    Str::new(&ch_s, &mut actor.alloc).into()
}

/// Try to parse the string as an integer with the given radix
pub(crate) fn string_parse_int(actor: &mut Actor, s: Value, radix: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let radix = unwrap_u32!(radix);

    if !(2..=36).contains(&radix) {
        error!("radix must be between 2 and 36 in parse_int(), got {}", radix);
    }

    match i64::from_str_radix(s, radix) {
        Ok(int_val) => actor.int64(int_val).into(),
        Err(_) => Value::NIL.into(),
    }
}

/// Try to parse the string as a float
pub(crate) fn string_parse_float(actor: &mut Actor, s: Value) -> HostResult
{
    let s = unwrap_str!(s);

    match s.parse::<f64>() {
        Ok(float_val) => actor.float64(float_val).into(),
        Err(_) => Value::NIL.into(),
    }
}

/// Get the byte index of the first occurrence of a substring
/// Returns nil if the substring is not found
pub(crate) fn string_find(actor: &mut Actor, s: Value, sub: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let sub = unwrap_str!(sub);

    match s.find(sub) {
        Some(idx) => actor.int64(idx as i64).into(),
        None => Value::NIL.into(),
    }
}

/// Trim whitespace
pub(crate) fn string_trim(actor: &mut Actor, s: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let s = s.trim().to_string();
    actor.gc_check(Str::alloc_size(s.len()), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

/// Uppercase a String
pub(crate) fn string_upper(actor: &mut Actor, s: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let s = s.to_uppercase();
    actor.gc_check(Str::alloc_size(s.len()), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

/// Lowercase a String
pub(crate) fn string_lower(actor: &mut Actor, s: Value) -> HostResult
{
    let s = unwrap_str!(s);
    let s = s.to_lowercase();
    actor.gc_check(Str::alloc_size(s.len()), &mut []);
    Str::new(&s, &mut actor.alloc).into()
}

fn string_pad(actor: &mut Actor, input: Value, width: Value, padding: Value, left: bool) -> HostResult
{
    let input_s = unwrap_str!(input);
    let width = unwrap_usize!(width);
    let padding = unwrap_str!(padding);

    if padding.chars().count() != 1 {
        error!("padding must be exactly one character");
    }

    let input_width = input_s.chars().count();
    if input_width >= width {
        return input.into();
    }

    let num_padding = width - input_width;
    let padding_bytes = match padding.len().checked_mul(num_padding) {
        Some(len) => len,
        None => error!("padded string is too large"),
    };
    let output_len = match input_s.len().checked_add(padding_bytes) {
        Some(len) => len,
        None => error!("padded string is too large"),
    };

    let mut output = String::with_capacity(output_len);
    if left {
        for _ in 0..num_padding { output.push_str(padding); }
    }
    output.push_str(input_s);
    if !left {
        for _ in 0..num_padding { output.push_str(padding); }
    }

    actor.gc_check(Str::alloc_size(output.len()), &mut []);
    Str::new(&output, &mut actor.alloc).into()
}

/// Pad a string on the left to a minimum character width
pub(crate) fn string_lpad(actor: &mut Actor, input: Value, width: Value, padding: Value) -> HostResult
{
    string_pad(actor, input, width, padding, true)
}

/// Pad a string on the right to a minimum character width
pub(crate) fn string_rpad(actor: &mut Actor, input: Value, width: Value, padding: Value) -> HostResult
{
    string_pad(actor, input, width, padding, false)
}

/// Split a string by a separator and return an array of strings
pub(crate) fn string_split(actor: &mut Actor, input: Value, sep: Value) -> HostResult
{
    let s = unwrap_str!(input);
    let sep = unwrap_str!(sep);

    // Copy the input in case we have to trigger GC
    let s = s.to_owned();

    // Split the string into tokens
    let str_parts: Vec<&str> = s.split(sep).collect();
    let num_strs = str_parts.len();
    let total_str_len: usize = str_parts.iter().map(|s| s.len()).sum();

    // We need to keep the input string alive because we're
    // relying on string slices for the string parts
    // The extra 8 bytes per string cover rounding each one up to the
    // allocation alignment
    actor.gc_check(
        Array::alloc_size(num_strs) +
        num_strs * Str::alloc_size(8) +
        total_str_len,
        &mut []
    );

    let array = Array::with_capacity(num_strs, &mut actor.alloc);
    for part in str_parts {
        let str_val = Str::new(part, &mut actor.alloc);
        array.as_arr().push(str_val, &mut actor.alloc);
    }

    array.into()
}

/// Join an array of strings, using the receiver string as the separator
pub(crate) fn string_join(actor: &mut Actor, sep: Value, arr: Value) -> HostResult
{
    let sep = unwrap_str!(sep);
    let arr = unwrap_arr!(arr);

    // Build the result in a Rust string before allocating, so that
    // no heap pointers are held across a potential GC
    let mut out = String::new();
    for i in 0..arr.len() {
        let elem = arr.get(i);
        match elem.to_str() {
            Some(s) => {
                if i > 0 {
                    out.push_str(sep);
                }
                out.push_str(s);
            }
            None => error!("join expected a string at index {} of the array", i),
        }
    }

    actor.gc_check(Str::alloc_size(out.len()), &mut []);
    Str::new(&out, &mut actor.alloc).into()
}

pub fn init_runtime(prog: &mut Program)
{
    /*
    // Int64
    let mut int64_class = Class::default();
    int64_class.id = INT64_ID;
    prog.reg_class(int64_class);

    // ByteArray
    let mut ba_class = Class::default();
    ba_class.id = BYTEARRAY_ID;
    prog.reg_class(ba_class);
    */

    // UIEvent
    // Note: in the future we may move this into
    // an importable module instead of making it a core
    // runtime object class
    let mut ui_class = Class::default();
    ui_class.id = UIEVENT_ID;
    ui_class.reg_field("kind");
    ui_class.reg_field("window");
    ui_class.reg_field("key");
    ui_class.reg_field("button");
    ui_class.reg_field("x");
    ui_class.reg_field("y");
    ui_class.reg_field("dx");
    ui_class.reg_field("dy");
    ui_class.reg_field("text");
    prog.reg_class(ui_class);

    // AudioNeeded
    // Note: in the future we may move this into
    // an importable module instead of making it a core
    // runtime object class
    let mut audio_needed = Class::default();
    audio_needed.id = AUDIO_NEEDED_ID;
    audio_needed.reg_field("num_samples");
    audio_needed.reg_field("num_channels");
    audio_needed.reg_field("device");
    prog.reg_class(audio_needed);

    // AudioData
    // Note: the field order must match the slots written
    // by the audio input callback
    let mut audio_data = Class::default();
    audio_data.id = AUDIO_DATA_ID;
    audio_data.reg_field("device");
    audio_data.reg_field("num_samples");
    prog.reg_class(audio_data);

    // Error
    // Runtime errors thrown by the VM are instances of this class.
    // Note: in the future this should become a proper Plush class
    // once a core library exists
    let mut error_class = Class::default();
    error_class.id = ERROR_ID;
    error_class.name = "Error".to_string();
    error_class.reg_field("msg");
    error_class.reg_field("src_name");
    error_class.reg_field("line_no");
    error_class.reg_field("col_no");
    prog.reg_class(error_class);
}

pub(crate) fn dict_has(_actor: &mut Actor, d: Value, key: Value) -> HostResult
{
    let d = unwrap_dict!(d);
    if !Dict::is_valid_key(key) {
        error!("{}", Dict::invalid_key_msg(key));
    }
    Value::from(d.has(key)).into()
}

pub(crate) fn dict_get_or(_actor: &mut Actor, d: Value, key: Value, default: Value) -> HostResult
{
    let d = unwrap_dict!(d);
    if !Dict::is_valid_key(key) {
        error!("{}", Dict::invalid_key_msg(key));
    }
    d.get(key).unwrap_or(default).into()
}

/// Array of the keys of a dict, in no particular order
pub(crate) fn dict_keys(actor: &mut Actor, mut d: Value) -> HostResult
{
    let len = unwrap_dict!(d).len();

    // Only the array is allocated: its elements are the dict's own keys,
    // which are immutable and so can be shared
    actor.gc_check(Array::alloc_size(len), &mut [&mut d]);

    let array = Array::with_capacity(len, &mut actor.alloc);
    for key in d.as_dict().keys() {
        array.as_arr().push(key, &mut actor.alloc);
    }

    array.into()
}

pub(crate) fn dict_remove(_actor: &mut Actor, d: Value, key: Value) -> HostResult
{
    let d = unwrap_dict!(d);
    if !Dict::is_valid_key(key) {
        error!("{}", Dict::invalid_key_msg(key));
    }
    match d.remove(key) {
        Some(val) => val.into(),
        None => error!("key {} not found in dict", Dict::key_repr(key)),
    }
}

pub(crate) fn dict_num_keys(_actor: &mut Actor, d: Value) -> HostResult
{
    Value::fixnum(unwrap_dict!(d).len() as i64).into()
}

pub(crate) fn fun_dump_bytecode(actor: &mut Actor, f: Value) -> HostResult
{
    let dump = match actor.dump_fun_bytecode(f) {
        Ok(dump) => dump,
        Err(msg) => return HostResult::err(msg),
    };

    print!("{}", dump);
    Value::NIL.into()
}

/// Get the method associated with a core value
pub fn get_method(val: Value, method_name: &str) -> Option<HostFnId>
{
    use crate::host::HostFnId::*;

    // Dispatch on the language-level type first, so that a value that
    // has no methods at all costs one branch and no string compares
    let f = match (val.type_of(), method_name) {
        (Type::Int64, "abs") => int64_abs,
        (Type::Int64, "sign") => int64_sign,
        (Type::Int64, "min") => int64_min,
        (Type::Int64, "max") => int64_max,
        (Type::Int64, "clip") => int64_clip,
        (Type::Int64, "idiv") => int64_idiv,
        (Type::Int64, "to_f") => int64_to_f,
        (Type::Int64, "to_s") => int64_to_s,
        (Type::Int64, "comma_sep") => int64_comma_sep,
        (Type::Int64, "to_hex") => int64_to_hex,

        (Type::Float64, "abs") => float64_abs,
        (Type::Float64, "sign") => float64_sign,
        (Type::Float64, "ceil") => float64_ceil,
        (Type::Float64, "floor") => float64_floor,
        (Type::Float64, "trunc") => float64_trunc,
        (Type::Float64, "sin") => float64_sin,
        (Type::Float64, "cos") => float64_cos,
        (Type::Float64, "tan") => float64_tan,
        (Type::Float64, "atan") => float64_atan,
        (Type::Float64, "sqrt") => float64_sqrt,
        (Type::Float64, "min") => float64_min,
        (Type::Float64, "max") => float64_max,
        (Type::Float64, "clip") => float64_clip,
        (Type::Float64, "pow") => float64_pow,
        (Type::Float64, "exp") => float64_exp,
        (Type::Float64, "ln") => float64_ln,
        (Type::Float64, "to_f") => float64_to_f,
        (Type::Float64, "to_s") => float64_to_s,
        (Type::Float64, "format_decimals") => float64_format_decimals,

        (Type::String, "byte_at") => string_byte_at,
        (Type::String, "char_at") => string_char_at,
        (Type::String, "slice") => string_slice,
        (Type::String, "parse_int") => string_parse_int,
        (Type::String, "parse_float") => string_parse_float,
        (Type::String, "find") => string_find,
        (Type::String, "trim") => string_trim,
        (Type::String, "upper") => string_upper,
        (Type::String, "lower") => string_lower,
        (Type::String, "lpad") => string_lpad,
        (Type::String, "rpad") => string_rpad,
        (Type::String, "split") => string_split,
        (Type::String, "join") => string_join,
        (Type::String, "to_s") => string_to_s,

        (Type::Array, "push") => array_push,
        (Type::Array, "pop") => array_pop,
        (Type::Array, "remove") => array_remove,
        (Type::Array, "insert") => array_insert,
        (Type::Array, "append") => array_append,
        (Type::Array, "resize") => array_resize,
        (Type::Array, "slice") => array_slice,

        (Type::ByteArray, "load_u32") => ba_load_u32,
        (Type::ByteArray, "store_u32") => ba_store_u32,
        (Type::ByteArray, "load_u16") => ba_load_u16,
        (Type::ByteArray, "store_u16") => ba_store_u16,
        (Type::ByteArray, "load_f32") => ba_load_f32,
        (Type::ByteArray, "store_f32") => ba_store_f32,
        (Type::ByteArray, "get_u32") => ba_get_u32,
        (Type::ByteArray, "set_u32") => ba_set_u32,
        (Type::ByteArray, "get_f32") => ba_get_f32,
        (Type::ByteArray, "set_f32") => ba_set_f32,
        (Type::ByteArray, "push_u8") => ba_push_u8,
        (Type::ByteArray, "push_u16") => ba_push_u16,
        (Type::ByteArray, "push_u32") => ba_push_u32,
        (Type::ByteArray, "push_string") => ba_push_string,
        (Type::ByteArray, "num_u32") => ba_num_u32,
        (Type::ByteArray, "num_f32") => ba_num_u32,
        (Type::ByteArray, "memcpy") => ba_memcpy,
        (Type::ByteArray, "resize") => ba_resize,
        (Type::ByteArray, "clear") => ba_clear,
        (Type::ByteArray, "zero_fill") => ba_zero_fill,
        (Type::ByteArray, "fill_u32") => ba_fill_u32,
        (Type::ByteArray, "dot_f32") => ba_dot_f32,
        (Type::ByteArray, "axpy_f32") => ba_axpy_f32,
        (Type::ByteArray, "to_hex") => ba_to_hex,

        (Type::Dict, "has") => dict_has,
        (Type::Dict, "get_or") => dict_get_or,
        (Type::Dict, "keys") => dict_keys,
        (Type::Dict, "num_keys") => dict_num_keys,
        (Type::Dict, "remove") => dict_remove,

        (Type::Fun, "dump_bytecode") => fun_dump_bytecode,
        (Type::Closure, "dump_bytecode") => fun_dump_bytecode,

        (Type::Bool, "to_s") => if val.as_bool() { true_to_s } else { false_to_s },
        (Type::Nil, "to_s") => nil_to_s,

        // Static methods, called on the class itself
        (Type::Class, _) => match (val.as_class(), method_name) {
            (STRING_ID, "from_codepoint") => string_from_codepoint,
            (STRING_ID, "from_utf8") => string_from_utf8,
            (ARRAY_ID, "with_size") => array_with_size,
            (BYTEARRAY_ID, "with_size") => ba_with_size,
            _ => return None,
        }

        // Method not defined on type
        _ => return None,
    };

    Some(f)
}

pub fn get_class_id(val: Value) -> ClassId
{
    match val.type_of() {
        Type::Object => val.as_obj().class_id(),

        Type::Nil => NIL_ID,
        Type::Bool => BOOL_ID,
        Type::Int64 => INT64_ID,
        Type::Float64 => FLOAT64_ID,
        Type::String => STRING_ID,
        Type::Array => ARRAY_ID,
        Type::ByteArray => BYTEARRAY_ID,
        Type::Dict => DICT_ID,

        // Values such as functions have no class, and so are
        // not an instance of any class
        _ => ClassId::default(),
    }
}
