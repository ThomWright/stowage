//! The CLI, run on an order as its users would give it.

#[test]
fn an_order_prints_its_total() {
    let order = r#"{ "lines": [{ "item": "tea", "quantity": 2, "unit_price": 350 }] }"#;
    let mut output = Vec::new();

    shop_cli::run(order.as_bytes(), &mut output).unwrap();

    assert_eq!(String::from_utf8(output).unwrap(), "£7.00\n");
}

#[test]
fn an_order_without_lines_is_invalid() {
    let mut output = Vec::new();

    let error = shop_cli::run(r#"{ "lines": [] }"#.as_bytes(), &mut output).unwrap_err();

    assert!(
        matches!(error, shop_cli::Error::InvalidOrder(_)),
        "{error:?}"
    );
    assert!(output.is_empty(), "no total is written");
}
