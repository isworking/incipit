#[cfg(test)]
mod tests {
    use ath_core::epub::container::*;

    #[test]
    fn finds_opf_path() {
        let xml = br#"
            <?xml version="1.0" encoding="UTF-8"?>
            <container version="1.0">
                <rootfiles>
                    <rootfile
                        full-path="OEBPS/content.opf"
                        media-type="application/oebps-package+xml"/>
                </rootfiles>
            </container>
        "#;

        let path = find_opf(xml).unwrap();

        assert_eq!(path, "OEBPS/content.opf");
    }
}
