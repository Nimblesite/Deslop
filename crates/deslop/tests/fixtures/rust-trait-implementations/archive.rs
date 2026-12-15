use crate::exporter::{ExportError, Exporter, Row};

pub struct Archive;

impl Exporter for Archive {
    fn name(&self) -> &'static str {
        "archive"
    }

    fn export(&self, rows: &[Row]) -> Result<String, ExportError> {
        let newest = rows.iter().map(|row| row.id).max().ok_or(ExportError::Empty)?;
        let digest = match Digest::of(rows) {
            Digest::Short(text) => text,
            Digest::Long { head, .. } => head,
        };
        Ok([newest.to_string(), digest].join(":"))
    }
}
