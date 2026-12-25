//! The reading of the runtime's output at the limits of a line and of a reply, through the
//! function that the fuzz target runs.

use oxabl_schema_link::{
    Decoded, decode_output, describe, ibm850_byte, ibm850_char, is_latin1, latin1, line_round_trip,
    program_file_name, program_text,
};

const LINE_BYTES_MAX: usize = 64 * 1024;
const FIELDS_MAX: usize = 64;
const FRAMES_MAX: usize = 100_000;

fn decoded(text: &[u8]) -> (usize, usize, usize, usize) {
    let found = decode_output(text);
    (found.frames, found.broken, found.too_long, found.replies)
}

/// A line of exactly `bytes` bytes without its line end.
fn line_of(bytes: usize) -> Vec<u8> {
    let head = b"OXS1\tTEXT\t";
    let mut line = head.to_vec();
    line.resize(bytes, b'a');
    line.push(b'\n');
    line
}

#[test]
fn a_line_is_too_long_past_64_kilobytes() {
    assert_eq!(decoded(&line_of(LINE_BYTES_MAX)), (1, 0, 0, 0));
    assert_eq!(decoded(&line_of(LINE_BYTES_MAX + 1)), (0, 0, 1, 0));
    let mut two = line_of(LINE_BYTES_MAX + 1000);
    two.extend(line_of(20));
    assert_eq!(decoded(&two), (1, 0, 1, 0));
    let mut without_end = line_of(LINE_BYTES_MAX);
    without_end.pop();
    assert_eq!(decoded(&without_end), (0, 0, 0, 0));
}

#[test]
fn a_line_is_a_frame_by_its_prefix_its_kind_and_its_fields() {
    let fields = |count: usize| {
        let mut line = b"OXS1\tTEXT".to_vec();
        for _ in 0..count {
            line.extend_from_slice(b"\tx");
        }
        line.push(b'\n');
        line
    };
    assert_eq!(decoded(&fields(FIELDS_MAX)), (1, 0, 0, 0));
    assert_eq!(decoded(&fields(FIELDS_MAX + 1)), (0, 1, 0, 0));
    for (text, wanted) in [
        ("OXS1\tTEXT\r\n", (1, 0, 0, 0)),
        ("OXS1\tOK\n", (1, 0, 0, 1)),
        ("OXS1\tOK\t\t\n", (1, 0, 0, 1)),
        ("OXS1\ttext\n", (0, 1, 0, 0)),
        ("OXS1\t\n", (0, 1, 0, 0)),
        ("OXS1\tTE5T\n", (0, 1, 0, 0)),
        ("OXS1\tTEXT\t%zz\n", (0, 1, 0, 0)),
        ("OXS1\tTEXT\t%4\n", (0, 1, 0, 0)),
        ("OXS1\tTEXT\t%41\n", (1, 0, 0, 0)),
        ("OXS1\tTEXT\t%4a\n", (1, 0, 0, 0)),
        ("OXS1\tTEXT\t%4A\n", (1, 0, 0, 0)),
        ("OXS1\tTEXT\t%g1\n", (0, 1, 0, 0)),
        ("OXS1\tTEXT\t%1g\n", (0, 1, 0, 0)),
        ("OXS1\tTEXT\ta b\n", (1, 0, 0, 0)),
        ("OXS1\tTEXT\t\u{e9}\n", (0, 1, 0, 0)),
        ("OXS1\tTEXT\t~\n", (1, 0, 0, 0)),
        ("OXS1\tTEXT\t\x7f\n", (0, 1, 0, 0)),
        ("OXS1\tTEXT\t\x1f\n", (0, 1, 0, 0)),
        ("OXS1TEXT\n", (0, 0, 0, 0)),
        ("noise\nOXS1\tOK\nmore noise", (1, 0, 0, 1)),
        ("OXS1 \tOK\n", (0, 0, 0, 0)),
    ] {
        assert_eq!(decoded(text.as_bytes()), wanted, "{text:?}");
    }
}

