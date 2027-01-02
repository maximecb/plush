use rustc_hash::FxHashMap as HashMap;
use std::fs;
use std::fmt;
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
struct FileIdMap
{
    // Map of file names to unique ids
    name_to_id: HashMap<String, u32>,

    // Map of integer ids to file names
    id_to_name: Vec<String>,
}

// Define the global hash map using OnceLock with u32 keys
static FILE_ID_MAP: OnceLock<Mutex<FileIdMap>> = OnceLock::new();

/// Helper function to get or initialize the global map
fn get_file_id_map() -> &'static Mutex<FileIdMap>
{
    FILE_ID_MAP.get_or_init(|| Mutex::new(FileIdMap::default()))
}

/// Get a unique id for a given file name
fn get_file_id(name: &str) -> u32
{
    let mut map = get_file_id_map().lock().unwrap();

    if let Some(id) = map.name_to_id.get(name) {
        return *id;
    }

    let new_id = map.id_to_name.len() as u32;
    assert!(new_id < MAX_FILES, "too many source files");
    map.id_to_name.push(name.to_owned());
    map.name_to_id.insert(name.to_owned(), new_id);
    new_id
}

/// Get the file name associated with a unique id
pub fn name_from_id(id: u32) -> String
{
    let id = id as usize;
    let map = get_file_id_map().lock().unwrap();
    assert!(id < map.id_to_name.len());
    map.id_to_name[id].clone()
}

/// Source position, packed into a single 64-bit word.
///
/// One of these is stored on every AST node, so its size drives the size
/// of the whole tree: `ExprBox` is a pointer plus a position, and the
/// expression variants are made of `ExprBox`es in turn. Keeping it to one
/// word instead of three cuts the tree by about 15%.
///
/// The bits go to the line number, because that is where the length of a
/// file actually goes: 2^32 lines is over 100GB of ordinary source. A
/// column past `MAX_COL_NO` is clamped rather than rejected, so a file
/// with one very long line (a minified program, or a generated table on a
/// single line) still compiles and still reports the right line
///
/// Layout: col_no in bits 0..14, line_no in 14..46, file_id in 46..64
#[derive(Copy, Clone, Default, Eq, PartialEq, Hash)]
pub struct SrcPos(u64);

const COL_BITS: u32 = 14;
const LINE_BITS: u32 = 32;
const FILE_BITS: u32 = 18;

/// Highest column a position can represent. Positions further right on
/// the same line all report this column
pub const MAX_COL_NO: u32 = (1 << COL_BITS) - 1;

/// Highest line a position can represent
pub const MAX_LINE_NO: u32 = ((1u64 << LINE_BITS) - 1) as u32;

/// Number of distinct source files a program can be built from
pub const MAX_FILES: u32 = 1 << FILE_BITS;

const _: () = assert!(COL_BITS + LINE_BITS + FILE_BITS == 64);

impl SrcPos
{
    pub fn new(file_id: u32, line_no: u32, col_no: u32) -> Self
    {
        // Running out of file ids is a hard limit rather than something
        // to degrade: a clamped id would name the wrong file
        assert!(file_id < MAX_FILES, "too many source files");

        let col_no = std::cmp::min(col_no, MAX_COL_NO) as u64;
        let line_no = std::cmp::min(line_no, MAX_LINE_NO) as u64;

        Self(
            col_no
            | (line_no << COL_BITS)
            | ((file_id as u64) << (COL_BITS + LINE_BITS))
        )
    }

    pub fn get_src_name(&self) -> String
    {
        name_from_id(self.file_id())
    }

    pub fn file_id(&self) -> u32 { (self.0 >> (COL_BITS + LINE_BITS)) as u32 }
    pub fn line_no(&self) -> u32 { ((self.0 >> COL_BITS) as u32) & MAX_LINE_NO }
    pub fn col_no(&self) -> u32 { (self.0 as u32) & MAX_COL_NO }
}

impl fmt::Display for SrcPos
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let src_name = name_from_id(self.file_id());
        write!(f, "{}@{}:{}", src_name, self.line_no(), self.col_no())
    }
}

impl fmt::Debug for SrcPos
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file_id(), self.line_no(), self.col_no())
    }
}

#[derive(Debug, Clone)]
pub struct ParseError
{
    pub msg: String,
    pub pos: SrcPos,
}

impl ParseError
{
    pub fn new(input: &Lexer, msg: &str) -> Self
    {
        ParseError {
            msg: msg.to_string(),
            pos: input.get_pos(),
        }
    }

    /// Parse error with just an error message and position
    pub fn with_pos<T>(msg: &str, pos: &SrcPos) -> Result<T, ParseError>
    {
        Err(ParseError {
            msg: msg.to_string(),
            pos: *pos,
        })
    }

}

impl fmt::Display for ParseError
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.pos.line_no() != 0 {
            write!(f, "{}: {}",  self.pos, self.msg)
        } else
        {
            write!(f, "{}", self.msg)
        }
    }
}

