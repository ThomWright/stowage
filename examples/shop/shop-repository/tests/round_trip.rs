//! Orders survive being stored and read back.

use shop_domain::{Line, Order};

#[test]
fn a_stored_order_reads_back_unchanged() {
    let order = Order::new(vec![Line {
        item: "tea".to_owned(),
        quantity: 2,
        unit_price: 350,
    }])
    .unwrap();

    let read = shop_repository::from_json(&shop_repository::to_json(&order)).unwrap();

    assert_eq!(read, order);
}

#[test]
fn a_stored_order_rejected_by_the_domain_cant_be_read() {
    let error = shop_repository::from_json(r#"{ "lines": [] }"#).unwrap_err();

    assert!(matches!(
        error,
        shop_repository::ReadError::Order(shop_domain::OrderError::Empty)
    ));
}
