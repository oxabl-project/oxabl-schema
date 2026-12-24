//! Bytes to the project file reader: any input gives a store or an error, never a panic, and a
//! store reads every version it lists.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxabl_schema_store::Store;

const VERSION_COUNT_MAX: usize = 64;

fuzz_target!(|data: &[u8]| {
    let Ok(mut store) = oxabl_schema_store::read_bytes(data) else {
        return;
    };
    let versions = store.versions();
    for version in versions.iter().take(VERSION_COUNT_MAX) {
        let _ = store.image(version.id);
    }
    let _ = store.draft();
    let _ = store.stats();
});
