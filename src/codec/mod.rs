//! Compression and image/text codecs.
pub mod cn_text;
pub mod image;
pub mod lzss;
pub mod sjis;
pub mod sjis_table;
pub mod tga;

#[cfg(windows)]
mod win_webp;
