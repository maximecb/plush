When making file edits of any kind, prefer using tools rather than running
shell commands, as shell commands hide the file edits from the user.

Commenting:
- Avoid overcommenting:
  - Keep comments concise and relevant in lexical context
  - Avoid long multi-line comments
- Comments should start with an uppercase letter, e.g.
  // This is a comment

Benchmarking:
- Performed interleaved runs and use the median for each configuration
  to mitigate the impact of thermal noise.

Licensing:
- Avoid copying copyrighted code or data from online or offline sources
- Copying code or data which is classified as public domain, CC0 or unlicense is fine
- The implementation of Plush and its libraries is under an Apache 2.0 license
- The code and data found under `examples/` is under CC0 1.0

If you give me a sample command to run a program with plush, use
`cargo run --release <program_name>` rather than `plush` in the command so
that I can test it with the current version of Plush from this repository.
