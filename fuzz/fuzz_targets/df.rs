//! Text to `Image::from_df`; an image that loads writes a `.df` text that loads to the same image.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxabl_schema_image::Image;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(loaded) = Image::from_df(text) else {
        return;
    };
    let written = loaded.image.to_df();
    let Ok(again) = Image::from_df(&written) else {
        panic!("the written text does not load:\n{written}");
    };
    assert_eq!(again.image.digest(), loaded.image.digest());
    assert_eq!(again.image.to_df(), written);
});