#[test]
fn a_reply_that_has_too_many_frames_is_dropped_and_one_at_the_limit_is_read() {
    let reply = |hits: usize| {
        let mut text = Vec::new();
        for _ in 0..hits {
            text.extend_from_slice(b"OXS1\tHIT\tT\tF\tid\tx\n");
        }
        text.extend_from_slice(b"OXS1\tOK\tno\n");
        decode_output(&text)
    };
    assert_eq!(reply(FRAMES_MAX).hits, FRAMES_MAX);
    assert_eq!(reply(FRAMES_MAX + 1).hits, 0);
    assert_eq!(reply(FRAMES_MAX + 1).replies, 1);
}

#[test]
fn what_a_reply_holds_is_counted_by_kind() {
    let text = concat!(
        "OXS1\tFIELD\tA\nOXS1\tROW\tr1\nOXS1\tV\t=1\nOXS1\tROW\tr2\nOXS1\tV\t?\nOXS1\tOK\n",
        "OXS1\tHIT\tT\tF\tid\tx\nOXS1\tHIT\tT\tF\tid2\ty\nOXS1\tOK\tyes\n",
        "OXS1\tTEXT\tabc\nOXS1\tTEXT\tde\nOXS1\tOK\n",
        "OXS1\tREFUSED\tno\nOXS1\tHIT\tT\tF\tlost\tz\nOXS1\tERROR\tx\n",
        "OXS1\tOK\n",
    );
    let found = decode_output(text.as_bytes());
    assert_eq!(
        found,
        Decoded {
            frames: 16,
            broken: 0,
            too_long: 0,
            replies: 4,
            rows: 2,
            hits: 2,
            text_bytes: 7,
        }
    );
}

#[test]
fn a_line_comes_back_from_its_encoding_whatever_it_holds() {
    for text in [
        "",
        "plain",
        "tab\there",
        "100% sure",
        "line\r\nbreak",
        "\u{e9}\u{20ac}\u{1f600}",
        "%41",
        "\0\x7f",
    ] {
        assert!(line_round_trip(text), "{text:?}");
    }
}

/// FNV-1a over 64 bits, the digest that the name of the program file holds.
fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[test]
fn the_program_is_its_parts_in_order_and_its_file_is_named_by_its_text() {
    let parts = [
        include_str!("../src/agent/head.p"),
        include_str!("../src/agent/facts.p"),
        include_str!("../src/agent/rows.p"),
        include_str!("../src/agent/search.p"),
        include_str!("../src/agent/measure.p"),
        include_str!("../src/agent/change.p"),
        include_str!("../src/agent/scratch.p"),
        include_str!("../src/agent/storage.p"),
        include_str!("../src/agent/main.p"),
    ];
    let text = program_text();
    assert_eq!(text, parts.join("\n"));
    assert_eq!(
        program_file_name(),
        format!("oxs-agent-{:016x}.p", fnv1a(&text))
    );
    assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
}

#[test]
fn the_code_pages_of_openedge_are_read_and_written_as_they_are_defined() {
    for (byte, wanted) in [
        (0x41, 'A'),
        (0x7f, '\u{7f}'),
        (0x80, '\u{c7}'),
        (0x82, '\u{e9}'),
        (0xb0, '\u{2591}'),
        (0xd5, '\u{131}'),
        (0xff, '\u{a0}'),
    ] {
        assert_eq!(ibm850_char(byte), wanted, "{byte:#x}");
        assert_eq!(ibm850_byte(wanted), Some(byte), "{wanted}");
    }
    assert_eq!(ibm850_byte('\u{20ac}'), None);
    assert_eq!(ibm850_byte('\u{80}'), None);
    for byte in 0..=u8::MAX {
        assert_eq!(ibm850_byte(ibm850_char(byte)), Some(byte), "{byte:#x}");
    }
    assert_eq!(latin1("caf\u{e9}"), Ok(vec![b'c', b'a', b'f', 0xe9]));
    assert_eq!(latin1("\u{20ac}"), Err('\u{20ac}'));
    assert!(is_latin1("ISO8859-1") && is_latin1("iso-8859-1") && is_latin1("Latin1"));
    assert!(!is_latin1("ISO8859-15") && !is_latin1("1252"));
    assert_eq!(describe('\u{20ac}'), "\u{20ac} (U+20AC)");
    assert_eq!(describe('\u{7}'), "U+0007");
}
