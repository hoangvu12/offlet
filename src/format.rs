use std::path::Path;

use crate::icons::Icon;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Xlsx,
    Docx,
    Pptx,
    Pdf,
    Markdown,
    Csv,
}

impl Format {
    pub const ALL: [Format; 6] = [Format::Xlsx, Format::Csv, Format::Docx, Format::Pptx, Format::Pdf, Format::Markdown];

    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|format| format.extensions().contains(&extension.as_str()))
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Xlsx => &["xlsx"],
            Format::Docx => &["docx"],
            Format::Pptx => &["pptx"],
            Format::Pdf => &["pdf"],
            Format::Markdown => &["md", "markdown", "mdown", "mkd"],
            Format::Csv => &["csv", "tsv"],
        }
    }

    pub fn extension(self) -> &'static str {
        self.extensions()[0]
    }

    pub fn editable(self) -> bool {
        matches!(self, Format::Xlsx | Format::Docx | Format::Markdown)
    }

    pub fn kind(self) -> &'static str {
        match self {
            Format::Xlsx => "Excel workbook",
            Format::Docx => "Word document",
            Format::Pptx => "PowerPoint presentation",
            Format::Pdf => "PDF document",
            Format::Markdown => "Markdown document",
            Format::Csv => "CSV file",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Format::Xlsx | Format::Csv => Icon::FileSpreadsheet,
            Format::Docx | Format::Markdown => Icon::FileText,
            Format::Pptx => Icon::FileChartPie,
            Format::Pdf => Icon::File,
        }
    }

    pub fn older_kind_of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "xls" => Some(Format::Xlsx),
            "doc" | "rtf" => Some(Format::Docx),
            "ppt" => Some(Format::Pptx),
            _ => None,
        }
    }
}
