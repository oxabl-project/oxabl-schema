//! Structured edits of the sample schema; the rules are in `fuzz/src/checks.rs`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxabl_schema_fuzz::checks;
use oxabl_schema_image::Image;
use std::sync::LazyLock;

const SPORTS: &str = include_str!("../../crates/image/tests/fixtures/sp2k.df");

static BASE: LazyLock<Option<Image>> =
    LazyLock::new(|| Image::from_df(SPORTS).ok().map(|loaded| loaded.image));

fuzz_target!(|data: &[u8]| {
    let Some(base) = BASE.as_ref() else {
        panic!("the sample schema loads");
    };
    checks::edit(base, data);
});
