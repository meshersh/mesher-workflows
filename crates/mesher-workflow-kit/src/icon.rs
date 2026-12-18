// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! A workflow's manifest `icons`: its package's `icon.svg`, embedded.
//!
//! An installed workflow is a connector, and mesher shows a connector's
//! icon from its manifest, but only a `data:` one: it never fetches an
//! `https:` icon. The workflows catalog lists a workflow only when its
//! manifest has one. So every manifest carries [`icons`] of its own
//! `icon.svg`; `tests/packages.rs` checks that it does, and writes them with
//! `MESHER_WRITE_ICONS=1`.
//!
//! ```
//! use mesher_workflow_kit::icon;
//!
//! let icons = icon::icons(br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#);
//! assert_eq!(icons[0]["mimeType"], "image/svg+xml");
//! assert_eq!(icons[0]["src"], "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4=");
//! ```

use serde_json::{Value, json};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The manifest's `icons` for an SVG icon: one entry, its bytes as a base64
/// `data:` URI, of any size.
#[must_use]
pub fn icons(svg: &[u8]) -> Value {
    json!([{
        "src": format!("data:image/svg+xml;base64,{}", base64(svg)),
        "mimeType": "image/svg+xml",
        "sizes": ["any"],
    }])
}

/// `bytes` in standard base64 (RFC 4648 §4), padded.
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_as_rfc_4648_does() {
        // RFC 4648 §10's test vectors.
        let vectors = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, encoded) in vectors {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn icons_are_one_svg_data_uri_of_any_size() {
        assert_eq!(
            icons(b"<svg/>"),
            json!([{"src": "data:image/svg+xml;base64,PHN2Zy8+", "mimeType": "image/svg+xml", "sizes": ["any"]}])
        );
    }
}
