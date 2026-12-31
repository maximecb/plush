Default to short and concise responses.

Commenting:
- Every struct should have at least a one-line comment explaining what it's used for

Rust code:
- Try to avoid lifetime parameters on structs as they tend to proliferate everywhere
- Keep all `use` declarations grouped together in one contiguous block at the
  beginning of the file, with no blank lines separating `std::`, external
  crate, and `crate::` imports

Naming:
- Struct/class names containing acronyms should have the acronym letters
  capitalized. E.g. GCRoot, not GcRoot.

Benchmarking:
- Performed interleaved runs and use the median for each configuration
  to mitigate the impact of thermal noise.

Testing:
- Avoid long inline test fixtures in Rust source files; prefer adding
  or extending files under `tests/` (which are automatically discovered
  and run by `cargo test`).

Licensing:
- Avoid copying copyrighted code or data from online or offline sources
- Copying code or data which is classified as public domain, CC0 or unlicense is fine
- The implementation of Plush and its libraries is under an Apache 2.0 license
- The code and data found under `examples/` is under CC0 1.0

If you give me a sample command to run a program with plush, use
`cargo run --release <program_name>` rather than `plush` in the command so
that I can test it with the current version of Plush from this repository.
