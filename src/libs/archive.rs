//! `gzip` and `zip`.
use crate::native::native;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

fn io(path: &Path) -> impl Fn(std::io::Error) -> String { move |e| format!("{}: {}", path.display(), crate::runtime::io_text(&e)) }
fn open(path: &str) -> Result<ZipArchive<std::io::BufReader<File>>, String> {
    let f = File::open(path).map_err(io(Path::new(path)))?;
    ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| format!("{path}: {e}"))
}

/// Adds a file, or a folder with everything in it.
fn add(z: &mut ZipWriter<File>, path: &Path, name: &str, own: &Path) -> Result<(), String> {
    let info = std::fs::symlink_metadata(path).map_err(io(path))?;
    let time = info.modified().ok().and_then(|t| jiff::Timestamp::try_from(t).ok()).map(|t| jiff::tz::TimeZone::system().to_datetime(t))
        .and_then(|t| zip::DateTime::from_date_and_time(t.year() as u16, t.month() as u8, t.day() as u8, t.hour() as u8, t.minute() as u8, t.second() as u8).ok()).unwrap_or_default();
    let how = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).last_modified_time(time);
    let bad = |e: zip::result::ZipError| format!("{}: {e}", path.display());
    // A link could lead anywhere, also back to a folder above.
    if info.is_symlink() { return Ok(()); }
    if info.is_dir() {
        if !name.is_empty() { z.add_directory(name, how).map_err(bad)?; }
        let mut names: Vec<_> = std::fs::read_dir(path).map_err(io(path))?.flatten().map(|e| e.file_name()).collect();
        names.sort();
        for n in names { add(z, &path.join(&n), &format!("{name}{}{}", if name.is_empty() { "" } else { "/" }, n.to_string_lossy()), own)?; }
        return Ok(());
    }
    // The archive can be inside the folder that is being packed.
    if path.canonicalize().is_ok_and(|p| p == own) { return Ok(()); }
    z.start_file(name, how.large_file(info.len() >= u32::MAX as u64)).map_err(bad)?;
    std::io::copy(&mut File::open(path).map_err(io(path))?, z).map_err(io(path))?;
    Ok(())
}

native! { table:
    fn gzip_compress(b: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        e.write_all(b).and_then(|_| e.finish()).expect("writing to memory")
    }
    fn gzip_decompress(b: &[u8], limit: i64) -> Result<Vec<u8>, String> {
        let mut out = vec![];
        flate2::read::MultiGzDecoder::new(b).take(limit.max(0) as u64 + 1).read_to_end(&mut out).map_err(|_| "this is not gzip data, or it is damaged")?;
        if out.len() as i64 > limit { return Err(format!("the data is larger than {limit} bytes when opened")); }
        Ok(out)
    }

    fn zip_create(path: &str, items: Vec<&str>) -> Result<(), String> {
        let p = Path::new(path);
        let mut z = ZipWriter::new(File::create(p).map_err(io(p))?);
        let own = p.canonicalize().unwrap_or_default();
        for i in items {
            let i = Path::new(i);
            // "." and ".." have no name of their own, their contents go to the top.
            let name = i.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            if let Err(e) = add(&mut z, i, &name, &own) { drop(z); let _ = std::fs::remove_file(p); return Err(e); }
        }
        z.finish().map_err(|e| format!("{path}: {e}"))?;
        Ok(())
    }
    fn zip_list(path: &str) -> Result<Vec<(String, i64, i64, bool)>, String> {
        let mut z = open(path)?;
        (0..z.len()).map(|i| z.by_index_raw(i).map(|f| (f.name().unwrap_or_default().into_owned(), f.size() as i64, f.compressed_size() as i64, f.is_dir())).map_err(|e| format!("{path}: {e}"))).collect()
    }
    fn zip_extract(path: &str, to: &str) -> Result<i64, String> {
        let mut z = open(path)?;
        let to = Path::new(to);
        let mut count = 0;
        // All names are checked before the first file is written.
        for i in 0..z.len() {
            let f = z.by_index_raw(i).map_err(|e| format!("{path}: {e}"))?;
            if f.enclosed_name().is_none() { return Err(format!("{path}: '{}' would be written outside the folder", f.name().unwrap_or_default())); }
        }
        std::fs::create_dir_all(to).map_err(io(to))?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|e| format!("{path}: {e}"))?;
            if f.is_symlink() { continue; }
            let p = to.join(f.enclosed_name().unwrap_or_default());
            if f.is_dir() { std::fs::create_dir_all(&p).map_err(io(&p))?; continue; }
            if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(io(d))?; }
            std::io::copy(&mut f, &mut File::create(&p).map_err(io(&p))?).map_err(io(&p))?;
            count += 1;
        }
        Ok(count)
    }
    fn zip_read(path: &str, name: &str) -> Result<Vec<u8>, String> {
        let mut z = open(path)?;
        let mut f = z.by_name(name).map_err(|_| format!("{path}: there is no '{name}' in the archive"))?;
        let mut out = vec![];
        f.read_to_end(&mut out).map_err(io(Path::new(path)))?;
        Ok(out)
    }
}
