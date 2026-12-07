#[cfg(test)]
mod tests {
    use incipit::epub::opf::*;

    #[test]
    fn parses_basic_opf() {
        let xml = br#"
            <?xml version="1.0" encoding="UTF-8"?>
            <package>

                <metadata>
                    <dc:title>Overlord</dc:title>
                    <dc:creator>Kugane Maruyama</dc:creator>
                </metadata>

                <manifest>
                    <item
                        id="chapter1"
                        href="text/chapter1.xhtml"
                        media-type="application/xhtml+xml"/>

                    <item
                        id="cover"
                        href="images/cover.jpg"
                        media-type="image/jpeg"/>
                </manifest>

                <spine>
                    <itemref idref="chapter1"/>
                </spine>

            </package>
        "#;

        let opf = parse_opf(xml).unwrap();

        assert_eq!(opf.title, "Overlord");

        assert_eq!(opf.authors.first().map(|a| a.name.as_str()), Some("Kugane Maruyama"));

        assert_eq!(opf.manifest.len(), 2);

        assert_eq!(opf.manifest[0].id, "chapter1");
        assert_eq!(opf.manifest[0].href, "text/chapter1.xhtml");
        assert_eq!(opf.manifest[0].media_type, "application/xhtml+xml");

        assert_eq!(opf.spine.iter().map(|s| s.idref.as_str()).collect::<Vec<_>>(), vec!["chapter1"]);
    }

    #[test]
    fn parses_opf_without_author() {
        let xml = br#"
        <package>

            <metadata>
                <dc:title>Unnamed Book</dc:title>
            </metadata>

            <manifest />

            <spine />

        </package>
    "#;

        let opf = parse_opf(xml).unwrap();

        assert_eq!(opf.title, "Unnamed Book");

        assert!(opf.authors.is_empty());
    }
}
