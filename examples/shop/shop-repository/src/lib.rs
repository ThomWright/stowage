//! Orders stored as JSON.
//!
//! The JSON shape is defined here rather than on the domain types, so it can change without
//! touching the domain, and the domain's rules still apply to every order read back.

use serde::{Deserialize, Serialize};
use shop_domain::{Line, Order, OrderError};

/// Why an order couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The JSON doesn't have the shape of an order.
    #[error("invalid order JSON")]
    Json(#[from] serde_json::Error),
    /// The JSON is an order the domain doesn't accept.
    #[error("invalid order")]
    Order(#[from] OrderError),
}

#[derive(Serialize, Deserialize)]
struct OrderRecord {
    lines: Vec<LineRecord>,
}

#[derive(Serialize, Deserialize)]
struct LineRecord {
    item: String,
    quantity: u32,
    unit_price: u64,
}

/// Writes an order as JSON.
pub fn to_json(order: &Order) -> String {
    let record = OrderRecord {
        lines: order
            .lines()
            .iter()
            .map(|line| LineRecord {
                item: line.item.clone(),
                quantity: line.quantity,
                unit_price: line.unit_price,
            })
            .collect(),
    };
    serde_json::to_string(&record).expect("strings and integers always serialise")
}

/// Reads an order written by [`to_json`].
pub fn from_json(json: &str) -> Result<Order, ReadError> {
    let record: OrderRecord = serde_json::from_str(json)?;
    let lines = record
        .lines
        .into_iter()
        .map(|line| Line {
            item: line.item,
            quantity: line.quantity,
            unit_price: line.unit_price,
        })
        .collect();
    Ok(Order::new(lines)?)
}