/// Check if a character can be part of an identifier
#[inline(always)]
pub fn is_ident_ch(ch: char) -> bool
{
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// Check if an identifier is a reserved keyword
pub fn is_reserved(ident: &str) -> bool
{
    matches!(ident,
        // Currently in use and potentially unusable
        // or confusing if chosen as a name
        "true" | "false" | "nil" |
        "let" | "var" | "fun" |
        "class" | "extends" |
        "if" | "else" | "loop" | "while" | "for" |
        "return" | "break" | "continue" | "assert" |
        "try" | "catch" | "throw" |
        "instanceof" | "import" | "export" |

        // Reserved for future use
        "finally" |
        "yield" | "do" | "in" | "match" |
        "typeof" | "const" | "as" | "super"
    )
}

/// Check that the source only contains characters we accept, and return
/// the byte offset and description of the first one that isn't.
/// Only ASCII is accepted outside of strings and comments, which the
/// lexer checks separately. Here we reject control characters other than
/// tabs and newlines, and invisible or bidirectional characters, which
/// can make code look different from how it runs (CVE-2021-42574)
fn check_chars(src: &[u8]) -> Result<(), (usize, String)>
{
    const HI: u64 = 0x8080_8080_8080_8080;
    const SUB_20: u64 = 0x2020_2020_2020_2020;
    const ADD_01: u64 = 0x0101_0101_0101_0101;

    let mut idx = 0;

    while idx < src.len() {
        // Fast path: check 8 printable ASCII bytes (0x20..=0x7E) at a time
        while idx + 8 <= src.len() {
            let w = u64::from_ne_bytes(src[idx..idx + 8].try_into().unwrap());
            if ((w | w.wrapping_sub(SUB_20) | w.wrapping_add(ADD_01)) & HI) != 0 {
                break;
            }
            idx += 8;
        }

        if idx >= src.len() {
            break;
        }

        let b = src[idx];

        // Fast path for printable ASCII
        if b >= 0x20 && b < 0x7F {
            idx += 1;
            continue;
        }

        match b {
            b'\t' | b'\n' => {
                idx += 1;
                continue;
            }

            // Accept \r only as part of a \r\n line ending
            b'\r' => {
                if src.get(idx + 1) != Some(&b'\n') {
                    return Err((idx, "carriage return not followed by a newline".to_string()));
                }
                idx += 2;
                continue;
            }

            _ => {}
        }

        // Length of the UTF-8 sequence. The input is valid UTF-8
        let len = match b {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            _ => 4,
        };

        // The forbidden characters have fixed UTF-8 encodings
        let seq = &src[idx..idx + len];
        let forbidden = match seq {
            // C0 controls and DEL
            [0x00..=0x1F] | [0x7F] => true,
            // C1 controls, U+0080 to U+009F
            [0xC2, 0x80..=0x9F] => true,
            // Arabic letter mark, U+061C
            [0xD8, 0x9C] => true,
            // Zero-width chars and LRM/RLM, U+200B to U+200F
            [0xE2, 0x80, 0x8B..=0x8F] => true,
            // Bidi embeddings and overrides, U+202A to U+202E
            [0xE2, 0x80, 0xAA..=0xAE] => true,
            // Word joiner, U+2060, and bidi isolates, U+2066 to U+2069
            [0xE2, 0x81, 0xA0] | [0xE2, 0x81, 0xA6..=0xA9] => true,
            // Zero-width no-break space / byte order mark, U+FEFF
            [0xEF, 0xBB, 0xBF] => true,
            // Tag characters, U+E0000 to U+E007F
            [0xF3, 0xA0, 0x80..=0x81, _] => true,
            _ => false,
        };

        if forbidden {
            // Safe because the input is valid UTF-8 and seq is one char
            let ch = std::str::from_utf8(seq).unwrap().chars().next().unwrap();
            let msg = format!(
                "character U+{:04X} is not allowed in source code, use an escape sequence in strings",
                ch as u32
            );
            return Err((idx, msg));
        }

        idx += len;
    }

    Ok(())
}

#[derive(Debug, Clone)]
pub struct Lexer
{
    // Source text. Outside of strings and comments it must be ASCII,
    // so the lexer works on bytes
    input: String,

    // Current byte index in the input string
    idx: usize,

    // Source file id
    pub file_id: u32,

    // Current line number
    pub line_no: u32,

    // Current column number
    pub col_no: u32,
}

/// Result of scanning a decimal numeric literal
pub enum NumLit
{
    Int64(i64),
    Float64(f64),
}

impl Lexer
{
    pub fn from_file(file_name: &str) -> Result<Self, ParseError>
    {
        let data = match fs::read_to_string(file_name) {
            Ok(data) => data,
            Err(_) => {
                return Err(ParseError {
                    msg: format!("could not read input file \"{}\"", file_name),
                    pos: SrcPos::default()
                })
            }
        };

        Self::from_string(data, file_name)
    }

    pub fn new(input_str: &str, src_name: &str) -> Result<Self, ParseError>
    {
        // Skip a byte order mark before copying
        let input_str = input_str.strip_prefix('\u{FEFF}').unwrap_or(input_str);
        Self::from_string(input_str.to_owned(), src_name)
    }

    /// Build a lexer taking ownership of `input`, avoiding an extra full-file copy
    pub fn from_string(input: String, src_name: &str) -> Result<Self, ParseError>
    {
        let file_id = get_file_id(src_name);

        // Skip a byte order mark, which some editors on Windows write
        let start_idx = if input.starts_with('\u{FEFF}') { 3 } else { 0 };

        let mut lexer = Self {
            input,
            file_id,
            idx: start_idx,
            line_no: 1,
            col_no: 1
        };

        if let Err((err_rel, msg)) = check_chars(&lexer.input.as_bytes()[start_idx..]) {
            let err_idx = start_idx + err_rel;
            // Advance to the error to report its position
            while lexer.idx < err_idx {
                lexer.eat_ch();
            }
            return lexer.parse_error(&msg);
        }

        Ok(lexer)
    }

    pub fn get_src_name(&self) -> String
    {
        name_from_id(self.file_id)
    }

    #[inline(always)]
    pub fn get_pos(&self) -> SrcPos
    {
        SrcPos::new(self.file_id, self.line_no, self.col_no)
    }

    /// Test if the end of the input has been reached
    #[inline(always)]
    pub fn eof(&self) -> bool
    {
        self.idx >= self.input.len()
    }

    /// Peek at a byte from the input, as a char. A non-ASCII byte gives a
    /// non-ASCII char, which never matches anything outside of strings
    #[inline(always)]
    pub fn peek_ch(&self) -> char
    {
        self.peek_ch_at(0)
    }

    /// Peek at a byte further ahead in the input, as a char
    #[inline(always)]
    pub fn peek_ch_at(&self, offset: usize) -> char
    {
        match self.input.as_bytes().get(self.idx + offset) {
            Some(b) => *b as char,
            None => '\0',
        }
    }

    /// Advance past `n` single-line ASCII bytes (no newlines or multi-byte UTF-8)
    #[inline(always)]
    pub(crate) fn advance_ascii(&mut self, n: usize)
    {
        self.idx += n;
        self.col_no += n as u32;
    }

    /// Consume a byte from the input, returned as a char
    #[inline(always)]
    pub fn eat_ch(&mut self) -> char
    {
        let ch = self.peek_ch();

        // Move to the next byte
        self.idx += 1;

        if ch == '\n'
        {
            self.line_no += 1;
            self.col_no = 1;
        }
        else if (ch as u32) & 0xC0 != 0x80
        {
            // Count columns in characters, so skip UTF-8 continuation bytes
            self.col_no += 1;
        }

        ch
    }

    /// Match a single character in the input, no preceding whitespace allowed
    #[inline(always)]
    pub fn match_char(&mut self, ch: char) -> bool
    {
        if self.peek_ch() == ch {
            self.eat_ch();
            return true;
        }

        false
    }

    /// Peek for a sequence of characters
    #[inline(always)]
    pub fn peek_chars(&mut self, chars: &[char]) -> bool
    {
        let end_pos = self.idx + chars.len();

        if end_pos > self.input.len() {
            return false;
        }

        // Compare the characters to match
        let bytes = self.input.as_bytes();
        for i in 0..chars.len() {
            if chars[i] != bytes[self.idx + i] as char {
                return false;
            }
        }

        true
    }

    /// Match characters in the input, no preceding whitespace allowed
    #[inline(always)]
    pub fn match_chars(&mut self, chars: &[char]) -> bool
    {
        if !self.peek_chars(chars) {
            return false;
        }

        debug_assert!(chars.iter().all(|&c| c.is_ascii() && c != '\n'));
        self.advance_ascii(chars.len());
        true
    }

    /// Peek for a string
    #[inline(always)]
    pub fn peek_str(&self, s: &str) -> bool
    {
        // An inline loop avoids calling memcmp for short tokens
        let input = self.input.as_bytes();
        let s = s.as_bytes();
        let end = self.idx + s.len();

        if end > input.len() {
            return false;
        }

        for i in 0..s.len() {
            if input[self.idx + i] != s[i] {
                return false;
            }
        }

        true
    }

    /// Consume characters until the end of a single-line comment
    pub fn eat_comment(&mut self)
    {
        let bytes = self.input.as_bytes();
        let start = self.idx;
        let mut i = start;

        while i < bytes.len() {
            if bytes[i] == b'\n' {
                self.idx = i + 1;
                self.line_no += 1;
                self.col_no = 1;
                return;
            }
            i += 1;
        }

        // Reached EOF without a trailing newline: count UTF-8 chars for col_no
        for &b in &bytes[start..i] {
            if (b & 0xC0) != 0x80 {
                self.col_no += 1;
            }
        }
        self.idx = i;
    }

    /// Consume characters until the end of a multi-line comment
    pub fn eat_multi_comment(&mut self) -> Result<(), ParseError>
    {
        let mut depth = 1;
        let bytes = self.input.as_bytes();
        let len = bytes.len();
        let mut i = self.idx;
        let mut line_no = self.line_no;
        let mut col_no = self.col_no;

        while i < len {
            let b = bytes[i];
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                depth += 1;
                i += 2;
                col_no += 2;
            } else if b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                depth -= 1;
                i += 2;
                col_no += 2;
                if depth == 0 {
                    self.idx = i;
                    self.line_no = line_no;
                    self.col_no = col_no;
                    return Ok(());
                }
            } else if b == b'\n' {
                i += 1;
                line_no += 1;
                col_no = 1;
            } else {
                if (b & 0xC0) != 0x80 {
                    col_no += 1;
                }
                i += 1;
            }
        }

        self.idx = i;
        self.line_no = line_no;
        self.col_no = col_no;
        self.parse_error("unexpected end of input inside multi-line comment")
    }

    /// Consume whitespace
    #[inline(always)]
    pub fn eat_ws(&mut self) -> Result<(), ParseError>
    {
        // Fast path: zero or one space followed by printable ASCII (not '/')
        let bytes = self.input.as_bytes();
        let mut i = self.idx;
        if i < bytes.len() && bytes[i] == b' ' {
            i += 1;
            self.idx = i;
            self.col_no += 1;
        }
        if i < bytes.len() {
            let b = bytes[i];
            if b > b' ' && b != b'/' && b < 0x80 {
                return Ok(());
            }
            return self.eat_ws_slow();
        }
        Ok(())
    }

    /// Consume whitespace and comments, kept out of line so eat_ws inlines well
    #[inline(never)]
    fn eat_ws_slow(&mut self) -> Result<(), ParseError>
    {
        let len = self.input.len();
        let mut i = self.idx;

        while i < len {
            let bytes = self.input.as_bytes();
            match bytes[i] {
                // Horizontal whitespace: scan the whole run and update col_no once.
                // check_chars ensures any '\r' is followed by '\n', which resets col_no.
                b' ' | b'\t' | b'\r' => {
                    let start = i;
                    i += 1;
                    while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r') {
                        i += 1;
                    }
                    self.col_no += (i - start) as u32;
                }

                // Newline: advance line_no, reset col_no, and absorb leading indentation
                // right away to avoid another iteration of the outer loop
                b'\n' => {
                    i += 1;
                    self.line_no += 1;
                    self.col_no = 1;
                    let start = i;
                    while i < len && matches!(bytes[i], b' ' | b'\t') {
                        i += 1;
                    }
                    self.col_no += (i - start) as u32;
                }

                // Comments start with '/' (rare compared to whitespace); a bare '/'
                // is an operator and ends whitespace skipping
                b'/' => {
                    let next = bytes.get(i + 1).copied().unwrap_or(0);
                    if next == b'/' {
                        // Single-line comment: scan straight to '\n' or EOF.
                        // When terminated by '\n', col_no resets to 1 so we skip
                        // counting UTF-8 characters inside the comment body.
                        let start = i;
                        i += 2;
                        while i < len && bytes[i] != b'\n' {
                            i += 1;
                        }
                        if i < len {
                            i += 1;
                            self.line_no += 1;
                            self.col_no = 1;
                        } else {
                            // Comment ran to EOF without a newline: count non-continuation
                            // UTF-8 bytes so col_no is still accurate for EOF errors
                            for &b in &bytes[start..i] {
                                if (b & 0xC0) != 0x80 {
                                    self.col_no += 1;
                                }
                            }
                            break;
                        }
                    } else if next == b'*' {
                        // Multi-line comment: sync cursor past "/*", let eat_multi_comment
                        // handle nested "/* ... */" and line/col tracking, then resume
                        self.idx = i + 2;
                        self.col_no += 2;
                        self.eat_multi_comment()?;
                        i = self.idx;
                    } else {
                        break;
                    }
                }

                _ => break,
            }
        }

        self.idx = i;

        // Every token is preceded by whitespace, so this catches
        // non-ASCII characters outside of strings and comments
        if i < len && self.input.as_bytes()[i] >= 0x80 {
            return self.parse_error("non-ASCII character outside of a string or comment");
        }

        Ok(())
    }

    /// Match a string in the input, ignoring preceding whitespace
    /// Do not use this method to match a keyword which could be
    /// an identifier.
    #[inline(always)]
    pub fn match_token(&mut self, token: &str) -> Result<bool, ParseError>
    {
        // Consume preceding whitespace
        self.eat_ws()?;

        if !self.peek_str(token) {
            return Ok(false);
        }

        debug_assert!(token.bytes().all(|b| b < 0x80 && b != b'\n'));
        self.advance_ascii(token.len());
        Ok(true)
    }

    /// Check if a keyword comes next, without consuming it
    #[inline(always)]
    pub fn peek_keyword(&self, keyword: &str) -> bool
    {
        self.peek_str(keyword) && !is_ident_ch(self.peek_ch_at(keyword.len()))
    }

    /// Match a keyword in the input, ignoring preceding whitespace
    /// This is different from match_token because there can't be a
    /// match if the following chars are also valid identifier chars.
    #[inline(always)]
    pub fn match_keyword(&mut self, keyword: &str) -> Result<bool, ParseError>
    {
        // Consume preceding whitespace
        self.eat_ws()?;

        if !self.peek_str(keyword) {
            return Ok(false);
        }

        let num_chars = keyword.len();

        // We can't match as a keyword if the next chars are
        // valid identifier characters
        if is_ident_ch(self.peek_ch_at(num_chars)) {
            return Ok(false);
        }

        debug_assert!(keyword.bytes().all(|b| b < 0x80 && b != b'\n'));
        self.advance_ascii(num_chars);
        Ok(true)
    }

    /// Shortcut for yielding a parse error wrapped in a result type
    pub fn parse_error<T>(&self, msg: &str) -> Result<T, ParseError>
    {
        Err(ParseError::new(self, msg))
    }

    /// Produce an error if the input doesn't match a given token
    #[inline(always)]
    pub fn expect_token(&mut self, token: &str) -> Result<(), ParseError>
    {
        if self.match_token(token)? {
            return Ok(())
        }

        self.parse_error(&format!("expected token \"{}\"", token))
    }

    /// Parse an integer value in the given radix
    pub fn parse_int(&mut self, radix: u32) -> Result<i128, ParseError>
    {
        let bytes = self.input.as_bytes();
        let start_idx = self.idx;
        let mut i = start_idx;
        let mut int_val: i128 = 0;

        if i >= bytes.len() || (bytes[i] as char).to_digit(radix).is_none() {
            return self.parse_error("expected digit");
        }

        while i < bytes.len() {
            let b = bytes[i];

            // Separators must be single underscores between digits
            if b == b'_' {
                let next_ok = bytes
                    .get(i + 1)
                    .and_then(|&nb| (nb as char).to_digit(radix))
                    .is_some();
                if !next_ok {
                    self.col_no += (i - start_idx) as u32;
                    self.idx = i;
                    return self.parse_error("only one numeric separator can occur between digits");
                }

                i += 1;
                continue;
            }

            let Some(digit) = (b as char).to_digit(radix) else {
                break;
            };

            // Guard against overflowing the accumulator, so that an
            // absurdly long literal is a parse error and not a panic
            int_val = match int_val
                .checked_mul(radix as i128)
                .and_then(|v| v.checked_add(digit as i128))
            {
                Some(v) => v,
                None => {
                    self.col_no += (i - start_idx) as u32;
                    self.idx = i;
                    return self.parse_error("integer literal is too large");
                }
            };

            i += 1;
        }

        self.col_no += (i - start_idx) as u32;
        self.idx = i;
        Ok(int_val)
    }

    /// Parse an unsigned decimal integer or floating-point literal.
    /// Accumulates plain integers directly into i64 with no heap allocation.
    pub fn parse_number(&mut self) -> Result<NumLit, ParseError>
    {
        let bytes = self.input.as_bytes();
        let start_idx = self.idx;
        let mut i = start_idx;
        let mut val: u64 = 0;
        let mut overflow = false;
        let mut has_underscore = false;

        // Read integer part
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_digit() {
                if !overflow {
                    match val.checked_mul(10).and_then(|v| v.checked_add((b - b'0') as u64)) {
                        Some(v) if v <= i64::MAX as u64 => val = v,
                        _ => overflow = true,
                    }
                }
                i += 1;
            } else if b == b'_' {
                if !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                    self.col_no += (i - start_idx) as u32;
                    self.idx = i;
                    return self.parse_error("only one numeric separator can occur between digits");
                }
                has_underscore = true;
                i += 1;
            } else {
                break;
            }
        }

        let next = bytes.get(i).copied().unwrap_or(0);

        // Fast path: plain integer (no fractional part or exponent)
        if next != b'.' && next != b'e' && next != b'E' {
            self.col_no += (i - start_idx) as u32;
            self.idx = i;
            if overflow {
                return self.parse_error("integer literal outside of int64 range");
            }
            return Ok(NumLit::Int64(val as i64));
        }

        // Fractional part. A digit has to follow the dot, otherwise the dot
        // belongs to a method call: `10.idiv(3)` is an integer with a method
        // on it, not the float `10.` followed by a stray name
        if next == b'.' {
            let after_dot = bytes.get(i + 1).copied().unwrap_or(0);
            if after_dot == b'_' {
                self.col_no += (i - start_idx) as u32;
                self.idx = i;
                return self.parse_error("only one numeric separator can occur between digits");
            }
            if !after_dot.is_ascii_digit() {
                self.col_no += (i - start_idx) as u32;
                self.idx = i;
                if overflow {
                    return self.parse_error("integer literal outside of int64 range");
                }
                return Ok(NumLit::Int64(val as i64));
            }

            i += 1;
            while i < bytes.len() {
                let b = bytes[i];
                if b.is_ascii_digit() {
                    i += 1;
                } else if b == b'_' {
                    if !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                        self.col_no += (i - start_idx) as u32;
                        self.idx = i;
                        return self.parse_error("only one numeric separator can occur between digits");
                    }
                    has_underscore = true;
                    i += 1;
                } else {
                    break;
                }
            }
        }

        // Exponent. Unlike the fractional part above, there is no valid
        // syntax where an `e` follows a number, so rather than backtrack
        // we report a missing exponent as an error
        let next = bytes.get(i).copied().unwrap_or(0);
        if next == b'e' || next == b'E' {
            i += 1;
            if matches!(bytes.get(i), Some(b'+') | Some(b'-')) {
                i += 1;
            }
            if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
                self.col_no += (i - start_idx) as u32;
                self.idx = i;
                return self.parse_error("expected digits in floating-point exponent");
            }
            while i < bytes.len() {
                let b = bytes[i];
                if b.is_ascii_digit() {
                    i += 1;
                } else if b == b'_' {
                    if !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                        self.col_no += (i - start_idx) as u32;
                        self.idx = i;
                        return self.parse_error("only one numeric separator can occur between digits");
                    }
                    has_underscore = true;
                    i += 1;
                } else {
                    break;
                }
            }
        }

        self.col_no += (i - start_idx) as u32;
        self.idx = i;

        // Parse float directly from slice when there are no underscore separators
        let float_val: f64 = if !has_underscore {
            match self.input[start_idx..i].parse() {
                Ok(v) => v,
                Err(_) => return self.parse_error("invalid numeric literal"),
            }
        } else {
            let cleaned = self.input[start_idx..i].replace('_', "");
            match cleaned.parse() {
                Ok(v) => v,
                Err(_) => return self.parse_error("invalid numeric literal"),
            }
        };

        Ok(NumLit::Float64(float_val))
    }

    /// Read the characters of a numeric value into a string
    pub fn read_numeric(&mut self) -> Result<String, ParseError>
    {
        /// Read a run of digits, returning false if there is no first digit
        fn read_digits(input: &mut Lexer) -> Result<bool, ParseError>
        {
            let ch = input.peek_ch();

            // The first char must be a digit
            if !ch.is_ascii_digit() {
                return Ok(false);
            }

            loop
            {
                let ch = input.peek_ch();
                if ch == '_' {
                    if !input.peek_ch_at(1).is_ascii_digit() {
                        return input.parse_error("only one numeric separator can occur between digits");
                    }

                    input.eat_ch();
                    continue;
                }

                if !ch.is_ascii_digit() {
                    break;
                }
                input.eat_ch();
            }

            Ok(true)
        }

        fn read_sign(input: &mut Lexer)
        {
            let _ = input.match_char('+') || input.match_char('-');
        }

        let start_idx = self.idx;

        // Read optional sign
        read_sign(self);

        // Read decimal part
        read_digits(self)?;

        // Do not interpret an underscore after a dot as a member name
        if self.peek_ch() == '.' && self.peek_ch_at(1) == '_' {
            return self.parse_error("only one numeric separator can occur between digits");
        }

        // Fractional part. A digit has to follow the dot, otherwise the dot
        // belongs to a method call: `10.idiv(3)` is an integer with a method
        // on it, not the float `10.` followed by a stray name
        if self.peek_ch() == '.' && self.peek_ch_at(1).is_ascii_digit() {
            self.eat_ch();
            read_digits(self)?;
        }

        // Exponent. Unlike the fractional part above, there is no valid
        // syntax where an `e` follows a number, so rather than backtrack
        // we report a missing exponent as an error
        if self.match_char('e') || self.match_char('E') {
            read_sign(self);

            if !read_digits(self)? {
                return self.parse_error("expected digits in floating-point exponent");
            }
        }

        // Remove any underscore separators
        let num_str = self.input[start_idx..self.idx].replace("_", "");

        return Ok(num_str);
    }

    /// Parse a string literal
    pub fn parse_str(&mut self, end_ch: char) -> Result<String, ParseError>
    {
        // Eat the opening character
        self.eat_ch();

        let mut out = String::new();

        let end_b = end_ch as u8;

        loop
        {
            // Copy runs of plain characters in one go. The run ends on an
            // ASCII byte, so it always ends on a character boundary
            let run_start = self.idx;
            let bytes = self.input.as_bytes();
            let mut i = run_start;
            let mut line_no = self.line_no;
            let mut col_no = self.col_no;
            while i < bytes.len() {
                let b = bytes[i];
                if b == end_b || b == b'\\' || b == b'\r' || b == b'\t' {
                    break;
                }
                if b == b'\n' {
                    line_no += 1;
                    col_no = 1;
                } else if (b & 0xC0) != 0x80 {
                    col_no += 1;
                }
                i += 1;
            }
            self.idx = i;
            self.line_no = line_no;
            self.col_no = col_no;
            out.push_str(&self.input[run_start..i]);

            if self.eof() {
                return self.parse_error("unexpected end of input while parsing string literal");
            }

            let ch = self.eat_ch();

            if ch == end_ch {
                break;
            }

            // Normalize \r\n line endings to \n
            if ch == '\r' {
                continue;
            }

            if ch == '\t' {
                return self.parse_error("tab characters are not allowed in string literals, use \\t");
            }

            if ch == '\\' {
                match self.eat_ch() {
                    '\\' => out.push('\\'),
                    '\'' => out.push('\''),
                    '\"' => out.push('\"'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'n' => out.push('\n'),
                    '0' => out.push('\0'),

                    // Hexadecimal escape sequence, limited to ASCII since
                    // strings are UTF-8 and a single byte above 0x7F is invalid
                    'x' => {
                        let digit0 = self.eat_ch().to_digit(16);
                        let digit1 = self.eat_ch().to_digit(16);

                        match (digit0, digit1) {
                            (Some(d0), Some(d1)) => {
                                let byte_val = (d0 << 4) + d1;
                                if byte_val > 0x7F {
                                    return self.parse_error("hexadecimal escape sequence must be in the ASCII range \\x00-\\x7F");
                                }
                                out.push(byte_val as u8 as char);
                            }
                            _ => return self.parse_error("invalid hexadecimal escape sequence")
                        }
                    }

                    // Unicode escape sequence with 1 to 6 hex digits, e.g. \u{1F600}
                    'u' => {
                        if !self.match_char('{') {
                            return self.parse_error("expected `{` in unicode escape sequence");
                        }

                        let mut codepoint: u32 = 0;
                        let mut num_digits = 0;

                        while let Some(d) = self.peek_ch().to_digit(16) {
                            if num_digits == 6 {
                                return self.parse_error("unicode escape sequence has more than 6 hex digits");
                            }

                            self.eat_ch();
                            codepoint = (codepoint << 4) + d;
                            num_digits += 1;
                        }

                        if num_digits == 0 {
                            return self.parse_error("expected hex digits in unicode escape sequence");
                        }

                        if !self.match_char('}') {
                            return self.parse_error("expected `}` in unicode escape sequence");
                        }

                        // Rejects surrogates and values above 0x10FFFF
                        match char::from_u32(codepoint) {
                            Some(ch) => out.push(ch),
                            None => return self.parse_error("invalid unicode codepoint in escape sequence"),
                        }
                    }

                    _ => return self.parse_error("unknown escape sequence")
                }

                continue;
            }
        }

        return Ok(out);
    }

    /// Parse a C-style alphanumeric identifier
    pub fn parse_ident(&mut self) -> Result<String, ParseError>
    {
        let bytes = self.input.as_bytes();
        let start_idx = self.idx;
        if !bytes.get(start_idx).is_some_and(|&b| b.is_ascii_alphabetic() || b == b'_') {
            return self.parse_error("expected identifier");
        }

        let mut i = start_idx + 1;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_alphanumeric() || b == b'_' {
                i += 1;
            } else {
                break;
            }
        }

        self.col_no += (i - start_idx) as u32;
        self.idx = i;
        Ok(self.input[start_idx..i].to_string())
    }
}

