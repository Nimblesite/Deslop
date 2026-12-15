pub trait Exporter {
    fn name(&self) -> &'static str;
    fn export(&self, rows: &[Row]) -> Result<String, ExportError>;
}
