//! Text to `Image::from_df`; the rules are in `fuzz/src/checks.rs`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxabl_schema_fuzz::checks;

fuzz_target!(|data: &[u8]| checks::df(data));