#[cfg(test)]
mod tests
{
    use super::*;

    #[test]
    fn src_pos_size()
    {
        assert_eq!(std::mem::size_of::<SrcPos>(), 8);
    }

    #[test]
    fn src_pos_roundtrip()
    {
        for (file_id, line_no, col_no) in [
            (0, 0, 0),
            (0, 1, 1),
            (7, 1234, 56),
            (MAX_FILES - 1, MAX_LINE_NO, MAX_COL_NO),
            (MAX_FILES - 1, 1, 1),
            (0, MAX_LINE_NO, 0),
            (0, 0, MAX_COL_NO),
        ] {
            let pos = SrcPos::new(file_id, line_no, col_no);
            assert_eq!(pos.file_id(), file_id);
            assert_eq!(pos.line_no(), line_no);
            assert_eq!(pos.col_no(), col_no);
        }
    }

    // A column past the limit is clamped, so that a file with one very
    // long line still compiles and still reports the right line
    #[test]
    fn src_pos_clamps_col()
    {
        let pos = SrcPos::new(3, 42, MAX_COL_NO + 1);
        assert_eq!(pos.file_id(), 3);
        assert_eq!(pos.line_no(), 42);
        assert_eq!(pos.col_no(), MAX_COL_NO);

        let pos = SrcPos::new(3, 42, 1_000_000);
        assert_eq!(pos.line_no(), 42);
        assert_eq!(pos.col_no(), MAX_COL_NO);
    }

