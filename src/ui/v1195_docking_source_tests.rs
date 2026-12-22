use super::tests::docking_pin_source;

#[test]
fn v1195_docking_source_preserves_scan_boundaries_and_text() {
    let cases = [
        ("empty", "", ""),
        ("comments only", "// line\n  /// doc\n\t//! module\n", ""),
        (
            "production cutoff and inline comment",
            "  first(); // inline\n\n  second();\nmod tests {\n    test_only();\n}",
            "  first(); // inline\n\n  second();",
        ),
        (
            "CRLF and Unicode whitespace",
            "\u{2003}// hidden\r\n  clé();  \r\nnext();\r\nmod tests {\r\n    test_only();\r\n}",
            "  clé();  \nnext();\r", // The cutoff consumes \n but not the preceding \r.
        ),
        (
            "only a column-zero module cuts off; block comments aren't parsed",
            "/* outer /* nested */ comment */\n    mod tests {}\nlast();\n",
            "/* outer /* nested */ comment */\n    mod tests {}\nlast();",
        ),
    ];
    for (case, src, expected) in cases {
        assert_eq!(docking_pin_source(src), expected, "{case}");
    }
}
