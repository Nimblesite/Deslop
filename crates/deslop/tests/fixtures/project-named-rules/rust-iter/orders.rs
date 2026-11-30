pub struct Order {
    pub id: u64,
    pub customer: String,
    pub total: f64,
}

pub fn summarise_orders(orders: &[Order], threshold: f64) -> Vec<String> {
    let mut flagged = Vec::new();
    let mut running = 0.0;
    for order in orders {
        running += order.total;
        if order.total > threshold {
            flagged.push(format!("{}:{}", order.id, order.customer));
        }
        if running > threshold * 10.0 {
            flagged.push(format!("cap reached at {}", order.id));
            break;
        }
    }
    let customers: Vec<String> = orders.iter().map(|o| o.customer.to_uppercase()).collect();
    flagged.extend(customers);
    flagged.sort();
    flagged.dedup();
    flagged
}
