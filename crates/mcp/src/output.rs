use crate::Error;
use serde::Serialize;

#[derive(Clone, Copy)]
pub enum Format {
    Text,
    Json,
    Toon,
}

pub trait Report: Serialize {
    fn text(&self) -> String;
}

pub fn render(report: &impl Report, format: Format) -> Result<String, Error> {
    match format {
        Format::Text => Ok(report.text()),
        Format::Json => serde_json::to_string_pretty(report)
            .map_err(|e| Error::Output(e.to_string())),
        Format::Toon => toon_format::encode_default(report)
            .map_err(|e| Error::Output(e.to_string())),
    }
}

pub fn emit(report: &impl Report, format: Format) -> Result<(), Error> {
    println!("{}", render(report, format)?);
    Ok(())
}