    // A default position reads as line zero, which is what tells the
    // parser that an error has no position to report
    #[test]
    fn src_pos_default_has_no_line()
    {
        assert_eq!(SrcPos::default().line_no(), 0);
    }

    fn lex_str(src: &str) -> Result<String, ParseError>
    {
        let mut input = Lexer::new(src, "src")?;
        input.eat_ws()?;
        input.parse_str('"')
    }

    #[test]
    fn source_chars()
    {
        // Tabs and \r\n are accepted as whitespace and in comments
        assert!(Lexer::new("\tx // a\tb\r\n/* \r\n */", "src").is_ok());
        assert!(Lexer::new("\u{FEFF}x", "src").is_ok());

        // Lone \r, other control chars, bidi and invisible chars
        for src in ["x\ry", "x\x0Cy", "x\x7Fy", "\"\u{85}\"", "// \u{202E}",
                    "\"a\u{200B}b\"", "x\u{FEFF}", "\"\u{E0041}\""] {
            assert!(Lexer::new(src, "src").is_err(), "{:?}", src);
        }

        // The error is reported at the offending character
        let err = Lexer::new("let s = \"é\u{2066}\";", "src").unwrap_err();
        assert_eq!((err.pos.line_no(), err.pos.col_no()), (1, 11));
    }

