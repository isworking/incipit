#[cfg(test)]
mod tests {
    use ath_core::epub::parser::get_chapter_title;

    #[test]
    fn extracts_first_heading() {
        let html = b"<html><body><p>intro</p><h1>The Real Title</h1><p>more</p></body></html>";

        assert_eq!(get_chapter_title(html).as_deref(), Some("The Real Title"));
    }

    #[test]
    fn handles_nested_markup_in_heading() {
        let html = b"<html><body><h2>Chapter <em>One</em></h2></body></html>";

        assert_eq!(get_chapter_title(html).as_deref(), Some("Chapter One"));
    }

    #[test]
    fn returns_none_without_heading() {
        let html = b"<html><body><p>no headings here</p></body></html>";

        assert_eq!(get_chapter_title(html), None);
    }

    #[test]
    fn returns_none_on_garbage() {
        assert_eq!(get_chapter_title(b"<html><nav><<broken"), None);
        assert_eq!(get_chapter_title(b""), None);
    }
}
