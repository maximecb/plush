//! Standard library modules baked into the binary.
//!
//! These are imported without a leading `./`, e.g. `from random import *;`,
//! which sets them apart from relative imports of files on disk.

/// Key under which a module is registered in the program. Unit keys are
/// canonical file paths, so this is shaped to not collide with one, and
/// to read clearly in error messages
pub fn unit_key(module_path: &str) -> String
{
    format!("<std>/{}.psh", module_path)
}

/// Get the source of a module given its unit key, if the key names one
pub fn get_source(unit_key: &str) -> Option<&'static str>
{
    let module_path = unit_key
        .strip_prefix("<std>/")?
        .strip_suffix(".psh")?;

    let src = match module_path {
        "args" => include_str!("../lib/std/args.psh"),
        "base64" => include_str!("../lib/std/base64.psh"),
        "csv" => include_str!("../lib/std/csv.psh"),
        "datetime" => include_str!("../lib/std/datetime.psh"),
        "deflate" => include_str!("../lib/std/deflate.psh"),
        "fft" => include_str!("../lib/std/fft.psh"),
        "hll" => include_str!("../lib/std/hll.psh"),
        "image" => include_str!("../lib/std/image.psh"),
        "jpeg" => include_str!("../lib/std/jpeg.psh"),
        "json" => include_str!("../lib/std/json.psh"),
        "math" => include_str!("../lib/std/math.psh"),
        "mp3" => include_str!("../lib/std/mp3.psh"),
        "noise" => include_str!("../lib/std/noise.psh"),
        "pixelfont" => include_str!("../lib/std/pixelfont.psh"),
        "png" => include_str!("../lib/std/png.psh"),
        "random" => include_str!("../lib/std/random.psh"),
        "sha256" => include_str!("../lib/std/sha256.psh"),
        "sha512" => include_str!("../lib/std/sha512.psh"),
        "wav" => include_str!("../lib/std/wav.psh"),
        _ => return None
    };

    Some(src)
}
