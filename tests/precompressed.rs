//! Files written already compressed, as pieces compressed elsewhere

#![cfg(feature = "deflate-flate2")]

use std::io::{Cursor, Read, Write};

use flate2::{Compress, Compression, FlushCompress, Status};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// `data` as raw DEFLATE in independent pieces of `piece` bytes, each ended
/// on a byte boundary by a sync flush and the last by the stream's end, as
/// pigz joins them.
fn deflate_in_pieces(data: &[u8], piece: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let chunks: Vec<&[u8]> = if data.is_empty() {
        vec![&[]]
    } else {
        data.chunks(piece).collect()
    };
    for (index, chunk) in chunks.iter().enumerate() {
        let last = index + 1 == chunks.len();
        let mut compress = Compress::new(Compression::default(), false);
        let mut buffer = Vec::with_capacity(chunk.len() * 2 + 1024);
        let flush = if last {
            FlushCompress::Finish
        } else {
            FlushCompress::Sync
        };
        let status = compress.compress_vec(chunk, &mut buffer, flush).unwrap();
        assert_eq!(compress.total_in() as usize, chunk.len());
        if last {
            assert_eq!(status, Status::StreamEnd);
        }
        out.extend_from_slice(&buffer);
    }
    out
}

fn text(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| b"precompressed "[i % 14] ^ (i / 997) as u8)
        .collect()
}

fn write_files(mut writer: ZipWriter<impl Write + std::io::Seek>, files: &[(&str, Vec<u8>)]) {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in files {
        writer.start_precompressed_file(*name, options).unwrap();
        writer.write_all(&deflate_in_pieces(data, 4096)).unwrap();
        writer
            .finish_precompressed_file(crc32fast::hash(data), data.len() as u64)
            .unwrap();
    }
    writer.add_directory("folder", options).unwrap();
    writer.start_file("folder/plain.txt", options).unwrap();
    writer.write_all(b"written the usual way").unwrap();
    writer.finish().unwrap();
}

fn check(bytes: &[u8], files: &[(&str, Vec<u8>)]) {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.len(), files.len() + 2);
    for (name, data) in files {
        let mut file = archive.by_name(name).unwrap();
        assert_eq!(file.compression(), CompressionMethod::Deflated);
        assert_eq!(file.size(), data.len() as u64);
        assert_eq!(file.crc32(), crc32fast::hash(data));
        let mut back = Vec::new();
        file.read_to_end(&mut back).unwrap();
        assert_eq!(&back, data, "{name}");
    }
    let mut plain = String::new();
    archive
        .by_name("folder/plain.txt")
        .unwrap()
        .read_to_string(&mut plain)
        .unwrap();
    assert_eq!(plain, "written the usual way");
}

fn files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("empty.txt", Vec::new()),
        ("one piece.txt", text(1000)),
        ("many pieces.txt", text(100_000)),
    ]
}

#[test]
fn precompressed_files_read_back_from_a_stream() {
    let files = files();
    let mut out = Vec::new();
    {
        let writer = ZipWriter::new_stream(&mut out);
        write_files(writer, &files);
    }
    check(&out, &files);
}

#[test]
fn precompressed_files_read_back_from_a_seekable_writer() {
    let files = files();
    let mut out = Cursor::new(Vec::new());
    {
        let writer = ZipWriter::new(&mut out);
        write_files(writer, &files);
    }
    check(out.get_ref(), &files);
}

#[test]
fn a_precompressed_file_too_big_without_large_file_is_refused() {
    let mut writer = ZipWriter::new_stream(Vec::new());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer.start_precompressed_file("big", options).unwrap();
    writer.write_all(&deflate_in_pieces(b"", 1)).unwrap();
    assert!(
        writer
            .finish_precompressed_file(0, u64::from(u32::MAX) + 1)
            .is_err()
    );
}
