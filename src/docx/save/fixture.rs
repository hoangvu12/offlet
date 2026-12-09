use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub const HEADING: &str = "10000001";
pub const RUNS: &str = "10000002";
pub const RICH: &str = "10000003";
pub const INLINE: &str = "10000004";
pub const FIELDS: &str = "10000005";
pub const PICTURE: &str = "10000006";
pub const NOTES: &str = "10000007";
pub const LIST_ONE: &str = "10000008";
pub const LIST_TWO: &str = "10000009";
pub const SPACED: &str = "1000000A";
pub const COMMENTED: &str = "1000000B";
pub const TRACKED: &str = "1000000C";
pub const CELL: &str = "1000000D";
pub const PLAIN: &str = "1000000E";
pub const LAST: &str = "1000000F";
pub const SECOND_SECTION: &str = "00000001";
pub const HEADER: &str = "20000001";
pub const FOOTER: &str = "20000002";
pub const FOOTNOTE: &str = "20000003";
pub const ENDNOTE: &str = "20000004";

pub const COMMENT_TEXT: &str = "Existing comment";
pub const COMMENT_PARAGRAPH: &str = "30000001";
pub const PLAIN_TEXT: &str = "A plain paragraph that nothing edits.";

fn p(id: &str, ppr: &str, content: &str) -> String {
    format!(r#"<w:p w14:paraId="{id}" w14:textId="77777777">{ppr}{content}</w:p>"#)
}

fn r(rpr: &str, text: &str) -> String {
    format!(r#"<w:r>{rpr}<w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[200; 12]).unwrap();
    writer.finish().unwrap();
    bytes
}

fn drawing(rel: &str, id: u32) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="190500" cy="190500"/><wp:docPr id="{id}" name="Picture {id}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="image.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rel}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="190500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

fn root(name: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{name} xmlns:w="{W}" xmlns:r="{R}" xmlns:w14="{W14}" xmlns:wp="{WP}" xmlns:a="{A}" xmlns:pic="{PIC}">{body}</w:{name}>"#
    )
}

