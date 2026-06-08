use quick_xml::{Reader, events::Event};

use crate::error::Error;

pub fn find_opf(container_xml: &[u8]) -> Result<String, Error> {
    let mut reader = Reader::from_reader(container_xml);

    loop {
        match reader.read_event()? {
            Event::Start(ref e) | Event::Empty(ref e) if e.name().as_ref() == b"rootfile" => {
                for attr in e.attributes() {
                    let attr = attr?;

                    if attr.key.as_ref() == b"full-path" {
                        return Ok(attr
                            .decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                reader.decoder(),
                            )?
                            .into_owned());
                    }
                }
            }

            Event::Eof => break,

            _ => {}
        }
    }

    Err(Error::OpfNotFound)
}
