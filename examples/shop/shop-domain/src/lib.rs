//! Orders and the rules they follow, with no knowledge of how they're stored or shown.

/// A customer's order of one or more items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    lines: Vec<Line>,
    /// Worked out once, when the order is created, so that a total too large to hold makes the
    /// order invalid rather than wrong.
    total: u64,
}

/// A quantity of one item in an order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The item's name.
    pub item: String,
    /// How many of the item were ordered.
    pub quantity: u32,
    /// The price of one item, in pence.
    pub unit_price: u64,
}

/// Why an order isn't valid.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum OrderError {
    /// The order has no lines.
    #[error("an order needs at least one line")]
    Empty,
    /// A line has a quantity of zero.
    #[error("{item} has a quantity of zero")]
    ZeroQuantity {
        /// The line's item.
        item: String,
    },
    /// The order's total is more pence than a `u64` can hold.
    #[error("the order's total is too large")]
    TotalTooLarge,
}

impl Order {
    /// Creates an order, if it has at least one line, every quantity is above zero, and its total
    /// fits in a `u64`.
    pub fn new(lines: Vec<Line>) -> Result<Self, OrderError> {
        if lines.is_empty() {
            return Err(OrderError::Empty);
        }
        if let Some(line) = lines.iter().find(|line| line.quantity == 0) {
            return Err(OrderError::ZeroQuantity {
                item: line.item.clone(),
            });
        }
        let total = lines
            .iter()
            .try_fold(0_u64, |total, line| {
                u64::from(line.quantity)
                    .checked_mul(line.unit_price)
                    .and_then(|price| total.checked_add(price))
            })
            .ok_or(OrderError::TotalTooLarge)?;
        Ok(Self { lines, total })
    }

    /// The order's lines.
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The total price of the order, in pence.
    pub fn total(&self) -> u64 {
        self.total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(item: &str, quantity: u32, unit_price: u64) -> Line {
        Line {
            item: item.to_owned(),
            quantity,
            unit_price,
        }
    }

    #[test]
    fn the_total_is_each_lines_quantity_times_its_price() {
        let order = Order::new(vec![line("tea", 2, 350), line("cake", 1, 425)]).unwrap();

        assert_eq!(order.total(), 2 * 350 + 425);
    }

    #[test]
    fn an_order_needs_a_line() {
        assert_eq!(Order::new(vec![]), Err(OrderError::Empty));
    }

    #[test]
    fn a_line_needs_a_quantity() {
        let error = Order::new(vec![line("tea", 2, 350), line("cake", 0, 425)]).unwrap_err();

        assert_eq!(
            error,
            OrderError::ZeroQuantity {
                item: "cake".to_owned()
            }
        );
    }

    #[test]
    fn a_line_costing_more_than_a_u64_holds_is_invalid() {
        let error = Order::new(vec![line("tea", 2, u64::MAX)]).unwrap_err();

        assert_eq!(error, OrderError::TotalTooLarge);
    }

    #[test]
    fn lines_adding_up_to_more_than_a_u64_holds_are_invalid() {
        let error = Order::new(vec![line("tea", 1, u64::MAX), line("cake", 1, 1)]).unwrap_err();

        assert_eq!(error, OrderError::TotalTooLarge);
    }

    #[test]
    fn the_largest_total_that_fits_is_valid() {
        let order = Order::new(vec![line("tea", 1, u64::MAX - 1), line("cake", 1, 1)]).unwrap();

        assert_eq!(order.total(), u64::MAX);
    }
}
