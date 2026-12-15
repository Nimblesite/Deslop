use crate::exporter::{ExportError, Exporter, Row};

pub struct Ledger;

impl Exporter for Ledger {
    fn name(&self) -> &'static str {
        "ledger"
    }

    fn export(&self, rows: &[Row]) -> Result<String, ExportError> {
        let mut out = String::from("id;total\n");
        for row in rows {
            if row.total < 0 {
                return Err(ExportError::Negative(row.id));
            }
            out.push_str(&format!("{};{}\n", row.id, row.total));
        }
        Ok(out)
    }
}