    #[test]
    fn non_ascii()
    {
        assert_eq!(lex_str("\"héllo 日本\"").unwrap(), "héllo 日本");
        assert_eq!(lex_str("\"\\u{202E}\"").unwrap(), "\u{202E}");

        // Columns count characters, not bytes
        let mut input = Lexer::new("\"日本\" x", "src").unwrap();
        input.parse_str('"').unwrap();
        input.eat_ws().unwrap();
        assert_eq!(input.col_no, 6);

        let mut input = Lexer::new("é", "src").unwrap();
        assert!(input.eat_ws().is_err());
    }

    #[test]
    fn multiline_strings()
    {
        assert_eq!(lex_str("\"a\r\nb\"").unwrap(), "a\nb");
        assert_eq!(lex_str("\"a\nb\"").unwrap(), "a\nb");
        assert!(lex_str("\"a\tb\"").is_err());
    }

    #[test]
    #[should_panic(expected = "too many source files")]
    fn src_pos_rejects_bad_file_id()
    {
        SrcPos::new(MAX_FILES, 1, 1);
    }

    #[test]
    fn check_chars_word_boundaries()
    {
        // Printable ASCII boundaries (0x20 space and 0x7E '~') across 8-byte chunks
        for len in 0..=24 {
            let s: String = (0..len).map(|i| if i % 2 == 0 { ' ' } else { '~' }).collect();
            assert!(Lexer::from_string(s, "src").is_ok(), "len={}", len);
        }

        // Reject forbidden bytes/chars at every offset 0..=16 (both 8-byte chunks
        // and trailing bytes) and verify exact reported column
        let bad_cases: &[(&str, &str)] = &[
            ("\x00", "a"),
            ("\x1F", "a"),
            ("\x7F", "a"),
            ("\r", "a"),
            ("\r", ""),
            ("\u{0085}", "a"),
            ("\u{202E}", "a"),
            ("\u{FEFF}", "a"),
        ];

        for prefix_len in 0..=16 {
            let prefix = "a".repeat(prefix_len);
            for &(bad, suffix) in bad_cases {
                // Skip BOM at byte 0 (a leading BOM is stripped, not rejected)
                if prefix_len == 0 && bad == "\u{FEFF}" {
                    continue;
                }
                let src = format!("{}{}{}", prefix, bad, suffix);
                let err = Lexer::from_string(src.clone(), "src").unwrap_err();
                assert_eq!(
                    (err.pos.line_no(), err.pos.col_no()),
                    (1, (prefix_len + 1) as u32),
                    "prefix_len={} bad={:?}",
                    prefix_len,
                    bad
                );
            }
        }
    }

