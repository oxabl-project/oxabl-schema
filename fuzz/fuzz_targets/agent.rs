//! Bytes from the runtime to the reader and the parser of the link: any
//! output gives answers or nothing, never a panic, and text comes back the
//! same from a protocol line.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let decoded = oxabl_schema_link::decode_output(data);
    assert!(decoded.frames + decoded.broken + decoded.too_long <= data.len());
    if let Ok(text) = std::str::from_utf8(data) {
        assert!(oxabl_schema_link::line_round_trip(text));
    }
});
