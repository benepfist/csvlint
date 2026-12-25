//! Ein- und Ausgabe über Blobs: Die Eingabe wird blockweise gelesen, die
//! Ausgabe blockweise an den Browser abgegeben. So liegt keine der beiden
//! vollständig im WASM-Speicher.

use std::cell::RefCell;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::rc::Rc;

use anyhow::Result;
use csvlint_core::Source;
use csvlint_core::check::ReadSeek;
use js_sys::{Array, Uint8Array};
use wasm_bindgen::JsValue;
use web_sys::{Blob, BlobPropertyBag, FileReaderSync};

use crate::events::Events;

/// Größe der Blöcke beim Lesen und Schreiben.
const CHUNK: usize = 1024 * 1024;

pub struct BlobSource<'e> {
    blob: Blob,
    events: &'e Events,
}

impl<'e> BlobSource<'e> {
    pub fn new(blob: Blob, events: &'e Events) -> Self {
        Self { blob, events }
    }
}

impl Source for BlobSource<'_> {
    fn open(&self) -> Result<Box<dyn ReadSeek + '_>> {
        Ok(Box::new(BlobReader {
            source: self,
            reader: FileReaderSync::new().map_err(io_error)?,
            size: self.blob.size() as u64,
            pos: 0,
            chunk: Vec::new(),
            chunk_start: 0,
        }))
    }
}

struct BlobReader<'a> {
    source: &'a BlobSource<'a>,
    reader: FileReaderSync,
    size: u64,
    pos: u64,
    /// Zuletzt gelesener Block ab `chunk_start`.
    chunk: Vec<u8>,
    chunk_start: u64,
}

impl BlobReader<'_> {
    /// Rest des aktuellen Blocks ab `pos`; leer, wenn `pos` außerhalb liegt.
    fn buffered(&self) -> &[u8] {
        self.pos
            .checked_sub(self.chunk_start)
            .and_then(|offset| usize::try_from(offset).ok())
            .and_then(|offset| self.chunk.get(offset..))
            .unwrap_or_default()
    }

    fn load(&mut self) -> io::Result<()> {
        // je Block: Fortschritt und gesammelte Befunde melden
        self.source.events.flush();
        self.source.events.progress();
        let end = (self.pos + CHUNK as u64).min(self.size);
        let slice = self
            .source
            .blob
            .slice_with_f64_and_f64(self.pos as f64, end as f64)
            .map_err(io_error)?;
        let buffer = self.reader.read_as_array_buffer(&slice).map_err(io_error)?;
        self.chunk = Uint8Array::new(&buffer).to_vec();
        self.chunk_start = self.pos;
        if self.chunk.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
}

impl Read for BlobReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.size {
            return Ok(0);
        }
        if self.buffered().is_empty() {
            self.load()?;
        }
        let data = self.buffered();
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for BlobReader<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(pos) => Some(pos),
            SeekFrom::End(offset) => self.size.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.pos.checked_add_signed(offset),
        };
        self.pos = pos.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}

/// Sammelt Ausgaben in einem Blob. Klone schreiben in denselben Blob.
#[derive(Clone, Default)]
pub struct BlobWriter(Rc<RefCell<Parts>>);

#[derive(Default)]
struct Parts {
    buf: Vec<u8>,
    /// Fertige Blöcke; der Browser kann Blobs auf die Festplatte auslagern.
    blobs: Array,
}

impl Parts {
    fn push_chunk(&mut self) -> Result<(), JsValue> {
        if !self.buf.is_empty() {
            let bytes = Uint8Array::from(self.buf.as_slice());
            let blob = Blob::new_with_u8_array_sequence(&Array::of1(&bytes))?;
            self.blobs.push(&blob);
            self.buf.clear();
        }
        Ok(())
    }
}

impl BlobWriter {
    pub fn into_blob(self, mime: &str) -> Result<Blob, JsValue> {
        let mut parts = self.0.borrow_mut();
        parts.push_chunk()?;
        let options = BlobPropertyBag::new();
        options.set_type(mime);
        Blob::new_with_blob_sequence_and_options(&parts.blobs, &options)
    }
}

impl Write for BlobWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut parts = self.0.borrow_mut();
        parts.buf.extend_from_slice(buf);
        if parts.buf.len() >= CHUNK {
            parts.push_chunk().map_err(io_error)?;
        }
        Ok(buf.len())
    }

    /// Der Rest wird erst in [`BlobWriter::into_blob`] abgegeben.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Fehler des Browsers, z.B. wenn sich die Datei während des Lesens ändert.
fn io_error(err: JsValue) -> io::Error {
    let text = js_sys::Reflect::get(&err, &"message".into())
        .ok()
        .and_then(|m| m.as_string())
        .unwrap_or_else(|| format!("{err:?}"));
    io::Error::other(format!(
        "Zugriff auf die Datei fehlgeschlagen; wurde sie inzwischen geändert, bitte neu öffnen ({text})"
    ))
}
