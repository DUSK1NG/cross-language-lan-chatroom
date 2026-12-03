use lan_chat_protocol::{JoinUri, JoinUriError};

fn parse(uri: &str) -> Result<JoinUri, JoinUriError> {
    uri.parse()
}

#[test]
fn serializes_the_documented_shape_and_round_trips() {
    let invite = JoinUri {
        host: "192.168.1.20".into(),
        port: 8888,
        code: "AB3D".into(),
        fingerprint: "0427".into(),
        name: Some("Alice 的聊天室".into()),
    };
    let text = invite.to_string();
    assert_eq!(
        text,
        "lanchat://join?v=1&host=192.168.1.20&port=8888&code=AB3D&fp=0427&name=Alice%20%E7%9A%84%E8%81%8A%E5%A4%A9%E5%AE%A4"
    );
    assert_eq!(parse(&text).unwrap(), invite);
}

#[test]
fn name_is_optional_and_omitted_when_absent() {
    let invite = parse("lanchat://join?v=1&host=chat.lan&port=443&code=WXYZ&fp=1234").unwrap();
    assert_eq!(invite.name, None);
    assert!(!invite.to_string().contains("name="));
}

#[test]
fn accepts_ipv4_ipv6_and_hostnames_and_percent_encoded_brackets() {
    for (host, expected) in [
        ("10.0.0.5", "10.0.0.5"),
        ("[fe80::1]", "[fe80::1]"),
        ("%5Bfe80%3A%3A1%5D", "[fe80::1]"),
        ("room-pc.local", "room-pc.local"),
    ] {
        let invite = parse(&format!(
            "lanchat://join?v=1&host={host}&port=8888&code=AB3D&fp=0427"
        ))
        .unwrap();
        assert_eq!(invite.host, expected, "{host}");
        // The serialized form must parse back to the same host.
        assert_eq!(parse(&invite.to_string()).unwrap().host, expected);
    }
}

#[test]
fn code_is_uppercased_and_unknown_parameters_are_ignored() {
    let invite =
        parse("lanchat://join?v=1&host=a.lan&port=1&code=ab3d&fp=0427&future=x&name=").unwrap();
    assert_eq!(invite.code, "AB3D");
    assert_eq!(invite.name, None, "an empty name is the same as none");
}

#[test]
fn parameter_order_does_not_matter() {
    let invite = parse("lanchat://join?fp=0427&code=AB3D&port=8888&host=a.lan&v=1").unwrap();
    assert_eq!(invite.port, 8888);
}

#[test]
fn rejects_the_wrong_scheme_action_and_version() {
    let base = "host=a.lan&port=8888&code=AB3D&fp=0427";
    assert!(parse(&format!("https://join?v=1&{base}")).is_err());
    assert!(parse(&format!("lanchat://leave?v=1&{base}")).is_err());
    assert!(parse(&format!("lanchat://join?v=2&{base}")).is_err());
    assert!(
        parse(&format!("lanchat://join?{base}")).is_err(),
        "v is required"
    );
    assert!(parse("lanchat://join").is_err());
}

#[test]
fn rejects_missing_or_malformed_required_fields() {
    for query in [
        "v=1&port=8888&code=AB3D&fp=0427",
        "v=1&host=a.lan&code=AB3D&fp=0427",
        "v=1&host=a.lan&port=8888&fp=0427",
        "v=1&host=a.lan&port=8888&code=AB3D",
        "v=1&host=&port=8888&code=AB3D&fp=0427",
        "v=1&host=a.lan&port=0&code=AB3D&fp=0427",
        "v=1&host=a.lan&port=65536&code=AB3D&fp=0427",
        "v=1&host=a.lan&port=80a&code=AB3D&fp=0427",
        "v=1&host=a.lan&port=8888&code=AB3&fp=0427",
        "v=1&host=a.lan&port=8888&code=AB3DE&fp=0427",
        "v=1&host=a.lan&port=8888&code=AB-D&fp=0427",
        "v=1&host=a.lan&port=8888&code=AB3D&fp=427",
        "v=1&host=a.lan&port=8888&code=AB3D&fp=04a7",
        "v=1&host=a.lan&port=8888&code=AB3D&fp=04270",
    ] {
        assert!(
            parse(&format!("lanchat://join?{query}")).is_err(),
            "{query}"
        );
    }
}

#[test]
fn rejects_hosts_that_could_redirect_the_connection() {
    for host in [
        "a.lan/evil",
        "a.lan%20b",
        "user@a.lan",
        "a.lan:8888",
        "[fe80::1",
        "-a.lan",
        "a..lan",
    ] {
        let uri = format!("lanchat://join?v=1&host={host}&port=8888&code=AB3D&fp=0427");
        assert!(parse(&uri).is_err(), "{host}");
    }
    let long = "a".repeat(254);
    assert!(
        parse(&format!(
            "lanchat://join?v=1&host={long}&port=1&code=AB3D&fp=0427"
        ))
        .is_err()
    );
}

#[test]
fn rejects_duplicate_parameters_and_bad_encoding() {
    assert!(parse("lanchat://join?v=1&v=1&host=a.lan&port=1&code=AB3D&fp=0427").is_err());
    assert!(parse("lanchat://join?v=1&host=a.lan&host=b.lan&port=1&code=AB3D&fp=0427").is_err());
    assert!(parse("lanchat://join?v=1&host=a.lan&port=1&code=AB3D&fp=0427&name=%zz").is_err());
    assert!(parse("lanchat://join?v=1&host=a.lan&port=1&code=AB3D&fp=0427&name=%FF").is_err());
}

#[test]
fn name_is_bounded_and_free_of_control_characters() {
    let long = "名".repeat(30);
    assert!(
        parse(&format!(
            "lanchat://join?v=1&host=a.lan&port=1&code=AB3D&fp=0427&name={long}"
        ))
        .is_err(),
        "90 bytes is over the 64 byte limit"
    );
    assert!(
        parse("lanchat://join?v=1&host=a.lan&port=1&code=AB3D&fp=0427&name=a%0Ab").is_err(),
        "control characters are refused"
    );
    let ok = "名".repeat(21);
    assert!(
        parse(&format!(
            "lanchat://join?v=1&host=a.lan&port=1&code=AB3D&fp=0427&name={ok}"
        ))
        .is_ok()
    );
}

#[test]
fn the_uri_carries_no_secret_field() {
    let text = parse("lanchat://join?v=1&host=a.lan&port=1&code=AB3D&fp=0427")
        .unwrap()
        .to_string();
    for forbidden in ["password", "token", "secret", "key"] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
}
