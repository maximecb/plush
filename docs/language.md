# Plush Language Guide

This document provides a quick overview of the Plush programming language, its syntax, features, and built-in capabilities. It is intended for developers who want to get started with Plush and learn the basics of the language.

Plush is a simple programming language and virtual machine inspired by JavaScript, Lox, Lua, and Python. It features a simple, minimalistic design with a register-based bytecode interpreter, actor-based parallelism, and an easily extensible set of host functions.

The Plush language has:
- Dynamic typing
- Classes, objects, inheritance
- Closures/lambdas
- Dynamic arrays aka vectors/lists
- Dictionaries with JSON-like syntax
- A native byte array type
- A simple frame buffer API for graphics and animations
- A simple audio output API
- A simple TCP networking API
- Memory safe, actor-based parallelism
- A copying garbage-collector that runs independently for each actor
- A very fast register-based interpreter that can even outperform Lua
- No global VM lock

If you would like to know more about the design principles and ideas behind Plush, a
[design notes](design.md) document is also available.

## Getting Started

To run a Plush script, you can use the `cargo run` command, followed by the path to the script. For example:

```sh
cargo run examples/helloworld.psh
```

This will execute the `helloworld.psh` script and print "Hello World!" to the console. Any of the other
examples can be run the same way, e.g. `cargo run examples/amigaball.psh`. More example programs
can be found in the [`examples/`](/examples) directory. These examples are available under the
[CC0 license](https://creativecommons.org/public-domain/cc0/) (public domain).

## Language Basics

### Data Types

Plush is a dynamically typed language and supports the following data types:

-   **Int64**: 64-bit signed integers (e.g., `10`, `-5`).
-   **Float64**: 64-bit floating-point numbers (e.g., `3.14`, `-0.5`).
-   **String**: Immutable UTF-8 encoded strings (e.g., `"hello"`, `'world'`).
-   **Bool**: The constants `true` or `false`.
-   **Nil**: The constant `nil` represents the absence of a value.
-   **Array**: Ordered collections of values (e.g., `[1, 2, 3]`).
-   **ByteArray**: Raw, mutable byte buffers (e.g., `#[.hex 01 02 FF]`).
-   **Object**: Instances of classes.
-   **Dictionaries**: Hash maps with string or integer keys, with a JSON-like syntax (e.g., `{a:1, b: 2}`)

### Variables

Variables are declared using the `let` keyword. By default, variables are immutable. To declare a mutable variable, use `let var`.

```plush
let x = 10;          // Immutable variable
let var y = 20;      // Mutable variable
y = 30;              // Reassigning a mutable variable
```

Assignment is a statement, not an expression. It changes its target but does not produce a value. This
prevents an assignment accidentally being used where a comparison was intended, such as writing `=`
instead of `==` in a condition.

```plush
let var flag = false;
flag = true;          // Valid assignment statement
if (flag == true) {}  // Valid comparison

// Invalid: assignment cannot be used as an expression
// if (flag = true) {}
// let result = (flag = true);
```

Compound assignments (`+=`, `-=`, `*=`, `/=`, `%=`, `<<=`, `>>=`, `&=`, `^=`, and `|=`) are also
statements. Prefix increment and decrement, `++target` and `--target`, follow the same rule. Postfix
increment and decrement are not supported.

Only function and method calls can be used as expression statements. Other expressions must be used as
part of a declaration, assignment, condition, or return value instead of being silently discarded.

```plush
items.push(value);  // Valid call statement
value + 1;          // Invalid: the result would be discarded
```

Loop counters, which are mutable, must be declared with `let var`, e.g.

```plush
for (let var i = 0; i < 10; ++i)
    $println(i);
```

### Operators

Plush supports a range of arithmetic, comparison, and logical operators:

-   **Arithmetic**: `+`, `-`, `*`, `/`, `%`
-   **Comparison**: `==`, `!=`, `<`, `>`, `<=`, `>=`.
-   **Logical**: `&&`, `||`, `!`
-   **Bitwise**: `&`, `|`, `^`, `~`, `<<`, `>>`

Bitwise operators bind tighter than comparison operators, so `x & 1 == 0` is parsed as `(x & 1) == 0`. Comparison operators are non-associative and cannot be chained without parentheses (write `a < b && b < c` or `(a == b) == c`).

The shift operators work on 64-bit integers. Bits shifted past either end are dropped, so `1 << 63`
is the most negative integer, and `>>` preserves the sign. The shift amount must be between 0 and 63,
anything else is a runtime error.

The division operator `/` always yields a floating-point value. To divide integers and stay in the integer
domain, use the [`idiv`](#core-methods) method, which performs truncated division: `10.idiv(3)` is `3`.

Note that unlike in JavaScript, the `==` operator performs reference equality for objects, arrays and
dictionaries, not structural equality.

Strings are the exception: they compare structurally, so two strings with the same contents are equal
regardless of how they were produced. The ordered comparison operators also accept strings, and compare
them lexicographically by UTF-8 bytes.

```plush
$println("abc" == "ab" + "c");  // true
$println("abc" < "abd");        // true
```

Numbers compare across types, that is, an integer and a float are equal if they represent the same
number, e.g. `1 == 1.0` is `true`. Note also that the `+` operator does not perform implicit
conversions: adding a string and a number is an error, and you have to call `to_s()` yourself.

### Control Flow

Plush provides `if`/`else` statements for conditional execution and `for` and `while` loops for iteration.

```plush
if (x > 5) {
    $println("x is greater than 5");
} else {
    $println("x is not greater than 5");
}

for (let var i = 0; i < 10; ++i) {
    $println(i);
}

let var i = 0;
while (i < 10) {
    $println(i);
    i = i + 1;
}
```

The third clause of a `for` loop accepts either a call statement or an assignment statement. The statement's
trailing semicolon is omitted inside the loop header.

```plush
for (let var i = 0; i < 10; i = i + 1) {}
for (; should_continue(); advance()) {}
```

The `loop` statement is an infinite loop, equivalent to `while (true)`:

```plush
loop {
    let line = $readln();
    $println(line);
}
```

Inside any of the loop forms, `break` exits the loop and `continue` skips to the next iteration. Both
apply to the innermost enclosing loop, as there are no loop labels.

```plush
for (let var i = 0; i < 10; ++i) {
    if (i % 2 == 0)
        continue;

    if (i > 5)
        break;

    $println(i); // 1, 3, 5
}
```

### Exceptions

Any value can be thrown as an exception with `throw`, and caught by an enclosing `try` / `catch` block:

```plush
fun parse_port(s) {
    let port = s.parse_int(10);
    if (port == nil || port < 1 || port > 65535) {
        throw "invalid port: " + s;
    }
    return port;
}

try {
    let port = parse_port("99999");
    $println(port);
} catch (err) {
    $println("Error: " + err);
}
```

The catch variable (`err` above) is immutable and scoped to the `catch` block, and can be omitted (`catch { ... }`) if the thrown value is not needed. An uncaught `throw` prints the thrown value and a full stack trace, then exits.

Runtime errors raised by the VM (such as out-of-bounds indexing, type mismatches, division by zero, failed assertions, and stack overflows) are also thrown as instances of the built-in `Error` class, with `msg`, `src_name`, `line_no`, and `col_no` fields:

```plush
try {
    let a = [1, 2, 3];
    $println(a[10]);
} catch (e) {
    if (e instanceof Error) {
        $println(e.src_name + ":" + e.line_no.to_s() + ": " + e.msg);
    }
}
```

### Functions

Functions are defined using the `fun` keyword. They can take arguments and return values.

```plush
fun add(a, b) {
    return a + b;
}

let result = add(5, 10);
$println(result); // 15
```

### Closures and Lambdas

Anonymous functions are written with the parameter list between vertical bars, followed by either a single
expression or a block. In the expression form, the value of the expression is returned implicitly.

```plush
let square = |x| x * x;
let greet = |name| { $println("Hello " + name); };

$println(square(5));  // 25
greet("world");
```

Lambdas are commonly passed directly as arguments:

```plush
fun apply(f, v) {
    return f(v);
}

$println(apply(|x| x + 1, 41)); // 42
```

Both lambdas and nested `fun` declarations are closures: they capture variables from the enclosing function,
and can mutate them if the captured variable was declared with `let var`.

```plush
fun counter() {
    let var n = 0;
    return || { n = n + 1; return n; };
}

let next = counter();
$println(next()); // 1
$println(next()); // 2
```

### Strings

String literals can be written with either double or single quotes, and support the following
escape sequences:

-   `\\`, `\'`, `\"`: backslash and quotes
-   `\t`, `\r`, `\n`, `\0`: tab, carriage return, newline and null
-   `\xNN`: an ASCII character given as two hex digits, from `\x00` to `\x7F`
-   `\u{N}`: a Unicode codepoint given as 1 to 6 hex digits, e.g. `\u{E9}` or `\u{1F600}`

Since strings are UTF-8 encoded, a codepoint above `\u{7F}` takes more than one byte,
so `"\u{E9}".len` is 2.

### Arrays

The syntax for array literals is similar to that of JavaScript, e.g.

```
let a = [0, 1, 2, 3, 4];
```

Array elements can be accessed using the indexing operator with square brackets, e.g. `a[0] = 1`.
ByteArrays can also be indexed using square brackets to read and write individual bytes.
The length of arrays, ByteArrays and strings is accessed via the `.len` field. For strings,
this is the length in UTF-8 bytes, not in characters.

### ByteArray Literals

A `ByteArray` can be written as a literal between `#[` and `]`. Its contents are a sequence of
directives, each followed by the data it applies to:

-   `.u8`, `.u16`, `.u32`, `.u64`: unsigned decimal integers in little-endian order
-   `.i8`, `.i16`, `.i32`, `.i64`: signed decimal integers in little-endian order
-   `.f32`, `.f64`: IEEE 754 floating-point numbers in little-endian order
-   `.hex`: bytes written as pairs of hexadecimal digits, in upper or lower case, e.g. `.hex 89 50 4E 47` or `.hex 89504e47`
-   `.bin`: bytes written as binary digits, most significant bit first, e.g. `.bin 1000 0001` or `.bin 10000001`
-   `.zero n`: `n` zero bytes
-   `.utf8 "..."`: the UTF-8 bytes of a double-quoted string literal, with the same escape sequences as string literals and no terminating zero byte

Integer and floating-point directives accept underscores between digits (e.g. `.u32 1_000_000`),
and do not accept `0x` or `0b` prefixes. Directives can be mixed freely in the same literal, and
comments and newlines can appear between directives and items:

```plush
let header = #[
    .utf8 "GIF89a"
    .u16 10 10
    .bin 1000 0000
];

let palette = #[.u8 0 0 0 255 .hex FF00FFFF .u32 1 2 3];
let png_signature = #[.hex 89 50 4E 47 0D 0A 1A 0A];
```

The digits of `.hex` and `.bin` can be grouped with spaces or newlines so long sequences can span
multiple lines:

-   Hex digits can be separated between bytes (after any even number of digits).
-   Binary digits can be separated after any multiple of 4 digits (between nibbles or between bytes), and must add up to a whole number of bytes.

A space anywhere else (e.g. `.hex 8 9` or `.bin 100 00001`), an incomplete byte, or underscores in
`.hex` or `.bin` are parse errors.

### Dictionaries

Dictionaries are hash maps with string, integer, or opaque handle keys, written with a JSON-like syntax. Keys in
dictionary literals can be written as identifiers or as quoted strings. An unquoted key with no `: value`
uses the variable of the same name (shorthand for `name: name`):

```plush
let x = 10;
let d = { a: 1, "b": 2, x };   // same as { a: 1, "b": 2, x: x }
```

Values can be read and written using either the dot syntax or the indexing operator. Indexing takes
any string, integer, or handle expression as the key, which is what you need when the key is computed at run
time. Assigning to a key that isn't present yet adds it to the dictionary:

```plush
let key = "b";
$println(d.a);      // 1
$println(d[key]);   // 2

d.c = 3;            // Adds a new key
d["e"] = 4;         // Same thing, with a computed key
d[7] = 5;           // Integer key
```

Integer, string, and handle keys are distinct, so `d[1]` and `d["1"]` are two different entries. Other
types, including floats, cannot be used as keys. Since `1 == 1.0` is true, accepting floats would make
it ambiguous which entry `d[1.0]` refers to.

Reading a key that is not present is an error, so use the `has(key)` method to check for a key that
may be absent:

```plush
if (d.has("f"))
    $println(d.f);
```

Method call syntax `d.foo(...)` always calls a built-in `Dict` method
rather than looking up `"foo"` in the dictionary. If a dictionary stores a function value, call it
through indexing or bind it to a variable first:

```plush
let ops = { inc: |x| x + 1 };
$println(ops["inc"](5));   // 6
```

### Classes

Plush supports object-oriented programming with classes. Classes are defined using the `class` keyword, and instances are created by calling the class name as a function. Note that the first argument to a method, including `init`, is the explicit `self` argument representing the current object. This argument can have any name, which avoids the JavaScript issue with closures shadowing an implicit `this` argument.

```plush
class Point {
    init(self, x, y) {
        self.x = x;
        self.y = y;
    }

    to_s(self) {
        return "(" + self.x.to_s() + ", " + self.y.to_s() + ")";
    }
}

let p = Point(10, 20);
$println(p.to_s()); // (10, 20)
```

A class can only be instantiated if it has an `init` method, either its own or one inherited from a parent class.
A class without one, such as a base class that only provides shared methods, cannot be instantiated.

### Inheritance

A class can inherit from a single parent class using the `extends` keyword. The child inherits the parent's
methods and can override them by redefining a method with the same name. There is no `super` keyword: to call
a parent method, including the parent's constructor, name the parent class explicitly and pass `self` as the
first argument.

```plush
class Point3D extends Point {
    init(self, x, y, z) {
        Point.init(self, x, y);
        self.z = z;
    }

    to_s(self) {
        return "(" + self.x.to_s() + ", " + self.y.to_s() + ", " + self.z.to_s() + ")";
    }
}

let p = Point3D(1, 2, 3);
$println(p.to_s()); // (1, 2, 3)
```

The `instanceof` operator checks whether a value is an instance of a class or one of its subclasses.
It also works with the built-in `Int64`, `Float64`, `String`, `Array`, `ByteArray` and `Dict` classes.

```plush
$println(p instanceof Point);       // true
$println(p instanceof Point3D);     // true
$println("abc" instanceof String);  // true
```

### Imports and Exports

Plush supports an `import` directive with a syntax similar to Python's, making it possible to split code across multiple files (units).
All import directives must be placed at the beginning of the file.

Top-level declarations are private to their unit by default. To make a top-level function (`fun`), class (`class`), or immutable global (`let`) importable by other units, prefix it with `export`. Mutable globals declared with `let var` cannot be exported, and `export` is only allowed at the top level of a unit.

Example module (`geometry.psh`):

```plush
// Private helper, not visible to importers
fun sq(v) {
    return v * v;
}

export let ORIGIN_X = 0;

export class Vec2 {
    init(self, x, y) {
        self.x = x;
        self.y = y;
    }

    length_sq(self) {
        return sq(self.x) + sq(self.y);
    }
}

export fun add(a, b) {
    return Vec2(a.x + b.x, a.y + b.y);
}
```

Example usage:

```plush
from ./geometry import Vec2, add;
from ./font import Font, render_text;

let pos = add(Vec2(10, 20), Vec2(1, 2));
render_text("Hello world");
```

The path in an import directive can also name a subdirectory, e.g. `from ./ui/font import Font;`. To
import every symbol a unit exports instead of listing them, use `*`:

```plush
from ./font import *;
```

A path without a leading `./` names a standard library module. These are built into the Plush binary,
so they can be imported from anywhere. The available modules can be found in the
[`lib/std/`](/lib/std) directory:

```plush
from random import Xoshiro128;

let rng = Xoshiro128(1234);
$println(rng.int(0, 100));
```

## Built-in Functions and Methods

### Core Methods

-   **Int64**
    -   `abs()`: Get the absolute value of this number.
    -   `sign()`: Returns `-1`, `0`, or `1` according to the sign of this integer.
    -   `idiv(other)`: Truncated integer division. Both operands must be integers, and the result is an integer, whereas the `/` operator yields a float. Dividing by zero is an error.
    -   `min(other)`: Returns the minimum of this number and `other`.
    -   `max(other)`: Returns the maximum of this number and `other`.
    -   `clip(min, max)`: Restrict the value if it's outside the range defined by `min` and `max`.
    -   `to_f()`: Converts the integer to a 64-bit float.
    -   `to_s()`: Converts the integer to a string.
    -   `comma_sep()`: Converts the integer to a string with the digits grouped in threes by commas, e.g. `1000000` becomes `"1,000,000"`.
    -   `to_hex(digits)`: Get a zero-padded, lowercase hexadecimal string representation of this integer. Call `upper()` on the result if you want capitals.
-   **Float64**
    -   `abs()`: Get the absolute value of this number.
    -   `sign()`: Returns `-1`, `0`, or `1` as an integer according to the sign of this float. Rejects `NaN`.
    -   `ceil()`: Returns the smallest integer greater than or equal to the float. It's an error if the result doesn't fit in the integer range.
    -   `floor()`: Returns the largest integer less than or equal to the float. It's an error if the result doesn't fit in the integer range.
    -   `trunc()`: Truncate the float and produce an integer value. It's an error if the result doesn't fit in the integer range.
    -   `sin()`: Returns the sine of the float.
    -   `cos()`: Returns the cosine of the float.
    -   `tan()`: Returns the tangent of the float.
    -   `atan()`: Returns the arctangent of the float.
    -   `sqrt()`: Returns the square root of the float.
    -   `pow(exp)`: Raise the value to the given power.
    -   `exp()`: Returns e raised to the power of the number.
    -   `ln()`: Returns the natural logarithm of the number.
    -   `min(other)`: Returns the minimum of this number and `other`.
    -   `max(other)`: Returns the maximum of this number and `other`.
    -   `clip(min, max)`: Restrict the value if it's outside the range defined by `min` and `max`.
    -   `to_f()`: Returns the float itself. Provided so that code can accept both integers and floats.
    -   `to_s()`: Returns a string representation of the float.
    -   `format_decimals(n)`: Produce a string representation with a given number of decimals.

-   **String**
    -   `from_codepoint(int_val)`: Get a single-character string representing the given unicode codepoint value.
    -   `from_utf8(bytes, start, len)`: Decode `len` bytes of a `ByteArray`, starting at index `start`, as UTF-8. Returns `nil` if that run of bytes is not valid UTF-8.
    -   `byte_at(byte_idx)`: Get the UTF-8 byte at the given byte index.
    -   `char_at(byte_idx)`: Get a string for the single character at the given byte index. Returns `nil` if `byte_idx` doesn't fall on an UTF-8 character boundary (allowing byte-by-byte scanning).
    -   `slice(start, end)`: Returns a new string holding the bytes from `start` (inclusive) to `end` (exclusive).
    -   `parse_int(radix)`: Try to parse the entire string as an integer of the given `radix`. Returns `nil` on failure.
    -   `parse_float()`: Try to parse the entire string as a float. Returns `nil` on failure.
    -   `find(substr)`: Get the byte index of the first occurrence of `substr`. Returns `nil` if not found.
    -   `trim()`: Produce a new string without whitespace at the beginning or end.
    -   `upper()`: Produce a new string as the uppercase version of the string.
    -   `lower()`: Produce a new string as the lowercase version of the string.
    -   `lpad(width, ch)`: Pad the left side with the single character `ch` until the string is at least `width` characters long.
    -   `rpad(width, ch)`: Pad the right side with the single character `ch` until the string is at least `width` characters long.
    -   `split(sep)`: Given a separator string, split a string into an array of parts.
    -   `join(arr)`: Join an array of strings into one string, using this string as the separator, e.g. `", ".join(["a", "b"])`. It is an error if any element is not a string.
    -   `to_s()`: Returns the string itself. Provided so that `to_s()` can be called on any primitive value.
-   **Bool** and **Nil**
    -   `to_s()`: Returns `"true"`, `"false"` or `"nil"`.
-   **Array**
    -   `with_size(size, value)`: Creates a new array of the given size, filled with the given value.
    -   `push(value)`: Adds a value to the end of the array.
    -   `pop()`: Removes and returns the last value from the array.
    -   `remove(idx)`: Removes and returns the element at the given index.
    -   `insert(idx, val)`: Insert a new element at the given index, shifting elements from that index to the right.
    -   `append(other_array)`: Appends all elements from `other_array` to the end of this array.
    -   `resize(new_size, fill_val)`: Resizes the array. If the new size is larger, the new elements are set to `fill_val`, otherwise the extra elements are dropped.
    -   `slice(start, end)`: Returns a new array holding a shallow copy of the elements from `start` (inclusive) to `end` (exclusive). Errors if `start > end` or `end` is past the end of the array.
-   **ByteArray**
    -   Indexed writes (`ba[i] = val`, `store_u16`, `store_u32`, `set_u32`, `fill_u32`) write the low 8, 16, or 32 bits of an integer value (truncating without range checks). The `push_u8`, `push_u16`, and `push_u32` methods range-check that the integer fits in the target unsigned width.
    -   `with_size(size)`: Creates a new `ByteArray` of the given size.
    -   `resize(new_size)`: Resizes the `ByteArray`. If the new size is larger, the new bytes are filled with zeros.
    -   `clear()`: Resets the length to zero and overwrites the backing data with zeros.
    -   `load_u32(byte_idx)`: Reads a 32-bit unsigned integer from the `ByteArray` at the given byte index.
    -   `store_u32(byte_idx, value)`: Writes a 32-bit unsigned integer to the `ByteArray` at the given byte index.
    -   `load_u16(byte_idx)`: Reads a 16-bit unsigned integer from the `ByteArray` at the given byte index.
    -   `store_u16(byte_idx, value)`: Writes a 16-bit unsigned integer to the `ByteArray` at the given byte index.
    -   `load_f32(byte_idx)`: Reads a 32-bit float from the `ByteArray` at the given byte index.
    -   `store_f32(byte_idx, value)`: Writes a 32-bit float to the `ByteArray` at the given byte index.
    -   `get_u32(index)`: Treat the byte array as an array of u32 values and read the element at the given index.
    -   `set_u32(index, value)`: Treat the byte array as an array of u32 values and write the element at the given index.
    -   `get_f32(index)`: Treat the byte array as an array of f32 values and read the element at the given index.
    -   `set_f32(index, value)`: Treat the byte array as an array of f32 values and write the element at the given index.
    -   `push_u8(value)`: Appends an 8-bit unsigned integer to the end of the `ByteArray`.
    -   `push_u16(value)`: Appends a 16-bit unsigned integer to the end of the `ByteArray` in little-endian byte order.
    -   `push_u32(value)`: Appends a 32-bit unsigned integer to the end of the `ByteArray` in little-endian byte order.
    -   `push_string(string)`: Appends a string's UTF-8 bytes to the end of the `ByteArray`, without a terminator or length prefix.
    -   `num_u32()`: How many `u32` values can fit in this `ByteArray`. Size must be divisible by 4.
    -   `num_f32()`: How many `f32` values can fit in this `ByteArray`. Size must be divisible by 4.
    -   `memcpy(dst_idx, src_bytes, src_idx, len)`: Copies a block of memory from a source `ByteArray` to this one.
    -   `zero_fill()`: Overwrite the contents of the `ByteArray` with zeros.
    -   `fill_u32(start_index, count, value)`: Fills a portion of the `ByteArray` with a repeated 32-bit unsigned integer value.
    -   `dot_f32(idx_a, stride_a, b, idx_b, stride_b, count)`: Dot product of two runs of `f32` values, `count` elements long. An `f64` accumulator is used, so the result is more accurate than the same sum done in `f32`.
    -   `axpy_f32(idx_y, stride_y, x, idx_x, stride_x, count, a)`: Computes `y += a * x` over two runs of `f32` values, `count` elements long, where `y` is this `ByteArray`. The runs may overlap, in which case the result matches the equivalent element-by-element loop.
    -   `to_hex()`: Get the bytes as a lowercase hexadecimal string, two digits per byte, with nothing between them.
-   **Dict**
    -   `has(key)`: Check if the dictionary contains this key.
    -   `get_or(key, default)`: Get the value for this key, or `default` if the key is missing.
    -   `keys()`: Get a new array of the dictionary's keys, in no particular order.
    -   `num_keys()`: Get the number of entries in the dictionary.
    -   `remove(key)`: Removes the entry for `key` and returns its value. Errors if the key is not present.
-   **Function**
    -   `dump_bytecode()`: Print the bytecode this function compiled to, as a debugging aid.

### Host Functions

Plush provides a set of built-in host functions that can be accessed from your code. Host
functions are prefixed with a `$` sign and serve to expose functionality from the host system,
including various input/output functions, as well as the ability to create new actors and
communicate with them.

These host functions are defined in [`src/host.rs`](/src/host.rs):

-   `$time_epoch()`: Returns the wall-clock time as a float number of seconds since the Unix epoch. This can jump forward or backward if the system clock is adjusted, so it should not be used to measure elapsed time.
-   `$time_monotonic()`: Returns a float number of seconds on a clock that never goes backward, counting from around the time the VM started. Use this to measure elapsed time. Its resolution depends on the platform, and it may not advance while the machine is asleep.
-   `$cmd_num_args()`: Get the number of command-line arguments available to the program.
-   `$cmd_get_arg(idx)`: Get the command-line argument at the given index. Returns `nil` if absent.
-   `$cmd_get_arg_or(idx, default)`: Get the command-line argument at the given index. Returns `default` if absent.
-   `$print(value)`: Prints a value to the console.
-   `$println(value)`: Prints a value to the console, followed by a newline.
-   `$readln()`: Read one line of input into a string. Returns `nil` on EOF, and throws an `Error` on I/O failure.
-   `$fs_read_file(file_path)`: Read an entire file into a new `ByteArray`. Throws an `Error` on failure.
-   `$fs_read_file_utf8(file_path)`: Read an entire file encoded as valid UTF-8 into a `String`. Throws an `Error` on failure or invalid UTF-8.
-   `$fs_write_file(file_path, bytes)`: Writes a `ByteArray` to a file. The parent directory must already exist. Throws an `Error` on failure.
-   `$fs_make_dir(dir_path)`: Creates a directory, along with any missing parent directories. Succeeds if the directory already exists, and throws an `Error` on failure.
-   `$fs_list_dir(dir_path)`: Returns a sorted `Array` of the names of the entries in a directory, not including `.` and `..`. The names of subdirectories end with `/`. Throws an `Error` if the directory can't be read.
-   `$gc_shrink_heap(size)`: Shrinks the current actor's GC heap to `size` bytes. Primarily useful for testing the collector.
-   `$gc_collect()`: Immediately runs a garbage-collection cycle in the current actor.
-   `$gc_mem_size()`: Returns the total committed capacity, in bytes, of the current actor's GC and incoming-message heaps.
-   `$actor_id()`: Returns an opaque handle to the current actor.
-   `$actor_parent()`: Returns an opaque handle to the parent actor, or `nil` for the main actor.
-   `$actor_sleep(secs)`: Pauses the current actor for at least the given number of seconds, which may be fractional, e.g. `0.016`. The actual wake-up time depends on the OS scheduler.
-   `$actor_spawn(function)`: Spawns a new actor that executes the given function and returns an opaque handle to it.
-   `$actor_join(actor)`: Waits for a child actor spawned by this actor to finish and returns its result.
-   `$actor_send(actor, message)`: Sends a message to the specified actor.
-   `$actor_recv()`: Receives a message from the current actor's mailbox, blocking until a message is available.
-   `$actor_poll()`: Polls the actor's mailbox for a message, returning `nil` if empty.
-   `$window_create(width, height, title, flags)`: Creates a new window and returns an opaque window handle. `flags` must currently be `0`.
-   `$window_draw_frame(window, frame_buffer)`: Draws a BGRA `ByteArray` frame buffer (`4 * width * height` bytes) to the specified window.
-   `$window_lock_mouse(window, enabled)`: Locks the mouse to the window for FPS-style mouse look. The `dx` and `dy` fields of `MOUSE_MOVE` events report relative motion as floats.
-   `$audio_open_output(sample_rate, num_channels)`: Opens an audio output device with the specified sample rate and number of channels. Returns an opaque audio output handle.
-   `$audio_write_samples(device, samples)`: Writes a `ByteArray` of `float32` audio samples to the specified audio output device.
-   `$audio_open_input(sample_rate, num_channels)`: Opens an audio input device with the specified sample rate and number of channels. Returns an opaque audio input handle.
-   `$audio_read_samples(device, num_samples, dst_ba, index)`: Reads `num_samples` of `float32` audio samples from the specified audio input device into a destination `ByteArray` starting at `index`. This function blocks until enough samples are available.
-   `$net_listen(addr)`: Open a listening TCP socket bound to an address such as `"127.0.0.1:8080"`. Returns an opaque TCP listener handle, or throws an `Error` if the address could not be bound.
-   `$net_connect(addr)`: Connect to a remote address such as `"example.com:80"`. Returns an opaque TCP stream handle, or throws an `Error` if the connection failed.
-   `$net_accept(socket)`: Blocks until a connection arrives on a listening socket. Returns an opaque TCP stream handle for the new connection, or `nil` if the listening socket was closed.
-   `$net_peer_addr(socket)`: Returns the address of the peer on a TCP stream as a string, or `nil` if the stream is closed.
-   `$net_local_addr(socket)`: Returns the address a socket is bound to as a string, or `nil` if the socket is closed. Bind a listener to port `0` and read this back to find the port the OS assigned.
-   `$net_read(socket, byte_array, start, max_len)`: Reads up to `max_len` bytes into a `ByteArray` at index `start`, blocking until data is available. Returns the number of bytes read, `0` if the read timed out (10 seconds by default), or `nil` once the connection is over.
-   `$net_write(socket, byte_array, start, len)`: Writes `len` bytes of a `ByteArray`, starting at index `start`, blocking until all of it has been written. Returns `len`, or `nil` if the connection is over. There are no partial writes. A write that makes no progress for 30 seconds fails and shuts the connection down.
-   `$net_shutdown_write(socket)`: Shuts down the writing half of a connection, giving the peer an EOF while this end can still read. Use it to end a request that the peer reads to EOF, then keep reading for the response. Writing afterwards returns `nil`.
-   `$net_close(socket)`: Closes a socket. Closing a listening socket cancels an actor blocked in `$net_accept()`, and closing a connection wakes one blocked in `$net_read()`. Closing an already closed socket does nothing.
-   `$net_set_timeout(socket, secs)`: Sets the read timeout on a connected socket, in seconds, which may be fractional, replacing the 10 second default. A timeout of `nil` makes reads block indefinitely. Zero or negative timeouts are an error.
-   `$exit(code)`: End program execution and produce the given exit code (`0` to `255`).

## Concurrency with Actors

Plush supports actor-based concurrency, which allows you to write parallel programs that are safe and easy to reason about. Actors are independent processes that communicate by sending and receiving messages. A parent actor can spawn a child actor using the `$actor_spawn(f)` host function. This function takes a function as argument to be executed in the new actor. Actors work like isolated processes and can only communicate through message passing. When an actor spawns a child, the child gets a copy of the parent's global variables.

Any Plush object or value can be sent to another actor, including class instances and closures. Objects sent over are deepcopied and the process is relatively fast. Throughput is in the hundreds of thousands of messages per second, or tens of gigabytes per second.

```plush
fun worker() {
    let msg = $actor_recv();
    $println("Received: " + msg);
}

let worker_id = $actor_spawn(worker);
$actor_send(worker_id, "Hello from the main actor!");
$actor_join(worker_id);
```

The example above spawns a new worker actor, sends it a message, and then waits for it to complete. The worker receives the message and prints it to the console.

## TCP Networking

The networking API is blocking, and concurrency comes from actors: a server spawns one actor per
connection, and each actor blocks on its own socket. Sockets are opaque handle values that can be
passed to another actor cheaply.

```plush
fun handle_conn(sock) {
    let buf = ByteArray.with_size(4096);

    loop {
        let num_read = $net_read(sock, buf, 0, buf.len);

        // nil means the connection is over, 0 means the read timed out
        if (num_read == nil)
            break;

        $net_write(sock, buf, 0, num_read);
    }

    $net_close(sock);
}

let server = $net_listen("127.0.0.1:8080");

loop {
    let sock = $net_accept(server);

    // nil means the listening socket was closed
    if (sock == nil)
        break;

    $actor_spawn(|| handle_conn(sock));
}
```

Opening a socket with `$net_listen()` or `$net_connect()` throws an `Error` on failure. Once a socket is
open, losing a connection is routine, so `$net_accept()`, `$net_read()`, and `$net_write()` report a closed
connection as `nil` rather than throwing. A socket handle that has already been closed behaves like a
connection that has ended, so closing a socket from one actor while another is blocked on it is safe.

On an open socket, `nil` means the connection is over. A `$net_read()` that times out returns `0` and leaves
the connection open.

Connects and reads time out after 10 seconds by default, and writes after 30 seconds, so an actor never
blocks forever on a dead peer. Since a quiet connection may still be healthy, detecting a dead peer is up to the program,
e.g. by sending heartbeat messages. A connection that no call has used for an hour is closed
automatically, which reclaims sockets left open by an actor that ended with an error.

A client that ends its request by closing the connection also gives up the response, since `$net_close()`
shuts down both directions at once. When the peer reads to EOF to know the request is complete, use
`$net_shutdown_write()` instead: it sends the EOF and leaves this end able to read.

An actor cannot wait on both its mailbox and a socket at once, since both `$actor_recv()` and
`$net_read()` block. Such an actor can poll its mailbox with `$actor_poll()` whenever a read returns `0`,
shortening the timeout with `$net_set_timeout()` if needed.

## Debugging

To help in debugging, you can print values with `$println()` and you can use the built in `assert()` statement to
validate your assumptions. If you run into a Rust panic with not enough context, you can also run Plush with
`RUST_BACKTRACE=1` to produce a backtrace,
e.g.

```
RUST_BACKTRACE=1 cargo run my_program.psh
```

Garbage collection is silent by default. To see each collection reported on stdout, along with how much
was copied and how long it took, build with the `log_gc` feature:

```
cargo run --features log_gc my_program.psh
```

## Manipulating Image Data

In Plush, graphical applications often handle image data directly in memory. This is typically done using `ByteArray` objects, which represent raw, mutable buffers. This approach provides a high degree of control and performance for graphics-intensive tasks.

### Pixel Format: BGRA32

The pixel data for frame buffers is stored in the BGRA32 format. This means that each pixel occupies 4 bytes in memory, with the
blue component at the lowest memory address, and the alpha component at the highest address.
When working with 32-bit integer values to represent colors, this corresponds to a little-endian `0xAARRGGBB` format. Most examples in this project use a helper function to construct color values:

```plush
// Helper function to convert RGB values to a 32-bit color
fun rgb32(r, g, b) {
    // The alpha channel is set to 0xFF (fully opaque)
    return 0xFF000000 | (r << 16) | (g << 8) | b;
}

let red = rgb32(255, 0, 0);
```

### Common Operations

Here are some of the common operations used to manipulate image data stored in a `ByteArray`:

*   **Creating a framebuffer:** A `ByteArray` is created to hold the pixel data for a window or image.
    ```plush
    let frame_buffer = ByteArray.with_size(width * height * 4);
    ```
*   **Setting a single pixel:** The `set_u32` method can be used to set the color of a single pixel at a given `(x, y)` coordinate.
    ```plush
    let index = y * width + x;
    frame_buffer.set_u32(index, color);
    ```
*   **Filling a rectangle:** The `fill_u32` method is an efficient way to fill a rectangular area with a single color.
    ```plush
    // Fills a width x height rectangle at (x, y)
    for (let var j = y; j < y + height; ++j) {
        let start_index = j * width + x;
        frame_buffer.fill_u32(start_index, width, color);
    }
    ```
*   **Clearing the buffer:** The `zero_fill` method can be used to quickly clear the entire buffer to black.
    ```plush
    frame_buffer.zero_fill();
    ```

By manipulating the `ByteArray` directly, you can implement a wide range of graphics effects and rendering techniques.
