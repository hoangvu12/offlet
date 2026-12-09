use std::io::{Cursor, Read, Write};

pub const HYPERLINK: &str = "Hyperlink";
const DEFINITION: &str = r#"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:color w:val="0563C1" w:themeColor="hyperlink"/><w:u w:val="single"/></w:rPr></w:style>"#;

pub fn with_hyperlink_style(package: Vec<u8>, document_path: &str) -> Result<Vec<u8>, String> {
    let zip_error = |error: zip::result::ZipError| error.to_string();
    let mut archive = zip::ZipArchive::new(Cursor::new(&package[..])).map_err(zip_error)?;
    let folder = document_path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let styles_path = format!("{folder}/styles.xml").trim_start_matches('/').to_owned();
    let mut read = |name: &str| {
        let mut text = String::new();
        archive.by_name(name).ok()?.read_to_string(&mut text).ok()?;
        Some(text)
    };
    let used = read(document_path).is_some_and(|xml| xml.contains(&format!(r#"<w:rStyle w:val="{HYPERLINK}"/>"#)));
    let Some(styles) = read(&styles_path) else { return Ok(package) };
    if !used || styles.contains(&format!(r#"w:styleId="{HYPERLINK}""#)) {
        return Ok(package);
    }
    let end = styles.rfind("</w:styles>").ok_or("the styles part has no end")?;
    let patched = [&styles[..end], DEFINITION, &styles[end..]].concat();

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(zip_error)?;
        if file.name().map_err(zip_error)? != styles_path {
            writer.raw_copy_file(file).map_err(zip_error)?;
            continue;
        }
        let options = zip::write::SimpleFileOptions::default().compression_method(file.compression());
        writer.start_file(styles_path.as_str(), options).map_err(zip_error)?;
        writer.write_all(patched.as_bytes()).map_err(|error| error.to_string())?;
    }
    Ok(writer.finish().map_err(zip_error)?.into_inner())
}
