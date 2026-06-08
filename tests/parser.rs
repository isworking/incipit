#[cfg(test)]
mod tests {
    use ath_core::epub::{opf::*, parser::*};

    #[test]
    fn builds_book_from_opf() {
        let opf = OpfDocument {
            title: "Overlord".into(),
            author: Some("Kugane Maruyama".into()),
            description: None,

            cover_image: None,

            manifest: vec![
                OpfManifestItem {
                    id: "chapter1".into(),
                    href: "chapter1.xhtml".into(),
                    media_type: "application/xhtml+xml".into(),
                },
                OpfManifestItem {
                    id: "cover".into(),
                    href: "cover.jpg".into(),
                    media_type: "image/jpeg".into(),
                },
            ],

            spine: vec!["chapter1".into()],
        };

        let book = build_book(opf);

        assert_eq!(book.title, "Overlord");

        assert_eq!(book.author.as_deref(), Some("Kugane Maruyama"));

        assert_eq!(book.chapters.len(), 1);

        assert_eq!(book.chapters[0].href, "chapter1.xhtml");

        assert_eq!(book.assets.len(), 1);

        assert_eq!(book.assets[0].href, "cover.jpg");
    }
}
