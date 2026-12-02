pub struct Invoice {
    pub id: u64,
    pub client: String,
    pub total: f64,
}

pub fn summarise_invoices(invoices: &[Invoice], threshold: f64) -> Vec<String> {
    let mut flagged = Vec::new();
    let mut running = 0.0;
    for invoice in invoices {
        running += invoice.total;
        if invoice.total > threshold {
            flagged.push(format!("{}:{}", invoice.id, invoice.client));
        }
        if running > threshold * 10.0 {
            flagged.push(format!("cap reached at {}", invoice.id));
            break;
        }
    }
    let clients: Vec<String> = invoices.iter().map(|o| o.client.to_uppercase()).collect();
    flagged.extend(clients);
    flagged.sort();
    flagged.dedup();
    flagged
}
