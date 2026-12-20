//! FBX 7.4 binary records. All offsets are absolute, properties are little-endian.
//! The interchange limits keep each uncompressed mesh below the 32-bit file limit.
use super::{Result, invalid};
use std::io::Write;

pub(super) enum Prop<'a> {
    I(i32),
    L(i64),
    D(f64),
    S(&'a str),
    Raw(&'a [u8]),
}

pub(super) struct Binary(Vec<u8>);
pub(super) struct Block(usize);
const VERSION: u32 = 7400;
const END: [u8; 13] = [0; 13];

impl Binary {
    pub fn new() -> Self {
        let mut bytes = b"Kaydara FBX Binary  \x00\x1a\x00".to_vec();
        bytes.extend(VERSION.to_le_bytes());
        Self(bytes)
    }
    fn header(&mut self, name: &str, count: usize) -> Block {
        let start = self.0.len();
        self.0.extend([0; 4]);
        self.0.extend((count as u32).to_le_bytes());
        self.0.extend([0; 4]);
        self.0.push(name.len() as u8);
        self.0.extend(name.as_bytes());
        Block(start)
    }
    fn property_size(&mut self, block: &Block) {
        let start = block.0;
        let size = self.0.len() - start - 13 - self.0[start + 12] as usize;
        self.0[start + 8..start + 12].copy_from_slice(&(size as u32).to_le_bytes());
    }
    pub fn begin(&mut self, name: &str, props: &[Prop<'_>]) -> Block {
        let block = self.header(name, props.len());
        for p in props {
            use Prop::*;
            match p {
                I(i) => {
                    self.0.push(b'I');
                    self.0.extend(i.to_le_bytes());
                }
                L(i) => {
                    self.0.push(b'L');
                    self.0.extend(i.to_le_bytes());
                }
                D(f) => {
                    self.0.push(b'D');
                    self.0.extend(f.to_le_bytes());
                }
                S(s) => self.blob(b'S', s.as_bytes()),
                Raw(bytes) => self.blob(b'R', bytes),
            }
        }
        self.property_size(&block);
        block
    }
    fn blob(&mut self, tag: u8, bytes: &[u8]) {
        self.0.push(tag);
        self.0.extend((bytes.len() as u32).to_le_bytes());
        self.0.extend(bytes);
    }
    pub fn node(&mut self, name: &str, props: &[Prop<'_>]) {
        let block = self.begin(name, props);
        self.finish(block);
    }
    fn finish(&mut self, block: Block) {
        let size = self.0.len() as u32;
        self.0[block.0..block.0 + 4].copy_from_slice(&size.to_le_bytes());
    }
    pub fn end(&mut self, block: Block) {
        self.0.extend(END);
        self.finish(block);
    }
    fn array<const N: usize>(
        &mut self,
        name: &str,
        tag: u8,
        values: impl Iterator<Item = [u8; N]>,
    ) {
        let block = self.header(name, 1);
        self.0.push(tag);
        let start = self.0.len();
        self.0.extend([0; 12]); // element count, no compression, payload size
        for bytes in values {
            self.0.extend(bytes);
        }
        let len = self.0.len() - start - 12;
        self.0[start..start + 4].copy_from_slice(&((len / N) as u32).to_le_bytes());
        self.0[start + 8..start + 12].copy_from_slice(&(len as u32).to_le_bytes());
        self.property_size(&block);
        self.finish(block);
    }
    pub fn ints(&mut self, name: &str, values: impl IntoIterator<Item = i32>) {
        self.array(name, b'i', values.into_iter().map(i32::to_le_bytes));
    }
    pub fn doubles(&mut self, name: &str, values: impl IntoIterator<Item = f64>) {
        self.array(name, b'd', values.into_iter().map(f64::to_le_bytes));
    }
    pub fn write(mut self, mut file: impl Write) -> Result<()> {
        self.0.extend(END);
        self.0.extend([
            0xfa, 0xbc, 0xab, 0x09, 0xd0, 0xc8, 0xd4, 0x66, 0xb1, 0x76, 0xfb, 0x83, 0x1c, 0xf7,
            0x26, 0x7e,
        ]);
        self.0.resize(self.0.len().next_multiple_of(16) + 4, 0);
        self.0.extend(VERSION.to_le_bytes());
        self.0.extend([0; 120]);
        self.0.extend([
            0xf8, 0x5a, 0x8c, 0x6a, 0xde, 0xf5, 0xd9, 0x7e, 0xec, 0xe9, 0x0c, 0xe3, 0x75, 0x8f,
            0x29, 0x0b,
        ]);
        if self.0.len() > u32::MAX as usize {
            return Err(invalid("Mesh exceeds the FBX 7.4 file limit."));
        }
        file.write_all(&self.0)?;
        Ok(())
    }
}