fn document(body: Body) -> String {
    let deleted_space = match body {
        Body::Spliced => r#" xml:space="preserve""#,
        Body::Rewritten => "",
    };
    let body = [
        p(HEADING, r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#, &r("", "Heading one")),
        p(
            RUNS,
            "",
            &[
                r("", "Al"),
                r("", "pha "),
                r("<w:rPr><w:b/></w:rPr>", "bold"),
                r("", " and "),
                r("<w:rPr><w:i/></w:rPr>", "italic"),
                r("", " end."),
            ]
            .concat(),
        ),
        p(
            RICH,
            "",
            &[
                r(r#"<w:rPr><w:u w:val="single"/></w:rPr>"#, "under "),
                r(r#"<w:rPr><w:color w:val="FF0000"/></w:rPr>"#, "red "),
                r(r#"<w:rPr><w:sz w:val="32"/><w:szCs w:val="32"/></w:rPr>"#, "big "),
                r(r#"<w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/></w:rPr>"#, "arial "),
                r(r#"<w:rPr><w:highlight w:val="yellow"/></w:rPr>"#, "marked "),
                r("<w:rPr><w:strike/></w:rPr>", "struck "),
                r(r#"<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#, "up "),
                r("<w:rPr><w:caps/></w:rPr>", "caps"),
            ]
            .concat(),
        ),
        p(
            INLINE,
            "",
            &format!(
                r#"{}<w:r><w:tab/></w:r>{}<w:r><w:br/></w:r><w:bookmarkStart w:id="0" w:name="mark"/>{}<w:bookmarkEnd w:id="0"/><w:hyperlink r:id="rIdLink" w:history="1"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>link</w:t></w:r></w:hyperlink>{}"#,
                r("", "before"),
                r("", "after tab"),
                r("", "marked "),
                r("", " tail")
            ),
        ),
        p(
            FIELDS,
            "",
            &format!(
                r#"{}<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>{}<w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>1</w:t></w:r></w:fldSimple>"#,
                r("", "Page "),
                r("", " of ")
            ),
        ),
        p(PICTURE, "", &format!("{}{}{}", r("", "Picture: "), drawing("rIdImage", 1), r("", " done"))),
        p(
            NOTES,
            "",
            &format!(
                r#"{}<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="1"/></w:r>{}<w:r><w:rPr><w:rStyle w:val="EndnoteReference"/></w:rPr><w:endnoteReference w:id="1"/></w:r>"#,
                r("", "Noted"),
                r("", " and ended")
            ),
        ),
        p(
            LIST_ONE,
            r#"<w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#,
            &r("", "First item"),
        ),
        p(
            LIST_TWO,
            r#"<w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#,
            &r("", "Second item"),
        ),
        p(
            SPACED,
            r#"<w:pPr><w:spacing w:before="240" w:after="120"/><w:ind w:left="720"/><w:jc w:val="center"/></w:pPr>"#,
            &r("", "Centred and spaced"),
        ),
        p(
            COMMENTED,
            "",
            &format!(
                r#"<w:commentRangeStart w:id="0"/>{}<w:commentRangeEnd w:id="0"/><w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:commentReference w:id="0"/></w:r>{}"#,
                r("", "Commented words"),
                r("", " after")
            ),
        ),
        p(
            TRACKED,
            "",
            &format!(
                r#"{}<w:ins w:id="10" w:author="Ada" w:date="2026-01-01T00:00:00Z">{}</w:ins><w:del w:id="11" w:author="Ada" w:date="2026-01-01T00:00:00Z"><w:r><w:delText{deleted_space}>gone </w:delText></w:r></w:del>{}"#,
                r("", "Kept "),
                r("", "added "),
                r("", "tail")
            ),
        ),
        format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            p(CELL, "", &r("", "Cell A1")),
            p("1000001A", "", &r("", "Cell B1")),
            p("1000001B", "", &r("", "Cell A2")),
            p("1000001C", "", &r("", "Cell B2")),
        ),
        p(PLAIN, "", &r("", PLAIN_TEXT)),
        p(
            LAST,
            r#"<w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rIdHeader"/><w:footerReference w:type="default" r:id="rIdFooter"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:space="708"/></w:sectPr></w:pPr>"#,
            &r("", "Last paragraph of section one."),
        ),
    ]
    .concat();
    root(
        "document",
        &format!(
            r#"<w:body>{body}<w:p w14:paraId="{SECOND_SECTION}"><w:r><w:t>Second section.</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rIdHeader"/><w:footerReference w:type="default" r:id="rIdFooter"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body>"#
        ),
    )
}

fn styles() -> String {
    let style = |kind: &str, id: &str, extra: &str| {
        format!(
            r#"<w:style w:type="{kind}" w:styleId="{id}"><w:name w:val="{id}"/>{extra}</w:style>"#
        )
    };
    root(
        "styles",
        &[
            r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>"#.to_owned(),
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#.to_owned(),
            style("paragraph", "Heading1", r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="32"/></w:rPr>"#),
            style("paragraph", "Heading2", r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr>"#),
            style("paragraph", "ListParagraph", r#"<w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="720"/></w:pPr>"#),
            style("paragraph", "CommentText", r#"<w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="20"/></w:rPr>"#),
            style("paragraph", "FootnoteText", r#"<w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="20"/></w:rPr>"#),
            style("paragraph", "EndnoteText", r#"<w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="20"/></w:rPr>"#),
            style("paragraph", "Header", r#"<w:basedOn w:val="Normal"/>"#),
            style("paragraph", "Footer", r#"<w:basedOn w:val="Normal"/>"#),
            style("character", "CommentReference", r#"<w:rPr><w:sz w:val="16"/></w:rPr>"#),
            style("character", "FootnoteReference", r#"<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#),
            style("character", "EndnoteReference", r#"<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#),
            style("character", "Hyperlink", r#"<w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr>"#),
            style("table", "TableGrid", r#"<w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr>"#),
        ]
        .concat(),
    )
}

fn numbering() -> String {
    root(
        "numbering",
        r#"<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="1440" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
    )
}

fn notes(kind: &str, id: &str, text: &str) -> String {
    let reference = if kind == "footnote" {
        "footnoteRef"
    } else {
        "endnoteRef"
    };
    let style = if kind == "footnote" {
        "FootnoteText"
    } else {
        "EndnoteText"
    };
    let mark = if kind == "footnote" {
        "FootnoteReference"
    } else {
        "EndnoteReference"
    };
    root(
        &format!("{kind}s"),
        &format!(
            r#"<w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}><w:{kind} w:id="1"><w:p w14:paraId="{id}" w14:textId="77777777"><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{mark}"/></w:rPr><w:{reference}/></w:r>{}</w:p></w:{kind}>"#,
            r("", text)
        ),
    )
}

#[derive(Clone, Copy, Debug)]
pub enum Body {
    Spliced,
    Rewritten,
}

pub fn docx(body: Body) -> Vec<u8> {
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/><Override PartName="/word/endnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/><Override PartName="/word/commentsExtended.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"/><Override PartName="/word/commentsIds.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsIds+xml"/><Override PartName="/word/commentsExtensible.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtensible+xml"/></Types>"#;
    let package_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let document_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rIdNumbering" Type="{REL}/numbering" Target="numbering.xml"/><Relationship Id="rIdHeader" Type="{REL}/header" Target="header1.xml"/><Relationship Id="rIdFooter" Type="{REL}/footer" Target="footer1.xml"/><Relationship Id="rIdFootnotes" Type="{REL}/footnotes" Target="footnotes.xml"/><Relationship Id="rIdEndnotes" Type="{REL}/endnotes" Target="endnotes.xml"/><Relationship Id="rIdComments" Type="{REL}/comments" Target="comments.xml"/><Relationship Id="rIdCommentsEx" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/><Relationship Id="rIdCommentsIds" Type="http://schemas.microsoft.com/office/2016/09/relationships/commentsIds" Target="commentsIds.xml"/><Relationship Id="rIdCommentsCex" Type="http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible" Target="commentsExtensible.xml"/><Relationship Id="rIdImage" Type="{REL}/image" Target="media/image1.png"/><Relationship Id="rIdLink" Type="{REL}/hyperlink" Target="https://example.com/" TargetMode="External"/></Relationships>"#
    );
    let header = root(
        "hdr",
        &p(
            HEADER,
            r#"<w:pPr><w:pStyle w:val="Header"/></w:pPr>"#,
            &r("", "Header text"),
        ),
    );
    let footer = root(
        "ftr",
        &p(
            FOOTER,
            r#"<w:pPr><w:pStyle w:val="Footer"/></w:pPr>"#,
            &format!(
                r#"{}<w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>"#,
                r("", "Footer page ")
            ),
        ),
    );
    let comments = root(
        "comments",
        &format!(
            r#"<w:comment w:id="0" w:author="Ada" w:date="2026-01-01T00:00:00Z" w:initials="A"><w:p w14:paraId="{COMMENT_PARAGRAPH}" w14:textId="77777777"><w:pPr><w:pStyle w:val="CommentText"/></w:pPr><w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:annotationRef/></w:r><w:r><w:t>{COMMENT_TEXT}</w:t></w:r></w:p></w:comment>"#
        ),
    );
    let parts: Vec<(&str, Vec<u8>)> = vec![
        ("[Content_Types].xml", content_types.as_bytes().to_vec()),
        ("_rels/.rels", package_rels.into_bytes()),
        ("word/document.xml", document(body).into_bytes()),
        ("word/_rels/document.xml.rels", document_rels.into_bytes()),
        ("word/styles.xml", styles().into_bytes()),
        ("word/numbering.xml", numbering().into_bytes()),
        ("word/header1.xml", header.into_bytes()),
        ("word/footer1.xml", footer.into_bytes()),
        ("word/footnotes.xml", notes("footnote", FOOTNOTE, " The footnote.").into_bytes()),
        ("word/endnotes.xml", notes("endnote", ENDNOTE, " The endnote.").into_bytes()),
        ("word/comments.xml", comments.into_bytes()),
        (
            "word/commentsExtended.xml",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w15:commentEx w15:paraId="{COMMENT_PARAGRAPH}" w15:done="0"/></w15:commentsEx>"#).into_bytes(),
        ),
        (
            "word/commentsIds.xml",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w16cid:commentsIds xmlns:w16cid="http://schemas.microsoft.com/office/word/2016/wordml/cid"><w16cid:commentId w16cid:paraId="{COMMENT_PARAGRAPH}" w16cid:durableId="5A1B2C3D"/></w16cid:commentsIds>"#).into_bytes(),
        ),
        (
            "word/commentsExtensible.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w16cex:commentsExtensible xmlns:w16cex="http://schemas.microsoft.com/office/word/2018/wordml/cex"><w16cex:commentExtensible w16cex:durableId="5A1B2C3D" w16cex:dateUtc="2026-01-01T00:00:00Z"/></w16cex:commentsExtensible>"#.as_bytes().to_vec(),
        ),
        ("word/media/image1.png", png()),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