    #[test]
    fn from_string_bom_and_positions()
    {
        let mut lex = Lexer::from_string("\u{FEFF}let x = 1;".to_owned(), "src").unwrap();
        assert_eq!((lex.line_no, lex.col_no), (1, 1));
        assert!(lex.match_keyword("let").unwrap());
        assert_eq!((lex.line_no, lex.col_no), (1, 4));
        lex.eat_ws().unwrap();
        assert_eq!(lex.parse_ident().unwrap(), "x");

        // Error position after a leading BOM must ignore the 3 BOM bytes
        let err = Lexer::from_string("\u{FEFF}abc\x7Fdef".to_owned(), "src").unwrap_err();
        assert_eq!((err.pos.line_no(), err.pos.col_no()), (1, 4));

        // Only a single leading BOM is stripped; a second one is rejected at (1, 1)
        let err = Lexer::from_string("\u{FEFF}\u{FEFF}x".to_owned(), "src").unwrap_err();
        assert_eq!((err.pos.line_no(), err.pos.col_no()), (1, 1));
    }

    #[test]
    fn comments_and_whitespace_positions()
    {
        // Single-line comment at EOF without a trailing newline (ASCII and UTF-8)
        let mut lex = Lexer::new("x // hi", "src").unwrap();
        assert_eq!(lex.parse_ident().unwrap(), "x");
        lex.eat_ws().unwrap();
        assert!(lex.eof());
        assert_eq!((lex.line_no, lex.col_no), (1, 8));

        let mut lex = Lexer::new("x // 日本", "src").unwrap();
        assert_eq!(lex.parse_ident().unwrap(), "x");
        lex.eat_ws().unwrap();
        assert!(lex.eof());
        assert_eq!((lex.line_no, lex.col_no), (1, 8));

        // Nested multi-line comments with newlines keep line/col exact
        let mut lex = Lexer::new("a /* outer\n/* inner */\n */ b", "src").unwrap();
        assert_eq!(lex.parse_ident().unwrap(), "a");
        lex.eat_ws().unwrap();
        assert_eq!((lex.line_no, lex.col_no), (3, 5));
        assert_eq!(lex.parse_ident().unwrap(), "b");

        // Unterminated multi-line comments
        for src in ["/* abc", "/* /* nested */"] {
            let mut lex = Lexer::new(src, "src").unwrap();
            let err = lex.eat_ws().unwrap_err();
            assert_eq!(err.msg, "unexpected end of input inside multi-line comment");
        }

        // Indentation, CRLF, and bare '/' operator
        let mut lex = Lexer::new("a\n    b\r\n\tc / d", "src").unwrap();
        assert_eq!(lex.parse_ident().unwrap(), "a");
        lex.eat_ws().unwrap();
        assert_eq!((lex.line_no, lex.col_no), (2, 5));
        assert_eq!(lex.parse_ident().unwrap(), "b");
        lex.eat_ws().unwrap();
        assert_eq!((lex.line_no, lex.col_no), (3, 2));
        assert_eq!(lex.parse_ident().unwrap(), "c");
        lex.eat_ws().unwrap();
        assert_eq!(lex.peek_ch(), '/');
        assert_eq!((lex.line_no, lex.col_no), (3, 4));
    }

    #[test]
    fn string_escapes_and_errors()
    {
        assert_eq!(
            lex_str("\"\\\\\\'\\\"\\t\\r\\n\\0\\x41\\u{1F600}\"").unwrap(),
            "\\'\"\t\r\n\0A\u{1F600}"
        );

        // Unterminated strings and unknown escapes
        assert!(lex_str("\"abc").is_err());
        assert!(lex_str("\"abc\\\"").is_err());
        assert!(lex_str("\"\\q\"").is_err());

        let mut lex = Lexer::new("'unterminated", "src").unwrap();
        assert!(lex.parse_str('\'').is_err());

        // Line/col after multiline string
        let mut lex = Lexer::new("\"a\nb\nc\" x", "src").unwrap();
        assert_eq!(lex.parse_str('"').unwrap(), "a\nb\nc");
        lex.eat_ws().unwrap();
        assert_eq!((lex.line_no, lex.col_no), (3, 4));
        assert_eq!(lex.parse_ident().unwrap(), "x");
    }
}
